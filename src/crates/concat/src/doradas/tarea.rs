// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! A golden task: what a person asks the assistant, on which project, and
//! what the timeline must look like after - not the words the AI said nor
//! the steps it took, which can differ and still be right. One JSON file
//! each:
//!
//! ```json
//! {
//!   "pedido": "Pon un título que diga Hola al principio",
//!   "proyecto": "proyectos/entrevista",
//!   "comprobaciones": [
//!     {"tipo": "clips", "clase": "text", "minimo": 1},
//!     {"tipo": "titulo", "contiene": "hola"},
//!     {"tipo": "acabaBien"}
//!   ]
//! }
//! ```
//!
//! A trace line ([`asistente::traza`]) gives the start of one: the
//! person's words and the tools that worked, for the team to finish by
//! saying what the timeline should hold.

use std::path::{Path, PathBuf};

use asistente::Fin;
use concat_project::model::{ClipKind, KeyProperty, Project};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// One golden task.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tarea {
    /// Its name: the file's, when read from one.
    #[serde(default)]
    pub nombre: String,
    /// What the person asks.
    pub pedido: String,
    /// The project folder it starts from, beside the task file; an empty
    /// project when there is none.
    #[serde(default)]
    pub proyecto: Option<PathBuf>,
    /// What must be true afterwards.
    pub comprobaciones: Vec<Comprobacion>,
}

/// One thing that must be true once the turn is over.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "tipo", rename_all = "camelCase")]
pub enum Comprobacion {
    /// Between `minimo` and `maximo` clips of `clase` - any, without one.
    Clips {
        /// `video`, `audio`, `image`, `text`, `layer`, `shape`...
        #[serde(default)]
        clase: Option<ClipKind>,
        #[serde(default)]
        minimo: Option<usize>,
        #[serde(default)]
        maximo: Option<usize>,
    },
    /// A title whose words hold `contiene`, case aside.
    Titulo {
        /// Words the title must hold.
        contiene: String,
    },
    /// A clip with keys on `propiedad`.
    Llaves {
        /// `scale`, `offsetX`, `opacity`...
        propiedad: KeyProperty,
    },
    /// The timeline between `minimo` and `maximo` seconds long.
    Duracion {
        #[serde(default)]
        minimo: Option<f64>,
        #[serde(default)]
        maximo: Option<f64>,
    },
    /// The turn ran the tool `nombre`, and it worked.
    Herramienta {
        /// The tool.
        nombre: String,
    },
    /// The turn never ran the tool `nombre`.
    SinHerramienta {
        /// The tool.
        nombre: String,
    },
    /// The turn ended with an answer, not an error nor a stop.
    AcabaBien,
}

/// What a turn did, beyond the project it left.
#[derive(Clone, Debug, Default)]
pub struct Uso {
    /// The tools it ran that worked, in order.
    pub bien: Vec<String>,
    /// The tools it ran that failed.
    pub mal: Vec<String>,
    /// How it ended: `None` while it has not.
    pub fin: Option<Result<Fin, String>>,
}

impl Tarea {
    /// The task in the file at `archivo`, named after it; its project's
    /// folder made whole against the file's own.
    pub fn leer(archivo: &Path) -> Result<Tarea, String> {
        let texto = std::fs::read_to_string(archivo).map_err(|error| format!("{}: {error}", archivo.display()))?;
        let mut tarea: Tarea =
            serde_json::from_str(&texto).map_err(|error| format!("{}: {error}", archivo.display()))?;
        if tarea.nombre.is_empty() {
            tarea.nombre = archivo
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default();
        }
        if let (Some(proyecto), Some(carpeta)) = (&tarea.proyecto, archivo.parent()) {
            tarea.proyecto = Some(carpeta.join(proyecto));
        }
        if tarea.comprobaciones.is_empty() {
            return Err(format!("{}: una tarea sin comprobaciones no prueba nada", archivo.display()));
        }
        Ok(tarea)
    }

    /// Every task in `carpeta`, by name; a file that does not read is an
    /// error, not skipped.
    pub fn todas(carpeta: &Path) -> Result<Vec<Tarea>, String> {
        let mut archivos: Vec<PathBuf> = std::fs::read_dir(carpeta)
            .map_err(|error| format!("{}: {error}", carpeta.display()))?
            .filter_map(|entrada| entrada.ok().map(|e| e.path()))
            .filter(|ruta| ruta.extension().is_some_and(|e| e == "json"))
            .collect();
        archivos.sort();
        archivos.iter().map(|archivo| Tarea::leer(archivo)).collect()
    }

