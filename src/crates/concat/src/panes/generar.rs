// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! The "Generate with AI" sheet: a picture or a clip from words, made on
//! this computer by ComfyUI or, when the person chooses it, by Google's
//! API, which costs money. It is the agent's generator
//! ([`generativo::Generador`]) without the agent: what comes out lands in
//! `<project>/generado` and in the project's media. The sheet can be put
//! away while it works, and opened again to see how it goes or to stop it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use concat_host::media::{self, MediaSummary};
use generativo::{Fase, Formato, Motor, Pedido};

use crate::host::{on_ui_in_project, project_epoch, spawn_in_project};
use crate::i18n::{t, tf};
use crate::panes::Msg;
use crate::panes::media_bin::MediaMsg;
use crate::panes::{asistente_generativo, asistente_ia};
use crate::studio::Studio;
use crate::ui::GenerarData;

/// The longest clip the local models make, in seconds.
const MAX_SEGUNDOS: i32 = 5;

/// Everything that can happen to the sheet.
#[derive(Clone, Debug)]
pub enum GenerarMsg {
    Open,
    PromptEdited(String),
    /// "video", "format", "seconds" or "engine".
    Choice(String, i32),
    /// "begin", "stop" or "close".
    Action(String),
    /// Where the job goes.
    Phase(Fase),
    /// The job ended: what it made, or why it did not.
    Finished(Result<Vec<MediaSummary>, String>),
}

/// A job under way.
struct Trabajo {
    parada: Arc<AtomicBool>,
    inicio: Instant,
    fase: Fase,
    /// The project it is for: one closed meanwhile takes its job with it.
    epoch: u64,
}

/// The sheet's state.
#[derive(Default)]
pub struct GenerarPane {
    pub open: bool,
    prompt: String,
    video: bool,
    formato: i32,
    segundos: i32,
    google: bool,
    trabajo: Option<Trabajo>,
    nota: String,
    error: bool,
}

impl GenerarPane {
    pub fn update(&mut self, msg: GenerarMsg, studio: &mut Studio) {
        match msg {
            GenerarMsg::Open => self.show(studio),
            GenerarMsg::PromptEdited(texto) => self.prompt = texto,
            GenerarMsg::Choice(campo, valor) => match campo.as_str() {
                "video" => self.video = valor != 0,
                "format" => self.formato = valor.clamp(0, 2),
                "seconds" => self.segundos = (valor + 1).clamp(1, MAX_SEGUNDOS),
                "engine" => self.google = valor == 1,
                _ => {}
            },
            GenerarMsg::Action(nombre) => match nombre.as_str() {
                "begin" => self.begin(studio),
                "stop" => {
                    if let Some(trabajo) = &self.trabajo {
                        trabajo.parada.store(true, Ordering::Relaxed);
                    }
                }
                "close" => self.open = false,
                _ => {}
            },
            GenerarMsg::Phase(fase) => {
                if let Some(trabajo) = &mut self.trabajo {
                    trabajo.fase = fase;
                }
            }
            GenerarMsg::Finished(resultado) => self.finished(resultado, studio),
        }
    }

    /// The sheet, with the project's shape the first time it is opened for
    /// it; Google is chosen anew each time, never left on.
    fn show(&mut self, studio: &Studio) {
        if studio.session.is_none() {
            return;
        }
        if self.en_marcha().is_none() {
            self.trabajo = None;
            self.nota.clear();
            self.error = false;
            self.google = false;
            let cuadro = &studio.project().active().video;
            self.formato = match cuadro.width.cmp(&cuadro.height) {
                std::cmp::Ordering::Greater => 0,
                std::cmp::Ordering::Less => 1,
                std::cmp::Ordering::Equal => 2,
            };
            if self.segundos == 0 {
                self.segundos = 3;
            }
        }
        self.open = true;
    }

    /// The job of the project that is open, if there is one.
    fn en_marcha(&self) -> Option<&Trabajo> {
        self.trabajo
            .as_ref()
            .filter(|trabajo| trabajo.epoch == project_epoch())
    }

    fn pedido(&self) -> Option<Pedido> {
        let prompt = self.prompt.trim().to_owned();
        if prompt.is_empty() {
            return None;
        }
        let formato = match self.formato {
            1 => Formato::Vertical,
            2 => Formato::Cuadrado,
            _ => Formato::Horizontal,
        };
        Some(if self.video {
            Pedido::Video {
                prompt,
                negativo: None,
                imagen: None,
                segundos: f64::from(self.segundos),
                formato,
                semilla: None,
                flujo: None,
            }
        } else {
            Pedido::Imagen {
                prompt,
                formato,
                semilla: None,
                flujo: None,
            }
        })
    }

