//! The drop box: folders the team leaves - in Drive for desktop, or on a
//! server's disk - that Komunta montages on its own, as the Python engine's
//! `vigilante.py` did.
//!
//! ```text
//! buzon/
//!   ENTRADA/<vídeo>/   footage, photos, script... and pedido.txt
//!   REVISAR/           <vídeo> <formato>.mp4, <vídeo>_informe.md, and
//!                      <vídeo>/, the project to retouch in Komunta
//! ```
//!
//! What a folder asks for is its `pedido.txt` ([`PedidoBuzon`]); where it
//! stands is its own `estado.json` ([`crate::estado`]), so it can be seen
//! from Drive itself. This module decides which folders are ready; running
//! the montage is the app's.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::{Map, json};

use crate::estado;

/// A folder with no change for this long has finished syncing.
pub const ESTABLE: Duration = Duration::from_secs(60);

/// The file a folder asks with.
pub const PEDIDO: &str = "pedido.txt";

/// States of a folder being worked on: after a crash, they are taken up again.
pub const EN_CURSO: [&str; 4] = ["analizando", "planificando", "montando", "exportando"];

/// States of a folder that is done with, until its `pedido.txt` is saved again.
const ACABADOS: [&str; 2] = ["listo", "error"];

/// What the drop box leaves in `ENTRADA` for the team to copy.
pub const PEDIDO_EJEMPLO: &str = "\
# Copia este archivo como pedido.txt en la carpeta del vídeo cuando hayas subido todo.
# Komunta empieza cuando la carpeta lleva un minuto sin cambios.
# Para repetir un vídeo (acabado o con error), vuelve a guardar su pedido.txt.
plantilla: automatica     # automatica | mensaje_a_camara | voz_en_off | entrevista | resumen_acto
idioma: auto              # idioma en que se habla: es | eu | auto
marca:                    # kit de marca (Ajustes › Montaje); opcional
formatos: vertical        # vertical, 16x9, 1x1 (separados por comas; el primero manda)
pedido:                   # lo que quieres, en tus palabras; opcional
";

/// A drop box folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Buzon {
    /// The folder with `ENTRADA` and `REVISAR` in it.
    pub raiz: PathBuf,
}

impl Buzon {
    /// The drop box at `raiz`.
    pub fn en(raiz: impl Into<PathBuf>) -> Buzon {
        Buzon { raiz: raiz.into() }
    }

    /// Where the team leaves the folders.
    pub fn entrada(&self) -> PathBuf {
        self.raiz.join("ENTRADA")
    }

    /// Where the videos come out.
    pub fn revisar(&self) -> PathBuf {
        self.raiz.join("REVISAR")
    }

    /// Both folders made, and the example request left where the team
    /// sees it.
    pub fn preparar(&self) -> io::Result<()> {
        std::fs::create_dir_all(self.entrada())?;
        std::fs::create_dir_all(self.revisar())?;
        let ejemplo = self.entrada().join("PEDIDO_EJEMPLO.txt");
        if !ejemplo.exists() {
            std::fs::write(ejemplo, PEDIDO_EJEMPLO)?;
        }
        Ok(())
    }

    /// The folders of `ENTRADA`, by name.
    fn carpetas(&self) -> Vec<PathBuf> {
        let mut carpetas: Vec<PathBuf> = std::fs::read_dir(self.entrada())
            .into_iter()
            .flatten()
            .flatten()
            .map(|entrada| entrada.path())
            .filter(|ruta| ruta.is_dir())
            .collect();
        carpetas.sort();
        carpetas
    }

    /// Folders left half done by a run that ended (a crash, the machine
    /// off) marked new again, so they are taken up. How many there were.
    pub fn reanudar_interrumpidos(&self) -> io::Result<usize> {
        let mut cuantos = 0;
        for carpeta in self.carpetas() {
            if EN_CURSO.contains(&estado_de(&carpeta).as_str()) {
                let mut extra = Map::new();
                extra.insert("aviso".into(), json!("Se reanuda una operación interrumpida"));
                estado::guardar(&carpeta, "nuevo", extra)?;
                cuantos += 1;
            }
        }
        Ok(cuantos)
    }

    /// The folders ready to be montaged at `ahora`, in name order: asked
    /// for, not being worked on or done with, and settled.
    pub fn pendientes(&self, ahora: SystemTime) -> Vec<PathBuf> {
        self.carpetas()
            .into_iter()
            .filter(|carpeta| lista(carpeta, ahora))
            .collect()
    }
}

