// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! The assistant's golden tasks: `concat --doradas <carpeta>` runs each
//! task of the folder ([`tarea`]) through the assistant as the window
//! would - the same AI, the same standing instruction, the same tools -
//! on a copy of its project, with no window and every approval given, and
//! says which checks failed. A run asks the AI for real, so it spends:
//! it is for before a release or after a change to the prompt or the
//! tools, not for every build. The report is written beside the tasks as
//! `doradas-informe.md`.
//!
//! `concat --doradas-desde-traza <trazas.jsonl> <carpeta>` starts tasks
//! from the trace of real turns, one file each, for the team to finish.

pub mod banco;
pub mod tarea;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use asistente::{Aprobacion, Conversacion, Evento, Limites, Persona, Proveedor};
use concat_api::Api;
use concat_host::AppDirs;
use concat_project::model::VideoSettings;

use crate::doradas::banco::{Banco, Mesa};
use crate::doradas::tarea::Tarea;
use crate::i18n;
use crate::panes::asistente::sistema;
use crate::panes::asistente_ia::proveedor_de;
use crate::prefs::Preferences;

/// The report's file, beside the tasks.
const INFORME: &str = "doradas-informe.md";

/// The turns of the run, one trace line each, beside the report: what the
/// AI did, to read when a task fails.
const TRAZAS: &str = "doradas-trazas.jsonl";

/// How one task went.
#[derive(Debug)]
pub struct Resultado {
    /// The task's name.
    pub nombre: String,
    /// The checks that failed, or why the task did not run.
    pub fallos: Vec<String>,
    /// How long it took.
    pub segundos: f64,
}

/// Runs every task in `carpeta` with the AI the window's assistant talks
/// to, and writes the report. Fails only when nothing could be run.
pub fn run(carpeta: PathBuf) -> Result<(), String> {
    let dirs = AppDirs::locate().map_err(|error| error.to_string())?;
    let prefs = Preferences::load(&dirs);
    i18n::select(prefs.locale.as_deref().unwrap_or(i18n::DEFAULT), &dirs);
    let tareas = Tarea::todas(&carpeta)?;
    if tareas.is_empty() {
        return Err(format!("no hay tareas (*.json) en {}", carpeta.display()));
    }
    let sitio = std::env::temp_dir().join(format!("komunta-doradas-{}", std::process::id()));
    let trazas = carpeta.join(TRAZAS);
    let _ = std::fs::remove_file(&trazas);
    let mut resultados = Vec::new();
    for tarea in &tareas {
        eprintln!("doradas: {}…", tarea.nombre);
        let inicio = Instant::now();
        let fallos = proveedor_de(&dirs, &prefs)
            .and_then(|mut ia| correr(tarea, ia.as_mut(), &sitio.join(&tarea.nombre), &dirs.data))
            .map(|corrida| {
                if let Err(error) = asistente::traza::anotar(&trazas, &corrida.traza) {
                    log::warn!("doradas: the trace was not written: {error}");
                }
                corrida.fallos
            })
            .unwrap_or_else(|error| vec![format!("no se pudo correr: {error}")]);
        let resultado = Resultado {
            nombre: tarea.nombre.clone(),
            fallos,
            segundos: inicio.elapsed().as_secs_f64(),
        };
        eprintln!("doradas: {} {}", resultado.nombre, if resultado.fallos.is_empty() { "bien" } else { "MAL" });
        resultados.push(resultado);
    }
    let _ = std::fs::remove_dir_all(&sitio);
    let informe = informe(&resultados);
    print!("{informe}");
    std::fs::write(carpeta.join(INFORME), &informe).map_err(|error| format!("{INFORME}: {error}"))
}

