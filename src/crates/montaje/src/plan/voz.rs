// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! The first thing decided in a montage: what is said, and in what order.
//!
//! The AI is asked for that alone. It gets the sentences of the material
//! ([`crate::frases`]), each with its name, and answers with the names in
//! order; the program turns them into takes. So no take starts or ends
//! halfway through a sentence, nor says twice what two takes of it say -
//! what a planner handling word numbers keeps getting wrong. The rest of
//! the plan is then asked for over a voice that is already settled
//! ([`seccion`]) and stays as it is ([`imponer`]).

use std::collections::HashMap;
use std::path::Path;

use serde_json::{Value, json};

use crate::entrada::Analisis;
use crate::frases::{Frase, frases, repetidas};

/// Where the job keeps it.
pub(super) const ARCHIVO: &str = "voz.json";

const INSTRUCCIONES: &str = r##"Eres quien edita los vídeos de un equipo de comunicación. Antes de montar nada hay que decidir la VOZ: qué
frases se oyen y en qué orden. Es lo único que se te pide ahora; las imágenes, los textos y la música vienen después.

Debajo tienes los documentos del encargo (si los hay) y todo lo que se dice en el material, partido en frases. Cada
frase tiene un nombre, como «IMG_0045#2»: la segunda frase del clip IMG_0045.

## Cómo se elige
1. Se usan frases enteras. No puedes partir una frase ni inventar palabras.
2. Sigue el orden del guion si lo hay. Si no, ordénalas para que se entienda de qué va desde la primera, con una idea
   detrás de otra y un final que cierre.
3. Cada cosa se dice una sola vez. Donde pone «repite», son tomas de lo mismo: quédate con la más completa y limpia,
   normalmente la última buena.
4. Las transcripciones tienen erratas y pueden estar en otro idioma que el guion: compara lo que quieren decir, no las
   letras.
5. No uses lo que no va dirigido a quien verá el vídeo: pruebas, charla entre tomas, ruido, discursos de fondo,
   música o palabras sin sentido. Un clip con «cara_cerca=no» rara vez es una toma a cámara.
6. Evita las frases marcadas «puede estar cortada» si hay otra que diga lo mismo.
7. Con "quitar" puedes limpiar lo que estorba dentro de una frase: una coletilla («eh», «pues»), un arranque en falso
   que se repite enseguida, o un inciso entero antes del final. Copia las palabras tal como están escritas.
8. Si una frase acaba con las mismas palabras con que empieza la siguiente («...una cosa muy útil, a esperar.» y
   «A esperar a que salga el sol...»), ponlas seguidas sin más: el programa las deja una sola vez.
9. Si el vídeo no lleva a nadie hablando (un resumen con música), devuelve "frases": [].

{reglas}

## Formato de respuesta
Devuelve SOLO un JSON con esta forma:
{
  "frases": [
    {"frase": "IMG_0041#1"},
    {"frase": "IMG_0045#2", "quitar": ["eh"]}
  ],
  "notas": ["IMPORTANTE: la parte del guion sobre el horario no está grabada"]
}
En "notas", solo lo que tenga que mirar una persona. Empieza por "IMPORTANTE:" la que diga que el vídeo queda incompleto.
"##;

/// The voice of a montage: the sentences chosen, and the takes they make.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Voz {
    /// The sentences' names, in order.
    pub frases: Vec<String>,
    /// The takes, as the plan writes them. Sentences that follow one
    /// another in a clip are one take: there is no cut to make.
    pub tomas: Vec<Value>,
    /// What each take says.
    pub textos: Vec<String>,
    /// What the AI left for a person to look at.
    pub notas: Vec<String>,
}

