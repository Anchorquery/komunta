//! What every planner shares, whoever it is: it is asked once, its answer
//! is read and checked, and a broken plan goes back to it once with the
//! list of what is wrong, in the same conversation. The engine's
//! `motor/cerebros/__init__.py`.

use std::fmt;
use std::path::{Path, PathBuf};

use analisis::descripcion::google::ErrorGemini;
use analisis::descripcion::respuesta::leer_json;
use chrono::{DateTime, FixedOffset};
use serde_json::Value;

use super::validar::validar;
use super::voz::Voz;

/// How many times a broken plan goes back to be corrected.
const MAX_CORRECCIONES: usize = 1;
const CORRECCION: &str =
    "Tu respuesta tiene estos errores; devuelve solo el JSON completo corregido, sin texto alrededor:\n- ";

/// Why a planner gave no plan.
#[derive(Clone, Debug, PartialEq)]
pub enum Fallo {
    /// Gemini's free quota is spent; it renews then.
    Cuota(DateTime<FixedOffset>),
    /// Anything else, in a sentence.
    Otro(String),
}

impl fmt::Display for Fallo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Fallo::Cuota(renovacion) => ErrorGemini::CuotaAgotada(*renovacion).fmt(f),
            Fallo::Otro(texto) => f.write_str(texto),
        }
    }
}

impl std::error::Error for Fallo {}

impl From<std::io::Error> for Fallo {
    fn from(error: std::io::Error) -> Self {
        Fallo::Otro(error.to_string())
    }
}

/// A failed call to `proveedor`'s API, in a sentence: the status and what
/// the API said about it.
pub(super) fn fallo_http(proveedor: &str, error: ureq::Error) -> Fallo {
    match error {
        ureq::Error::Status(codigo, respuesta) => {
            let cuerpo = respuesta.into_string().unwrap_or_default();
            let mensaje = serde_json::from_str::<Value>(&cuerpo)
                .ok()
                .and_then(|v| v["error"]["message"].as_str().map(str::to_owned))
                .unwrap_or(cuerpo);
            Fallo::Otro(format!("{proveedor}: {codigo}: {}", mensaje.chars().take(300).collect::<String>()))
        }
        ureq::Error::Transport(error) => Fallo::Otro(format!("{proveedor}: {error}")),
    }
}

/// One planner: an API or a command-line AI, keeping its own conversation.
pub trait Conector: Send {
    /// Its `ia.modo` name: "anthropic", "claude_code"...
    fn nombre(&self) -> &'static str;
    /// Asks for the plan: the prompt `pedido` and the contact sheets
    /// `hojas` of the job in `trabajo`. Returns what it answered.
    fn primera(&mut self, trabajo: &Path, pedido: &str, hojas: &[PathBuf]) -> Result<String, Fallo>;
    /// Goes on with the same conversation: `mensaje` after its last
    /// answer.
    fn corregir(&mut self, trabajo: &Path, mensaje: &str) -> Result<String, Fallo>;
    /// What each call cost or said, for `ia/uso_<nombre>.json`.
    fn uso(&self) -> &[Value];
}

/// What a plan is checked against: the job's JSON files.
#[derive(Clone, Copy, Debug)]
pub struct Material<'a> {
    /// `analisis.json`.
    pub analisis: &'a Value,
    /// `inventario.json`.
    pub inventario: &'a Value,
}

/// Asks `conector` for the plan and checks it, with one round of
/// corrections; writes it as the job's `ia/plan.json`.
pub fn planificar(
    conector: &mut dyn Conector,
    trabajo: &Path,
    pedido: &str,
    hojas: &[PathBuf],
    material: Material,
) -> Result<Value, Fallo> {
    planificar_como(conector, trabajo, pedido, hojas, material, None, "")
}

