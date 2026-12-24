// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! The agent's hands: the editor's MCP tools and the agent's own recipes,
//! run on the project on screen from the thread the conversation runs on.
//!
//! The MCP tools ([`super::asistente_catalogo`]) go through [`Vivo`], a
//! backend that carries each request to the window's event loop and waits
//! for the answer there ([`crate::studio::Studio::atender_asistente`]);
//! what does not touch the project (probing a file, the effects
//! catalogue) is answered on this thread. The recipes
//! ([`super::asistente_recetas`]) read and edit through the same window.
//! A frame is gathered on the event loop and painted here, so the window
//! never waits for the compositor.

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use analisis::caras::{BuscaCaras, Detector};
use animacion::seguir::Caja;
use asistente::{Clase, Ejecutor, Herramienta, Imagen, Salida, Tipo};
use concat_api::{ApiError, ErrorCode, Reply, Request};
use concat_export::ExportClip;
use concat_host::preview::{FrameSpec, Monitor};
use concat_mcp::Backend;
use concat_mcp::tools::{Context, Toolbox};
use concat_project::model::Project;
use concat_project::{Command, DocumentSettings};
use serde_json::{Value, json};

use super::asistente_carpeta as carpeta;
use super::asistente_catalogo::{self as catalogo, quita_muchos};
use super::asistente_exportar as exportar;
use super::asistente_generativo as generativa;
use super::asistente_guion as guion;
use super::asistente_montaje as montaje;
use super::asistente_recetas::{self as recetas, Lienzo};
use super::asistente_stickers as stickers;
use crate::en_vivo;
use crate::studio::Studio;

/// The longest side of a frame shown to the AI: enough to read a title
/// and see a face, about a thousand tokens.
const LADO_FOTOGRAMA: u32 = 768;

/// The longest side of a frame looked at for faces: YuNet takes 640.
const LADO_CARAS: u32 = 640;

/// What the window hands over for a frame to be painted off its thread.
pub struct Materiales {
    /// The timeline, flattened.
    pub clips: Arc<Vec<ExportClip>>,
    /// The project's settings.
    pub ajustes: DocumentSettings,
    /// The compositor.
    pub monitor: Monitor,
    /// The frame's time, size and colour.
    pub spec: FrameSpec,
}

/// A backend that asks the window, for the project open in it.
pub struct Vivo {
    /// The project the turn began in; a request for a project since
    /// closed is never answered (`host::on_ui_in_project`).
    epoch: u64,
    /// The turn's gesture: its edits are one undo step.
    gesto: String,
    /// YuNet, loaded the first time a face is looked for.
    detector: Option<Detector>,
    /// Stop, as the person pressed it: a model's download gives up.
    parada: Arc<AtomicBool>,
}

impl Vivo {
    /// A backend for the open project, its edits under `gesto`; a long
    /// job gives up when `parada` is set.
    pub fn new(gesto: String, parada: Arc<AtomicBool>) -> Self {
        Self {
            epoch: crate::host::project_epoch(),
            gesto,
            detector: None,
            parada,
        }
    }

    /// Runs `trabajo` on the window's event loop with the studio and the
    /// turn's gesture, and waits for what it gives.
    pub(super) fn en_ventana<T: Send + 'static>(
        &self,
        trabajo: impl FnOnce(&mut Studio, &str) -> Result<T, ApiError> + Send + 'static,
    ) -> Result<T, ApiError> {
        let gesto = self.gesto.clone();
        en_vivo::en_ventana(Some(self.epoch), move |studio| trabajo(studio, &gesto))
    }
}

impl Vivo {
    /// The project as it is now on screen.
    pub(super) fn proyecto_abierto(&mut self) -> Result<Project, String> {
        self.en_ventana(|studio, _| studio.proyecto_asistente())
            .map_err(|error| error.message)
    }

