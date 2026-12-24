//! A montage project's link to its job: `montaje.json` in the project
//! folder says which job, recipe, kit and frames made it, so the script
//! pane can find the plan again and "Aplicar al vídeo" can rebuild it.
//!
//! Applying never touches what is already on the timelines: the plan
//! comes in as new timelines ("Montaje 2 · Vertical"...) beside the old
//! ones, so the team's hand edits are still there to compare or copy from.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use concat_project::{DocumentSettings, Project, from_document, to_document};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::datos::Datos;
use crate::entrada::Trabajo;
use crate::kit::Kit;
use crate::proyecto::{Formato, Opciones};
use crate::receta::Receta;
use crate::revision::{self, Aviso};
use crate::{Error, sondeo};

/// The file in the project folder.
pub const ARCHIVO: &str = "montaje.json";

/// What made a montage project.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Encargo {
    /// The job folder.
    pub trabajo: PathBuf,
    /// The montage's folder ([`Datos`]) the brand kits and settings came
    /// from; for a project the Python engine made, that engine's folder.
    #[serde(alias = "motor")]
    pub datos: PathBuf,
    /// The recipe the job was made with.
    pub receta: Receta,
    /// Brand kit id; None is the neutral look.
    pub marca: Option<String>,
    /// Frames, the main one first: "vertical", "16x9", "1x1".
    pub formatos: Vec<String>,
    /// How many times the plan has been laid out; the next timelines carry
    /// the number after it.
    pub version: u32,
    /// The material folder the job was read from, to ask again with.
    pub material: PathBuf,
    /// The recipe asked for, by id: "automatica" when the AI chose
    /// `receta`.
    pub pedida: String,
    /// "¿Qué quieres?", as it was asked.
    pub peticion: String,
    /// The AI's notes someone has marked as looked at, by their text.
    pub notas_revisadas: Vec<String>,
}

impl Encargo {
    /// The link of the project in `proyecto`, if it is a montage.
    pub fn leer(proyecto: &Path) -> Option<Encargo> {
        let texto = std::fs::read_to_string(proyecto.join(ARCHIVO)).ok()?;
        serde_json::from_str(&texto).ok()
    }

    /// Writes the link into the saved project folder, then marks the job
    /// ready. Planning alone is not enough: the timelines and their link
    /// must have reached disk before the job stops being in progress.
    pub fn guardar(&self, proyecto: &Path) -> Result<(), Error> {
        self.escribir(proyecto)?;
        let extra = json!({
            "proyecto": proyecto,
            "version": self.version,
            "formatos": self.formatos,
            "error": null,
            "fase_fallo": null,
            "traza": null,
        });
        crate::estado::guardar(&self.trabajo, "listo", extra.as_object().unwrap().clone())
            .map_err(|e| Error::Escribir(self.trabajo.join("estado.json"), e))
    }

    /// Writes the link alone, the job left as it is: a note marked as
    /// looked at.
    pub fn escribir(&self, proyecto: &Path) -> Result<(), Error> {
        let ruta = proyecto.join(ARCHIVO);
        let texto = serde_json::to_string_pretty(self).expect("always serialises");
        std::fs::write(&ruta, texto).map_err(|e| Error::Escribir(ruta, e))
    }

    /// The layout options for this job, the project's folder holding the
    /// drawn marks.
    pub fn opciones(&self, proyecto: &Path) -> Result<Opciones, Error> {
        let datos = Datos {
            carpeta: self.datos.clone(),
        };
        let marcas = datos.carpeta_marcas();
        let kit = match &self.marca {
            Some(id) => Kit::cargar(&marcas, id, datos.destello())?,
            None => Kit::neutro(&marcas.join("_comun").join("fuentes")),
        };
        let mut formatos: Vec<Formato> = self
            .formatos
            .iter()
            .filter_map(|f| Formato::de(f))
            .collect();
        if formatos.is_empty() {
            formatos.push(Formato::de("vertical").expect("vertical is a frame"));
        }
        Ok(Opciones {
            formatos,
            fps: 30,
            kit,
            carpeta: proyecto.to_path_buf(),
            sondear: sondeo::sondear,
            gigante: self.receta.gigante,
            encuadre: self.receta.encuadre,
        })
    }

