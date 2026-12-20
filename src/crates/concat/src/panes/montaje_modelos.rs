// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! Installing the whisper models a montage lacks, from the wizard that
//! needs them: what is missing and what it weighs, the one worker that
//! fetches the models one after the other, and the progress the wizard
//! draws while it does.
//!
//! The download itself is the transcriber's - the same mirror, the same
//! digest check, the same `.part` file as Settings - so a download begun
//! here is taken up from there, and the other way round.

use std::sync::Arc;

use concat_host::AppDirs;
use concat_speech::{DownloadProgress, Transcriber};
use montaje::ia::Ia;

use crate::i18n::{t, tf};
use crate::panes::Msg;
use crate::panes::montaje::MontajeMsg;
use crate::panes::montaje_analisis::faltan;
use crate::studio::Studio;

/// A model to fetch: which, and what it weighs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pendiente {
    pub id: String,
    pub bytes: u64,
}

/// The models a montage in `idioma` lacks, with their size. Empty when
/// nothing is missing.
pub(crate) fn pendientes(dirs: &AppDirs, ia: &Ia, idioma: Option<&str>) -> Vec<Pendiente> {
    let ids = faltan(dirs, ia, idioma);
    if ids.is_empty() {
        return Vec::new();
    }
    let conocidos = Transcriber::status(dirs)
        .map(|estado| estado.models)
        .unwrap_or_default();
    ids.into_iter()
        .map(|id| {
            let bytes = conocidos
                .iter()
                .find(|modelo| modelo.id == id)
                .map_or(0, |modelo| modelo.size_bytes);
            Pendiente { id, bytes }
        })
        .collect()
}

/// What the install button says: the verb and what it will fetch.
pub(crate) fn etiqueta(pendientes: &[Pendiente]) -> String {
    let bytes = pendientes.iter().map(|p| p.bytes).sum();
    format!("{} · {}", t("settings.install"), peso(bytes))
}

/// A size as a person reads it: megabytes up to a gigabyte, then
/// gigabytes.
fn peso(bytes: u64) -> String {
    let megas = bytes as f64 / 1_000_000.0;
    if megas >= 1000.0 {
        format!("{:.1} GB", megas / 1000.0)
    } else {
        format!("{megas:.0} MB")
    }
}

/// Fetches `ids` one after the other, on a worker. Its reports come back
/// as [`MontajeMsg::ModelsProgress`] and its end as
/// [`MontajeMsg::ModelsDone`]: the first model that fails stops the rest.
pub(crate) fn instalar(studio: &Studio, ids: Vec<String>) {
    let dirs = studio.host.dirs.clone();
    let transcriber = Arc::clone(&studio.host.transcriber);
    crate::host::spawn(
        move || {
            for id in &ids {
                transcriber.download_model(&dirs, id, |avance: DownloadProgress| {
                    crate::host::on_ui(move |studio, _, _| {
                        studio.handle(Msg::Montaje(MontajeMsg::ModelsProgress {
                            id: avance.id,
                            recibido: avance.received,
                            total: avance.total,
                        }));
                    });
                })?;
            }
            Ok(())
        },
        |studio, _, _, resultado| studio.handle(Msg::Montaje(MontajeMsg::ModelsDone(resultado))),
    );
}

/// How far one model of the install has come.
#[derive(Debug)]
struct Parcial {
    id: String,
    recibido: u64,
    total: u64,
}

/// The install under way: every model it fetches and how far each is.
#[derive(Debug)]
pub(crate) struct Instalacion {
    modelos: Vec<Parcial>,
    cancelada: bool,
}

impl Instalacion {
    pub fn nueva(pendientes: &[Pendiente]) -> Self {
        Self {
            modelos: pendientes
                .iter()
                .map(|p| Parcial {
                    id: p.id.clone(),
                    recibido: 0,
                    total: p.bytes,
                })
                .collect(),
            cancelada: false,
        }
    }

    /// A model reported its bytes so far; `total` is 0 when the server
    /// did not say, and the table's estimate stands.
    pub fn avance(&mut self, id: &str, recibido: u64, total: u64) {
        if let Some(modelo) = self.modelos.iter_mut().find(|m| m.id == id) {
            modelo.recibido = recibido;
            if total > 0 {
                modelo.total = total;
            }
        }
    }

    /// How far the whole install is, 0 to 1.
    pub fn fraccion(&self) -> f32 {
        let (recibido, total) = self.bytes();
        if total == 0 {
            0.0
        } else {
            (recibido as f64 / total as f64).min(1.0) as f32
        }
    }

    /// "1250 MB of 4176 MB".
    pub fn texto(&self) -> String {
        let (recibido, total) = self.bytes();
        let megas = |bytes: u64| format!("{:.0}", bytes as f64 / 1_000_000.0);
        tf("settings.mbOfMb", &[&megas(recibido), &megas(total)])
    }

    fn bytes(&self) -> (u64, u64) {
        self.modelos
            .iter()
            .fold((0, 0), |(recibido, total), m| {
                (recibido + m.recibido.min(m.total), total + m.total)
            })
    }

    /// The person stopped it: the download's own "cancelled" is not an
    /// error to show.
    pub fn cancelar(&mut self) {
        self.cancelada = true;
    }

    pub fn cancelada(&self) -> bool {
        self.cancelada
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dos() -> Instalacion {
        Instalacion::nueva(&[
            Pendiente { id: "a".into(), bytes: 1_000_000_000 },
            Pendiente { id: "b".into(), bytes: 3_000_000_000 },
        ])
    }

    #[test]
    fn the_whole_install_is_the_sum_of_its_models() {
        let mut instalacion = dos();
        assert_eq!(instalacion.fraccion(), 0.0);
        instalacion.avance("a", 1_000_000_000, 1_000_000_000);
        assert!((instalacion.fraccion() - 0.25).abs() < 1e-6);
        instalacion.avance("b", 1_500_000_000, 3_000_000_000);
        assert!((instalacion.fraccion() - 0.625).abs() < 1e-6);
    }

    #[test]
    fn a_report_for_a_model_not_in_the_install_changes_nothing() {
        let mut instalacion = dos();
        instalacion.avance("c", 5, 5);
        assert_eq!(instalacion.fraccion(), 0.0);
    }

    #[test]
    fn a_server_that_gives_no_length_leaves_the_estimate() {
        let mut instalacion = dos();
        instalacion.avance("a", 500_000_000, 0);
        assert!((instalacion.fraccion() - 0.125).abs() < 1e-6);
    }

    #[test]
    fn sizes_read_in_megabytes_then_gigabytes() {
        assert_eq!(peso(885_098), "1 MB");
        assert_eq!(peso(574_041_195), "574 MB");
        assert_eq!(peso(4_176_173_686), "4.2 GB");
    }

    #[test]
    fn cancelling_is_remembered() {
        let mut instalacion = dos();
        assert!(!instalacion.cancelada());
        instalacion.cancelar();
        assert!(instalacion.cancelada());
    }
}
