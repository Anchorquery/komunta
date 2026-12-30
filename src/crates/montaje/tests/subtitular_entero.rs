//! A whole speech to caption, as the team brings it: one long video, a
//! document with the text and other footage in the same folder.

use montaje::entrada::{ClipAnalisis, Palabra, Toma, Trabajo, Transcripcion, VideoInventario};
use montaje::linea::construir_linea;

/// 60 s of speech with a 5 s round of applause after every tenth word.
fn discurso() -> Trabajo {
    let mut t = 2.0;
    let palabras: Vec<Palabra> = (0..60)
        .map(|i| {
            let ini = t;
            t += if i % 10 == 9 { 5.5 } else { 0.5 };
            Palabra { i, ini, fin: ini + 0.4, txt: format!("hitza{i}"), coletilla: false }
        })
        .collect();
    let mut trabajo = Trabajo::default();
    trabajo.inventario.videos.push(VideoInventario {
        id: "acto".into(),
        ruta: "acto.mp4".into(),
        duracion: 70.0,
        fps: 25.0,
        ..VideoInventario::default()
    });
    trabajo.analisis.clips.push(ClipAnalisis {
        id: "acto".into(),
        duracion: 70.0,
        transcripcion: Some(Transcripcion { palabras }),
        ..ClipAnalisis::default()
    });
    trabajo.plan.tomas.push(Toma {
        clip: "acto".into(),
        entera: true,
        desde: Some(0),
        hasta: Some(59),
        ..Toma::default()
    });
    trabajo
}

#[test]
fn the_whole_video_is_kept_in_one_piece() {
    let linea = construir_linea(&discurso()).unwrap();
    let piezas: Vec<(f64, f64)> = linea.trozos.iter().map(|t| (t.ini, t.fin)).collect();
    assert_eq!(piezas, [(0.0, 70.0)], "{:.1} s of 70 are left", linea.duracion_voz);
}

#[test]
fn only_what_a_person_strikes_out_is_cut() {
    let mut trabajo = discurso();
    trabajo.plan.tomas[0].quitar = vec![[2, 3]];
    let linea = construir_linea(&trabajo).unwrap();
    let piezas: Vec<(f64, f64)> = linea.trozos.iter().map(|t| (t.ini, t.fin)).collect();
    assert_eq!(piezas, [(0.0, 3.0), (3.9, 70.0)]);
}

#[test]
fn the_check_has_nothing_to_say_of_a_long_speech_and_the_rate_is_the_videos() {
    let trabajo = discurso();
    let receta = montaje::receta::de_serie().into_iter().find(|r| r.integro).unwrap();
    assert_eq!(trabajo.cadencia(), Some(25));
    let (trabajo, linea) = montaje::linea_final(trabajo.clone(), &receta, true).unwrap();
    let avisos = montaje::revision::revisar(&trabajo, &linea);
    assert!(avisos.is_empty(), "{avisos:?}");
    let mut cortado = trabajo;
    cortado.plan.tomas[0].entera = false;
    assert_eq!(cortado.cadencia(), None);
}