/// Writes a task for each turn of the trace at `trazas` into `carpeta`,
/// skipping those that failed: the person's words and the tools that
/// worked, the timeline's checks left to the team.
pub fn desde_traza(trazas: &Path, carpeta: &Path) -> Result<(), String> {
    let texto = std::fs::read_to_string(trazas).map_err(|error| format!("{}: {error}", trazas.display()))?;
    std::fs::create_dir_all(carpeta).map_err(|error| format!("{}: {error}", carpeta.display()))?;
    let mut escritas = 0;
    for (n, linea) in texto.lines().enumerate() {
        let Ok(linea) = serde_json::from_str::<serde_json::Value>(linea) else {
            continue;
        };
        if linea["fin"] != "respuesta" {
            continue;
        }
        let Some(tarea) = Tarea::desde_traza(&linea) else {
            continue;
        };
        let archivo = carpeta.join(format!("traza-{:04}.json", n + 1));
        let json = serde_json::to_string_pretty(&tarea).map_err(|error| error.to_string())?;
        std::fs::write(&archivo, json).map_err(|error| format!("{}: {error}", archivo.display()))?;
        escritas += 1;
    }
    eprintln!("doradas: {escritas} tareas en {}", carpeta.display());
    Ok(())
}

/// What a task's run left.
pub struct Corrida {
    /// The checks that failed.
    pub fallos: Vec<String>,
    /// The turn, as a trace line.
    pub traza: serde_json::Value,
}

/// Runs `tarea` with `ia` on a copy of its project made under `sitio`: the
/// checks that failed and the turn's trace. `datos` is where the models are.
pub fn correr(tarea: &Tarea, ia: &mut dyn Proveedor, sitio: &Path, datos: &Path) -> Result<Corrida, String> {
    let _ = std::fs::remove_dir_all(sitio);
    std::fs::create_dir_all(sitio).map_err(|error| format!("{}: {error}", sitio.display()))?;
    // An API of its own, its recents and settings in the scratch folder,
    // so the person's list of projects never sees these.
    let mut api = Api::with_dirs(AppDirs::under(&sitio.join("app")), Arc::new(|_| {}));
    let proyecto = sitio.join("proyecto");
    match &tarea.proyecto {
        Some(origen) => copiar(origen, &proyecto)?,
        None => {
            api.create(&sitio.to_string_lossy(), "proyecto", VideoSettings::default())
                .map_err(|error| error.message)?;
        }
    }
    let mut banco = Banco::new(Mesa::abrir(api, &proyecto, datos.to_path_buf())?);
    let sistema = sistema(banco.linea_de_tiempo());
    let mut conversacion = Conversacion::default();
    let inicio = Instant::now();
    let nombre = ia.nombre();
    let fin = asistente::turno(
        ia,
        &mut banco,
        &mut Automatica,
        &mut conversacion,
        &sistema,
        &tarea.pedido,
        Limites::default(),
    );
    let mut traza = asistente::traza::linea(&tarea.pedido, &conversacion.mensajes, &fin, inicio.elapsed(), &nombre);
    traza["tarea"] = serde_json::json!(tarea.nombre);
    banco.uso.fin = Some(fin);
    let fallos = tarea.fallos(&banco.proyecto()?, &banco.uso);
    banco.cerrar();
    Ok(Corrida { fallos, traza })
}

/// The person in a golden task: says yes to everything - the project is a
/// copy - and never presses Stop.
struct Automatica;

impl Persona for Automatica {
    fn avisar(&mut self, _evento: Evento) {}

    fn aprobar(&mut self, _aprobacion: &Aprobacion) -> bool {
        true
    }

    fn parar(&self) -> bool {
        false
    }
}

/// `origen`, a project folder, copied whole to `destino`.
fn copiar(origen: &Path, destino: &Path) -> Result<(), String> {
    std::fs::create_dir_all(destino).map_err(|error| format!("{}: {error}", destino.display()))?;
    let entradas = std::fs::read_dir(origen).map_err(|error| format!("{}: {error}", origen.display()))?;
    for entrada in entradas {
        let entrada = entrada.map_err(|error| error.to_string())?;
        let destino = destino.join(entrada.file_name());
        if entrada.file_type().is_ok_and(|tipo| tipo.is_dir()) {
            copiar(&entrada.path(), &destino)?;
        } else {
            std::fs::copy(entrada.path(), &destino).map_err(|error| format!("{}: {error}", destino.display()))?;
        }
    }
    Ok(())
}