    /// The frame at timeline second `tiempo`, its longest side `lado`,
    /// written as a picture to `ruta` (PNG or JPEG by its extension): the
    /// start of a clip a video model makes.
    pub(super) fn fotograma_a_archivo(&mut self, tiempo: f64, lado: u32, ruta: &std::path::Path) -> Result<(), String> {
        let materiales = self
            .en_ventana(move |studio, _| studio.fotograma_asistente(tiempo, lado))
            .map_err(|error| error.message)?;
        let (ancho, alto) = (materiales.spec.width, materiales.spec.height);
        let pixeles = materiales.monitor.frame(materiales.clips, &materiales.ajustes, materiales.spec)?;
        let imagen = image::RgbaImage::from_raw(ancho, alto, pixeles)
            .ok_or_else(|| "el fotograma no tiene el tamaño que dice".to_owned())?;
        image::DynamicImage::ImageRgba8(imagen)
            .to_rgb8()
            .save(ruta)
            .map_err(|error| format!("no se pudo guardar el fotograma en {}: {error}", ruta.display()))
    }
}

impl Backend for Vivo {
    fn call(&mut self, request: Request) -> Result<Value, ApiError> {
        if let Some(local) = aqui(&request) {
            return local;
        }
        let request = en_vivo::preparar(request)?;
        self.en_ventana(move |studio, gesto| studio.atender_asistente(gesto, request))
    }

    fn describe(&self) -> Value {
        json!({ "mode": "window-live" })
    }
}

/// The requests answered on this thread: those that do not touch the
/// project.
fn aqui(request: &Request) -> Option<Result<Value, ApiError>> {
    let reply = match request {
        Request::MediaProbe { path } => concat_host::media::probe(path)
            .map(Reply::Media)
            .map_err(ApiError::failed),
        Request::CatalogueList { kind } => concat_api::catalogue(kind.as_deref()).map(Reply::Packages),
        _ => return None,
    };
    Some(reply.and_then(|reply| {
        serde_json::to_value(reply).map_err(|error| ApiError::failed(error.to_string()))
    }))
}

impl Lienzo for Vivo {
    fn proyecto(&mut self) -> Result<Project, String> {
        self.en_ventana(|studio, _| studio.proyecto_asistente())
            .map_err(|error| error.message)
    }

    fn aplicar(&mut self, comando: Command) -> Result<Option<String>, String> {
        self.en_ventana(move |studio, gesto| studio.editar_asistente(gesto, comando).map(|vista| vista.created_id))
            .map_err(|error| error.message)
    }

    fn fotograma(&mut self, tiempo: f64) -> Result<Imagen, String> {
        let materiales = self
            .en_ventana(move |studio, _| studio.fotograma_asistente(tiempo, LADO_FOTOGRAMA))
            .map_err(|error| error.message)?;
        pintar(materiales, tiempo)
    }

    fn importar(&mut self, archivo: &std::path::Path) -> Result<String, String> {
        let item = concat_host::media::probe(&archivo.to_string_lossy())?.to_new_media();
        self.aplicar(Command::AddMedia { item })?
            .ok_or_else(|| format!("{} no entró en el proyecto", archivo.display()))
    }

    /// Cut on this thread, the window not waiting: the planes go in the
    /// project's folder, so they travel with it.
    fn planos(&mut self, foto: &std::path::Path, cuantos: usize) -> Result<Vec<std::path::PathBuf>, String> {
        let (datos, proyecto) = self
            .en_ventana(|studio, _| {
                let datos = studio.host.dirs.data.clone();
                let proyecto = studio.session.as_ref().map(|sesion| std::path::PathBuf::from(sesion.path()));
                Ok((datos, proyecto))
            })
            .map_err(|error| error.message)?;
        let carpeta = proyecto.unwrap_or_else(|| datos.join("asistente")).join("planos");
        concat_host::depth::planos(&datos, foto, cuantos, &carpeta, &self.parada, &mut |_| {})
    }

