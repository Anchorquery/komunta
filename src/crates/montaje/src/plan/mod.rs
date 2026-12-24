//! The montage plan, asked of an AI: the port of the engine's `motor/ia.py`,
//! `motor/cerebros/` and `motor/validar.py`.
//!
//! [`preparar`] does what the engine's `preparar` did after the analysis:
//! the contact sheets, what is said ([`voz`]), the prompt ([`pedido`]) and
//! the plan from the planner `ia.modo` names - an API or a command-line AI on the team's
//! subscription ([`cadena`]) - checked ([`validar`]) and corrected once
//! when it is broken ([`cerebro`]). The plan is kept as the job's first
//! version.

pub mod anthropic;
pub mod cadena;
pub mod cerebro;
pub mod clis;
pub mod deepseek;
pub mod google;
pub mod ollama;
pub mod openai;
pub mod pedido;
pub mod proceso;
pub mod repaso;
pub mod validar;
pub mod voz;

use std::path::{Path, PathBuf};

use analisis::Inventario;
use serde::Deserialize;
use serde_json::{Map, Value, json};

pub use cadena::{Cadena, Entorno};
pub use cerebro::{Fallo, Material};
pub use repaso::{Nota, Repaso, repasar};

pub use voz::Voz;

use crate::entrada::Analisis;
use crate::estado;
use crate::avance::Avance;

/// A job ready to be planned.
#[derive(Clone, Debug)]
pub struct Encargo<'a> {
    /// The job's folder: its inventory and analysis are there.
    pub trabajo: &'a Path,
    /// The template's name, as the prompt says it.
    pub plantilla: &'a str,
    /// The recipe's rules, and the team's request.
    pub reglas: &'a str,
    /// The engine's settings and the keys.
    pub entorno: Entorno,
}

/// How the planning ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Resultado {
    /// The plan, now the job's `ia/plan.json`, and who made it.
    Plan {
        /// The plan.
        plan: Value,
        /// The planner that made it.
        cerebro: String,
    },
    /// `ia.modo` is "manual" and no one has written `ia/plan.json` yet:
    /// the prompt waits in `ia/pedido.md`.
    Esperando(PathBuf),
}

/// Draws the job's contact sheets, writes the prompt and asks for the plan,
/// telling `avisar` how it goes.
pub fn preparar(encargo: &Encargo, mut avisar: impl FnMut(Avance)) -> Result<Resultado, Fallo> {
    let trabajo = encargo.trabajo;
    let modo = encargo.entorno.config["ia"]["modo"].as_str().unwrap_or("manual").to_owned();
    let inventario = leer_json(&trabajo.join("inventario.json"))?;
    let analisis = leer_json(&trabajo.join("analisis.json"))?;
    let hojas = hojas(trabajo)?;
    estado::guardar(trabajo, "planificando", Map::new())?;
    let ia = trabajo.join("ia");
    std::fs::create_dir_all(&ia)?;
    let mut cadena = Cadena::crear(&encargo.entorno)?;
    let voz = match &mut cadena {
        Some(cadena) => {
            aviso(&mut avisar, 0.0, format!("Eligiendo lo que se dice ({modo})"));
            elegir_voz(cadena, trabajo, &inventario, &analisis, encargo.reglas)?
        }
        None => None,
    };
    aviso(&mut avisar, 0.4, format!("Pidiendo el plan ({modo})"));
    let mut pedido = pedido::construir(trabajo, &inventario, &analisis, &hojas, encargo.plantilla, encargo.reglas);
    if let Some(voz) = &voz {
        pedido = format!("{pedido}\n\n{}", voz.seccion());
    }
    std::fs::write(ia.join("pedido.md"), &pedido)?;
    let material = Material { analisis: &analisis, inventario: &inventario };
    let (plan, cerebro, fallos) = match cadena {
        Some(mut cadena) => {
            let plan = cadena.plan_como(trabajo, &pedido, &hojas, material, voz.as_ref(), "")?;
            (plan, cadena.nombre().to_owned(), cadena.fallos)
        }
        None => match leer_json(&ia.join("plan.json")) {
            Ok(plan) => (plan, modo.clone(), Vec::new()),
            Err(_) => return Ok(esperar(trabajo, &mut avisar)?),
        },
    };
    crate::versiones::guardar(trabajo, "ia", Some(&format!("Plan inicial ({cerebro})")), &[])?;
    if cerebro != modo {
        let mut extra = Map::new();
        extra.insert("cerebro_usado".into(), json!(cerebro));
        extra.insert("fallos_cerebro".into(), json!(fallos.iter().take(5).collect::<Vec<_>>()));
        estado::anotar(trabajo, extra)?;
        aviso(&mut avisar, 0.9, format!("{modo} no pudo; el plan lo hizo {cerebro}"));
    }
    aviso(&mut avisar, 1.0, resumen(&plan));
    Ok(Resultado::Plan { plan, cerebro })
}

