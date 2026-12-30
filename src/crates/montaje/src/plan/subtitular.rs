// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! The plan of a video that is only to be captioned ([`Receta::integro`]):
//! nothing in it is anybody's choice. Every video goes whole, one after
//! another, with nothing over it. The AI is only asked which sentence of
//! the team's document goes over which words, for the document is often a
//! translation of what is said; with no document it is not asked anything,
//! and the captions are written from the voice when it is laid out.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use super::cadena::Cadena;
use super::cerebro::{Fallo, escribir_plan};
use super::{Encargo, Resultado, aviso, leer_json, resumen};
use crate::avance::Avance;
use crate::entrada::{Analisis, ClipAnalisis, Documento, Inventario, Subtitulo};
use crate::estado;
use crate::receta::{ModoSubtitulos, Receta};
use crate::subtitulado::{self, Colocada, Tramo};

/// How many sentences may be missing from an answer before it is sent back.
const OLVIDOS: usize = 3;
/// How many stretches a sentence may go back from the ones before it in
/// the document: who speaks swaps a sentence or two, but an answer that
/// goes back further has lost its place.
const RETROCESO: usize = 5;

const INSTRUCCIONES: &str = r##"Vas a poner los subtítulos de un vídeo. Tienes dos listas:

- VOZ: lo que se dice en el vídeo, en tramos numerados y en orden, transcrito por una máquina (puede tener errores).
- TEXTO: las frases del documento que hay que poner como subtítulos, numeradas y en orden. Puede estar en otro idioma: será
  entonces la traducción de lo que se dice.

Di sobre qué tramos de VOZ va cada frase de TEXTO: los que dicen lo mismo que ella. No corrijas, traduzcas ni escribas nada.

- Las dos listas van casi en el mismo orden. Quien habla puede adelantar o atrasar alguna frase: ponla donde se dice, aunque
  retroceda un par de tramos, pero no más de 5.
- Si varias frases van sobre el mismo tramo, escríbelas en "lineas" en el orden en que se dicen.
- Guíate por el sentido, y ayúdate de nombres propios, cifras y frases que se repiten para no perder el sitio.
- Varias frases seguidas pueden ir sobre el mismo tramo, y una frase sobre varios seguidos.
- Quien habla puede acortar el texto o decirlo con otras palabras: coloca la frase si el sentido es el mismo, aunque en la
  voz sea más breve, y déjala fuera si nada de lo que dice se oye.
- Los títulos, rótulos, acotaciones y frases que no se dicen en el vídeo van en "no_dichas".
- Si se dice algo que el documento no tiene, deja esos tramos sin ninguna frase: no les pongas una que no les toca.
- Todas las frases de TEXTO tienen que aparecer, hasta la última: en "lineas" o en "no_dichas".

## Formato de respuesta
Devuelve SOLO un JSON. Cada elemento de "lineas" es [frase de TEXTO, primer tramo de VOZ, último tramo de VOZ]:
{"lineas": [[1, 1, 1], [3, 2, 4]], "no_dichas": [2]}"##;

/// Makes the plan of a video captioned whole and keeps it as the job's
/// `ia/plan.json`. `encargo.reglas` is only what the team wrote, if
/// anything. A document no planner could place is a failure: captions in
/// the wrong language would be worse than none.
pub fn subtitular(encargo: &Encargo, receta: &Receta, avisar: impl FnMut(Avance)) -> Result<Resultado, Fallo> {
    subtitular_con(encargo.trabajo, receta, encargo.reglas, &mut || Cadena::crear(&encargo.entorno), avisar)
}