    fn caras(&mut self, tiempo: f64) -> Result<Vec<Caja>, String> {
        let materiales = self
            .en_ventana(move |studio, _| studio.fotograma_asistente(tiempo, LADO_CARAS))
            .map_err(|error| error.message)?;
        let (ancho, alto) = (materiales.spec.width, materiales.spec.height);
        let rgba = materiales.monitor.frame(materiales.clips, &materiales.ajustes, materiales.spec)?;
        let detector = match &mut self.detector {
            Some(detector) => detector,
            hueco => hueco.insert(Detector::new()?),
        };
        let (w, h) = (f64::from(ancho), f64::from(alto));
        Ok(detector
            .caras(&rgba, ancho as usize, alto as usize)?
            .into_iter()
            .map(|cara| Caja {
                x: cara.x / w,
                y: cara.y / h,
                ancho: cara.ancho / w,
                alto: cara.alto / h,
            })
            .collect())
    }
}

/// The frame `materiales` make, as a JPEG.
fn pintar(materiales: Materiales, tiempo: f64) -> Result<Imagen, String> {
    let Materiales {
        clips,
        ajustes,
        monitor,
        spec,
    } = materiales;
    let pixeles = monitor.frame(clips, &ajustes, spec)?;
    let mut rgb = Vec::with_capacity(pixeles.len() / 4 * 3);
    for pixel in pixeles.chunks_exact(4) {
        rgb.extend_from_slice(&pixel[..3]);
    }
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 80)
        .encode(&rgb, spec.width, spec.height, image::ColorType::Rgb8.into())
        .map_err(|error| format!("el fotograma no se pudo codificar: {error}"))?;
    Ok(Imagen {
        mime: "image/jpeg".into(),
        datos: jpeg,
        nota: format!("t={tiempo:.2} s, {}×{}", spec.width, spec.height),
    })
}

/// The tools, run through [`Vivo`] on the project at `ruta`.
pub struct Herramientas {
    caja: Toolbox,
    vivo: Vivo,
    ruta: String,
    /// Stop, as the person pressed it: a long tool gives up early.
    parada: Arc<AtomicBool>,
}

impl Herramientas {
    /// The tools for the project at `ruta`, its edits under `gesto`; a
    /// tool under way gives up when `parada` is set.
    pub fn new(ruta: String, gesto: String, parada: Arc<AtomicBool>) -> Self {
        Self {
            caja: Toolbox::new(),
            vivo: Vivo::new(gesto, Arc::clone(&parada)),
            ruta,
            parada,
        }
    }

    /// The timeline as `timeline_read` gives it, to go with the person's
    /// words: the AI starts the turn knowing the ids, without asking.
    pub fn linea_de_tiempo(&mut self) -> Option<Value> {
        let inicio = std::time::Instant::now();
        let salida = self.ejecutar("timeline_read", json!({}));
        log::info!("asistente: timeline for the context {} ms", inicio.elapsed().as_millis());
        salida.ok().then_some(salida.valor)
    }

    fn mcp(&mut self, nombre: &str, argumentos: Value) -> Salida {
        let argumentos = con_ruta(argumentos, &self.ruta);
        let contexto = Context {
            backend: &mut self.vivo,
            cancelled: &self.parada,
            progress: None,
        };
        match self.caja.call(nombre, argumentos, contexto) {
            Some(resultado) if resultado.is_error => {
                Salida::mal(Tipo::Error, texto_de(resultado.structured, &resultado.content))
            }
            Some(resultado) => Salida::bien(valor_de(resultado.structured, &resultado.content)),
            None => Salida::mal(Tipo::Error, format!("no hay ninguna herramienta «{nombre}»")),
        }
    }
}

/// The window's own tools, the MCP server's aside: the recipes, a whole
/// folder brought in, the script and montage with AI, the export. `ver_fotograma` stays out: an
/// outside agent has `preview_frame`.
fn propias() -> Vec<Herramienta> {
    let mut propias = recetas::herramientas();
    propias.retain(|herramienta| herramienta.nombre != recetas::VER_FOTOGRAMA);
    propias.extend(carpeta::herramientas());
    propias.extend(stickers::herramientas());
    propias.extend(guion::herramientas());
    propias.extend(montaje::herramientas());
    propias.extend(generativa::herramientas());
    propias.extend(exportar::herramientas());
    propias
}

