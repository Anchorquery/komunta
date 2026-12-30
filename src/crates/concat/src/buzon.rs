// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! The drop box with no window: `concat --buzon <carpeta>`.
//!
//! Every folder the team leaves in `ENTRADA` with a `pedido.txt` (see
//! [`montaje::buzon`]) is montaged the way the window's Montaje does it
//! ([`Corrida`]), laid out as a project in `REVISAR` that can be opened and
//! retouched, and each of its frames written there as an MP4 with its
//! captions beside it, with a short report. One folder at a time, in name
//! order; the folder's `estado.json` says how it goes. One whose plan ran
//! into Gemini's daily quota waits there and is tried again once it renews
//! ([`montaje::buzon::esperar_cuota`]); any other failure is final until
//! its `pedido.txt` is saved again.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use concat_api::{Api, Event, ExportSpec};
use concat_host::AppDirs;
use concat_project::{Command, srt};
use montaje::avance::{Avance, Parada};
use montaje::buzon::{self, Buzon, PedidoBuzon};
use montaje::estado::Renovacion;
use montaje::receta::{self, Receta};
use montaje::revision::{self, Aviso};
use montaje::{Encargo, Pedido, estado, pedido};
use serde_json::{Map, Value, json};

use crate::i18n;
use crate::panes::export::{file_name, timeline_label, unique_path};
use crate::panes::montaje::{datos_de, env_viejo_de, recipes_folder_de, with_automatic};
use crate::panes::montaje_analisis;
use crate::panes::montaje_corrida::Corrida;
use crate::panes::montaje_textos;
use crate::prefs::Preferences;

/// How long the drop box waits between looks.
const INTERVALO: Duration = Duration::from_secs(60);

/// Watches the drop box at `raiz`, montaging each folder as it is ready;
/// with `una_vez`, one look and out.
pub fn run(raiz: PathBuf, una_vez: bool) -> Result<(), String> {
    let dirs = AppDirs::locate().map_err(|error| error.to_string())?;
    let prefs = Preferences::load(&dirs);
    i18n::select(prefs.locale.as_deref().unwrap_or(i18n::DEFAULT), &dirs);
    let vigilante = Vigilante {
        buzon: Buzon::en(raiz),
        dirs,
        prefs,
    };
    vigilante.buzon.preparar().map_err(|error| {
        format!("no se pudo preparar el buzón {}: {error}", vigilante.buzon.raiz.display())
    })?;
    match vigilante.buzon.reanudar_interrumpidos() {
        Ok(0) => {}
        Ok(n) => log::info!("buzon: {n} interrupted folder(s) taken up again"),
        Err(error) => log::warn!("buzon: could not take interrupted folders up: {error}"),
    }
    log::info!("buzon: watching {}", vigilante.buzon.entrada().display());
    loop {
        vigilante.vuelta();
        if una_vez {
            return Ok(());
        }
        std::thread::sleep(INTERVALO);
    }
}

/// The drop box and what a montage needs from the app.
struct Vigilante {
    buzon: Buzon,
    dirs: AppDirs,
    prefs: Preferences,
}

/// What a montaged folder left in `REVISAR`.
struct Salida {
    proyecto: PathBuf,
    videos: Vec<PathBuf>,
    informe: PathBuf,
}

/// Why a folder gave no video.
#[derive(Debug, PartialEq)]
enum Fallo {
    /// Gemini's quota is spent; it renews then.
    Cuota(Renovacion),
    /// Anything else, in a sentence.
    Otro(String),
}

impl From<String> for Fallo {
    fn from(texto: String) -> Self {
        Fallo::Otro(texto)
    }
}

impl Fallo {
    /// Why the job in `trabajo` got no plan: the quota when its state says
    /// so, `error` otherwise.
    fn del_plan(trabajo: &Path, error: String) -> Self {
        estado::cuota_hasta(trabajo).map_or(Fallo::Otro(error), Fallo::Cuota)
    }

    /// Writes it as the state of `carpeta`: waiting for the quota, or done
    /// with.
    fn anotar(self, carpeta: &Path, nombre: &str) -> std::io::Result<()> {
        match self {
            Fallo::Cuota(renovacion) => {
                let reanudar = buzon::esperar_cuota(carpeta, renovacion, SystemTime::now())?;
                log::warn!("buzon: {nombre}: out of Gemini's quota, waiting until {reanudar}");
                Ok(())
            }
            Fallo::Otro(error) => {
                log::error!("buzon: {nombre}: {error}");
                let mut extra = buzon::sin_espera();
                extra.insert("error".into(), json!(error));
                estado::guardar(carpeta, "error", extra)
            }
        }
    }
}