    /// The start of a task from a trace line: the person's words, a check
    /// for each tool that worked, and that the turn ended well. The checks
    /// on the timeline are the team's to add.
    pub fn desde_traza(linea: &Value) -> Option<Tarea> {
        let pedido = linea["pedido"].as_str()?.to_owned();
        let mut usadas: Vec<String> = Vec::new();
        for paso in linea["pasos"].as_array().into_iter().flatten() {
            for parte in paso.as_array().into_iter().flatten() {
                if let (Some(nombre), Some(true)) = (parte["resultado"].as_str(), parte["ok"].as_bool())
                    && !usadas.iter().any(|u| u == nombre)
                {
                    usadas.push(nombre.to_owned());
                }
            }
        }
        let mut comprobaciones: Vec<Comprobacion> = usadas
            .into_iter()
            .filter(|nombre| nombre != "timeline_read" && nombre != "ver_fotograma")
            .map(|nombre| Comprobacion::Herramienta { nombre })
            .collect();
        comprobaciones.push(Comprobacion::AcabaBien);
        Some(Tarea {
            nombre: String::new(),
            pedido,
            proyecto: None,
            comprobaciones,
        })
    }

    /// Each check that fails on `proyecto` after a turn that did `uso`,
    /// with why; none when the task passed.
    pub fn fallos(&self, proyecto: &Project, uso: &Uso) -> Vec<String> {
        self.comprobaciones
            .iter()
            .filter_map(|comprobacion| comprobacion.evaluar(proyecto, uso).err())
            .collect()
    }
}

impl Comprobacion {
    /// Whether it holds; why not, when it does not.
    pub fn evaluar(&self, proyecto: &Project, uso: &Uso) -> Result<(), String> {
        let linea = proyecto.active();
        match self {
            Comprobacion::Clips { clase, minimo, maximo } => {
                let cuantos = linea
                    .clips
                    .iter()
                    .filter(|clip| clase.is_none_or(|clase| clip.kind == clase))
                    .count();
                let que = clase.map_or_else(|| "clips".to_owned(), |c| format!("clips {}", json!(c)));
                dentro(cuantos as f64, minimo.map(|m| m as f64), maximo.map(|m| m as f64))
                    .map_err(|rango| format!("{cuantos} {que}, se esperaban {rango}"))
            }
            Comprobacion::Titulo { contiene } => {
                let buscado = contiene.to_lowercase();
                let hay = linea
                    .clips
                    .iter()
                    .filter_map(|clip| clip.text.as_ref())
                    .any(|texto| texto.content.to_lowercase().contains(&buscado));
                hay.then_some(()).ok_or_else(|| format!("ningún título dice «{contiene}»"))
            }
            Comprobacion::Llaves { propiedad } => {
                let hay = linea
                    .clips
                    .iter()
                    .any(|clip| clip.keys.iter().any(|llave| llave.property == *propiedad));
                hay.then_some(())
                    .ok_or_else(|| format!("ningún clip tiene llaves de {}", json!(propiedad)))
            }
            Comprobacion::Duracion { minimo, maximo } => {
                let duracion = linea.duration();
                dentro(duracion, *minimo, *maximo)
                    .map_err(|rango| format!("la línea dura {duracion:.2} s, se esperaba {rango}"))
            }
            Comprobacion::Herramienta { nombre } => {
                if uso.bien.contains(nombre) {
                    Ok(())
                } else if uso.mal.contains(nombre) {
                    Err(format!("{nombre} se usó pero falló"))
                } else {
                    Err(format!("no se usó {nombre}"))
                }
            }
            Comprobacion::SinHerramienta { nombre } => {
                let usada = uso.bien.contains(nombre) || uso.mal.contains(nombre);
                (!usada).then_some(()).ok_or_else(|| format!("se usó {nombre}"))
            }
            Comprobacion::AcabaBien => match &uso.fin {
                Some(Ok(Fin::Respuesta)) => Ok(()),
                Some(Ok(Fin::Parada)) => Err("el turno se paró".to_owned()),
                Some(Err(error)) => Err(format!("el turno falló: {error}")),
                None => Err("el turno no acabó".to_owned()),
            },
        }
    }
}

/// Whether `valor` is within the bounds given; the range, in words, when not.
fn dentro(valor: f64, minimo: Option<f64>, maximo: Option<f64>) -> Result<(), String> {
    let bajo = minimo.is_some_and(|m| valor < m);
    let alto = maximo.is_some_and(|m| valor > m);
    if !(bajo || alto) {
        return Ok(());
    }
    Err(match (minimo, maximo) {
        (Some(min), Some(max)) => format!("entre {min} y {max}"),
        (Some(min), None) => format!("{min} como poco"),
        (None, Some(max)) => format!("{max} como mucho"),
        (None, None) => String::new(),
    })
}

#[cfg(test)]
mod tests {
    use concat_project::commands::NewMedia;
    use concat_project::model::{MediaKind, TextStyle};
    use concat_project::{Command, Editor};

    use super::*;

