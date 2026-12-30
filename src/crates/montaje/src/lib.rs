//! Komunta's montage: a job folder (the inventory, the analysis and the
//! AI's plan) turned into an editable project.
//!
//! [`linea`] works out the timeline in seconds, as the Python engine's
//! `construir_linea` did; [`proyecto`] lays it out as clips on lanes, one
//! timeline per frame. A [`receta`] says what kind of video it is and what
//! happens to captions; a [`kit`] brings the client's look. The result is
//! an ordinary project folder the editor opens, where every cut, caption
//! and piece of B-roll can still be changed.
//!
//! [`revision`] checks a plan's timeline for what the team should look at
//! (talking too long without B-roll, captions too short to read...).

pub mod ajustes;
pub mod avance;
pub mod buzon;
pub mod colocacion;
pub mod datos;
pub mod descripcion;
pub mod encargo;
pub mod entrada;
pub mod estado;
pub mod frases;
pub mod garabatos;
pub mod guion;
pub mod ia;
pub mod kit;
pub mod linea;
pub mod llavero;
pub mod pedido;
pub mod plantilla;
pub mod plan;
pub mod proveedores;
pub mod proyecto;
pub mod python;
pub mod receta;
pub mod reparto;
pub mod revision;
pub mod sondeo;
pub mod subtitulado;
pub mod versiones;

use std::path::{Path, PathBuf};

use concat_project::{DocumentSettings, Editor, Project, to_document};

pub use encargo::Encargo;
pub use entrada::Trabajo;
pub use guion::{Guion, PlanCrudo};
pub use ia::Ia;
pub use kit::Kit;
pub use linea::{Linea, construir_linea};
pub use datos::Datos;
pub use pedido::Pedido;
pub use proveedores::Proveedor;
pub use proyecto::{Formato, Opciones, construir_proyecto};
pub use receta::Receta;

/// What can go wrong reading a job or writing its project.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A file could not be read.
    #[error("no se pudo leer {0}: {1}")]
    Leer(PathBuf, std::io::Error),
    /// A file is not the JSON the engine writes.
    #[error("{0} no es válido: {1}")]
    Json(PathBuf, serde_json::Error),
    /// A brand kit's `kit.yaml` cannot be read.
    #[error("el kit de marca {0} no es válido: {1}")]
    Kit(PathBuf, String),
    /// The plan names a clip the inventory or the analysis does not have.
    #[error("el plan usa «{0}», que no está en el inventario o el análisis")]
    Falta(String),
    /// The plan names a take that does not exist.
    #[error("el plan usa la toma {0}, que no existe")]
    Toma(usize),
    /// The plan names a caption that does not exist.
    #[error("un recurso usa el subtítulo {0}, que no existe")]
    Subtitulo(usize),
    /// The plan names a word past the end of a transcription.
    #[error("el plan usa la palabra {1} de «{0}», que no existe")]
    Palabra(String, usize),
    /// A piece of B-roll is anchored to nothing.
    #[error("el recurso «{0}» no dice dónde va")]
    Anclaje(String),
    /// A hand-drawn mark could not be drawn.
    #[error("no se pudo dibujar el garabato «{0}»")]
    Garabato(String),
    /// The project came out in a shape the editor refuses.
    #[error("el proyecto generado no es válido para el editor")]
    Proyecto,
    /// The project could not be written.
    #[error("no se pudo escribir {0}: {1}")]
    Escribir(PathBuf, std::io::Error),
}

/// The project for a job folder under a recipe, checked by loading it the
/// way the editor does. Captions are cut to fit the main frame's width, or
/// the narrowest's when the video is only captioned: all of them are read.
pub fn montar(
    carpeta: &Path,
    nombre: &str,
    receta: &Receta,
    opciones: &Opciones,
) -> Result<(Project, DocumentSettings), Error> {
    let horizontal = receta.para_ancho(&opciones.formatos);
    let (trabajo, linea) = linea_final(Trabajo::leer(carpeta)?, receta, horizontal)?;
    let fps = trabajo.cadencia().unwrap_or(opciones.fps);
    let project = construir_proyecto(&trabajo, &linea, &Opciones { fps, ..opciones.clone() })?;
    let video = &project.active().video;
    let settings = DocumentSettings {
        name: nombre.to_owned(),
        width: video.width,
        height: video.height,
        rate_num: video.rate_num,
        rate_den: video.rate_den,
    };
    let document = to_document(&settings, &project);
    let editor = Editor::from_document(&document).ok_or(Error::Proyecto)?;
    Ok((editor.project().clone(), settings))
}

/// The job as the recipe leaves it, and the timeline it lays out: what
/// [`montar`] works from. Captions are cut to fit a horizontal or an
/// upright frame.
pub fn linea_final(
    mut trabajo: Trabajo,
    receta: &Receta,
    horizontal: bool,
) -> Result<(Trabajo, Linea), Error> {
    receta::aplicar(&mut trabajo, receta, if horizontal { 42 } else { 32 });
    let linea = construir_linea(&trabajo)?;
    Ok((trabajo, linea))
}

/// What the quality check finds that the AI can fix in the plan of the
/// job in `carpeta`, laid out under `receta` for a horizontal or upright
/// main frame: the second pass's measure. None when the plan cannot be
/// read or laid out.
pub fn nota_revision(carpeta: &Path, receta: &Receta, horizontal: bool) -> Option<plan::Nota> {
    let trabajo = Trabajo::leer(carpeta).ok()?;
    let (trabajo, linea) = linea_final(trabajo, receta, horizontal).ok()?;
    let avisos = revision::revisar(&trabajo, &linea);
    Some(plan::Nota {
        puntos: revision::puntuacion(&avisos),
        mensaje: revision::mensaje_correccion(&avisos),
    })
}

/// Writes a project folder (`concat.json` inside `destino`) the editor
/// opens.
pub fn escribir(
    destino: &Path,
    settings: &DocumentSettings,
    project: &Project,
) -> Result<PathBuf, Error> {
    std::fs::create_dir_all(destino).map_err(|error| Error::Escribir(destino.into(), error))?;
    let ruta = destino.join("concat.json");
    let document = to_document(settings, project);
    let texto = serde_json::to_string_pretty(&document).expect("a document always serialises");
    std::fs::write(&ruta, texto).map_err(|error| Error::Escribir(ruta.clone(), error))?;
    Ok(ruta)
}