/// What the AI is asked: the job's `documentos` and each clip's
/// `descripciones`, already written out, the rules of the recipe and every
/// sentence. None when there is nothing to choose, for nobody speaks.
pub(super) fn pedido(
    documentos: &[String],
    descripciones: &HashMap<String, String>,
    analisis: &Analisis,
    caras: &HashMap<String, bool>,
    reglas: &str,
) -> Option<String> {
    let clips: Vec<Vec<Frase>> = analisis.clips.iter().map(frases).filter(|f| !f.is_empty()).collect();
    if clips.is_empty() {
        return None;
    }
    let todas: Vec<&Frase> = clips.iter().flatten().collect();
    let mut partes = vec![INSTRUCCIONES.replace("{reglas}", reglas), "## Documentos".to_owned()];
    partes.extend(documentos.iter().cloned());
    partes.push("## Lo que se dice en el material".to_owned());
    for suyas in &clips {
        let clip = &suyas[0].clip;
        let cara = match caras.get(clip) {
            Some(true) => "sí",
            Some(false) => "no",
            None => "?",
        };
        let descripcion = descripciones.get(clip).filter(|d| !d.is_empty());
        let descripcion = descripcion.map(|d| format!(" — {d}")).unwrap_or_default();
        let mut lineas = vec![format!("### {clip} (cara_cerca={cara}){descripcion}")];
        lineas.extend(suyas.iter().map(|frase| linea(frase, &todas)));
        partes.push(lineas.join("\n"));
    }
    Some(partes.join("\n\n"))
}

/// `- IMG_0059#1 (3.2 s; repite IMG_0058#1): Y por eso...`
fn linea(frase: &Frase, todas: &[&Frase]) -> String {
    let mut avisos = vec![format!("{:.1} s", frase.duracion())];
    let iguales: Vec<String> = todas.iter().filter(|f| **f != frase && f.repite(frase)).map(|f| f.id()).collect();
    if !iguales.is_empty() {
        avisos.push(format!("repite {}", iguales.join(", ")));
    }
    if frase.a_medias {
        avisos.push("puede estar cortada".to_owned());
    }
    format!("- {} ({}): {}", frase.id(), avisos.join("; "), frase.texto())
}

/// The voice an answer describes, or what is wrong with it, for the AI to
/// correct.
pub(super) fn leer(respuesta: &Value, analisis: &Analisis) -> Result<Voz, Vec<String>> {
    let Some(lista) = respuesta["frases"].as_array() else {
        return Err(vec!["Falta \"frases\": la lista de nombres de frase, en orden.".into()]);
    };
    let todas: Vec<Frase> = analisis.clips.iter().flat_map(frases).collect();
    let por_id: HashMap<String, &Frase> = todas.iter().map(|f| (f.id(), f)).collect();
    let mut errores = Vec::new();
    let mut elegidas: Vec<(&Frase, Vec<[usize; 2]>)> = Vec::new();
    for (n, elemento) in lista.iter().enumerate() {
        let id = elemento.as_str().or_else(|| elemento["frase"].as_str()).unwrap_or_default().trim();
        let Some(frase) = por_id.get(id) else {
            errores.push(format!("frases[{n}]: «{id}» no es ninguna de las frases."));
            continue;
        };
        if elegidas.iter().any(|(otra, _)| otra.id() == id) {
            errores.push(format!("frases[{n}]: {id} ya está elegida; cada frase va una vez."));
            continue;
        }
        let mut quitar = Vec::new();
        for texto in elemento["quitar"].as_array().into_iter().flatten() {
            match frase.quitar(texto.as_str().unwrap_or_default()) {
                Ok(tramo) => quitar.push(tramo),
                Err(error) => errores.push(format!("frases[{n}]: {error}.")),
            }
        }
        quitar.sort_unstable();
        quitar.dedup();
        elegidas.push((frase, quitar));
    }
    let solas: Vec<&Frase> = elegidas.iter().map(|(frase, _)| *frase).collect();
    for (a, b) in repetidas(&solas) {
        errores.push(format!(
            "{} y {} dicen lo mismo: deja solo la mejor.",
            solas[a].id(),
            solas[b].id()
        ));
    }
    if !errores.is_empty() {
        return Err(errores);
    }
    let notas = respuesta["notas"].as_array().into_iter().flatten();
    let mut voz = Voz {
        frases: solas.iter().map(|f| f.id()).collect(),
        notas: notas.filter_map(Value::as_str).map(str::to_owned).collect(),
        ..Voz::default()
    };
    for (n, (frase, quitar)) in elegidas.iter().enumerate() {
        let solape = elegidas.get(n + 1).map_or(0, |(siguiente, _)| frase.solape(siguiente));
        voz.sumar(&frase.sin_final(solape), quitar);
    }
    Ok(voz)
}