fn subtitular_con(
    trabajo: &Path,
    receta: &Receta,
    peticion: &str,
    crear: &mut dyn FnMut() -> Result<Option<Cadena>, Fallo>,
    mut avisar: impl FnMut(Avance),
) -> Result<Resultado, Fallo> {
    let inventario: Inventario = leer(&trabajo.join("inventario.json"))?;
    let analisis: Analisis = leer(&trabajo.join("analisis.json"))?;
    estado::guardar(trabajo, "planificando", Map::new())?;
    std::fs::create_dir_all(trabajo.join("ia"))?;
    let (clips, mut notas) = videos(&inventario, &analisis);
    if clips.is_empty() {
        return Err(Fallo::Otro("No hay ningún vídeo analizado que subtitular.".into()));
    }
    let tramos = subtitulado::tramos(&clips);
    if tramos.is_empty() {
        notas.push("IMPORTANTE: no se oye a nadie hablar; el vídeo sale sin subtítulos.".into());
    }
    let documento = documento(&inventario)
        .filter(|_| receta.subtitulos.para_entero() == ModoSubtitulos::Documento && !tramos.is_empty());
    let mut cerebro = "Komunta".to_owned();
    let mut subtitulos = Vec::new();
    if let Some(documento) = documento {
        aviso(&mut avisar, 0.2, format!("Colocando el texto de «{}» sobre la voz", documento.id));
        let mut cadena = crear()?.ok_or_else(|| {
            Fallo::Otro(format!(
                "Para colocar el texto de «{}» sobre la voz hace falta una IA: elígela en Ajustes › Montaje, o pide \
                 los subtítulos de la voz.",
                documento.id
            ))
        })?;
        let frases = subtitulado::frases(&documento.lineas);
        let pedido = pedido(&frases, &tramos, peticion);
        std::fs::write(trabajo.join("ia").join("pedido_subtitulos.md"), &pedido)?;
        let colocadas =
            cadena.subtitulos(trabajo, &pedido, &|respuesta| leer_colocadas(respuesta, frases.len(), tramos.len()))?;
        notas.extend(sin_colocar(documento, &frases, &colocadas));
        subtitulos = subtitulado::colocar(&frases, &colocadas, &tramos);
        cerebro = cadena.nombre().to_owned();
    }
    let plan = plan(receta, &clips, &subtitulos, &notas);
    escribir_plan(trabajo, &plan)?;
    crate::versiones::guardar(trabajo, "ia", Some(&format!("Vídeo entero con subtítulos ({cerebro})")), &[])?;
    aviso(&mut avisar, 1.0, resumen(&plan));
    Ok(Resultado::Plan { plan, cerebro })
}

fn leer<T: DeserializeOwned>(ruta: &Path) -> Result<T, Fallo> {
    serde_json::from_value(leer_json(ruta)?).map_err(|e| Fallo::Otro(format!("{}: {e}", ruta.display())))
}

/// The analysis of every video, in the inventory's order, and a note for
/// each one that has none and is left out.
fn videos<'a>(inventario: &Inventario, analisis: &'a Analisis) -> (Vec<&'a ClipAnalisis>, Vec<String>) {
    let mut notas = Vec::new();
    let mut clips = Vec::new();
    for video in &inventario.videos {
        match analisis.clips.iter().find(|c| c.id == video.id) {
            Some(clip) => clips.push(clip),
            None => notas.push(format!("IMPORTANTE: «{}» no se pudo analizar y no está en el vídeo.", video.id)),
        }
    }
    (clips, notas)
}

/// The text to caption with: the captions document, else the script, else
/// the longest of the rest, whatever its name says. A script chosen apart
/// is the last one listed.
fn documento(inventario: &Inventario) -> Option<&Documento> {
    let letras = |d: &Documento| d.lineas.iter().map(String::len).sum::<usize>();
    inventario.documentos.iter().filter(|d| letras(d) > 0).max_by_key(|d| match d.rol.as_str() {
        "subtitulos" => (2, 0),
        "guion" => (1, 0),
        _ => (0, letras(d)),
    })
}

fn pedido(frases: &[String], tramos: &[Tramo], peticion: &str) -> String {
    let mut pedido = INSTRUCCIONES.to_owned();
    if !peticion.trim().is_empty() {
        let _ = write!(pedido, "\n\n## Lo que pide el equipo\n{}", peticion.trim());
    }
    pedido.push_str("\n\n## VOZ");
    for (n, tramo) in tramos.iter().enumerate() {
        let segundos = tramo.ini as u64;
        let _ = write!(pedido, "\n{} [{}:{:02}] {}", n + 1, segundos / 60, segundos % 60, tramo.texto);
    }
    pedido.push_str("\n\n## TEXTO");
    for (n, frase) in frases.iter().enumerate() {
        let _ = write!(pedido, "\n{} {frase}", n + 1);
    }
    pedido
}

