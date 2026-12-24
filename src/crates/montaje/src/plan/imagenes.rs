// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! What is seen while the voice goes on, chosen once the voice is laid out.
//!
//! The AI judges and the program decides: it is given the voice in
//! stretches a shot long and says, of each, which clips and stills would
//! go with it and how well; [`crate::reparto`] then spreads them over the
//! whole montage, in runs, none twice and no more than the recipe allows.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::entrada::{Analisis, Plan};
use crate::reparto::{Opcion, Tramo, Valoracion};

const INSTRUCCIONES: &str = r##"Eres quien edita los vídeos de un equipo de comunicación. La voz del vídeo ya está montada: es una persona
hablando a cámara. Ahora hay que elegir QUÉ SE VE mientras habla.

La voz está partida en tramos (T1, T2...), cada uno de lo que dura un plano. Para cada tramo, di qué clips o fotos del
material quedarían bien encima y cuánto encajan. No decides el montaje: un programa los reparte después en tandas de
varios planos seguidos, sin repetir ninguno y volviendo a la persona entre tanda y tanda. Por eso necesita opciones.

## Cómo se valora
- 3: enseña justo lo que se dice (el lugar, la persona, el objeto o la acción), o es lo que pide el guion ahí.
- 2: va de lo mismo. Se habla de los vecinos y se ve a gente del pueblo charlando; se habla de escuchar y se ve a alguien
  escuchando; se habla del pueblo y se ve una de sus calles.
- 1: no molesta, pero solo acompaña.
- Lo que contradiga o distraiga de lo que se dice, no lo pongas.

## Cómo se elige
1. Compara lo que se dice en el tramo, dentro de su frase, con lo que se VE en el material: su descripción y los
   fotogramas de las hojas de contacto.
2. Da de 2 a 4 opciones por tramo, distintas entre tramos vecinos, también en los de "cara". Un mismo clip puede ser
   opción de varios tramos: el programa lo usará una vez, donde mejor quede. Si de lo que se nombra no hay ninguna
   imagen, ofrece con un 1 lo que lo sitúe sin engañar: una calle del pueblo, su gente, el ambiente. No pongas nunca un
   sitio como si fuera otro.
3. Los tramos seguidos de una misma idea quedan mejor con planos que cuenten algo juntos: del general al detalle, o
   personas distintas en el mismo sitio.
4. En una enumeración, un plano para cada cosa que se nombra.
5. En "cara" pon los tramos en que conviene ver a la persona diciéndolo: compromisos, opiniones, lo más personal y el
   mensaje final. Más o menos uno de cada tres.
6. No pongas planos movidos, desenfocados, preparativos ni gente mirando a la cámara sin querer, ni a otra persona
   hablando a cámara. "desde_seg" es el segundo del clip en que empieza lo bueno.

## Formato de respuesta
Devuelve SOLO un JSON con esta forma:
{
  "tramos": [
    {"tramo": "T4", "opciones": [
      {"clip": "IMG_0032", "encaje": 3, "desde_seg": 1.2, "motivo": "dice «la plaza» y se ve la plaza"},
      {"clip": "IMG_0040", "encaje": 2, "desde_seg": 0.5, "motivo": "vecinos hablando en la calle"}
    ]}
  ],
  "cara": ["T1", "T9"],
  "notas": []
}
En "notas", solo lo que tenga que mirar una persona: algo que pide el guion y no está en el material.
"##;

/// How long each clip and still that could be seen can be on screen: all
/// but the ones that speak in the montage or are shots of their own, and
/// the ones whoever watched them said are no good for this.
pub(super) fn disponibles(plan: &Plan, analisis: &Analisis) -> HashMap<String, f64> {
    let tomas: HashSet<&str> = plan.tomas.iter().map(|toma| toma.clip.as_str()).collect();
    let sirve = |id: &str, uso: Option<&str>| !tomas.contains(id) && !matches!(uso, Some("no_usar" | "toma_a_camara"));
    let clips = analisis.clips.iter().filter(|c| sirve(&c.id, c.uso.as_deref())).map(|c| (c.id.clone(), c.duracion));
    let fotos =
        analisis.imagenes.iter().filter(|i| sirve(&i.id, i.uso.as_deref())).map(|i| (i.id.clone(), f64::INFINITY));
    clips.chain(fotos).collect()
}