impl Voz {
    /// Adds a sentence after the last one, in its take when the clip goes
    /// straight from one to the other.
    fn sumar(&mut self, frase: &Frase, quitar: &[[usize; 2]]) {
        let seguida = self.tomas.last_mut().filter(|toma| {
            toma["clip"] == frase.clip.as_str() && toma["hasta"].as_u64() == frase.desde.checked_sub(1).map(|i| i as u64)
        });
        if let (Some(toma), Some(texto)) = (seguida, self.textos.last_mut()) {
            toma["hasta"] = json!(frase.hasta);
            if let Some(fuera) = toma["quitar"].as_array_mut() {
                fuera.extend(quitar.iter().map(|tramo| json!(tramo)));
            }
            texto.push(' ');
            texto.push_str(&frase.texto());
            return;
        }
        self.tomas
            .push(json!({"clip": frase.clip, "desde": frase.desde, "hasta": frase.hasta, "quitar": quitar}));
        self.textos.push(frase.texto());
    }

    /// Keeps it as the job's `ia/voz.json`.
    pub(super) fn guardar(&self, trabajo: &Path, cerebro: &str) -> std::io::Result<()> {
        let voz = json!({
            "frases": self.frases, "tomas": self.tomas, "textos": self.textos,
            "notas": self.notas, "cerebro": cerebro,
        });
        let texto = serde_json::to_string_pretty(&voz).map_err(std::io::Error::other)?;
        std::fs::write(trabajo.join("ia").join(ARCHIVO), texto)
    }

    /// The voice the job's `plan` was made over. None when it was made
    /// without one, or someone has changed what is said since: then the
    /// plan's own takes are what counts.
    pub(super) fn de_plan(trabajo: &Path, plan: &Value) -> Option<Voz> {
        let texto = std::fs::read_to_string(trabajo.join("ia").join(ARCHIVO)).ok()?;
        let guardada: Value = serde_json::from_str(&texto).ok()?;
        let cadenas = |clave: &str| -> Vec<String> {
            guardada[clave].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect()
        };
        let voz = Voz {
            frases: cadenas("frases"),
            tomas: guardada["tomas"].as_array()?.clone(),
            textos: cadenas("textos"),
            notas: cadenas("notas"),
        };
        let suyas: Vec<Value> = plan["tomas"].as_array()?.iter().filter(|t| habla(t)).map(esencia).collect();
        (!voz.tomas.is_empty() && suyas == voz.tomas.iter().map(esencia).collect::<Vec<_>>()).then_some(voz)
    }

    /// What the planner is told of it, after everything else.
    pub(super) fn seccion(&self) -> String {
        let tomas: Vec<String> =
            self.tomas.iter().zip(&self.textos).map(|(toma, texto)| format!("{toma}  // {texto}")).collect();
        format!(
            "## Voz ya decidida\nQué se dice y en qué orden ya está elegido. Estas son las tomas con voz: cópialas en \
             \"tomas\" tal cual y en este orden. No las cambies, no las partas, no quites ninguna y no añadas otras con \
             palabras. Lo que sí decides: ponerles \"solo_audio\", y meter entre ellas planos sin palabras \
             (\"desde_seg\" y \"dur\") si la receta los pide. Un clip con voz que no esté aquí solo puede salir como \
             recurso o plano, sin que se le oiga.\n{}",
            tomas.join("\n")
        )
    }

    /// What was left to look at when the voice was chosen, with the notes
    /// of the plan: that a part of the script is not recorded is known here.
    fn anotar(&self, plan: &mut Value) {
        if plan["notas"].is_null() {
            plan["notas"] = json!([]);
        }
        if let Some(notas) = plan["notas"].as_array_mut() {
            let nuevas: Vec<Value> = self.notas.iter().map(|n| json!(n)).filter(|n| !notas.contains(n)).collect();
            notas.splice(0..0, nuevas);
        }
    }