/// Where the AI put each sentence, or what is wrong with its answer.
fn leer_colocadas(respuesta: &Value, frases: usize, tramos: usize) -> Result<Vec<Colocada>, Vec<String>> {
    let Some(lineas) = respuesta["lineas"].as_array().filter(|l| !l.is_empty()) else {
        return Err(vec!["\"lineas\" está vacío: coloca las frases de TEXTO que se dicen en el vídeo.".into()]);
    };
    let mut errores = Vec::new();
    let mut colocadas: Vec<Colocada> = Vec::new();
    for linea in lineas {
        let numeros: Vec<usize> =
            linea.as_array().into_iter().flatten().filter_map(Value::as_u64).map(|n| n as usize).collect();
        match numeros[..] {
            [frase, desde, hasta]
                if (1..=frases).contains(&frase) && 1 <= desde && desde <= hasta && hasta <= tramos =>
            {
                if colocadas.iter().all(|c| c.frase != frase - 1) {
                    colocadas.push(Colocada { frase: frase - 1, desde: desde - 1, hasta: hasta - 1 });
                }
            }
            _ => errores.push(format!(
                "{linea} no vale: es [frase de 1 a {frases}, primer tramo, último tramo], con tramos de 1 a {tramos}."
            )),
        }
    }
    errores.extend(perdidas(&colocadas));
    errores.extend(olvidadas(respuesta, frases, &colocadas));
    if errores.is_empty() {
        // As they are said; over the same stretch, as the answer has them.
        colocadas.sort_by_key(|c| c.desde);
        Ok(colocadas)
    } else {
        errores.truncate(20);
        Err(errores)
    }
}

/// An error for each sentence placed too far back from the ones before it
/// in the document ([`RETROCESO`]).
fn perdidas(colocadas: &[Colocada]) -> Vec<String> {
    let por_frase: BTreeMap<usize, usize> = colocadas.iter().map(|c| (c.frase, c.desde)).collect();
    let mut ultimo = 0;
    let mut errores = Vec::new();
    for (frase, desde) in por_frase {
        if desde + RETROCESO < ultimo {
            errores.push(format!(
                "La frase {} empieza en el tramo {}, muy por detrás de las anteriores (tramo {}).",
                frase + 1,
                desde + 1,
                ultimo + 1
            ));
        }
        ultimo = ultimo.max(desde);
    }
    errores
}

/// The error for an answer that says nothing of too many sentences, as one
/// that gives up halfway does. A few are taken as not said.
fn olvidadas(respuesta: &Value, frases: usize, colocadas: &[Colocada]) -> Option<String> {
    let puestas: BTreeSet<usize> = colocadas.iter().map(|c| c.frase).collect();
    let no_dichas: BTreeSet<usize> =
        respuesta["no_dichas"].as_array().into_iter().flatten().filter_map(Value::as_u64).map(|n| n as usize).collect();
    let faltan: Vec<String> = (1..=frases)
        .filter(|n| !puestas.contains(&(n - 1)) && !no_dichas.contains(n))
        .map(|n| n.to_string())
        .collect();
    (faltan.len() > OLVIDOS.max(frases / 20))
        .then(|| format!("Faltan frases de TEXTO, en \"lineas\" o en \"no_dichas\": {}.", faltan.join(", ")))
}

/// A note with the sentences of the document that are not on screen.
fn sin_colocar(documento: &Documento, frases: &[String], colocadas: &[Colocada]) -> Option<String> {
    let puestas: BTreeSet<usize> = colocadas.iter().map(|c| c.frase).collect();
    let fuera: Vec<String> =
        (0..frases.len()).filter(|n| !puestas.contains(n)).map(|n| format!("«{}»", frases[n])).collect();
    (!fuera.is_empty()).then(|| {
        format!(
            "De «{}» no salen {} frases, por ser títulos o no oírse en el vídeo: {}",
            documento.id,
            fuera.len(),
            fuera.join(" ")
        )
    })
}

fn plan(receta: &Receta, clips: &[&ClipAnalisis], subtitulos: &[Subtitulo], notas: &[String]) -> Value {
    let tomas: Vec<Value> = clips
        .iter()
        .map(|clip| {
            let mut toma = json!({"clip": clip.id, "entera": true});
            let palabras = clip.transcripcion.as_ref().map_or(0, |t| t.palabras.len());
            if let Some(ultima) = palabras.checked_sub(1) {
                toma["desde"] = json!(0);
                toma["hasta"] = json!(ultima);
                toma["quitar"] = json!([]);
            }
            toma
        })
        .collect();
    let subtitulos: Vec<Value> = subtitulos
        .iter()
        .map(|s| {
            json!({"texto": s.texto, "toma": s.toma, "desde": s.desde, "hasta": s.hasta, "estilo": s.estilo,
                   "posicion": s.posicion})
        })
        .collect();
    json!({"plantilla": receta.id, "tomas": tomas, "subtitulos": subtitulos, "recursos": [], "notas": notas})
}

#[cfg(test)]
mod tests {
    use super::super::cerebro::pruebas::{Guionizado, trabajo};
    use super::*;
    use crate::receta;