/// [`propias`] for an outside agent (`window.tools`), as MCP lists a tool:
/// each schema with the project's `path`, which the server goes by.
pub fn propias_para_mcp() -> Vec<Value> {
    propias()
        .into_iter()
        .map(|herramienta| {
            let mut esquema = herramienta.esquema;
            esquema["properties"]["path"] = json!({
                "type": "string",
                "description": "The project folder: the one open in Komunta.",
            });
            let mut requeridos = esquema["required"].as_array().cloned().unwrap_or_default();
            requeridos.push(json!("path"));
            esquema["required"] = Value::Array(requeridos);
            json!({
                "name": herramienta.nombre,
                "description": herramienta.descripcion,
                "inputSchema": esquema,
                "annotations": {
                    "readOnlyHint": herramienta.clase.solo_lee(),
                    "destructiveHint": herramienta.clase == Clase::Destructiva,
                    "openWorldHint": herramienta.clase == Clase::Gasto,
                },
            })
        })
        .collect()
}

/// Runs the window's own tool `nombre` for an outside agent on the
/// project at `ruta`, as the window's agent would: the clips it names
/// checked first, and what asks first put to the person in the pane.
pub fn ejecutar_propia(ruta: String, nombre: &str, argumentos: Value, gesto: String) -> Result<Value, ApiError> {
    let herramienta = propias()
        .into_iter()
        .find(|herramienta| herramienta.nombre == nombre)
        .ok_or_else(|| ApiError::new(ErrorCode::NotFound, format!("no hay ninguna herramienta «{nombre}» en la ventana")))?;
    let mut herramientas = Herramientas::new(ruta, gesto, Arc::default());
    herramientas.comprobar(nombre, &argumentos).map_err(ApiError::invalid)?;
    if herramientas.pide_aprobacion(&herramienta, &argumentos)
        && !en_vivo::preguntar(nombre, herramientas.detalle(nombre, &argumentos))
    {
        return Err(ApiError::new(ErrorCode::Refused, "la persona no lo ha permitido"));
    }
    let salida = herramientas.ejecutar(nombre, argumentos);
    if salida.ok() {
        return Ok(salida.valor);
    }
    let motivo = salida.valor.as_str().map_or_else(|| salida.valor.to_string(), str::to_owned);
    Err(ApiError::failed(match salida.sugerencia {
        Some(sugerencia) => format!("{motivo} ({sugerencia})"),
        None => motivo,
    }))
}

impl Ejecutor for Herramientas {
    fn herramientas(&self) -> Vec<Herramienta> {
        let mut todas = catalogo::herramientas(&self.caja);
        todas.extend(recetas::herramientas());
        todas.extend(carpeta::herramientas());
        todas.extend(stickers::herramientas());
        todas.extend(guion::herramientas());
        todas.extend(montaje::herramientas());
        todas.extend(generativa::herramientas());
        todas.extend(exportar::herramientas());
        todas
    }

    /// The clips a call names exist on the timeline: a wrong id is told to
    /// the AI before anything runs or is put to the person. So is an
    /// export that could not start.
    fn comprobar(&mut self, nombre: &str, argumentos: &Value) -> Result<(), String> {
        if exportar::es_de_exportar(nombre) {
            return exportar::comprobar(&self.vivo, argumentos);
        }
        let nombrados = ids_de_clips(argumentos);
        if nombrados.is_empty() {
            return Ok(());
        }
        let proyecto = self.vivo.proyecto()?;
        let linea = proyecto.active();
        match nombrados.iter().find(|id| linea.clip(id).is_none()) {
            Some(id) => Err(format!("no hay ningún clip {id} en la línea de tiempo: mira timeline_read")),
            None => Ok(()),
        }
    }

    fn pide_aprobacion(&self, herramienta: &Herramienta, argumentos: &Value) -> bool {
        herramienta.clase.pide_aprobacion() || quita_muchos(&herramienta.nombre, argumentos)
    }