    fn begin(&mut self, studio: &mut Studio) {
        if self.en_marcha().is_some() {
            return;
        }
        let Some(pedido) = self.pedido() else {
            return;
        };
        let Some(destino) = studio
            .session
            .as_ref()
            .map(|session| Path::new(session.path()).join("generado"))
        else {
            return;
        };
        let motor = if self.google { Motor::Google } else { Motor::Local };
        let clave = asistente_ia::clave_google(studio);
        let parada = Arc::new(AtomicBool::new(false));
        let epoch = project_epoch();
        self.nota.clear();
        self.error = false;
        self.trabajo = Some(Trabajo {
            parada: Arc::clone(&parada),
            inicio: Instant::now(),
            fase: Fase::Generando,
            epoch,
        });
        let acabado = Arc::new(AtomicBool::new(false));
        latir(epoch, Arc::clone(&parada), Arc::clone(&acabado));
        spawn_in_project(
            move || {
                let resultado = generar(clave, &pedido, motor, &destino, &parada, epoch);
                acabado.store(true, Ordering::Relaxed);
                resultado
            },
            |studio, _, _, resultado| {
                studio.handle(Msg::Generar(GenerarMsg::Finished(resultado)));
            },
        );
    }

    fn finished(&mut self, resultado: Result<Vec<MediaSummary>, String>, studio: &mut Studio) {
        let parado = self
            .trabajo
            .take()
            .is_some_and(|trabajo| trabajo.parada.load(Ordering::Relaxed));
        match resultado {
            Ok(medios) => {
                let nombres: Vec<String> = medios
                    .iter()
                    .filter_map(|medio| Path::new(&medio.path).file_name())
                    .map(|nombre| nombre.to_string_lossy().into_owned())
                    .collect();
                studio.handle(Msg::Media(MediaMsg::Imported(
                    medios.into_iter().map(Ok).collect(),
                )));
                self.nota = tf("generar.done", &[&nombres.join(", ")]);
                self.error = false;
            }
            Err(_) if parado => {
                self.nota = t("generar.stopped");
                self.error = false;
            }
            Err(error) => {
                self.nota = error;
                self.error = true;
            }
        }
        // Put away while it worked: say it where it is seen.
        if !self.open {
            studio.notify(&self.nota, self.error);
        }
    }

    /// The sheet as Slint shows it.
    pub fn data(&self) -> GenerarData {
        let trabajo = self.en_marcha();
        let nota = match trabajo {
            Some(trabajo) => {
                let van = reloj(trabajo.inicio.elapsed());
                match trabajo.fase {
                    Fase::Arrancando => tf("generar.starting", &[&van]),
                    Fase::Generando | Fase::Trayendo => tf("generar.working", &[&van]),
                }
            }
            None => self.nota.clone(),
        };
        GenerarData {
            open: self.open,
            prompt: self.prompt.as_str().into(),
            video: self.video,
            format: self.formato,
            seconds: (self.segundos - 1).max(0),
            engine: i32::from(self.google),
            running: trabajo.is_some(),
            note: nota.as_str().into(),
            error: trabajo.is_none() && self.error,
        }
    }
}

/// Publishes once a second while the job runs, so its clock moves, and
/// stops the job once its project has closed.
fn latir(epoch: u64, parada: Arc<AtomicBool>, acabado: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        while !acabado.load(Ordering::Relaxed) {
            if project_epoch() != epoch {
                parada.store(true, Ordering::Relaxed);
                return;
            }
            on_ui_in_project(epoch, |_, _, _| {});
            std::thread::sleep(Duration::from_secs(1));
        }
    });
}

fn generar(
    clave: Option<String>,
    pedido: &Pedido,
    motor: Motor,
    destino: &Path,
    parada: &AtomicBool,
    epoch: u64,
) -> Result<Vec<MediaSummary>, String> {
    let avisar = |fase| {
        on_ui_in_project(epoch, move |studio, _, _| {
            studio.handle(Msg::Generar(GenerarMsg::Phase(fase)));
        });
    };
    let hecho =
        asistente_generativo::generador(clave)?.generar(pedido, motor, destino, parada, &avisar)?;
    hecho.archivos.iter().map(resumen).collect()
}

fn resumen(archivo: &PathBuf) -> Result<MediaSummary, String> {
    media::probe(&archivo.to_string_lossy())
}

/// `1:05`.
fn reloj(tiempo: Duration) -> String {
    let segundos = tiempo.as_secs();
    format!("{}:{:02}", segundos / 60, segundos % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_typed_is_what_is_asked_for() {
        let mut hoja = GenerarPane {
            prompt: "   ".into(),
            segundos: 4,
            ..GenerarPane::default()
        };
        assert!(hoja.pedido().is_none(), "no words, nothing to make");
        hoja.prompt = " a lighthouse ".into();
        assert!(matches!(
            hoja.pedido(),
            Some(Pedido::Imagen { prompt, formato: Formato::Horizontal, .. }) if prompt == "a lighthouse"
        ));
        hoja.video = true;
        hoja.formato = 1;
        assert!(matches!(
            hoja.pedido(),
            Some(Pedido::Video { formato: Formato::Vertical, segundos, .. }) if segundos == 4.0
        ));
    }

    #[test]
    fn a_job_of_a_project_since_closed_is_not_shown_as_running() {
        let mut hoja = GenerarPane {
            trabajo: Some(Trabajo {
                parada: Arc::default(),
                inicio: Instant::now(),
                fase: Fase::Arrancando,
                epoch: project_epoch().wrapping_sub(1),
            }),
            ..GenerarPane::default()
        };
        assert!(!hoja.data().running);
        hoja.trabajo.as_mut().unwrap().epoch = project_epoch();
        assert!(hoja.data().running);
        assert_eq!(reloj(Duration::from_secs(125)), "2:05");
    }
}