    fn subtitular_entero() -> Receta {
        receta::de_serie().into_iter().find(|r| r.integro).unwrap()
    }

    /// A speech in Basque, a photo beside it and its text in Spanish, in a
    /// document whose name says nothing of captions.
    fn preparar(nombre: &str, documentos: Value) -> std::path::PathBuf {
        let trabajo = trabajo(nombre);
        let dichas = "Arratsalde on, lagunok! Itsasoak itxaroten irakatsi digu. Gora herria!";
        let palabras: Vec<Value> = (dichas.split(' ').enumerate())
            .map(|(i, txt)| json!({"i": i, "ini": 3.0 + i as f64 * 2.0, "fin": 3.5 + i as f64 * 2.0, "txt": txt}))
            .collect();
        let escribir = |nombre: &str, valor: Value| std::fs::write(trabajo.join(nombre), valor.to_string()).unwrap();
        escribir(
            "analisis.json",
            json!({"clips": [{"id": "acto", "duracion": 40.0, "transcripcion": {"palabras": palabras}},
                             {"id": "mudo", "duracion": 5.0}]}),
        );
        escribir(
            "inventario.json",
            json!({"videos": [{"id": "acto", "ruta": "acto.mp4", "duracion": 40.0},
                              {"id": "mudo", "ruta": "mudo.mp4", "duracion": 5.0}],
                   "imagenes": [{"id": "foto", "ruta": "foto.jpg"}], "audios": [], "documentos": documentos}),
        );
        trabajo
    }

    fn testua() -> Value {
        json!([{"id": "TESTUA GAZTELANIAZ", "rol": "notas", "lineas":
            ["¡Buenas tardes, amigos!", "## EL MAR", "El mar nos ha enseñado a esperar.", "¡Viva el pueblo!"]}])
    }

    fn pedir(trabajo: &Path, receta: &Receta, respuestas: Vec<Result<&str, Fallo>>) -> Result<Value, Fallo> {
        let mut respuestas = Some(respuestas);
        let mut crear = || Ok(respuestas.take().map(|r| Cadena::new(vec![Box::new(Guionizado::new("prueba", r))])));
        match subtitular_con(trabajo, receta, "", &mut crear, |_| {})? {
            Resultado::Plan { plan, .. } => Ok(plan),
            otro => panic!("{otro:?}"),
        }
    }

    #[test]
    fn the_document_goes_over_the_voice_and_the_video_stays_whole() {
        let trabajo = preparar("entero", testua());
        // The first answer forgets nothing; it only goes back in time.
        let bien = r#"{"lineas": [[1, 1, 3], [3, 4, 7], [4, 8, 9]], "no_dichas": [2]}"#;
        let mal = r#"{"lineas": [[1, 8, 8], [3, 1, 2], [4, 8, 9]], "no_dichas": [2]}"#;
        let receta = subtitular_entero();
        let plan = pedir(&trabajo, &receta, vec![Ok(mal), Ok(bien)]).unwrap();
        let textos: Vec<&str> =
            plan["subtitulos"].as_array().unwrap().iter().map(|s| s["texto"].as_str().unwrap()).collect();
        assert_eq!(textos, ["¡Buenas tardes, amigos!", "El mar nos ha enseñado a esperar.", "¡Viva el pueblo!"]);
        assert!(plan["notas"][0].as_str().unwrap().contains("«EL MAR»"));

        let (_, linea) = crate::linea_final(crate::Trabajo::leer(&trabajo).unwrap(), &receta, true).unwrap();
        let piezas: Vec<(&str, f64, f64)> = linea.trozos.iter().map(|t| (t.clip.as_str(), t.ini, t.fin)).collect();
        assert_eq!(piezas, [("acto", 0.0, 40.0), ("mudo", 0.0, 5.0)]);
        assert!(linea.recursos.is_empty() && linea.musica.is_none());
        let inicios: Vec<f64> = linea.subtitulos.iter().map(|s| s.ini).collect();
        assert_eq!(inicios, [3.0, 9.0, 17.0], "each when it is said");
        let _ = std::fs::remove_dir_all(&trabajo);
    }

    #[test]
    fn sentences_said_in_another_order_go_where_they_are_said() {
        let respuesta = json!({"lineas": [[1, 1, 2], [4, 3, 3], [2, 3, 3], [3, 4, 5], [5, 2, 2]]});
        let frases: Vec<usize> = leer_colocadas(&respuesta, 5, 9).unwrap().iter().map(|c| c.frase + 1).collect();
        assert_eq!(frases, [1, 5, 4, 2, 3]);
        let perdida = json!({"lineas": [[1, 1, 1], [2, 9, 9], [3, 2, 2]]});
        assert!(leer_colocadas(&perdida, 3, 9).unwrap_err()[0].contains("La frase 3"));
    }