    fn detalle(&self, nombre: &str, argumentos: &Value) -> String {
        guion::detalle(nombre, argumentos)
            .or_else(|| montaje::detalle(nombre, argumentos))
            .or_else(|| carpeta::detalle(nombre, argumentos))
            .or_else(|| generativa::detalle(nombre, argumentos))
            .or_else(|| stickers::detalle(nombre, argumentos))
            .or_else(|| exportar::detalle(&self.vivo, nombre, argumentos))
            .unwrap_or_else(|| detalle(nombre, argumentos))
    }

    fn ejecutar(&mut self, nombre: &str, argumentos: Value) -> Salida {
        if recetas::es_receta(nombre) {
            return recetas::ejecutar(&mut self.vivo, nombre, &argumentos);
        }
        if carpeta::es_de_carpeta(nombre) {
            return carpeta::ejecutar(&mut self.vivo, &self.ruta, &argumentos);
        }
        if stickers::es_de_stickers(nombre) {
            return stickers::ejecutar(&mut self.vivo, nombre, &argumentos);
        }
        if guion::es_del_guion(nombre) {
            return guion::ejecutar(&mut self.vivo, nombre, &argumentos);
        }
        if montaje::es_del_montaje(nombre) {
            return montaje::ejecutar(&mut self.vivo, nombre, &argumentos);
        }
        if generativa::es_generativa(nombre) {
            return generativa::ejecutar(&mut self.vivo, &self.ruta, nombre, &argumentos, &self.parada);
        }
        if exportar::es_de_exportar(nombre) {
            return exportar::ejecutar(&self.vivo, &argumentos, &self.parada);
        }
        if catalogo::ofrecida(nombre).is_none() {
            return Salida::mal(Tipo::Error, format!("no hay ninguna herramienta «{nombre}»"));
        }
        self.mcp(nombre, argumentos)
    }
}

/// What a call to approve will do, in the person's words.
fn detalle(nombre: &str, argumentos: &Value) -> String {
    match nombre {
        "clips_remove" => {
            let ids = ids_de_clips(argumentos);
            crate::i18n::tf("asistente.approve.remove", &[&ids.len(), &ids.join(", ")])
        }
        "edit_apply" => match solo_quita(&argumentos["command"]) {
            Some(ids) => crate::i18n::tf("asistente.approve.remove", &[&ids.len(), &ids.join(", ")]),
            None => format!("{nombre} {argumentos}"),
        },
        "media_import" => crate::i18n::tf(
            "asistente.approve.import",
            &[&argumentos["file"].as_str().unwrap_or_default()],
        ),
        "project_set_video" => crate::i18n::tf(
            "asistente.approve.video",
            &[&argumentos["video"]["width"], &argumentos["video"]["height"]],
        ),
        otra => format!("{otra} {argumentos}"),
    }
}

/// The clips a raw command removes, when removing clips is all it does: one
/// that does more is shown to the person whole.
fn solo_quita(comando: &Value) -> Option<Vec<String>> {
    match comando["op"].as_str()? {
        "removeClips" => Some(ids_de_clips(comando)),
        "batch" => {
            let partes: Option<Vec<_>> = comando["commands"].as_array()?.iter().map(solo_quita).collect();
            partes.map(|partes| partes.concat())
        }
        _ => None,
    }
}

/// The clip ids a call names: `clipId`, `clipIds`, or the clips of `moves`.
fn ids_de_clips(argumentos: &Value) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    if let Some(id) = argumentos["clipId"].as_str() {
        ids.push(id.to_owned());
    }
    for lista in [&argumentos["clipIds"], &argumentos["moves"]] {
        for elemento in lista.as_array().into_iter().flatten() {
            let id = elemento.as_str().or_else(|| elemento["clipId"].as_str());
            ids.extend(id.map(str::to_owned));
        }
    }
    ids
}