/// The voice of the montage, chosen before the rest and kept as
/// `ia/voz.json`; none when nobody speaks or the video is not led by a
/// voice. When no planner can choose it, the plan is still asked for, whole,
/// as it used to be: only a spent quota, worth waiting for, ends it here.
fn elegir_voz(
    cadena: &mut Cadena,
    trabajo: &Path,
    inventario: &Value,
    analisis: &Value,
    reglas: &str,
) -> Result<Option<Voz>, Fallo> {
    let _ = std::fs::remove_file(trabajo.join("ia").join(voz::ARCHIVO));
    let dichos = Analisis::deserialize(analisis).map_err(|e| Fallo::Otro(format!("analisis.json: {e}")))?;
    let Some(pedido) = pedido::de_la_voz(inventario, analisis, &dichos, reglas) else {
        return Ok(None);
    };
    std::fs::write(trabajo.join("ia").join("pedido_voz.md"), &pedido)?;
    match cadena.voz(trabajo, &pedido, &dichos) {
        Ok(voz) if voz.tomas.is_empty() => Ok(None),
        Ok(voz) => {
            voz.guardar(trabajo, cadena.nombre())?;
            Ok(Some(voz))
        }
        Err(cuota @ Fallo::Cuota(_)) => Err(cuota),
        Err(fallo) => {
            log::warn!("montaje: the voice was not chosen apart, the plan chooses it: {fallo}");
            Ok(None)
        }
    }
}

/// The job's contact sheets, drawn afresh from its analysis.
pub(crate) fn hojas(trabajo: &Path) -> std::io::Result<Vec<PathBuf>> {
    let inventario = Inventario::leer(trabajo)?;
    let celdas = analisis::hojas::celdas(trabajo, &inventario)?;
    analisis::hojas::generar(trabajo, &celdas)
}

fn esperar(trabajo: &Path, avisar: &mut impl FnMut(Avance)) -> std::io::Result<Resultado> {
    estado::guardar(trabajo, "esperando_plan", Map::new())?;
    aviso(avisar, 0.0, "Esperando plan manual (ia/plan.json)".into());
    Ok(Resultado::Esperando(trabajo.join("ia").join("pedido.md")))
}

pub(crate) fn aviso(avisar: &mut impl FnMut(Avance), fraccion: f64, mensaje: String) {
    avisar(Avance { fase: "plan".into(), fraccion, mensaje });
}

/// `Plan: 12 tomas, 20 subtítulos, 9 recursos`.
fn resumen(plan: &Value) -> String {
    let cuantos = |clave: &str| plan[clave].as_array().map_or(0, Vec::len);
    format!(
        "Plan: {} tomas, {} subtítulos, {} recursos",
        cuantos("tomas"),
        cuantos("subtitulos"),
        cuantos("recursos")
    )
}