/// What the AI is asked, with the job's `documentos` and `material`
/// already written out, and its contact sheets' list `hojas`.
pub(super) fn pedido(documentos: &[String], material: &[String], hojas: &str, tramos: &[Tramo]) -> String {
    let mut voz = Vec::new();
    for (n, tramo) in tramos.iter().enumerate() {
        if tramo.empieza_frase && n > 0 {
            voz.push(String::new());
        }
        let tapar = if tramo.tapar { ", no se ve a la persona: hay que taparlo" } else { "" };
        voz.push(format!("{} ({:.1} s{tapar}): {}", nombre(n), tramo.dur, tramo.texto));
    }
    let mut partes = vec![INSTRUCCIONES.to_owned(), "## Documentos".to_owned()];
    partes.extend(documentos.iter().cloned());
    partes.push(format!("## La voz, tramo a tramo\n{}", voz.join("\n")));
    partes.push(format!("## Material que se puede ver\n{}", material.join("\n")));
    partes.push(hojas.to_owned());
    partes.join("\n\n")
}

/// `T1` is the first stretch.
fn nombre(n: usize) -> String {
    format!("T{}", n + 1)
}

/// What an answer says of each of the `cuantos` stretches, and its notes;
/// or what is wrong with it, for the AI to correct.
pub(super) fn leer(
    respuesta: &Value,
    cuantos: usize,
    disponibles: &HashMap<String, f64>,
) -> Result<(Vec<Valoracion>, Vec<String>), Vec<String>> {
    let Some(lista) = respuesta["tramos"].as_array() else {
        return Err(vec!["Falta \"tramos\": la lista con las opciones de cada tramo.".into()]);
    };
    let mut valoraciones = vec![Valoracion::default(); cuantos];
    let mut errores = Vec::new();
    let cual = |valor: &Value| -> Result<usize, String> {
        let id = valor.as_str().unwrap_or_default().trim();
        let n = id.strip_prefix('T').and_then(|n| n.parse::<usize>().ok()).filter(|n| (1..=cuantos).contains(n));
        n.map(|n| n - 1).ok_or_else(|| format!("«{id}» no es ningún tramo (van de T1 a T{cuantos})."))
    };
    for elemento in lista {
        let n = match cual(&elemento["tramo"]) {
            Ok(n) => n,
            Err(error) => {
                errores.push(error);
                continue;
            }
        };
        for opcion in elemento["opciones"].as_array().into_iter().flatten() {
            let clip = opcion["clip"].as_str().unwrap_or_default().trim();
            let Some(disponible) = disponibles.get(clip) else {
                errores.push(format!("{}: «{clip}» no está en el material que se puede ver.", nombre(n)));
                continue;
            };
            let encaje = opcion["encaje"].as_f64().unwrap_or(f64::NAN);
            if !(0.0..=3.0).contains(&encaje) {
                errores.push(format!("{}: el encaje de {clip} tiene que ser 1, 2 o 3.", nombre(n)));
                continue;
            }
            valoraciones[n].opciones.push(Opcion {
                clip: clip.to_owned(),
                encaje: encaje.round() as u8,
                desde_seg: opcion["desde_seg"].as_f64().unwrap_or(0.0).max(0.0),
                disponible: *disponible,
                motivo: opcion["motivo"].as_str().unwrap_or_default().trim().to_owned(),
            });
        }
    }
    for tramo in respuesta["cara"].as_array().into_iter().flatten() {
        match cual(tramo) {
            Ok(n) => valoraciones[n].cara = true,
            Err(error) => errores.push(format!("cara: {error}")),
        }
    }
    if !errores.is_empty() {
        return Err(errores);
    }
    let notas = respuesta["notas"].as_array().into_iter().flatten();
    Ok((valoraciones, notas.filter_map(Value::as_str).map(str::to_owned).collect()))
}