impl Vigilante {
    /// One look: every folder ready, one after another.
    fn vuelta(&self) {
        for carpeta in self.buzon.pendientes(SystemTime::now()) {
            self.procesar(&carpeta);
        }
    }

    /// One folder, its state kept in its `estado.json` as it goes.
    fn procesar(&self, carpeta: &Path) {
        let nombre = nombre_de(carpeta);
        log::info!("buzon: {nombre}");
        let resultado = self.montar(carpeta, &nombre);
        let escrito = match resultado {
            Ok(salida) => {
                log::info!("buzon: {nombre} listo");
                let mut extra = campos([
                    ("proyecto", json!(salida.proyecto)),
                    ("videos", json!(salida.videos)),
                    ("informe", json!(salida.informe)),
                    ("error", Value::Null),
                ]);
                extra.extend(buzon::sin_espera());
                estado::guardar(carpeta, "listo", extra)
            }
            Err(fallo) => fallo.anotar(carpeta, &nombre),
        };
        if let Err(error) = escrito {
            log::warn!("buzon: {nombre}: the state was not written: {error}");
        }
    }

    /// The montage of `carpeta`, from its request to the videos.
    fn montar(&self, carpeta: &Path, nombre: &str) -> Result<Salida, Fallo> {
        let pedido_buzon = PedidoBuzon::de_carpeta(carpeta)
            .map_err(|error| format!("no se pudo leer {}: {error}", buzon::PEDIDO))?;
        let pedido = self.pedido(carpeta, nombre, &pedido_buzon)?;
        let faltan = montaje_analisis::faltan(&self.dirs, &self.prefs.montaje.ia, pedido.idioma.as_deref());
        if !faltan.is_empty() {
            return Err(format!(
                "faltan modelos de transcripción ({}): descárgalos en Ajustes › Transcriptor",
                faltan.join(", ")
            )
            .into());
        }
        // The count of tries stays: it is the quota's until there is a plan.
        self.fase(
            carpeta,
            "analizando",
            campos([
                ("trabajo", json!(pedido.id)),
                ("motivo", Value::Null),
                ("reanudar", Value::Null),
            ]),
        );
        let proyecto = carpeta_libre(&self.buzon.revisar(), nombre);
        let corrida = Corrida {
            datos: datos_de(&self.dirs, &self.prefs.montaje),
            env_viejo: env_viejo_de(&self.prefs.montaje),
            dirs: self.dirs.clone(),
            ia: self.prefs.montaje.ia.clone(),
            parada: Parada::default(),
            proyecto: proyecto.clone(),
            version: 0,
            formatos: pedido_buzon.formatos.clone(),
        };
        let mut encargo = corrida
            .planificar(&pedido, avisar)
            .map_err(|error| Fallo::del_plan(&corrida.datos.trabajos().join(&pedido.id), error))?;
        if encargo.receta.formato != pedido_buzon.formatos[0] {
            log::warn!("buzon: {nombre}: the recipe's frame is not the one asked for");
        }
        self.fase(carpeta, "montando", Map::new());
        let (encargo_trabajo, integro) = (encargo.trabajo.clone(), encargo.receta.integro);
        encargo
            .crear(&proyecto, nombre, |nuevo| {
                if !integro {
                    montaje_textos::acomodar(&self.dirs, &encargo_trabajo, nuevo, &corrida.parada);
                }
            })
            .map_err(|error| error.to_string())?;
        self.fase(carpeta, "exportando", campos([("proyecto", json!(proyecto))]));
        let videos = exportar(&self.dirs, &proyecto, &self.buzon.revisar(), nombre)?;
        let informe = self
            .buzon
            .revisar()
            .join(format!("{nombre}_informe.md"));
        let texto = informe_de(nombre, carpeta, &encargo, &proyecto, &videos);
        std::fs::write(&informe, texto)
            .map_err(|error| format!("no se pudo escribir {}: {error}", informe.display()))?;
        Ok(Salida {
            proyecto,
            videos,
            informe,
        })
    }