/// `argumentos` naming the open project, whatever path the AI gave.
pub(crate) fn con_ruta(argumentos: Value, ruta: &str) -> Value {
    let mut objeto = match argumentos {
        Value::Object(objeto) => objeto,
        _ => serde_json::Map::new(),
    };
    objeto.insert("path".to_owned(), json!(ruta));
    Value::Object(objeto)
}

/// What a tool gave, as JSON: its structured result, or its text.
pub(crate) fn valor_de(estructurado: Option<Value>, contenido: &[Value]) -> Value {
    estructurado.unwrap_or_else(|| json!(texto_de(None, contenido)))
}

/// Why a tool failed, in words.
pub(crate) fn texto_de(estructurado: Option<Value>, contenido: &[Value]) -> String {
    let texto: Vec<&str> = contenido.iter().filter_map(|c| c["text"].as_str()).collect();
    match (texto.is_empty(), estructurado) {
        (true, Some(valor)) => valor.to_string(),
        _ => texto.join("\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_outside_agent_gets_montage_script_folder_and_export_but_no_second_frame_tool() {
        let propias = propias_para_mcp();
        let nombres: Vec<&str> = propias.iter().filter_map(|h| h["name"].as_str()).collect();
        for nombre in [montaje::LANZAR, carpeta::IMPORTAR, "guion_leer", "zoom_en", generativa::VIDEO, exportar::EXPORTAR] {
            assert!(nombres.contains(&nombre), "{nombre} is missing");
        }
        assert!(!nombres.contains(&recetas::VER_FOTOGRAMA), "preview_frame does that");
        for herramienta in &propias {
            let requeridos = herramienta["inputSchema"]["required"].as_array().unwrap();
            assert!(requeridos.contains(&json!("path")), "{} is routed by its path", herramienta["name"]);
            assert_eq!(herramienta["inputSchema"]["properties"]["path"]["type"], "string");
        }
    }

    #[test]
    fn the_path_is_put_back_in_the_call() {
        let llamada = con_ruta(json!({"time": 2.0, "path": "C:/otro"}), "C:/proyecto");
        assert_eq!(llamada, json!({"time": 2.0, "path": "C:/proyecto"}));
        assert_eq!(con_ruta(Value::Null, "C:/p"), json!({"path": "C:/p"}));
    }

    #[test]
    fn a_result_without_structure_reads_as_its_text() {
        let contenido = [json!({"type": "text", "text": "hecho"})];
        assert_eq!(valor_de(None, &contenido), json!("hecho"));
        assert_eq!(valor_de(Some(json!({"a": 1})), &contenido), json!({"a": 1}));
    }

    #[test]
    fn the_clips_a_call_names_are_found_wherever_it_names_them() {
        assert_eq!(ids_de_clips(&json!({"clipId": "c1"})), ["c1"]);
        assert_eq!(ids_de_clips(&json!({"clipIds": ["c1", "c2"]})), ["c1", "c2"]);
        assert_eq!(
            ids_de_clips(&json!({"moves": [{"clipId": "c3", "start": 1, "trackId": "t1"}]})),
            ["c3"]
        );
        assert!(ids_de_clips(&json!({"time": 1})).is_empty());
    }

    #[test]
    fn a_raw_command_is_told_as_a_removal_only_when_it_is_nothing_else() {
        let quita = json!({"op": "removeClips", "clipIds": ["c1", "c2"]});
        let lote = json!({"op": "batch", "commands": [quita, {"op": "removeClips", "clipIds": ["c3"]}]});
        assert_eq!(solo_quita(&lote).unwrap(), ["c1", "c2", "c3"]);
        let mezcla = json!({"op": "batch", "commands": [quita, {"op": "addTrack"}]});
        assert_eq!(solo_quita(&mezcla), None);
    }

    #[test]
    fn the_catalogue_and_a_probe_are_answered_without_the_window() {
        assert!(aqui(&Request::CatalogueList { kind: None }).is_some_and(|r| r.is_ok()));
        assert!(aqui(&Request::Version).is_none());
    }
}