    /// Puts the voice back in `plan` where the planner touched its words:
    /// the takes are the ones chosen, whatever it copied. An error when
    /// they are not the same takes at all.
    pub(super) fn imponer(&self, plan: &mut Value) -> Result<(), String> {
        let Some(tomas) = plan["tomas"].as_array_mut() else {
            return Ok(()); // The check of the plan says so better.
        };
        let habladas: Vec<&mut Value> = tomas.iter_mut().filter(|t| habla(t)).collect();
        let mismas = habladas.len() == self.tomas.len()
            && habladas.iter().zip(&self.tomas).all(|(suya, voz)| suya["clip"] == voz["clip"]);
        if !mismas {
            let orden: Vec<&str> = self.tomas.iter().filter_map(|t| t["clip"].as_str()).collect();
            return Err(format!(
                "Las tomas con palabras tienen que ser las de «Voz ya decidida», todas y en su orden: {}.",
                orden.join(", ")
            ));
        }
        for (suya, voz) in habladas.into_iter().zip(&self.tomas) {
            for clave in ["desde", "hasta", "quitar"] {
                suya[clave] = voz[clave].clone();
            }
        }
        self.anotar(plan);
        Ok(())
    }
}

/// A take with words, and not a shot cut by seconds.
fn habla(toma: &Value) -> bool {
    toma["desde"].is_number() || (toma.is_object() && toma["desde_seg"].is_null())
}