    /// What the quality check finds in `trabajo`'s plan as this job would
    /// lay it out: under its recipe, for its main frame.
    pub fn revisar(&self, trabajo: &Trabajo) -> Result<Vec<Aviso>, Error> {
        let horizontal = self
            .formatos
            .first()
            .and_then(|f| Formato::de(f))
            .is_some_and(|f| f.horizontal());
        let (trabajo, linea) = crate::linea_final(trabajo.clone(), &self.receta, horizontal)?;
        Ok(revision::revisar(&trabajo, &linea))
    }

    /// Whether the main frame is wider than tall, or square.
    pub fn horizontal(&self) -> bool {
        self.formatos
            .first()
            .and_then(|f| Formato::de(f))
            .is_some_and(|f| f.horizontal())
    }

    /// The rules the planner gets for this job, as the run gave them: the
    /// recipe it was laid out with, then the request.
    pub fn reglas(&self) -> String {
        crate::Pedido {
            receta: self.receta.clone(),
            peticion: self.peticion.clone(),
            ..crate::Pedido::default()
        }
        .reglas()
    }

    /// What a second pass would be asked to fix in the job's plan as it
    /// is on disk ([`crate::nota_revision`]).
    pub fn nota(&self, trabajo: &Path) -> Option<crate::plan::Nota> {
        crate::nota_revision(trabajo, &self.receta, self.horizontal())
    }

    /// Lays the job out as a new project in `proyecto` and links it;
    /// `retocar` has the project before it is saved.
    pub fn crear(
        &mut self,
        proyecto: &Path,
        nombre: &str,
        retocar: impl FnOnce(&mut Project),
    ) -> Result<PathBuf, Error> {
        let opciones = self.opciones(proyecto)?;
        let (mut project, settings) = crate::montar(&self.trabajo, nombre, &self.receta, &opciones)?;
        retocar(&mut project);
        let ruta = crate::escribir(proyecto, &settings, &project)?;
        self.version = 1;
        self.guardar(proyecto)?;
        Ok(ruta)
    }

    /// Lays the job's plan out again as new timelines of the project in
    /// `proyecto`, after the ones it has, and makes the first of them the
    /// open one. Works on the project's saved file.
    pub fn aplicar(&mut self, proyecto: &Path) -> Result<(), Error> {
        let ruta = proyecto.join("concat.json");
        let texto = std::fs::read_to_string(&ruta).map_err(|e| Error::Leer(ruta.clone(), e))?;
        let documento: Value = serde_json::from_str(&texto).map_err(|e| Error::Json(ruta, e))?;
        let nuevo = self.aplicar_documento(&documento, proyecto)?;
        let ruta = proyecto.join("concat.json");
        let texto = serde_json::to_string_pretty(&nuevo).expect("a document always serialises");
        std::fs::write(&ruta, texto).map_err(|e| Error::Escribir(ruta, e))?;
        self.guardar(proyecto)
    }

    /// [`Encargo::aplicar`] on a project document in memory - the editor's
    /// own, unsaved edits and all - returning the document to save. The
    /// version count goes up; saving the link is the caller's.
    pub fn aplicar_documento(
        &mut self,
        documento: &Value,
        proyecto: &Path,
    ) -> Result<Value, Error> {
        let nuevo = self.preparar(proyecto)?;
        self.injertar(documento, nuevo)
    }

    /// The slow half of [`Encargo::aplicar_documento`]: the plan laid out
    /// on its own, every file probed. For a worker.
    pub fn preparar(&self, proyecto: &Path) -> Result<Project, Error> {
        let opciones = self.opciones(proyecto)?;
        let (nuevo, _) = crate::montar(&self.trabajo, "Montaje", &self.receta, &opciones)?;
        Ok(nuevo)
    }

    /// The quick half: `nuevo`'s timelines added to the document, so it can
    /// be done on the document as it is at that moment.
    pub fn injertar(&mut self, documento: &Value, nuevo: Project) -> Result<Value, Error> {
        let mut destino = from_document(documento).ok_or(Error::Proyecto)?;
        let nombre = documento["name"].as_str().unwrap_or("Montaje").to_owned();
        // A project's first montage takes the place of the empty timeline
        // it was made with.
        if self.version == 0 && !nuevo.timelines.is_empty() {
            destino.timelines.retain(|tl| !tl.clips.is_empty());
        }
        self.version += 1;
        anadir(&mut destino, nuevo, self.version);
        let video = &destino.active().video;
        let settings = DocumentSettings {
            name: nombre,
            width: video.width,
            height: video.height,
            rate_num: video.rate_num,
            rate_den: video.rate_den,
        };
        Ok(to_document(&settings, &destino))
    }
}

