// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! Dictating to the assistant: the microphone button beside Send records
//! the person, a second press stops it, and whisper - the transcriber the
//! captions use, on this machine, no AI asked - turns the take into words
//! that join what is already in the field, to be read over and sent.

use std::path::PathBuf;
use std::sync::Arc;

use concat_host::record::Microphone;
use concat_speech::transcribe::{Segment, TranscribeRequest};

use crate::host::spawn;
use crate::i18n::{t, tf};
use crate::panes::Msg;
use crate::panes::asistente::AsistenteMsg;
use crate::panes::settings::{ModelState, installed};
use crate::studio::Studio;

/// Where dictation stands, as the button shows it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fase {
    /// Ready to record.
    #[default]
    Quieto,
    /// The microphone is on.
    Grabando,
    /// Whisper is at the take.
    Transcribiendo,
}

impl Fase {
    /// As the window has it: 0, 1, 2.
    pub fn numero(self) -> i32 {
        self as i32
    }
}

/// The dictation of the assistant's field.
#[derive(Default)]
pub struct Dictado {
    fase: Fase,
    microfono: Option<Microphone>,
    /// The words of the last take, for the field to take in.
    texto: String,
    /// Bumped with each take's words, so the field takes each in once.
    serie: i32,
}

impl Dictado {
    /// Where it stands.
    pub fn fase(&self) -> Fase {
        self.fase
    }

    /// The last take's words and their number.
    pub fn ultimo(&self) -> (&str, i32) {
        (&self.texto, self.serie)
    }

    /// The button pressed: starts a take, or ends the one running and
    /// has it transcribed. A failure is the notice's to say.
    pub fn alternar(&mut self, studio: &mut Studio) {
        let resultado = match self.fase {
            Fase::Quieto => self.empezar(studio),
            Fase::Grabando => self.acabar(studio),
            Fase::Transcribiendo => Ok(()),
        };
        if let Err(error) = resultado {
            self.fase = Fase::Quieto;
            self.microfono = None;
            studio.notify(&tf("asistente.dictation.failed", &[&error]), true);
        }
    }

    /// The microphone open and the take begun.
    fn empezar(&mut self, studio: &Studio) -> Result<(), String> {
        if modelo(&studio.settings.transcribers).is_none() {
            return Err(t("asistente.dictation.noModel"));
        }
        let microfono = Microphone::open(studio.prefs.voiceover.device.as_deref())?;
        microfono.begin(toma(studio))?;
        self.microfono = Some(microfono);
        self.fase = Fase::Grabando;
        Ok(())
    }

    /// The take closed and sent to whisper on a worker.
    fn acabar(&mut self, studio: &Studio) -> Result<(), String> {
        let microfono = self.microfono.take().ok_or_else(|| t("asistente.dictation.noTake"))?;
        let toma = microfono.end()?;
        drop(microfono);
        if !(toma.seconds > 0.2) {
            self.fase = Fase::Quieto;
            return Ok(());
        }
        let modelo = modelo(&studio.settings.transcribers).ok_or_else(|| t("asistente.dictation.noModel"))?;
        let pedido = TranscribeRequest {
            path: toma.path.to_string_lossy().into_owned(),
            audio_stream: None,
            source_start: 0.0,
            window: toma.seconds,
            model_id: modelo,
            device: studio.prefs.montaje.ia.whisper_device().to_owned(),
        };
        let dirs = studio.host.dirs.clone();
        let transcriptor = Arc::clone(&studio.host.transcriber);
        self.fase = Fase::Transcribiendo;
        spawn(
            move || transcriptor.transcribe(&dirs, &pedido, |_| {}),
            |studio, _, _, resultado| studio.handle(Msg::Asistente(AsistenteMsg::Dictated(resultado))),
        );
        Ok(())
    }

    /// Whisper is done: the words for the field, or the notice says why not.
    pub fn transcrito(&mut self, resultado: Result<Vec<Segment>, String>, studio: &mut Studio) {
        self.fase = Fase::Quieto;
        match resultado {
            Ok(segmentos) => {
                let texto = unir(&segmentos);
                if texto.is_empty() {
                    studio.notify(&t("asistente.dictation.nothingHeard"), false);
                } else {
                    self.texto = texto;
                    self.serie += 1;
                }
            }
            Err(error) => studio.notify(&tf("asistente.dictation.failed", &[&error]), true),
        }
    }
}

/// The take's file, in the app's data folder; each take writes over the last.
fn toma(studio: &Studio) -> PathBuf {
    studio.host.dirs.data.join("asistente").join("dictado.wav")
}

/// The transcriber to dictate with: the one chosen in Settings unless it
/// only knows English, else the first that knows more.
fn modelo(modelos: &[ModelState]) -> Option<String> {
    let instalados = installed(modelos);
    let multilingue = |m: &ModelState| !m.id.ends_with(".en");
    instalados
        .iter()
        .find(|m| m.active && multilingue(m))
        .or_else(|| instalados.iter().find(|m| multilingue(m)))
        .or_else(|| instalados.first())
        .map(|m| m.id.clone())
}

/// What whisper heard, as one line: its segments joined, without the
/// marks it writes for silence or music.
fn unir(segmentos: &[Segment]) -> String {
    segmentos
        .iter()
        .map(|s| s.text.trim())
        .filter(|texto| !texto.is_empty() && !(texto.starts_with('[') && texto.ends_with(']')))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modelo_(id: &str, instalado: bool, activo: bool) -> ModelState {
        ModelState {
            id: id.into(),
            installed: instalado,
            active: activo,
            ..ModelState::default()
        }
    }

    #[test]
    fn dictation_takes_a_model_that_knows_more_than_english() {
        let modelos = [
            modelo_("base.en", true, true),
            modelo_("small", false, false),
            modelo_("base", true, false),
        ];
        assert_eq!(modelo(&modelos).as_deref(), Some("base"));
        let solo_ingles = [modelo_("base.en", true, true)];
        assert_eq!(modelo(&solo_ingles).as_deref(), Some("base.en"));
        assert_eq!(modelo(&[modelo_("base", false, true)]), None);
    }

    #[test]
    fn the_words_are_joined_without_the_marks_for_silence() {
        let segmento = |texto: &str| Segment {
            start: 0.0,
            end: 1.0,
            text: texto.into(),
        };
        let texto = unir(&[segmento(" Pon un título "), segmento("[BLANK_AUDIO]"), segmento("que diga hola.")]);
        assert_eq!(texto, "Pon un título que diga hola.");
    }
}