    #[test]
    fn with_no_document_nobody_is_asked_and_the_voice_is_captioned() {
        let trabajo = preparar("sin-documento", json!([]));
        let receta = subtitular_entero();
        let plan = subtitular_con(&trabajo, &receta, "", &mut || panic!("no AI is needed"), |_| {});
        assert!(matches!(plan, Ok(Resultado::Plan { .. })));
        let (_, linea) = crate::linea_final(crate::Trabajo::leer(&trabajo).unwrap(), &receta, true).unwrap();
        assert_eq!(linea.duracion_voz, 45.0);
        assert!(linea.subtitulos.iter().any(|s| s.texto.contains("lagunok")), "{:?}", linea.subtitulos);
        let _ = std::fs::remove_dir_all(&trabajo);
    }

    #[test]
    fn a_document_nobody_can_place_is_said_and_not_swapped_for_the_voice() {
        let trabajo = preparar("sin-ia", testua());
        let receta = subtitular_entero();
        let manual = subtitular_con(&trabajo, &receta, "", &mut || Ok(None), |_| {}).unwrap_err();
        assert!(manual.to_string().contains("TESTUA GAZTELANIAZ"));
        let caida = pedir(&trabajo, &receta, vec![Err(Fallo::Otro("sin red".into()))]);
        assert_eq!(caida, Err(Fallo::Otro("sin red".into())));
        assert!(!trabajo.join("ia/plan.json").exists());
        let _ = std::fs::remove_dir_all(&trabajo);
    }

    #[test]
    fn a_captioned_video_is_never_sent_back_to_be_cut() {
        let trabajo = preparar("sin-repaso", json!([]));
        let receta = subtitular_entero();
        subtitular_con(&trabajo, &receta, "", &mut || Ok(None), |_| {}).unwrap();
        let entorno = super::super::Entorno { config: json!({"ia": {"modo": "codex"}}), ..Default::default() };
        let encargo = Encargo { trabajo: &trabajo, plantilla: "", reglas: "", entorno, imagenes_aparte: false };
        let revisar = |_: &Path| Some(super::super::Nota { puntos: 9.0, mensaje: "corta".into() });
        assert_eq!(super::super::repasar(&encargo, &revisar, |_| {}), Ok(None));
        let _ = std::fs::remove_dir_all(&trabajo);
    }

    #[test]
    fn an_answer_that_gives_up_halfway_is_sent_back() {
        let error = |respuesta: Value| leer_colocadas(&respuesta, 100, 80).unwrap_err().join(" ");
        assert!(error(json!({"lineas": [[1, 1, 1], [2, 2, 2]], "no_dichas": [3]})).contains("Faltan frases"));
        assert!(error(json!({"lineas": []})).contains("vacío"));
        assert!(error(json!({"lineas": [[1, 1, 81]]})).contains("no vale"));
        assert!(error(json!({"lineas": [[1, 1]]})).contains("no vale"));
        let casi: Vec<Value> = (1..=97).map(|n| json!([n, n.min(80), n.min(80)])).collect();
        assert_eq!(leer_colocadas(&json!({"lineas": casi}), 100, 80).unwrap().len(), 97);
    }

    #[test]
    fn the_text_is_the_captions_then_the_script_then_the_longest() {
        let doc = |id: &str, rol: &str, linea: &str| Documento { id: id.into(), rol: rol.into(), lineas: vec![linea.into()] };
        let elegido = |documentos: Vec<Documento>| {
            documento(&Inventario { documentos, ..Inventario::default() }).map(|d| d.id.clone())
        };
        let (notas, discurso) = (doc("notas", "notas", "ojo"), doc("testua", "notas", "un texto mucho más largo"));
        let (guion, subs) = (doc("guion", "guion", "x"), doc("subs", "subtitulos", "x"));
        assert_eq!(elegido(vec![discurso.clone(), notas.clone()]).as_deref(), Some("testua"));
        assert_eq!(elegido(vec![discurso.clone(), guion.clone()]).as_deref(), Some("guion"));
        assert_eq!(elegido(vec![subs, guion, discurso]).as_deref(), Some("subs"));
        assert_eq!(elegido(vec![doc("vacío", "guion", "")]), None);
    }
}