    /// The request as the window's Montaje would make it.
    fn pedido(&self, carpeta: &Path, nombre: &str, pedido: &PedidoBuzon) -> Result<Pedido, String> {
        let recetas = with_automatic(receta::cargar(&recipes_folder_de(&self.dirs)));
        let ajustar = |mut receta: Receta| {
            receta.formato = pedido.formatos[0].clone();
            receta.formatos_extra = pedido.formatos[1..].to_vec();
            receta
        };
        let receta = match &pedido.plantilla {
            None => receta::automatica(),
            Some(id) => recetas.iter().find(|r| &r.id == id).cloned().ok_or_else(|| {
                let ids: Vec<&str> = recetas.iter().map(|r| r.id.as_str()).collect();
                format!("no hay ninguna plantilla «{id}»; las que hay: {}", ids.join(", "))
            })?,
        };
        let receta = ajustar(receta);
        let candidatas = if receta.es_automatica() {
            recetas
                .into_iter()
                .filter(|r| !r.es_automatica())
                .map(ajustar)
                .collect()
        } else {
            Vec::new()
        };
        Ok(Pedido {
            material: carpeta.to_path_buf(),
            id: pedido::id_trabajo(nombre, &pedido::ahora()),
            receta,
            peticion: pedido.peticion.clone(),
            guion: None,
            idioma: pedido.idioma.clone(),
            marca: pedido.marca.clone(),
            cerebro: self.prefs.montaje.ia.cerebro.clone(),
            candidatas,
        })
    }

    /// The folder's state set to `fase`; a failure to write it is only
    /// logged, the montage goes on.
    fn fase(&self, carpeta: &Path, fase: &str, extra: Map<String, Value>) {
        if let Err(error) = estado::guardar(carpeta, fase, extra) {
            log::warn!("buzon: the state of {} was not written: {error}", carpeta.display());
        }
    }
}

/// A montage's progress, to the log.
fn avisar(avance: Avance) {
    log::info!(
        "buzon: [{} {:.0}%] {}",
        avance.fase,
        avance.fraccion * 100.0,
        avance.mensaje
    );
}

/// Every timeline of the project at `proyecto` written to `destino` as
/// `<nombre> <formato>.mp4`, with its captions as a `.srt` of the same name
/// when it has any. The files written.
fn exportar(dirs: &AppDirs, proyecto: &Path, destino: &Path, nombre: &str) -> Result<Vec<PathBuf>, String> {
    let final_ = Arc::new(Mutex::new(None::<Result<String, String>>));
    let sink = {
        let final_ = Arc::clone(&final_);
        Arc::new(move |event: Event| match event {
            Event::ExportDone { output, .. } => *final_.lock().unwrap() = Some(Ok(output)),
            Event::ExportFailed { error, .. } => {
                *final_.lock().unwrap() = Some(Err(error.message.clone()));
            }
            Event::ExportProgress { frame, total, .. } if total > 0 && frame % 250 == 0 => {
                log::info!("buzon: export {frame}/{total}");
            }
            _ => {}
        })
    };
    let mut api = Api::with_dirs(dirs.clone(), sink);
    let ruta = proyecto.to_string_lossy().into_owned();
    let vista = api.open(&ruta).map_err(|error| error.message)?;
    let timelines: Vec<_> = vista
        .project
        .timelines
        .iter()
        .filter(|timeline| !timeline.clips.is_empty())
        .cloned()
        .collect();
    let base = file_name(nombre).unwrap_or_else(|| "video".to_owned());
    let mut videos = Vec::new();
    for timeline in &timelines {
        api.apply(
            &ruta,
            Command::SelectTimeline {
                timeline_id: timeline.id.clone(),
            },
        )
        .map_err(|error| error.message)?;
        let salida = unique_path(destino, &format!("{base} {}.mp4", timeline_label(&timeline.name)));
        let spec = ExportSpec {
            output: salida.to_string_lossy().into_owned(),
            ..ExportSpec::default()
        };
        *final_.lock().unwrap() = None;
        api.export(&ruta, &spec).map_err(|error| error.message)?;
        api.finish();
        match final_.lock().unwrap().take() {
            Some(Ok(_)) => {}
            Some(Err(error)) => return Err(format!("no se pudo exportar {}: {error}", salida.display())),
            None => return Err(format!("la exportación de {} no dijo cómo acabó", salida.display())),
        }
        let pistas = srt::title_cues(timeline, srt::busiest_title_lane(timeline).as_deref());
        if !pistas.is_empty() {
            let subtitulos = salida.with_extension("srt");
            if let Err(error) = std::fs::write(&subtitulos, srt::write(&pistas)) {
                log::warn!("buzon: {} not written: {error}", subtitulos.display());
            }
        }
        videos.push(salida);
    }
    let _ = api.close(&ruta, false);
    if videos.is_empty() {
        return Err("el montaje no dejó nada en la línea de tiempo".to_owned());
    }
    Ok(videos)
}