/// The report, as Markdown: a line per task, and what failed under it.
fn informe(resultados: &[Resultado]) -> String {
    let bien = resultados.iter().filter(|r| r.fallos.is_empty()).count();
    let mut texto = format!("# Tareas doradas\n\n{bien} de {} bien.\n\n", resultados.len());
    for resultado in resultados {
        let marca = if resultado.fallos.is_empty() { "bien" } else { "MAL" };
        texto.push_str(&format!("- **{}**: {marca} ({:.0} s)\n", resultado.nombre, resultado.segundos));
        for fallo in &resultado.fallos {
            texto.push_str(&format!("  - {fallo}\n"));
        }
    }
    texto
}

#[cfg(test)]
mod tests {
    use asistente::{Mensaje, Parte, Pedido, Rol};
    use serde_json::json;

    use super::*;

    /// An AI that puts a title, then says it is done: the whole chain with
    /// nothing asked of a real one.
    struct Guion(usize);

    impl Proveedor for Guion {
        fn nombre(&self) -> String {
            "guion".into()
        }

        fn responder(&mut self, pedido: &Pedido<'_>) -> Result<Mensaje, String> {
            self.0 += 1;
            assert!(pedido.sistema.contains("La línea de tiempo ahora"), "the timeline goes with the words");
            let parte = if self.0 == 1 {
                Parte::Llamada {
                    id: "1".into(),
                    nombre: "titulo_animado".into(),
                    argumentos: json!({"texto": "Hola, Bilbao", "desde": 0, "hasta": 2, "entrada": "subir"}),
                }
            } else {
                Parte::Texto("Hecho.".into())
            };
            Ok(Mensaje {
                rol: Rol::Modelo,
                partes: vec![parte],
                crudo: None,
            })
        }
    }

    fn tarea() -> Tarea {
        serde_json::from_value(json!({
            "nombre": "titulo",
            "pedido": "Pon un título que diga Hola, Bilbao",
            "comprobaciones": [
                {"tipo": "clips", "clase": "text", "minimo": 1, "maximo": 1},
                {"tipo": "titulo", "contiene": "bilbao"},
                {"tipo": "llaves", "propiedad": "offsetY"},
                {"tipo": "herramienta", "nombre": "titulo_animado"},
                {"tipo": "acabaBien"}
            ]
        }))
        .unwrap()
    }

    #[test]
    fn a_task_runs_on_a_project_of_its_own_and_its_checks_read_what_the_turn_left() {
        let sitio = std::env::temp_dir().join(format!("komunta-dorada-{}", std::process::id()));
        let corrida = correr(&tarea(), &mut Guion(0), &sitio, &sitio.join("datos")).unwrap();
        assert_eq!(corrida.fallos, Vec::<String>::new());
        assert_eq!(corrida.traza["tarea"], "titulo");
        assert!(corrida.traza.to_string().contains("titulo_animado"), "the trace holds the call");

        // The same task, asked for something the turn did not do, fails.
        let mut otra = tarea();
        otra.comprobaciones.push(serde_json::from_value(json!({"tipo": "titulo", "contiene": "adiós"})).unwrap());
        let fallos = correr(&otra, &mut Guion(0), &sitio, &sitio.join("datos")).unwrap().fallos;
        assert_eq!(fallos.len(), 1, "{fallos:?}");
        let _ = std::fs::remove_dir_all(&sitio);
    }

    #[test]
    fn the_report_counts_and_lists_what_failed() {
        let informe = informe(&[
            Resultado {
                nombre: "uno".into(),
                fallos: Vec::new(),
                segundos: 3.0,
            },
            Resultado {
                nombre: "dos".into(),
                fallos: vec!["no se usó zoom_en".into()],
                segundos: 5.0,
            },
        ]);
        assert!(informe.contains("1 de 2 bien"));
        assert!(informe.contains("- **dos**: MAL (5 s)\n  - no se usó zoom_en"));
    }
}