/// The shots chosen, as the plan writes them.
pub(super) fn recursos(tramos: &[Tramo], valoraciones: &[Valoracion], elegidas: &[Option<usize>]) -> Vec<Value> {
    let elegida = |n: usize| -> Option<&Opcion> {
        valoraciones.get(n)?.opciones.get((*elegidas.get(n)?)?)
    };
    (0..tramos.len())
        .filter_map(|n| Some(recurso(tramos, n, elegida(n)?, elegida(n + 1).is_some())))
        .collect()
}

/// `opcion` over the stretch `n`, as the plan writes it; `sigue` when the
/// next stretch is covered too.
pub(super) fn recurso(tramos: &[Tramo], n: usize, opcion: &Opcion, sigue: bool) -> Value {
    let tramo = &tramos[n];
    // One shot into the next: a hair of overlap, which the timeline trims,
    // or a frame of the person would blink between the two.
    let dur = tramo.dur + if sigue { 0.05 } else { 0.0 };
    let mut recurso = json!({
        "clip": opcion.clip,
        "toma": tramo.toma,
        "dur": milesimas(dur),
        "desde_seg": milesimas(opcion.desde_seg),
        "motivo": opcion.motivo,
    });
    // The first of a take goes from its very start, before the word.
    let primero = n == 0 || tramos[n - 1].toma != tramo.toma;
    if primero {
        recurso["seg"] = json!(0.0);
    } else {
        recurso["palabra"] = json!(tramo.palabra);
    }
    recurso
}

/// The stretch a piece of B-roll of the plan covers, when it is one of ours.
pub(super) fn tramo_de(tramos: &[Tramo], recurso: &Value) -> Option<usize> {
    let toma = recurso["toma"].as_u64()? as usize;
    match recurso["palabra"].as_u64() {
        Some(palabra) => tramos.iter().position(|t| t.toma == toma && t.palabra == palabra as usize),
        None if recurso["seg"].as_f64() == Some(0.0) => tramos.iter().position(|t| t.toma == toma),
        None => None,
    }
}

/// What the choice was made from, kept beside the plan for whoever looks
/// at the montage to have what else there was.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Eleccion {
    pub tramos: Vec<Tramo>,
    pub valoraciones: Vec<Valoracion>,
}

/// Its file in the job's `ia` folder.
const ARCHIVO: &str = "imagenes.json";

impl Eleccion {
    pub(super) fn guardar(&self, trabajo: &Path) -> std::io::Result<()> {
        let texto = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(trabajo.join("ia").join(ARCHIVO), texto)
    }

    /// The one kept for the job, with how long each clip lasts put back
    /// from `disponibles`.
    pub(super) fn leer(trabajo: &Path, disponibles: &HashMap<String, f64>) -> Option<Self> {
        let texto = std::fs::read_to_string(trabajo.join("ia").join(ARCHIVO)).ok()?;
        let mut eleccion: Self = serde_json::from_str(&texto).ok()?;
        for valoracion in &mut eleccion.valoraciones {
            valoracion.opciones.retain_mut(|opcion| {
                let dura = disponibles.get(&opcion.clip);
                opcion.disponible = dura.copied().unwrap_or_default();
                dura.is_some()
            });
        }
        Some(eleccion)
    }
}