/// [`planificar`], its answers kept as `respuesta_<nombre>_<etiqueta><n>.md`
/// (the second pass's beside the first plan's), over the voice `voz` when
/// it is settled: what is said is that, whatever the planner copies.
pub fn planificar_como(
    conector: &mut dyn Conector,
    trabajo: &Path,
    pedido: &str,
    hojas: &[PathBuf],
    material: Material,
    voz: Option<&Voz>,
    etiqueta: &str,
) -> Result<Value, Fallo> {
    let pregunta = Pregunta { trabajo, pedido, hojas, etiqueta, que: "un plan válido" };
    let plan = preguntar(conector, &pregunta, &|mut plan| {
        if let Some(voz) = voz {
            voz.imponer(&mut plan).map_err(|error| vec![error])?;
        }
        let errores = validar(&plan, material.analisis, material.inventario);
        if errores.is_empty() { Ok(plan) } else { Err(errores) }
    })?;
    escribir_plan(trabajo, &plan)?;
    Ok(plan)
}

/// One thing asked of a planner.
pub(super) struct Pregunta<'a> {
    /// The job's folder.
    pub trabajo: &'a Path,
    /// The prompt.
    pub pedido: &'a str,
    /// The contact sheets to look at; none when words are enough.
    pub hojas: &'a [PathBuf],
    /// What its answers are filed under, `respuesta_<nombre>_<etiqueta><n>.md`.
    pub etiqueta: &'a str,
    /// What it is, for the failure: "un plan válido".
    pub que: &'a str,
}

/// Asks `conector` and reads the answer with `leer`; when that finds it
/// wrong, asks once more with what is wrong. Every answer is kept in `ia/`.
pub(super) fn preguntar<T>(
    conector: &mut dyn Conector,
    pregunta: &Pregunta,
    leer: &dyn Fn(Value) -> Result<T, Vec<String>>,
) -> Result<T, Fallo> {
    let Pregunta { trabajo, etiqueta, .. } = *pregunta;
    let mut texto = conector.primera(trabajo, pregunta.pedido, pregunta.hojas)?;
    let ia = trabajo.join("ia");
    let mut intento = 0;
    let resultado = loop {
        let respuesta = ia.join(format!("respuesta_{}_{etiqueta}{intento}.md", conector.nombre()));
        std::fs::write(respuesta, &texto)?;
        let leida = leer_json(&texto)
            .map_err(|error| vec![format!("La respuesta no es JSON válido: {error}")])
            .and_then(leer);
        match leida {
            Err(errores) if intento < MAX_CORRECCIONES => {
                intento += 1;
                texto = conector.corregir(trabajo, &format!("{CORRECCION}{}", errores.join("\n- ")))?;
            }
            otra => break otra,
        }
    };
    let uso = serde_json::to_string_pretty(conector.uso()).unwrap_or_default();
    std::fs::write(ia.join(format!("uso_{}.json", conector.nombre())), uso)?;
    resultado.map_err(|errores| {
        Fallo::Otro(format!("{}: no devolvió {}:\n- {}", conector.nombre(), pregunta.que, errores.join("\n- ")))
    })
}

/// Writes `plan` as the job's `ia/plan.json`, indented as the engine does.
pub fn escribir_plan(trabajo: &Path, plan: &Value) -> std::io::Result<()> {
    let mut texto = Vec::new();
    let formato = serde_json::ser::PrettyFormatter::with_indent(b" ");
    let mut escritor = serde_json::Serializer::with_formatter(&mut texto, formato);
    serde::Serialize::serialize(plan, &mut escritor).map_err(std::io::Error::other)?;
    std::fs::write(trabajo.join("ia").join("plan.json"), texto)
}

#[cfg(test)]
pub(crate) mod pruebas {
    //! A planner that answers what it is given, for the tests.

    use super::*;
    use std::collections::VecDeque;

    pub struct Guionizado {
        pub nombre: &'static str,
        pub respuestas: VecDeque<Result<String, Fallo>>,
        pub mensajes: Vec<String>,
    }