/// Adds `nuevo`'s timelines to `destino`, numbered `version`, with every
/// id made fresh past the ones `destino` uses and media matched by file,
/// so a clip already in the bin is not listed twice. The first of them
/// becomes the open timeline.
pub fn anadir(destino: &mut Project, nuevo: Project, version: u32) {
    let mut siguiente = mayor_id(destino) + 1;
    let mut fresco = |prefijo: &str| {
        let id = format!("{prefijo}{siguiente}");
        siguiente += 1;
        id
    };
    // The new project's media ids, to the ids they have in `destino`.
    let mut medios: HashMap<String, String> = HashMap::new();
    for mut medio in nuevo.media {
        let viejo = medio.id.clone();
        let id = match destino
            .media
            .iter()
            .find(|m| mismo_archivo(&m.path, &medio.path))
        {
            Some(existente) => existente.id.clone(),
            None => {
                medio.id = fresco("m");
                let id = medio.id.clone();
                destino.media.push(medio);
                id
            }
        };
        medios.insert(viejo, id);
    }
    for fuente in nuevo.fonts {
        if !destino
            .fonts
            .iter()
            .any(|f| f.family == fuente.family && mismo_archivo(&f.path, &fuente.path))
        {
            destino.fonts.push(fuente);
        }
    }
    let mut primera = None;
    for linea in nuevo.timelines {
        let mut linea = (*linea).clone();
        linea.id = fresco("tl");
        linea.name = linea
            .name
            .replacen("Montaje", &format!("Montaje {version}"), 1);
        let mut pistas: HashMap<String, String> = HashMap::new();
        for pista in &mut linea.tracks {
            let id = fresco("t");
            pistas.insert(std::mem::replace(&mut pista.id, id.clone()), id);
        }
        for clip in &mut linea.clips {
            let clip = std::sync::Arc::make_mut(clip);
            clip.id = fresco("c");
            if let Some(id) = pistas.get(&clip.track_id) {
                clip.track_id = id.clone();
            }
            if let Some(id) = medios.get(&clip.media_id) {
                clip.media_id = id.clone();
            }
        }
        primera.get_or_insert_with(|| linea.id.clone());
        destino.timelines.push(std::sync::Arc::new(linea));
    }
    if let Some(id) = primera {
        destino.active_timeline_id = id;
    }
}

/// Whether two paths name the same file however they were spelt: a project
/// the command line wrote may say `C:/a/b` where the app says `C:\a\b`.
fn mismo_archivo(a: &str, b: &str) -> bool {
    Path::new(a) == Path::new(b)
}

