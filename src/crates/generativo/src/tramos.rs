// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! Ampliar un vídeo por tramos: el modelo saca cada fotograma a ×4 y
//! ComfyUI los guarda todos en la memoria del ordenador hasta que acaba,
//! así que un clip de unos segundos la llena. Aquí se corta en tramos que
//! caben, se amplía cada uno y ComfyUI los une, con el sonido del original.

use serde_json::{Map, Value, json};

/// Lo que se deja ocupar a los fotogramas de un tramo, a ×4.
const MEMORIA: f64 = 3e9;
/// Los vídeos que une de una vez el nodo `ConcatenateVideo`.
const POR_UNION: usize = 100;

/// Cómo es un vídeo, para saber en cuántos tramos va.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Medida {
    /// Su ancho en píxeles.
    pub ancho: u32,
    /// Su alto en píxeles.
    pub alto: u32,
    /// Sus fotogramas por segundo.
    pub fps: f64,
    /// Lo que dura.
    pub segundos: f64,
    /// Si tiene sonido.
    pub audio: bool,
}

/// Los tramos de un vídeo: dónde empieza cada uno y cuánto dura, en
/// segundos; 0 es hasta el final. Se corta entre dos fotogramas, para que
/// ninguno se repita ni se pierda. Vacío si cabe entero o no se sabe cómo
/// es.
pub fn tramos(medida: Medida) -> Vec<(f64, f64)> {
    let Medida { ancho, alto, fps, segundos, .. } = medida;
    // Tres colores de cuatro bytes, a ×4 de lado.
    let fotograma = f64::from(ancho) * f64::from(alto) * 16.0 * 12.0;
    if fotograma <= 0.0 || !(1.0..=240.0).contains(&fps) || !segundos.is_finite() || segundos <= 0.0 {
        return Vec::new();
    }
    let caben = (MEMORIA / fotograma).floor().max(4.0) as usize;
    let total = (segundos * fps).round() as usize;
    if total <= caben {
        return Vec::new();
    }
    // Un resto de un fotograma se queda con el tramo de antes: la duración
    // del archivo puede contar uno que no está.
    let cuantos = (total / caben + usize::from(total % caben > 1)).max(1);
    let corte = |k: usize| if k == 0 { 0.0 } else { ((k * caben) as f64 - 0.5) / fps };
    (0..cuantos)
        .map(|k| {
            let duracion = if k + 1 == cuantos { 0.0 } else { corte(k + 1) - corte(k) };
            (corte(k), duracion)
        })
        .collect()
}

/// El `grafo` de ampliar, solo para el tramo que empieza en `inicio` y
/// dura `duracion`, sin sonido y guardado con `prefijo`. Ninguno si el
/// flujo no carga y guarda el vídeo con los nodos de serie de ComfyUI.
pub fn de_tramo(grafo: &Value, inicio: f64, duracion: f64, prefijo: &str) -> Option<Value> {
    let nodos = grafo.as_object()?;
    let de_clase = |clase: &str| {
        let mut iguales = nodos.iter().filter(|(_, nodo)| nodo["class_type"] == clase);
        let (id, _) = iguales.next()?;
        iguales.next().is_none().then(|| id.clone())
    };
    let (carga, crea, guarda) = (de_clase("LoadVideo")?, de_clase("CreateVideo")?, de_clase("SaveVideo")?);
    let mut nuevos = nodos.clone();
    for nodo in nuevos.values_mut() {
        for entrada in nodo["inputs"].as_object_mut()?.values_mut() {
            if entrada[0] == carga.as_str() {
                *entrada = json!(["tramo", 0]);
            }
        }
    }
    nuevos.insert(
        "tramo".into(),
        json!({
            "class_type": "Video Slice",
            "inputs": {
                "video": [carga, 0],
                "start_time": inicio,
                "duration": duracion,
                "strict_duration": false,
            },
        }),
    );
    nuevos.get_mut(&crea)?["inputs"].as_object_mut()?.remove("audio");
    nuevos.get_mut(&guarda)?["inputs"]["filename_prefix"] = json!(prefijo);
    Some(Value::Object(nuevos))
}