/// Whether `carpeta` is to be montaged at `ahora`.
fn lista(carpeta: &Path, ahora: SystemTime) -> bool {
    let pedido = carpeta.join(PEDIDO);
    if !pedido.is_file() {
        return false;
    }
    let estado = estado_de(carpeta);
    if EN_CURSO.contains(&estado.as_str()) {
        return false;
    }
    // A finished folder is done with until its request is saved again.
    if ACABADOS.contains(&estado.as_str()) && !pedido_nuevo(carpeta) {
        return false;
    }
    ultimo_cambio(carpeta).is_none_or(|cambio| {
        ahora.duration_since(cambio).unwrap_or_default() >= ESTABLE
    })
}

/// The folder's state word; "nuevo" when it has none.
pub fn estado_de(carpeta: &Path) -> String {
    estado::leer(carpeta)["estado"]
        .as_str()
        .unwrap_or("nuevo")
        .to_owned()
}

/// Whether the request was saved after the folder last changed state.
fn pedido_nuevo(carpeta: &Path) -> bool {
    let cuando = |nombre: &str| std::fs::metadata(carpeta.join(nombre)).and_then(|m| m.modified());
    match (cuando(PEDIDO), cuando("estado.json")) {
        (Ok(pedido), Ok(estado)) => pedido > estado,
        _ => true,
    }
}

/// The latest change to any file under `carpeta` but its state.
fn ultimo_cambio(carpeta: &Path) -> Option<SystemTime> {
    let mut ultimo: Option<SystemTime> = None;
    let mut pendientes = vec![carpeta.to_path_buf()];
    while let Some(dir) = pendientes.pop() {
        for entrada in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let ruta = entrada.path();
            let Ok(meta) = entrada.metadata() else { continue };
            if meta.is_dir() {
                pendientes.push(ruta);
                continue;
            }
            let nombre = entrada.file_name();
            if nombre.to_string_lossy().starts_with("estado.json") {
                continue;
            }
            if let Ok(cambio) = meta.modified() {
                ultimo = Some(ultimo.map_or(cambio, |u| u.max(cambio)));
            }
        }
    }
    ultimo
}

/// What a folder's `pedido.txt` asks for. Every field may be left out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PedidoBuzon {
    /// The recipe's id; `None` is the automatic one.
    pub plantilla: Option<String>,
    /// "es" or "eu"; `None` lets the transcription tell.
    pub idioma: Option<String>,
    /// The brand kit's id.
    pub marca: Option<String>,
    /// The frames, the main one first; never empty.
    pub formatos: Vec<String>,
    /// What the team wants, in its words.
    pub peticion: String,
}

impl PedidoBuzon {
    /// The request in `carpeta`.
    pub fn de_carpeta(carpeta: &Path) -> io::Result<PedidoBuzon> {
        let bytes = std::fs::read(carpeta.join(PEDIDO))?;
        Ok(PedidoBuzon::leer(&String::from_utf8_lossy(&bytes)))
    }

    /// A request from its text: `clave: valor` lines, `#` comments.
    pub fn leer(texto: &str) -> PedidoBuzon {
        let mut pedido = PedidoBuzon::default();
        for linea in texto.lines() {
            let linea = linea.split('#').next().unwrap_or_default().trim();
            let Some((clave, valor)) = linea.split_once(':') else {
                continue;
            };
            let valor = valor.trim();
            match clave.trim().to_lowercase().as_str() {
                "plantilla" | "receta" => pedido.plantilla = plantilla(valor),
                "idioma" => pedido.idioma = idioma(valor),
                "marca" => pedido.marca = Some(valor.to_owned()).filter(|v| !v.is_empty()),
                "formatos" | "formato" => pedido.formatos = formatos(valor),
                "pedido" | "peticion" | "petición" => pedido.peticion = valor.to_owned(),
                _ => {}
            }
        }
        if pedido.formatos.is_empty() {
            pedido.formatos.push("vertical".to_owned());
        }
        pedido
    }
}

/// A recipe id, or `None` for the automatic one.
fn plantilla(valor: &str) -> Option<String> {
    let valor = valor.trim().to_lowercase();
    match valor.as_str() {
        "" | "auto" | "automatica" | "automática" => None,
        _ => Some(valor),
    }
}

/// "es" or "eu", or `None` to let the transcription tell.
fn idioma(valor: &str) -> Option<String> {
    match valor.trim().to_lowercase().as_str() {
        "es" | "castellano" | "español" | "espanol" => Some("es".to_owned()),
        "eu" | "euskera" | "euskara" => Some("eu".to_owned()),
        _ => None,
    }
}

