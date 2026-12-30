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
pub mod imagenes;
pub mod mirada;
pub mod ollama;
pub mod openai;
pub mod pedido;
pub mod proceso;
pub mod repaso;
pub mod subtitular;
pub mod validar;
pub mod voz;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use analisis::Inventario;
use serde::Deserialize;
use serde_json::{Map, Value, json};

pub use cadena::{Cadena, Entorno};
pub use cerebro::{Fallo, Material};
pub use repaso::{Nota, Repaso, repasar};
pub use subtitular::subtitular;

pub use voz::Voz;

use crate::avance::Avance;
use crate::entrada::{Analisis, Palabra, Trabajo};
use crate::estado;
use crate::linea::construir_linea;
use crate::receta::Receta;
use crate::reparto::{self, Medidas};
use imagenes::Eleccion;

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
    /// The pictures are chosen after the plan, by [`ilustrar`]: the plan is
    /// asked for without them.
    pub imagenes_aparte: bool,
}

/// What the plan is told when the pictures are chosen after it.
const SIN_RECURSOS: &str = "## Los recursos, aparte\nLos recursos se eligen después, con la voz ya montada: devuelve \
     \"recursos\": [] y no escribas notas sobre ellos. Las tomas sin palabras (\"desde_seg\" y \"dur\"), si la receta \
     las pide, sí las decides tú.";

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
    if encargo.imagenes_aparte && cadena.is_some() {
        pedido = format!("{pedido}\n\n{SIN_RECURSOS}");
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

/// How the pictures of a plan were chosen.
#[derive(Clone, Debug, PartialEq)]
pub struct Ilustrado {
    /// How many shots cover the voice.
    pub planos: usize,
    /// Of how many stretches it was parted into.
    pub tramos: usize,
    /// The planner that judged them.
    pub cerebro: String,
}

/// Chooses what is seen over the voice of the job's plan, laid out with
/// `receta`, and keeps it as a new version: the planner says what goes with
/// what is said ([`imagenes`]) and the program spreads it
/// ([`crate::reparto`]). None when there is no voice to cover, nothing to
/// cover it with, or no planner to ask (`ia.modo` manual). When no planner
/// can, the plan stays without pictures and a note says so.
pub fn ilustrar(encargo: &Encargo, receta: &Receta, mut avisar: impl FnMut(Avance)) -> Result<Option<Ilustrado>, Fallo> {
    let Some(mut cadena) = Cadena::crear(&encargo.entorno)? else {
        return Ok(None);
    };
    ilustrar_con(&mut cadena, encargo.trabajo, receta, &mut avisar)
}

fn ilustrar_con(
    cadena: &mut Cadena,
    trabajo: &Path,
    receta: &Receta,
    avisar: &mut impl FnMut(Avance),
) -> Result<Option<Ilustrado>, Fallo> {
    let mut montado = Trabajo::leer(trabajo).map_err(|e| Fallo::Otro(e.to_string()))?;
    montado.ritmo = receta.ritmo;
    let linea = construir_linea(&montado).map_err(|e| Fallo::Otro(e.to_string()))?;
    let palabras: HashMap<&str, &[Palabra]> = montado
        .analisis
        .clips
        .iter()
        .filter_map(|c| Some((c.id.as_str(), c.transcripcion.as_ref()?.palabras.as_slice())))
        .collect();
    let tramos = reparto::tramos(&montado.plan, &linea, receta, |id| palabras.get(id).copied().unwrap_or_default());
    let disponibles = imagenes::disponibles(&montado.plan, &montado.analisis);
    if tramos.is_empty() || disponibles.is_empty() {
        return Ok(None);
    }
    aviso(avisar, 0.7, format!("Eligiendo las imágenes ({})", cadena.nombre()));
    let inventario = leer_json(&trabajo.join("inventario.json"))?;
    let analisis = leer_json(&trabajo.join("analisis.json"))?;
    let hojas = hojas(trabajo)?;
    let pedido = pedido::de_las_imagenes(trabajo, &inventario, &analisis, &hojas, &tramos, &disponibles);
    std::fs::write(trabajo.join("ia").join("pedido_imagenes.md"), &pedido)?;
    let mut plan = leer_json(&trabajo.join("ia").join("plan.json"))?;
    let (recursos, notas) = match cadena.imagenes(trabajo, &pedido, &hojas, tramos.len(), &disponibles) {
        Ok((valoraciones, notas)) => {
            let elegidas = reparto::repartir(&tramos, &valoraciones, Medidas::de(receta));
            let recursos = imagenes::recursos(&tramos, &valoraciones, &elegidas);
            Eleccion { tramos: tramos.clone(), valoraciones }.guardar(trabajo)?;
            (recursos, notas)
        }
        Err(cuota @ Fallo::Cuota(_)) => return Err(cuota),
        Err(fallo) => {
            log::warn!("montaje: the pictures were not chosen: {fallo}");
            let nota = "IMPORTANTE: la IA no pudo elegir las imágenes; el vídeo se queda con la persona hablando.";
            (Vec::new(), vec![nota.to_owned()])
        }
    };
    let planos = recursos.len();
    plan["recursos"] = Value::Array(recursos);
    anotar(&mut plan, notas.into_iter());
    cerebro::escribir_plan(trabajo, &plan)?;
    let cerebro = cadena.nombre().to_owned();
    let nota = format!("Imágenes ({cerebro}): {planos} planos");
    crate::versiones::guardar(trabajo, "imagenes", Some(&nota), &[])?;
    aviso(avisar, 1.0, nota);
    Ok(Some(Ilustrado { planos, tramos: tramos.len(), cerebro }))
}

/// Adds `notas` to the plan's, for the team to read.
fn anotar(plan: &mut Value, notas: impl Iterator<Item = String>) {
    if !plan["notas"].is_array() {
        plan["notas"] = json!([]);
    }
    if let Some(todas) = plan["notas"].as_array_mut() {
        todas.extend(notas.map(Value::String));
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
    fn the_pictures_are_judged_by_the_planner_and_spread_by_the_program() {
        let trabajo = trabajo("imagenes");
        let dichas = "Abrimos hoy la huerta. Traed agua y un sombrero. Habrá pan para todos. Os esperamos aquí.";
        let palabras: Vec<Value> = (dichas.split(' ').enumerate())
            .map(|(i, txt)| json!({"i": i, "ini": i as f64 * 0.5, "fin": i as f64 * 0.5 + 0.45, "txt": txt}))
            .collect();
        let analisis = json!({"clips": [
            {"id": "voz", "duracion": 9.0, "transcripcion": {"palabras": palabras}},
            {"id": "agua", "duracion": 5.0}, {"id": "pan", "duracion": 5.0},
        ]});
        let videos: Vec<Value> =
            ["voz", "agua", "pan"].iter().map(|id| json!({"id": id, "ruta": format!("{id}.mp4")})).collect();
        let escribir = |nombre: &str, valor: &Value| std::fs::write(trabajo.join(nombre), valor.to_string()).unwrap();
        escribir("analisis.json", &analisis);
        escribir("inventario.json", &json!({"videos": videos, "imagenes": [], "documentos": [], "audios": []}));
        let ultima = palabras.len() - 1;
        let plan = json!({"tomas": [{"clip": "voz", "desde": 0, "hasta": ultima}], "recursos": [], "notas": ["una"]});
        escribir("ia/plan.json", &plan);
        let leer = || leer_json(&trabajo.join("ia/plan.json")).unwrap();

        let respuesta = r#"{"tramos": [
            {"tramo": "T2", "opciones": [{"clip": "agua", "encaje": 3, "motivo": "agua"}]},
            {"tramo": "T3", "opciones": [{"clip": "agua", "encaje": 3}, {"clip": "pan", "encaje": 3, "motivo": "pan"}]}],
            "notas": ["falta el sombrero"]}"#;
        let receta = Receta { recursos: 0.6, ..Receta::default() };
        let hecho = ilustrar_con(&mut cadena(vec![Ok(respuesta)]), &trabajo, &receta, &mut |_| {}).unwrap().unwrap();
        assert_eq!((hecho.planos, hecho.tramos), (2, 4), "{hecho:?}");
        let ilustrado = leer();
        let clips: Vec<&Value> = ilustrado["recursos"].as_array().unwrap().iter().map(|r| &r["clip"]).collect();
        assert_eq!(clips, ["agua", "pan"]);
        assert_eq!(ilustrado["notas"], json!(["una", "falta el sombrero"]));
        let linea = construir_linea(&Trabajo::leer(&trabajo).unwrap()).unwrap();
        let (uno, otro) = (&linea.recursos[0], &linea.recursos[1]);
        assert!((uno.t + uno.dur - otro.t).abs() < 1e-6, "one shot into the next: {uno:?} {otro:?}");

        let caida = vec![Err(Fallo::Otro("sin red".into()))];
        let hecho = ilustrar_con(&mut cadena(caida), &trabajo, &receta, &mut |_| {}).unwrap().unwrap();
        assert_eq!(hecho.planos, 0);
        assert!(leer()["notas"][2].as_str().unwrap().starts_with("IMPORTANTE:"));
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