/// El grafo que une los vídeos `tramos` (con su subcarpeta, en la salida
/// de ComfyUI), en orden, con el sonido de `audio` (en su entrada).
pub fn unir(tramos: &[String], audio: Option<&str>, prefijo: &str) -> Value {
    let mut nodos = Map::new();
    for (k, tramo) in tramos.iter().enumerate() {
        nodos.insert(
            format!("v{k}"),
            json!({"class_type": "LoadVideo", "inputs": {"file": format!("{tramo} [output]")}}),
        );
    }
    let mut unidos: Vec<String> = (0..tramos.len()).map(|k| format!("v{k}")).collect();
    let mut nivel = 0;
    loop {
        let ultimo = unidos.len() <= POR_UNION;
        let mut siguientes = Vec::new();
        for (k, grupo) in unidos.chunks(POR_UNION).enumerate() {
            let mut entradas = Map::new();
            entradas.insert("codec".into(), json!("auto"));
            for (i, id) in grupo.iter().enumerate() {
                entradas.insert(format!("videos.video{i}"), json!([id, 0]));
            }
            if ultimo && let Some(audio) = audio {
                nodos.insert(
                    "audio".into(),
                    json!({"class_type": "LoadAudio", "inputs": {"audio": audio}}),
                );
                entradas.insert("complete_audio".into(), json!(["audio", 0]));
            }
            let id = format!("u{nivel}_{k}");
            nodos.insert(id.clone(), json!({"class_type": "ConcatenateVideo", "inputs": entradas}));
            siguientes.push(id);
        }
        unidos = siguientes;
        nivel += 1;
        if ultimo {
            break;
        }
    }
    nodos.insert(
        "guardar".into(),
        json!({
            "class_type": "SaveVideo",
            "inputs": {
                "video": [unidos[0], 0],
                "filename_prefix": prefijo,
                "format": "auto",
                "codec": "auto",
            },
        }),
    );
    Value::Object(nodos)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn medida(ancho: u32, alto: u32, segundos: f64) -> Medida {
        Medida { ancho, alto, fps: 25.0, segundos, audio: true }
    }

    #[test]
    fn a_long_video_is_cut_between_frames_without_losing_or_repeating_any() {
        for (ancho, alto, segundos) in [(1920, 1080, 5.0), (832, 480, 5.0), (1280, 720, 61.04), (3840, 2160, 1.0)] {
            let tramos = tramos(medida(ancho, alto, segundos));
            let total = (segundos * 25.0_f64).round() as usize;
            let mut vistos = Vec::new();
            for (inicio, duracion) in &tramos {
                let fin = if *duracion == 0.0 { f64::MAX } else { inicio + duracion };
                let suyos: Vec<usize> = (0..total)
                    .filter(|f| (*inicio..fin).contains(&(*f as f64 / 25.0)))
                    .collect();
                assert!(!suyos.is_empty());
                let ocupan = suyos.len() as f64 * f64::from(ancho * alto) * 192.0;
                assert!(ocupan < MEMORIA * 1.2 || suyos.len() <= 5, "{ocupan}");
                vistos.extend(suyos);
            }
            assert_eq!(vistos, (0..total).collect::<Vec<_>>(), "{ancho}x{alto} {segundos}");
        }
    }

    #[test]
    fn what_fits_or_is_not_known_goes_whole() {
        assert!(tramos(medida(320, 240, 1.0)).is_empty());
        assert!(tramos(medida(0, 1080, 5.0)).is_empty());
        assert!(tramos(Medida { fps: 0.0, ..medida(1920, 1080, 5.0) }).is_empty());
        assert!(tramos(medida(1920, 1080, f64::NAN)).is_empty());
    }

    #[test]
    fn a_stretch_goes_through_the_same_flow_cut_and_without_sound() {
        let flujos = crate::flujo::todos(None);
        let ampliar = flujos.iter().find(|f| f.meta.id == "ampliar_video").unwrap();
        let grafo = de_tramo(&ampliar.prompt, 1.5, 2.0, "komunta/t/001").unwrap();
        assert_eq!(grafo["tramo"]["inputs"]["video"], json!(["1", 0]));
        assert_eq!(grafo["tramo"]["inputs"]["start_time"], 1.5);
        assert_eq!(grafo["2"]["inputs"]["video"], json!(["tramo", 0]));
        assert!(grafo["6"]["inputs"].get("audio").is_none());
        assert_eq!(grafo["7"]["inputs"]["filename_prefix"], "komunta/t/001");
        assert!(de_tramo(&json!({"1": {"class_type": "VHS_LoadVideo", "inputs": {}}}), 0.0, 1.0, "x").is_none());
    }

    #[test]
    fn the_stretches_are_joined_in_order_a_hundred_at_a_time() {
        let nombres: Vec<String> = (0..230).map(|k| format!("t/{k}.mp4")).collect();
        let grafo = unir(&nombres, Some("original.mp4"), "komunta/a_x2");
        assert_eq!(grafo["v7"]["inputs"]["file"], "t/7.mp4 [output]");
        assert_eq!(grafo["u0_2"]["inputs"]["videos.video29"], json!(["v229", 0]));
        assert!(grafo["u0_2"]["inputs"].get("complete_audio").is_none());
        assert_eq!(grafo["u1_0"]["inputs"]["videos.video2"], json!(["u0_2", 0]));
        assert_eq!(grafo["u1_0"]["inputs"]["complete_audio"], json!(["audio", 0]));
        assert_eq!(grafo["guardar"]["inputs"]["video"], json!(["u1_0", 0]));
        assert!(unir(&nombres[..2], None, "x").get("audio").is_none());
    }
}