    /// A ten-second video and a title saying hello over it.
    fn proyecto() -> Project {
        let mut editor = Editor::new();
        let medio = editor
            .apply(Command::AddMedia {
                item: NewMedia {
                    path: "/toma.mp4".into(),
                    name: "toma.mp4".into(),
                    duration: Some(10.0),
                    kind: MediaKind::Video,
                    width: Some(1920),
                    height: Some(1080),
                    frame_rate: Some(30.0),
                    frame_rate_fraction: Some("30/1".into()),
                    video_codec: Some("h264".into()),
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
        editor
            .apply(Command::AddClip {
                media_id: medio,
                track_id: pista,
                start: 0.0,
                ripple: false,
            })
            .unwrap();
        editor
            .apply(Command::AddTextClip {
                track_id: None,
                above: true,
                start: 1.0,
                style: Some(TextStyle {
                    content: "¡Hola, Bilbao!".into(),
                    ..TextStyle::default()
                }),
                duration: Some(3.0),
                offset_y: None,
            })
            .unwrap();
        editor.project().clone()
    }

    fn tarea(json: &str) -> Tarea {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn the_checks_read_the_timeline_the_turn_left() {
        let tarea = tarea(
            r#"{"pedido": "pon un título", "comprobaciones": [
                {"tipo": "clips", "clase": "text", "minimo": 1, "maximo": 1},
                {"tipo": "titulo", "contiene": "hola"},
                {"tipo": "duracion", "minimo": 9.5, "maximo": 10.5},
                {"tipo": "herramienta", "nombre": "titulo_animado"},
                {"tipo": "sinHerramienta", "nombre": "clips_remove"},
                {"tipo": "acabaBien"}
            ]}"#,
        );
        let uso = Uso {
            bien: vec!["titulo_animado".into()],
            mal: Vec::new(),
            fin: Some(Ok(Fin::Respuesta)),
        };
        assert_eq!(tarea.fallos(&proyecto(), &uso), Vec::<String>::new());
    }

    #[test]
    fn a_failing_check_says_why() {
        let tarea = tarea(
            r#"{"pedido": "x", "comprobaciones": [
                {"tipo": "clips", "clase": "image", "minimo": 1},
                {"tipo": "titulo", "contiene": "adiós"},
                {"tipo": "llaves", "propiedad": "scale"},
                {"tipo": "herramienta", "nombre": "zoom_en"},
                {"tipo": "acabaBien"}
            ]}"#,
        );
        let uso = Uso {
            bien: Vec::new(),
            mal: vec!["zoom_en".into()],
            fin: Some(Err("503".into())),
        };
        let fallos = tarea.fallos(&proyecto(), &uso);
        assert_eq!(fallos.len(), 5, "{fallos:?}");
        assert!(fallos[0].contains("1 como poco"), "{}", fallos[0]);
        assert!(fallos[3].contains("falló"));
        assert!(fallos[4].contains("503"));
    }

    #[test]
    fn a_trace_line_starts_a_task() {
        let linea = json!({
            "pedido": "acerca la cámara cuando dice hola",
            "pasos": [
                [{"llama": "timeline_read", "con": {}}],
                [{"resultado": "timeline_read", "ok": true, "valor": {}}],
                [{"llama": "zoom_en", "con": {}}],
                [{"resultado": "zoom_en", "ok": true, "valor": {}}],
                [{"resultado": "clips_remove", "ok": false, "valor": "no"}]
            ],
            "fin": "respuesta"
        });
        let tarea = Tarea::desde_traza(&linea).unwrap();
        assert_eq!(tarea.pedido, "acerca la cámara cuando dice hola");
        assert_eq!(
            tarea.comprobaciones,
            [
                Comprobacion::Herramienta { nombre: "zoom_en".into() },
                Comprobacion::AcabaBien
            ]
        );
        assert!(Tarea::desde_traza(&json!({})).is_none());
    }

    #[test]
    fn the_tasks_that_ship_all_read() {
        let carpeta = Path::new(env!("CARGO_MANIFEST_DIR")).join("doradas");
        let tareas = Tarea::todas(&carpeta).unwrap();
        assert!(tareas.len() >= 4, "{}", tareas.len());
        assert!(tareas.iter().all(|t| !t.nombre.is_empty() && !t.pedido.is_empty()));
    }

    #[test]
    fn a_task_file_is_named_after_itself_and_finds_its_project_beside_it() {
        let carpeta = std::env::temp_dir().join(format!("komunta-doradas-{}", std::process::id()));
        std::fs::create_dir_all(&carpeta).unwrap();
        std::fs::write(
            carpeta.join("titulo.json"),
            r#"{"pedido": "x", "proyecto": "proyectos/uno", "comprobaciones": [{"tipo": "acabaBien"}]}"#,
        )
        .unwrap();
        std::fs::write(carpeta.join("vacia.json"), r#"{"pedido": "x", "comprobaciones": []}"#).unwrap();
        let tarea = Tarea::leer(&carpeta.join("titulo.json")).unwrap();
        assert_eq!(tarea.nombre, "titulo");
        assert_eq!(tarea.proyecto, Some(carpeta.join("proyectos/uno")));
        assert!(Tarea::leer(&carpeta.join("vacia.json")).unwrap_err().contains("sin comprobaciones"));
        assert!(Tarea::todas(&carpeta).is_err(), "one bad file fails the lot");
        let _ = std::fs::remove_dir_all(&carpeta);
    }
}