/// The report the team reads beside the videos: what was made, where the
/// project is, and what the review found.
fn informe_de(nombre: &str, carpeta: &Path, encargo: &Encargo, proyecto: &Path, videos: &[PathBuf]) -> String {
    let mut texto = format!("# {nombre}\n\n");
    texto.push_str(&format!("- Plantilla: {}\n", encargo.receta.nombre));
    texto.push_str(&format!("- Material: {}\n", carpeta.display()));
    texto.push_str(&format!(
        "- Proyecto para retocar en Komunta: {}\n",
        proyecto.display()
    ));
    texto.push_str("- Vídeos:\n");
    for video in videos {
        let nombre = video.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        texto.push_str(&format!("  - {nombre}\n"));
    }
    texto.push_str("\n## Revisión\n\n");
    let avisos = avisos_de(encargo);
    if avisos.is_empty() {
        texto.push_str("Sin avisos.\n");
    }
    for aviso in avisos {
        texto.push_str(&format!("- {}\n", aviso.texto));
    }
    texto
}

/// The review of the plan and the AI's own notes, as the Guion pane shows them.
fn avisos_de(encargo: &Encargo) -> Vec<Aviso> {
    let Ok(trabajo) = montaje::Trabajo::leer(&encargo.trabajo) else {
        return Vec::new();
    };
    let mut avisos = encargo.revisar(&trabajo).unwrap_or_default();
    avisos.extend(revision::notas(&trabajo.plan));
    avisos
}

/// The folder's name, as the videos and the project are named.
fn nombre_de(carpeta: &Path) -> String {
    carpeta
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "video".to_owned())
}

/// `<destino>/<nombre>`, or the first `<nombre> (2)`, `(3)`... not taken.
fn carpeta_libre(destino: &Path, nombre: &str) -> PathBuf {
    let nombre = file_name(nombre).unwrap_or_else(|| "video".to_owned());
    unique_path(destino, &nombre)
}

/// A state's extra fields.
fn campos<const N: usize>(pares: [(&str, Value); N]) -> Map<String, Value> {
    pares.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repeated_folder_gets_a_project_of_its_own() {
        let destino = std::env::temp_dir().join(format!("komunta-buzon-app-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&destino);
        std::fs::create_dir_all(destino.join("Andoain")).unwrap();
        assert_eq!(carpeta_libre(&destino, "Andoain"), destino.join("Andoain (2)"));
        assert_eq!(carpeta_libre(&destino, "Otro"), destino.join("Otro"));
        let _ = std::fs::remove_dir_all(&destino);
    }

    #[test]
    fn only_a_spent_quota_leaves_the_folder_waiting() {
        let raiz = std::env::temp_dir().join(format!("komunta-buzon-cuota-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&raiz);
        let (trabajo, carpeta) = (raiz.join("trabajo"), raiz.join("carpeta"));
        // Any other failure is final, and says what it was.
        estado::guardar(&trabajo, "planificando", Map::new()).unwrap();
        let fallo = Fallo::del_plan(&trabajo, "google: no hay clave de API".into());
        assert_eq!(fallo, Fallo::Otro("google: no hay clave de API".into()));
        fallo.anotar(&carpeta, "video").unwrap();
        let datos = estado::leer(&carpeta);
        assert_eq!((datos["estado"].as_str(), datos["error"].as_str()), (Some("error"), Some("google: no hay clave de API")));

        // What `montaje_plan` leaves in the job when the quota is spent.
        let mut espera = campos([("estado", json!(estado::ESPERANDO_CUOTA))]);
        espera.insert("reanudar".into(), json!("2099-01-02T09:05:00+01:00"));
        std::fs::write(trabajo.join("estado.json"), json!(espera).to_string()).unwrap();
        let fallo = Fallo::del_plan(&trabajo, "google: se acabó la cuota".into());
        assert!(matches!(fallo, Fallo::Cuota(_)));
        fallo.anotar(&carpeta, "video").unwrap();
        let datos = estado::leer(&carpeta);
        assert_eq!(datos["estado"], estado::ESPERANDO_CUOTA);
        assert_eq!(datos["reanudar"], "2099-01-02T09:05:00+01:00");
        assert!(datos["error"].is_null());
        assert!(datos["motivo"].as_str().unwrap().contains("02/01 a las 09:05"));
        let _ = std::fs::remove_dir_all(&raiz);
    }

    #[test]
    fn the_report_lists_the_videos_and_says_when_there_is_nothing_to_check() {
        let encargo = Encargo {
            receta: receta::de_serie().remove(0),
            trabajo: PathBuf::from("no-existe"),
            ..Encargo::default()
        };
        let texto = informe_de(
            "Andoain",
            Path::new("ENTRADA/Andoain"),
            &encargo,
            Path::new("REVISAR/Andoain"),
            &[PathBuf::from("REVISAR/Andoain Vertical.mp4")],
        );
        assert!(texto.starts_with("# Andoain\n"));
        assert!(texto.contains("  - Andoain Vertical.mp4\n"));
        assert!(texto.ends_with("Sin avisos.\n"));
    }
}