/// The frames named, as the montage knows them, without repeats.
fn formatos(valor: &str) -> Vec<String> {
    let mut formatos: Vec<String> = Vec::new();
    for nombre in valor.split([',', ';', ' ']).filter(|n| !n.is_empty()) {
        let formato = match nombre.to_lowercase().as_str() {
            "vertical" | "9x16" | "9:16" | "reel" | "story" => "vertical",
            "16x9" | "16:9" | "horizontal" | "youtube" => "16x9",
            "1x1" | "1:1" | "cuadrado" => "1x1",
            _ => continue,
        };
        if !formatos.iter().any(|f| f == formato) {
            formatos.push(formato.to_owned());
        }
    }
    formatos
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buzon(nombre: &str) -> Buzon {
        let raiz = std::env::temp_dir().join(format!("komunta-buzon-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&raiz);
        let buzon = Buzon::en(raiz);
        buzon.preparar().unwrap();
        buzon
    }

    fn carpeta(buzon: &Buzon, nombre: &str, pedido: bool) -> PathBuf {
        let carpeta = buzon.entrada().join(nombre);
        std::fs::create_dir_all(&carpeta).unwrap();
        std::fs::write(carpeta.join("clip.mp4"), b"x").unwrap();
        if pedido {
            std::fs::write(carpeta.join(PEDIDO), "plantilla: entrevista\n").unwrap();
        }
        carpeta
    }

    fn luego() -> SystemTime {
        SystemTime::now() + ESTABLE + Duration::from_secs(1)
    }

    #[test]
    fn the_request_is_read_with_its_comments_and_defaults() {
        let pedido = PedidoBuzon::leer(
            "# un comentario\n\
             plantilla: Entrevista   # la de siempre\n\
             idioma: euskera\n\
             marca: andoain\n\
             formatos: 16:9, vertical, 16x9\n\
             pedido: Que dure 30 segundos\n\
             email: alguien@ejemplo.eus\n",
        );
        assert_eq!(pedido.plantilla.as_deref(), Some("entrevista"));
        assert_eq!(pedido.idioma.as_deref(), Some("eu"));
        assert_eq!(pedido.marca.as_deref(), Some("andoain"));
        assert_eq!(pedido.formatos, ["16x9", "vertical"]);
        assert_eq!(pedido.peticion, "Que dure 30 segundos");

        let vacio = PedidoBuzon::leer(PEDIDO_EJEMPLO);
        assert_eq!(vacio.plantilla, None);
        assert_eq!(vacio.idioma, None);
        assert_eq!(vacio.marca, None);
        assert_eq!(vacio.formatos, ["vertical"]);
        assert!(vacio.peticion.is_empty());
    }

    #[test]
    fn a_folder_waits_for_its_request_and_for_the_sync_to_settle() {
        let buzon = buzon("espera");
        let sin_pedido = carpeta(&buzon, "a_sin_pedido", false);
        let con_pedido = carpeta(&buzon, "b_con_pedido", true);
        assert!(buzon.pendientes(SystemTime::now()).is_empty(), "just written");
        assert_eq!(buzon.pendientes(luego()), [con_pedido]);
        assert!(sin_pedido.is_dir());
        // The example request is not a folder.
        assert!(buzon.entrada().join("PEDIDO_EJEMPLO.txt").is_file());
        let _ = std::fs::remove_dir_all(&buzon.raiz);
    }

    #[test]
    fn a_folder_being_worked_on_or_done_with_is_left_alone() {
        let buzon = buzon("estados");
        let carpeta = carpeta(&buzon, "video", true);
        estado::guardar(&carpeta, "analizando", Map::new()).unwrap();
        assert!(buzon.pendientes(luego()).is_empty());
        estado::guardar(&carpeta, "listo", Map::new()).unwrap();
        assert!(buzon.pendientes(luego()).is_empty());
        estado::guardar(&carpeta, "error", Map::new()).unwrap();
        assert!(buzon.pendientes(luego()).is_empty());
        let _ = std::fs::remove_dir_all(&buzon.raiz);
    }

    #[test]
    fn saving_the_request_again_asks_for_it_again() {
        let buzon = buzon("repetir");
        let carpeta = carpeta(&buzon, "video", true);
        estado::guardar(&carpeta, "error", Map::new()).unwrap();
        // Coarse clocks: make the request clearly newer than the state.
        std::thread::sleep(Duration::from_millis(1100));
        std::fs::write(carpeta.join(PEDIDO), "plantilla: entrevista\n").unwrap();
        assert_eq!(buzon.pendientes(luego()), [carpeta]);
        let _ = std::fs::remove_dir_all(&buzon.raiz);
    }

    #[test]
    fn an_interrupted_folder_is_taken_up_again() {
        let buzon = buzon("reanudar");
        let carpeta = carpeta(&buzon, "video", true);
        estado::guardar(&carpeta, "exportando", Map::new()).unwrap();
        assert_eq!(buzon.reanudar_interrumpidos().unwrap(), 1);
        assert_eq!(estado_de(&carpeta), "nuevo");
        assert_eq!(buzon.pendientes(luego()), [carpeta]);
        let _ = std::fs::remove_dir_all(&buzon.raiz);
    }
}