pub(crate) fn leer_json(ruta: &Path) -> Result<Value, Fallo> {
    let texto = std::fs::read_to_string(ruta).map_err(|e| Fallo::Otro(format!("{}: {e}", ruta.display())))?;
    serde_json::from_str(&texto).map_err(|e| Fallo::Otro(format!("{}: {e}", ruta.display())))
}

#[cfg(test)]
mod tests {
    use super::cerebro::pruebas::{Guionizado, trabajo};
    use super::*;

    fn material() -> (Value, Value) {
        let palabras = |texto: &str| -> Value {
            let dichas = texto.split(' ').enumerate();
            dichas.map(|(i, txt)| json!({"i": i, "ini": i as f64 * 0.4, "fin": i as f64 * 0.4 + 0.3, "txt": txt})).collect()
        };
        let analisis = json!({"clips": [
            {"id": "A", "duracion": 9.0, "cara_cerca": true,
             "transcripcion": {"palabras": palabras("Hola a todas. Esto es nuestro pueblo.")}},
            {"id": "B", "duracion": 4.0, "transcripcion": null},
        ]});
        (json!({"documentos": [], "imagenes": []}), analisis)
    }

    fn cadena(respuestas: Vec<Result<&str, Fallo>>) -> Cadena {
        Cadena::new(vec![Box::new(Guionizado::new("prueba", respuestas))])
    }

    #[test]
    fn the_voice_is_chosen_first_and_the_plan_is_made_over_it() {
        let trabajo = trabajo("con-voz");
        let (inventario, analisis) = material();
        let mut ia = cadena(vec![
            Ok(r#"{"frases": ["A#7"]}"#),
            Ok(r#"{"frases": ["A#2"], "notas": ["IMPORTANTE: falta el saludo"]}"#),
            // The planner cuts the sentence short; what is heard does not change.
            Ok(r#"{"tomas": [{"clip": "A", "desde": 3, "hasta": 4}], "notas": ["otra"]}"#),
        ]);
        let voz = elegir_voz(&mut ia, &trabajo, &inventario, &analisis, "R").unwrap().unwrap();
        assert!(trabajo.join("ia/pedido_voz.md").exists() && trabajo.join("ia/voz.json").exists());
        let material = Material { analisis: &analisis, inventario: &inventario };
        let plan = ia.plan_como(&trabajo, "p", &[], material, Some(&voz), "").unwrap();
        assert_eq!(plan["tomas"], json!([{"clip": "A", "desde": 3, "hasta": 6, "quitar": []}]));
        assert_eq!(plan["notas"], json!(["IMPORTANTE: falta el saludo", "otra"]));
        assert_eq!(Voz::de_plan(&trabajo, &plan), Some(voz), "a second pass keeps it too");
        let _ = std::fs::remove_dir_all(&trabajo);
    }

    #[test]
    fn without_a_voice_apart_the_plan_is_asked_for_as_before() {
        let trabajo = trabajo("sin-voz");
        let (inventario, analisis) = material();
        std::fs::write(trabajo.join("ia/voz.json"), "{}").unwrap();
        let pedir = |respuestas| elegir_voz(&mut cadena(respuestas), &trabajo, &inventario, &analisis, "");
        assert_eq!(pedir(vec![Ok(r#"{"frases": []}"#)]), Ok(None), "no one leads this video");
        assert_eq!(pedir(vec![Ok("no sé"), Ok("tampoco")]), Ok(None));
        assert!(!trabajo.join("ia/voz.json").exists(), "an old voice is not left behind");
        let renovacion = chrono::DateTime::parse_from_rfc3339("2026-12-24T09:00:00+01:00").unwrap();
        assert_eq!(pedir(vec![Err(Fallo::Cuota(renovacion))]), Err(Fallo::Cuota(renovacion)));
        let mudo = json!({"clips": [{"id": "B", "duracion": 4.0, "transcripcion": null}]});
        assert_eq!(elegir_voz(&mut cadena(vec![]), &trabajo, &inventario, &mudo, ""), Ok(None), "nothing is asked");
        let _ = std::fs::remove_dir_all(&trabajo);
    }
}