/// The highest number behind any id in the project: they share one
/// counter, whatever their letters.
fn mayor_id(project: &Project) -> u64 {
    let numero = |id: &str| -> u64 {
        id.trim_start_matches(|c: char| !c.is_ascii_digit())
            .parse()
            .unwrap_or(0)
    };
    let mut mayor = 0;
    for m in &project.media {
        mayor = mayor.max(numero(&m.id));
    }
    for tl in &project.timelines {
        mayor = mayor.max(numero(&tl.id));
        for t in &tl.tracks {
            mayor = mayor.max(numero(&t.id));
        }
        for c in &tl.clips {
            mayor = mayor.max(numero(&c.id));
        }
    }
    mayor
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use serde_json::json;

    use super::*;
    use crate::entrada::Trabajo;

    fn proyecto() -> Project {
        proyecto_con(Kit::neutro(Path::new("no-hay-fuentes")))
    }

    fn proyecto_con(kit: Kit) -> Project {
        let trabajo = Trabajo {
            plan: serde_json::from_value(json!({
                "tomas": [{"clip": "a", "desde": 0, "hasta": 1}],
                "subtitulos": [{"texto": "hola mundo", "toma": 0, "desde": 0, "hasta": 1}]
            }))
            .unwrap(),
            analisis: serde_json::from_value(json!({"clips": [{
                "id": "a", "duracion": 3.0,
                "transcripcion": {"palabras": [
                    {"i": 0, "ini": 0.5, "fin": 0.9, "txt": "hola"},
                    {"i": 1, "ini": 1.0, "fin": 1.4, "txt": "mundo"}
                ]}
            }]}))
            .unwrap(),
            inventario: serde_json::from_value(json!({"videos": [{
                "id": "a", "ruta": "C:/material/a.mp4", "duracion": 3.0,
                "ancho": 1080, "alto": 1920, "fps": 30.0, "audio": true
            }]}))
            .unwrap(),
            ritmo: Default::default(),
        };
        let linea = crate::construir_linea(&trabajo).unwrap();
        let opciones = Opciones {
            formatos: vec![
                Formato::de("vertical").unwrap(),
                Formato::de("1x1").unwrap(),
            ],
            fps: 30,
            kit,
            carpeta: std::env::temp_dir(),
            sondear: |_| None,
            gigante: true,
            encuadre: Default::default(),
        };
        crate::construir_proyecto(&trabajo, &linea, &opciones).unwrap()
    }

    #[test]
    fn an_opening_card_comes_first_and_the_rest_after_it() {
        let sin = proyecto();
        let mut kit = Kit::neutro(Path::new("no-hay-fuentes"));
        kit.aperturas
            .insert("vertical".into(), PathBuf::from("C:/marca/apertura.png"));
        kit.cierres
            .insert("vertical".into(), PathBuf::from("C:/marca/cierre.png"));
        let con = proyecto_con(kit);
        let (antes, despues) = (&sin.timelines[0], &con.timelines[0]);
        let apertura = despues.clips.iter().find(|c| c.name == "Apertura").unwrap();
        assert_eq!(apertura.start, 0.0);
        assert_eq!(apertura.duration, crate::kit::DURACION_IMAGEN);
        assert_eq!(apertura.kind, concat_project::model::ClipKind::Image);
        // The caption moves on by the card; the closing card follows the voice.
        let texto = |t: &concat_project::model::Timeline| {
            t.clips
                .iter()
                .find(|c| c.kind == concat_project::model::ClipKind::Text)
                .map(|c| c.start)
                .unwrap()
        };
        assert!((texto(despues) - texto(antes) - apertura.duration).abs() < 1e-9);
        let cierre = despues.clips.iter().find(|c| c.name == "Cierre").unwrap();
        let voz_fin = antes
            .clips
            .iter()
            .filter(|c| c.kind == concat_project::model::ClipKind::Video)
            .map(|c| c.start + c.duration)
            .fold(0.0, f64::max);
        assert!((cierre.start - voz_fin - apertura.duration).abs() < 1e-6);
        // Both fade in from black; the opening one out to the video too.
        assert_eq!(apertura.keys.len(), 4);
        assert_eq!(cierre.keys.len(), 2);
        // Every frame shows them: the square one takes the portrait card.
        assert!(con.timelines[1].clips.iter().any(|c| c.name == "Apertura"));
    }

    #[test]
    fn a_link_the_engine_wrote_still_reads() {
        let encargo: Encargo =
            serde_json::from_str(r#"{"motor": "C:/motor", "version": 2}"#).unwrap();
        assert_eq!(encargo.datos, PathBuf::from("C:/motor"));
        assert_eq!(encargo.version, 2);
    }

    #[test]
    fn a_saved_montage_finishes_the_job_and_clears_an_old_error() {
        let root = std::env::temp_dir().join(format!("montaje-saved-state-{}", std::process::id()));
        let trabajo = root.join("trabajo");
        let proyecto = root.join("proyecto");
        std::fs::create_dir_all(&proyecto).unwrap();
        crate::estado::guardar(
            &trabajo,
            "planificando",
            json!({
                "plantilla": "mensaje_a_camara", "error": "un intento anterior",
                "fase_fallo": "plan", "traza": "fallo anterior"
            })
            .as_object()
            .unwrap()
            .clone(),
        )
        .unwrap();
        let encargo = Encargo {
            trabajo: trabajo.clone(),
            version: 1,
            formatos: vec!["vertical".into()],
            ..Encargo::default()
        };

        encargo.guardar(&proyecto).unwrap();

        assert_eq!(Encargo::leer(&proyecto), Some(encargo));
        let estado = crate::estado::leer(&trabajo);
        assert_eq!(estado["estado"], "listo");
        assert_eq!(estado["proyecto"], json!(proyecto));
        assert_eq!(estado["version"], 1);
        assert_eq!(estado["formatos"], json!(["vertical"]));
        assert_eq!(estado["plantilla"], "mensaje_a_camara");
        assert!(estado["error"].is_null());
        assert!(estado["fase_fallo"].is_null());
        assert!(estado["traza"].is_null());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_link_that_could_not_be_saved_does_not_finish_the_job() {
        let root =
            std::env::temp_dir().join(format!("montaje-unsaved-state-{}", std::process::id()));
        let trabajo = root.join("trabajo");
        crate::estado::guardar(&trabajo, "planificando", serde_json::Map::new()).unwrap();
        let encargo = Encargo {
            trabajo: trabajo.clone(),
            ..Encargo::default()
        };

        assert!(
            encargo
                .guardar(&root.join("missing-project-folder"))
                .is_err()
        );
        assert_eq!(crate::estado::leer(&trabajo)["estado"], "planificando");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_new_layout_comes_in_beside_the_old_one() {
        let mut destino = proyecto();
        let antes = destino.timelines.len();
        anadir(&mut destino, proyecto(), 2);
        assert_eq!(destino.timelines.len(), antes * 2);
        // The same file is one item in the bin.
        assert_eq!(destino.media.len(), 1);
        let nombres: Vec<&str> = destino.timelines.iter().map(|t| t.name.as_str()).collect();
        assert!(nombres.contains(&"Montaje 2 · Vertical"), "{nombres:?}");
        let activa = destino.active();
        assert_eq!(activa.name, "Montaje 2 · Vertical");
        // Every id once, and every clip on a lane and a file that exist.
        let mut ids = HashSet::new();
        for tl in &destino.timelines {
            assert!(ids.insert(tl.id.clone()));
            for t in &tl.tracks {
                assert!(ids.insert(t.id.clone()));
            }
            for c in &tl.clips {
                assert!(ids.insert(c.id.clone()), "{}", c.id);
                assert!(tl.tracks.iter().any(|t| t.id == c.track_id));
                assert!(c.media_id.is_empty() || destino.media.iter().any(|m| m.id == c.media_id));
            }
        }
    }

    #[test]
    fn a_file_spelt_another_way_is_still_one_item_in_the_bin() {
        let mut destino = proyecto();
        let mut nuevo = proyecto();
        for medio in &mut nuevo.media {
            medio.path = medio.path.replace('\\', "/");
        }
        let mut otro = proyecto();
        for medio in &mut otro.media {
            medio.path = medio.path.replace('/', "\\");
        }
        anadir(&mut destino, nuevo, 2);
        anadir(&mut destino, otro, 3);
        if cfg!(windows) {
            assert_eq!(destino.media.len(), 1);
        }
        assert!(mismo_archivo("a/b/c.png", "a/b/c.png"));
        assert!(!mismo_archivo("a/b/c.png", "a/b/d.png"));
    }

    #[test]
    fn a_first_montage_takes_the_place_of_the_empty_timeline() {
        let mut destino = proyecto();
        let mut vacia = (*destino.timelines[0]).clone();
        vacia.id = "tl900".to_owned();
        vacia.name = "Timeline 1".to_owned();
        vacia.clips.clear();
        destino.timelines.push(std::sync::Arc::new(vacia));
        let video = &destino.active().video;
        let ajustes = DocumentSettings {
            name: "Fiesta".to_owned(),
            width: video.width,
            height: video.height,
            rate_num: video.rate_num,
            rate_den: video.rate_den,
        };
        let documento = to_document(&ajustes, &destino);
        let mut encargo = Encargo::default();
        let primero = encargo.injertar(&documento, proyecto()).unwrap();
        assert_eq!(encargo.version, 1);
        let primero = from_document(&primero).unwrap();
        assert!(primero.timelines.iter().all(|tl| !tl.clips.is_empty()));
        assert!(!primero.timelines.iter().any(|tl| tl.name == "Timeline 1"));
        // A second one keeps what is there, empty or not.
        let segundo = encargo.injertar(&documento, proyecto()).unwrap();
        let segundo = from_document(&segundo).unwrap();
        assert!(segundo.timelines.iter().any(|tl| tl.name == "Timeline 1"));
    }
}