fn milesimas(segundos: f64) -> f64 {
    (segundos * 1000.0).round() / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tramo(toma: usize, palabra: usize, texto: &str, empieza_frase: bool) -> Tramo {
        Tramo { toma, palabra, t: 0.0, dur: 1.5, texto: texto.into(), empieza_frase, tapar: false }
    }

    fn disponibles() -> HashMap<String, f64> {
        HashMap::from([("plaza".to_owned(), 4.0), ("foto".to_owned(), f64::INFINITY)])
    }

    #[test]
    fn the_request_gives_the_voice_a_shot_at_a_time() {
        let tramos = [
            tramo(0, 0, "Nos vemos en la plaza,", true),
            tramo(0, 5, "como siempre.", false),
            Tramo { tapar: true, ..tramo(1, 0, "Venid.", true) },
        ];
        let pedido = pedido(&["### guion".into()], &["- plaza (4s)".into()], "## Hojas de contacto", &tramos);
        assert!(pedido.contains(
            "## La voz, tramo a tramo\nT1 (1.5 s): Nos vemos en la plaza,\nT2 (1.5 s): como siempre.\n\n\
             T3 (1.5 s, no se ve a la persona: hay que taparlo): Venid.\n\n## Material que se puede ver\n- plaza (4s)"
        ), "{pedido}");
    }

    #[test]
    fn who_speaks_and_what_is_no_good_is_not_offered() {
        let analisis: Analisis = serde_json::from_value(json!({
            "clips": [
                {"id": "voz", "duracion": 9.0, "descripcion": null},
                {"id": "plaza", "duracion": 4.0, "descripcion": {"uso": "recurso"}},
                {"id": "movido", "duracion": 4.0, "descripcion": {"uso": "no_usar"}},
                {"id": "otra_toma", "duracion": 4.0, "descripcion": {"uso": "toma_a_camara"}},
            ],
            "imagenes": [{"id": "foto", "descripcion": null}],
        }))
        .unwrap();
        let plan: Plan = serde_json::from_value(json!({"tomas": [{"clip": "voz", "desde": 0, "hasta": 3}]})).unwrap();
        assert_eq!(super::disponibles(&plan, &analisis), disponibles());
    }

    #[test]
    fn an_answer_is_read_or_told_what_is_wrong() {
        let (valoraciones, notas) = leer(
            &json!({"tramos": [{"tramo": "T2", "opciones": [
                {"clip": "plaza", "encaje": 3, "desde_seg": 1.0, "motivo": "se ve la plaza"}, {"clip": "foto", "encaje": 1}]}],
                "cara": ["T1"], "notas": ["falta el horno"]}),
            2,
            &disponibles(),
        )
        .unwrap();
        assert!(valoraciones[0].cara && valoraciones[0].opciones.is_empty());
        assert_eq!((valoraciones[1].opciones[0].encaje, valoraciones[1].opciones[0].disponible), (3, 4.0));
        assert_eq!(notas, ["falta el horno"]);
        let errores = leer(
            &json!({"tramos": [{"tramo": "T9"}, {"tramo": "T1", "opciones": [{"clip": "voz", "encaje": 2},
                {"clip": "foto", "encaje": 7}]}], "cara": ["2"]}),
            2,
            &disponibles(),
        )
        .unwrap_err();
        assert_eq!(
            errores,
            [
                "«T9» no es ningún tramo (van de T1 a T2).",
                "T1: «voz» no está en el material que se puede ver.",
                "T1: el encaje de foto tiene que ser 1, 2 o 3.",
                "cara: «2» no es ningún tramo (van de T1 a T2).",
            ]
        );
        assert_eq!(leer(&json!([]), 1, &disponibles()).unwrap_err().len(), 1);
    }

    #[test]
    fn the_shots_chosen_are_written_one_into_the_next() {
        let tramos = [tramo(0, 0, "a", true), tramo(0, 4, "b", false), tramo(1, 2, "c", true)];
        let con = |clip: &str| Valoracion {
            cara: false,
            opciones: vec![Opcion { clip: clip.into(), encaje: 2, desde_seg: 0.5, motivo: "m".into(), ..Opcion::default() }],
        };
        let valoraciones = [con("x"), con("y"), con("z")];
        assert_eq!(
            recursos(&tramos, &valoraciones, &[None, Some(0), Some(0)]),
            [
                json!({"clip": "y", "toma": 0, "palabra": 4, "dur": 1.55, "desde_seg": 0.5, "motivo": "m"}),
                json!({"clip": "z", "toma": 1, "seg": 0.0, "dur": 1.5, "desde_seg": 0.5, "motivo": "m"}),
            ]
        );
        assert!(recursos(&tramos, &valoraciones, &[]).is_empty());
    }
}