    impl Guionizado {
        pub fn new(nombre: &'static str, respuestas: Vec<Result<&str, Fallo>>) -> Self {
            let respuestas = respuestas.into_iter().map(|r| r.map(str::to_owned)).collect();
            Self { nombre, respuestas, mensajes: Vec::new() }
        }

        fn siguiente(&mut self) -> Result<String, Fallo> {
            self.respuestas.pop_front().unwrap_or(Err(Fallo::Otro("sin respuesta".into())))
        }
    }

    impl Conector for Guionizado {
        fn nombre(&self) -> &'static str {
            self.nombre
        }

        fn primera(&mut self, _: &Path, pedido: &str, _: &[PathBuf]) -> Result<String, Fallo> {
            self.mensajes.push(pedido.to_owned());
            self.siguiente()
        }

        fn corregir(&mut self, _: &Path, mensaje: &str) -> Result<String, Fallo> {
            self.mensajes.push(mensaje.to_owned());
            self.siguiente()
        }

        fn uso(&self) -> &[Value] {
            &[]
        }
    }

    pub fn trabajo(nombre: &str) -> PathBuf {
        let trabajo = std::env::temp_dir().join(format!("komunta-plan-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&trabajo);
        std::fs::create_dir_all(trabajo.join("ia")).unwrap();
        trabajo
    }

    pub fn material() -> (Value, Value) {
        let analisis = serde_json::json!({"clips": [{"id": "A", "duracion": 5.0,
            "transcripcion": {"palabras": [{}, {}, {}]}}]});
        (analisis, serde_json::json!({"imagenes": []}))
    }

    pub const BUENO: &str = "```json\n{\"tomas\": [{\"clip\": \"A\", \"desde\": 0, \"hasta\": 2}]} // fin\n```";
}

#[cfg(test)]
mod tests {
    use super::pruebas::*;
    use super::*;

    #[test]
    fn a_broken_plan_goes_back_once_with_what_is_wrong() {
        let trabajo = trabajo("correccion");
        let (analisis, inventario) = material();
        let material = Material { analisis: &analisis, inventario: &inventario };
        let mut ia = Guionizado::new("prueba", vec![Ok("{\"tomas\": [{\"clip\": \"B\", \"desde\": 0, \"hasta\": 1}]}"), Ok(BUENO)]);
        let plan = planificar(&mut ia, &trabajo, "pedido", &[], material).unwrap();
        assert_eq!(plan["tomas"][0]["clip"], "A");
        assert_eq!(ia.mensajes[1], format!("{CORRECCION}tomas[0]: el clip «B» no existe."));
        assert!(trabajo.join("ia/respuesta_prueba_0.md").exists());
        assert!(trabajo.join("ia/respuesta_prueba_1.md").exists());
        let escrito = std::fs::read_to_string(trabajo.join("ia/plan.json")).unwrap();
        assert!(escrito.starts_with("{\n \"tomas\": [\n  {"), "{escrito}");
        let _ = std::fs::remove_dir_all(&trabajo);
    }

    #[test]
    fn a_plan_still_broken_after_the_correction_is_a_failure() {
        let trabajo = trabajo("roto");
        let (analisis, inventario) = material();
        let material = Material { analisis: &analisis, inventario: &inventario };
        let mut ia = Guionizado::new("prueba", vec![Ok("no sé"), Ok("{\"tomas\": []}")]);
        let fallo = planificar(&mut ia, &trabajo, "pedido", &[], material).unwrap_err();
        assert_eq!(fallo, Fallo::Otro("prueba: no devolvió un plan válido:\n- El plan no tiene tomas.".into()));
        assert!(ia.mensajes[1].contains("La respuesta no es JSON válido: no hay ningún objeto JSON"));
        assert!(!trabajo.join("ia/plan.json").exists());
        let _ = std::fs::remove_dir_all(&trabajo);
    }
}