/// What of a take says which words are heard.
fn esencia(toma: &Value) -> Value {
    let quitar = toma["quitar"].as_array().cloned().unwrap_or_default();
    json!([toma["clip"], toma["desde"], toma["hasta"], quitar])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frases::pruebas::clip;

    fn analisis() -> Analisis {
        Analisis {
            clips: vec![
                clip("A", "Hoy quiero explicar una cosa muy sencilla. Bueno, el pueblo necesita eh* un impulso."),
                clip("B", "Hoy quiero explicar una cosa muy sencilla. Venid a verlo."),
                clip("C", ""),
            ],
            ..Analisis::default()
        }
    }

    fn voz(respuesta: Value) -> Result<Voz, Vec<String>> {
        leer(&respuesta, &analisis())
    }

    #[test]
    fn the_request_lists_every_sentence_and_which_are_the_same() {
        let descripciones = HashMap::from([("A".to_owned(), "Mujer a cámara".to_owned())]);
        let caras = HashMap::from([("A".to_owned(), true), ("B".to_owned(), false)]);
        let pedido = pedido(&["### guion\nHola".into()], &descripciones, &analisis(), &caras, "REGLAS").unwrap();
        assert!(pedido.contains("\n\nREGLAS\n\n## Formato"));
        assert!(pedido.contains("## Documentos\n\n### guion\nHola\n\n## Lo que se dice"));
        assert!(pedido.contains("### A (cara_cerca=sí) — Mujer a cámara\n- A#1 (2.8 s; repite B#1): Hoy quiero"), "{pedido}");
        assert!(pedido.contains("### B (cara_cerca=no)\n"));
        assert!(pedido.contains("- B#2 (1.1 s): Venid a verlo."), "{pedido}");
        assert!(!pedido.contains("### C"), "nobody speaks there");
        let mudo = Analisis { clips: vec![clip("C", "")], ..Analisis::default() };
        assert!(super::pedido(&[], &HashMap::new(), &mudo, &HashMap::new(), "").is_none());
    }

    #[test]
    fn the_sentences_chosen_become_whole_takes() {
        let voz = voz(json!({"frases": ["A#1", {"frase": "A#2", "quitar": ["Bueno,", "eh"]}, {"frase": "B#2"}],
            "notas": ["IMPORTANTE: falta el final"]}))
        .unwrap();
        assert_eq!(voz.frases, ["A#1", "A#2", "B#2"]);
        assert_eq!(
            voz.tomas,
            [
                json!({"clip": "A", "desde": 0, "hasta": 13, "quitar": [[7, 7], [11, 11]]}),
                json!({"clip": "B", "desde": 7, "hasta": 9, "quitar": []}),
            ],
            "one sentence straight after another is the same take"
        );
        assert_eq!(voz.textos[1], "Venid a verlo.");
        assert_eq!(voz.notas, ["IMPORTANTE: falta el final"]);
        assert_eq!(super::leer(&json!({"frases": []}), &analisis()).unwrap(), Voz::default());
    }

    #[test]
    fn what_two_takes_share_at_the_seam_is_said_once() {
        let analisis = Analisis {
            clips: vec![clip("A", "He aprendido algo útil, a esperar."), clip("B", "A esperar el sol.")],
            ..Analisis::default()
        };
        let voz = leer(&json!({"frases": ["A#1", "B#1"]}), &analisis).unwrap();
        assert_eq!(voz.tomas[0], json!({"clip": "A", "desde": 0, "hasta": 3, "quitar": []}));
        assert_eq!(voz.textos, ["He aprendido algo útil,", "A esperar el sol."]);
    }

    #[test]
    fn a_wrong_choice_is_told_so_it_can_be_corrected() {
        assert_eq!(voz(json!({})).unwrap_err().len(), 1);
        let errores = voz(json!({"frases": ["A#1", "A#9", "B#1", "A#1", {"frase": "B#2", "quitar": ["verlo"]}]})).unwrap_err();
        assert_eq!(
            errores,
            [
                "frases[1]: «A#9» no es ninguna de las frases.",
                "frases[3]: A#1 ya está elegida; cada frase va una vez.",
                "frases[4]: quitar «verlo» deja coja la frase B#2; déjala entera o elige otra.",
                "A#1 y B#1 dicen lo mismo: deja solo la mejor.",
            ]
        );
    }

    #[test]
    fn the_planner_cannot_change_the_words_of_the_voice() {
        let voz = voz(json!({"frases": ["A#2", "B#2"]})).unwrap();
        assert!(voz.seccion().contains("{\"clip\":\"A\",\"desde\":7,\"hasta\":13,\"quitar\":[]}  // Bueno, el pueblo"));
        let mut plan = json!({"tomas": [
            {"clip": "A", "desde": 9, "hasta": 12, "solo_audio": true},
            {"clip": "C", "desde_seg": 1.0, "dur": 2.0},
            {"clip": "B", "desde": 7, "hasta": 9},
        ]});
        voz.imponer(&mut plan).unwrap();
        assert_eq!(
            plan["tomas"][0],
            json!({"clip": "A", "desde": 7, "hasta": 13, "quitar": [], "solo_audio": true})
        );
        assert_eq!(plan["tomas"][1], json!({"clip": "C", "desde_seg": 1.0, "dur": 2.0}));
        let mut otro = json!({"tomas": [{"clip": "B", "desde": 7, "hasta": 9}, {"clip": "A", "desde": 7, "hasta": 13}]});
        assert!(voz.imponer(&mut otro).unwrap_err().ends_with("todas y en su orden: A, B."));
    }

    #[test]
    fn a_kept_voice_counts_while_the_plan_still_says_it() {
        let trabajo = std::env::temp_dir().join(format!("komunta-voz-{}", std::process::id()));
        std::fs::create_dir_all(trabajo.join("ia")).unwrap();
        let voz = voz(json!({"frases": ["A#2", "B#2"]})).unwrap();
        voz.guardar(&trabajo, "prueba").unwrap();
        let mut plan = json!({"tomas": [
            {"clip": "A", "desde": 7, "hasta": 13, "solo_audio": true}, {"clip": "B", "desde": 7, "hasta": 9, "quitar": []}]});
        assert_eq!(Voz::de_plan(&trabajo, &plan), Some(voz));
        plan["tomas"][0]["hasta"] = json!(10);
        assert_eq!(Voz::de_plan(&trabajo, &plan), None, "someone cut it by hand");
        let _ = std::fs::remove_dir_all(&trabajo);
        assert_eq!(Voz::de_plan(&trabajo, &plan), None);
    }
}
