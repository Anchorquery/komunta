// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! A sticker: a picture with a transparent background - an emoji, an
//! arrow, a logo - set over the video for a moment at a spot of the frame,
//! coming in with a pop. This places a clip already on the timeline; the
//! pop is [`crate::movimiento::Efecto::Rebote`]'s.

use concat_project::Command;
use concat_project::commands::TrimEdge;
use concat_project::model::Clip;

/// The smallest and largest a sticker may be, as a share of the picture
/// fitted to the frame.
pub const TAMANO: (f64, f64) = (0.05, 1.0);

/// The shortest a sticker stays, in seconds: long enough to see its pop.
pub const DURACION_MIN: f64 = 0.5;

/// A spot of the frame, by name.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sitio {
    /// From the middle, as a share of the frame's width: right is positive.
    pub x: f64,
    /// From the middle, as a share of the frame's height: down is positive.
    pub y: f64,
}

/// The spots a sticker can go by name, and where they are.
const SITIOS: [(&str, f64, f64); 9] = [
    ("arriba-izquierda", -0.3, -0.32),
    ("arriba", 0.0, -0.32),
    ("arriba-derecha", 0.3, -0.32),
    ("izquierda", -0.3, 0.0),
    ("centro", 0.0, 0.0),
    ("derecha", 0.3, 0.0),
    ("abajo-izquierda", -0.3, 0.3),
    ("abajo", 0.0, 0.3),
    ("abajo-derecha", 0.3, 0.3),
];

impl Sitio {
    /// The names, for a tool's schema.
    pub const NOMBRES: [&'static str; 9] = [
        "arriba-izquierda",
        "arriba",
        "arriba-derecha",
        "izquierda",
        "centro",
        "derecha",
        "abajo-izquierda",
        "abajo",
        "abajo-derecha",
    ];

    /// The spot named `nombre`.
    pub fn por_nombre(nombre: &str) -> Option<Sitio> {
        SITIOS
            .iter()
            .find(|(n, _, _)| *n == nombre)
            .map(|&(_, x, y)| Sitio { x, y })
    }
}

/// The commands that make `clip` - a picture just put on the timeline -
/// last `duracion` seconds and stand at `sitio`, `tamano` of its fitted size.
pub fn colocar(clip: &Clip, duracion: f64, tamano: f64, sitio: Sitio) -> Result<Vec<Command>, String> {
    if !(duracion.is_finite() && duracion >= DURACION_MIN) {
        return Err(format!("un sticker dura {DURACION_MIN} s como poco, no {duracion}"));
    }
    if !(TAMANO.0..=TAMANO.1).contains(&tamano) {
        return Err(format!(
            "un tamaño de {tamano} no sirve: entre {} y {}",
            TAMANO.0, TAMANO.1
        ));
    }
    if !(sitio.x.abs() <= 0.5 && sitio.y.abs() <= 0.5) {
        return Err("el sitio se sale del cuadro: x e y entre -0.5 y 0.5".to_owned());
    }
    let mut comandos = Vec::new();
    let cambio = duracion - clip.duration;
    if cambio.abs() > 1e-6 {
        comandos.push(Command::TrimClip {
            clip_id: clip.id.clone(),
            edge: TrimEdge::End,
            delta: cambio,
            ripple: false,
        });
    }
    comandos.push(Command::SetClipTransform {
        clip_id: clip.id.clone(),
        scale: Some(tamano),
        offset_x: Some(sitio.x),
        offset_y: Some(sitio.y),
        rotation: None,
        stretch_x: None,
        stretch_y: None,
    });
    Ok(comandos)
}

#[cfg(test)]
mod tests {
    use concat_project::model::{ClipKind, KeyProperty};
    use concat_project::Editor;
    use concat_project::commands::NewMedia;
    use concat_project::model::MediaKind;

    use super::*;
    use crate::movimiento::{self, Efecto};

    /// A picture on the timeline, five seconds as a still lands; the editor
    /// and the clip.
    fn puesto() -> (Editor, String) {
        let mut editor = Editor::new();
        let medio = editor
            .apply(Command::AddMedia {
                item: NewMedia {
                    path: "/stickers/corazon.png".into(),
                    name: "corazon.png".into(),
                    duration: None,
                    kind: MediaKind::Image,
                    width: Some(512),
                    height: Some(512),
                    frame_rate: None,
                    frame_rate_fraction: None,
                    video_codec: None,
                    audio_codec: None,
                    has_audio: false,
                    audio_tracks: Vec::new(),
                    origin: None,
                    color_space: Default::default(),
                },
            })
            .unwrap()
            .created_id
            .unwrap();
        let pista = editor.project().active().tracks[0].id.clone();
        let clip = editor
            .apply(Command::AddClip {
                media_id: medio,
                track_id: pista,
                start: 3.0,
                ripple: false,
            })
            .unwrap()
            .created_id
            .unwrap();
        (editor, clip)
    }

    #[test]
    fn a_sticker_lasts_what_it_is_asked_and_stands_where_it_is_told() {
        let (mut editor, id) = puesto();
        let clip = editor.project().active().clip(&id).unwrap().clone();
        assert_eq!(clip.kind, ClipKind::Image);
        let sitio = Sitio::por_nombre("arriba-derecha").unwrap();
        for comando in colocar(&clip, 2.0, 0.3, sitio).unwrap() {
            editor.apply(comando).unwrap();
        }
        let clip = editor.project().active().clip(&id).unwrap().clone();
        assert!((clip.start - 3.0).abs() < 1e-9);
        assert!((clip.duration - 2.0).abs() < 1e-9, "{}", clip.duration);
        assert!((clip.scale - 0.3).abs() < 1e-9);
        assert!((clip.offset_x - 0.3).abs() < 1e-9);
        assert!((clip.offset_y + 0.32).abs() < 1e-9);

        // And it comes in with a pop from its own size.
        let pop = movimiento::efecto(&clip, Efecto::Rebote, clip.start, clip.start + clip.duration, 1.0).unwrap();
        for comando in pop {
            editor.apply(comando).unwrap();
        }
        let clip = editor.project().active().clip(&id).unwrap();
        assert!(clip.keys.iter().any(|llave| llave.property == KeyProperty::Scale));
    }

    #[test]
    fn a_sticker_out_of_bounds_is_refused() {
        let (editor, id) = puesto();
        let clip = editor.project().active().clip(&id).unwrap();
        let centro = Sitio::por_nombre("centro").unwrap();
        assert!(colocar(clip, 0.1, 0.3, centro).is_err());
        assert!(colocar(clip, 2.0, 3.0, centro).is_err());
        assert!(colocar(clip, 2.0, 0.3, Sitio { x: 0.9, y: 0.0 }).is_err());
        assert!(Sitio::por_nombre("encima").is_none());
        assert!(Sitio::NOMBRES.iter().all(|n| Sitio::por_nombre(n).is_some()));
    }
}
