//! Brand templates as the app's editor shows them: a kit's `kit.yaml` read
//! into the fields a person changes - name, the four caption faces and
//! sizes, the two colours, the opening and closing cards, how long a
//! picture card stays and whether the cards fade, the warm flare and the
//! music - and written back over the same file, the keys it does not know
//! left as they were. Files the person picks are copied into the kit's
//! folder, so a kit is a folder that can be passed on whole.

use std::path::{Path, PathBuf};

use serde_yaml::{Mapping, Value};

use crate::Error;
use crate::kit::{DURACION_IMAGEN, EXTENSIONES_TARJETA};

/// The four caption looks, in the order the editor lists them.
pub const ESTILOS: [&str; 4] = ["normal", "enfasis", "clave", "gigante"];

/// The kit's default faces and sizes, in [`ESTILOS`] order: the engine's.
const POR_DEFECTO: [(&str, f64); 4] = [
    ("Montserrat Extra Bold", 54.0),
    ("Bebas Neue", 72.0),
    ("Montserrat Extra Bold", 80.0),
    ("Bebas Neue", 300.0),
];

/// One caption look: the face by the name the kit writes, and its size in
/// kit pixels (on 720×1280).
#[derive(Clone, Debug, PartialEq)]
pub struct Letra {
    /// The face, as `kit.yaml` names it.
    pub fuente: String,
    /// Its size in kit pixels.
    pub tam: f64,
}

/// Where a picked file goes in the kit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hueco {
    /// The opening card, every frame's.
    Apertura,
    /// The closing card, every frame's.
    Cierre,
    /// The background music.
    Musica,
    /// A font file, for the faces' lists.
    Fuente,
}

/// A brand kit as the editor has it.
#[derive(Clone, Debug, PartialEq)]
pub struct Plantilla {
    /// The kit's folder name under `marcas`.
    pub id: String,
    /// What the team calls it.
    pub nombre: String,
    /// The looks, in [`ESTILOS`] order.
    pub letras: [Letra; 4],
    /// The captions' fill, `#rrggbb`.
    pub color: String,
    /// Their outline, `#rrggbb`.
    pub borde: String,
    /// The opening card, a file name inside the kit's folder.
    pub apertura: Option<String>,
    /// The closing card, likewise.
    pub cierre: Option<String>,
    /// The kit's music, likewise.
    pub musica: Option<String>,
    /// Seconds a card that is a picture stays on.
    pub duracion_imagen: f64,
    /// The cards fade in from black.
    pub fundido: bool,
    /// The warm flare, `0..=1`; None leaves it to Settings.
    pub destello: Option<f64>,
    /// The music's level under the voice.
    pub volumen_musica: f64,
}

impl Plantilla {
    /// A new kit named `nombre`, with the engine's looks, in a folder no
    /// kit in `marcas` has.
    pub fn nueva(marcas: &Path, nombre: &str) -> Plantilla {
        let base = carpeta_de(nombre);
        let id = std::iter::once(base.clone())
            .chain((2..).map(|n| format!("{base}-{n}")))
            .find(|id| !marcas.join(id).exists())
            .expect("an unused name");
        Plantilla {
            id,
            nombre: nombre.trim().to_owned(),
            letras: POR_DEFECTO.map(|(fuente, tam)| Letra {
                fuente: fuente.to_owned(),
                tam,
            }),
            color: "#FFFFFF".to_owned(),
            borde: "#000000".to_owned(),
            apertura: None,
            cierre: None,
            musica: None,
            duracion_imagen: DURACION_IMAGEN,
            fundido: true,
            destello: None,
            volumen_musica: 0.16,
        }
    }

    /// Moves a kit not yet saved to the folder its name gives, the files
    /// already copied into it with it: a new kit's folder is made under
    /// the name it starts with, before its own is typed.
    pub fn a_su_carpeta(&mut self, marcas: &Path) -> Result<(), Error> {
        let base = carpeta_de(&self.nombre);
        let ya = self.id == base
            || self
                .id
                .strip_prefix(&base)
                .and_then(|resto| resto.strip_prefix('-'))
                .is_some_and(|n| n.parse::<u32>().is_ok());
        if ya {
            return Ok(());
        }
        let nueva = Plantilla::nueva(marcas, &self.nombre).id;
        let antes = marcas.join(&self.id);
        if antes.exists() {
            let despues = marcas.join(&nueva);
            std::fs::rename(&antes, &despues).map_err(|e| Error::Escribir(despues, e))?;
        }
        self.id = nueva;
        Ok(())
    }

    /// The kit `id` in `marcas`, as its `kit.yaml` has it.
    pub fn leer(marcas: &Path, id: &str) -> Result<Plantilla, Error> {
        let ruta = marcas.join(id).join("kit.yaml");
        let yaml = leer_yaml(&ruta)?;
        let mut plantilla = Plantilla::nueva(Path::new(""), id);
        plantilla.id = id.to_owned();
        let texto = |clave: &str| yaml.get(clave).and_then(Value::as_str).map(str::to_owned);
        let numero = |clave: &str| yaml.get(clave).and_then(Value::as_f64);
        plantilla.nombre = texto("nombre").unwrap_or_else(|| id.to_owned());
        if let Some(letras) = yaml.get("texto").and_then(Value::as_mapping) {
            for (n, estilo) in ESTILOS.iter().enumerate() {
                let Some(look) = letras.get(*estilo) else {
                    continue;
                };
                if let Some(fuente) = look.get("fuente").and_then(Value::as_str) {
                    plantilla.letras[n].fuente = fuente.to_owned();
                }
                if let Some(tam) = look.get("tam").and_then(Value::as_f64) {
                    plantilla.letras[n].tam = tam;
                }
            }
            for (clave, campo) in [
                ("color", &mut plantilla.color),
                ("borde", &mut plantilla.borde),
            ] {
                if let Some(valor) = letras.get(clave).and_then(Value::as_str) {
                    *campo = valor.to_owned();
                }
            }
        }
        plantilla.apertura = texto("apertura");
        plantilla.cierre = texto("cierre");
        plantilla.musica = texto("musica");
        plantilla.duracion_imagen = numero("duracion_imagen").unwrap_or(DURACION_IMAGEN);
        plantilla.fundido = yaml.get("fundido").and_then(Value::as_bool).unwrap_or(true);
        plantilla.destello = numero("destello");
        plantilla.volumen_musica = numero("volumen_musica").unwrap_or(0.16);
        Ok(plantilla)
    }

    /// Writes the kit into `marcas/<id>/kit.yaml`, the folder made when it
    /// is new; the keys the editor does not know stay as the file had them.
    pub fn guardar(&self, marcas: &Path) -> Result<(), Error> {
        let carpeta = marcas.join(&self.id);
        std::fs::create_dir_all(&carpeta).map_err(|e| Error::Escribir(carpeta.clone(), e))?;
        let ruta = carpeta.join("kit.yaml");
        let mut yaml = if ruta.is_file() {
            leer_yaml(&ruta)?
        } else {
            Mapping::new()
        };
        let cadena = |s: &str| Value::String(s.to_owned());
        let opcional = |s: &Option<String>| s.as_deref().map_or(Value::Null, cadena);
        yaml.insert(cadena("nombre"), cadena(self.nombre.trim()));
        let mut texto = yaml
            .get("texto")
            .and_then(Value::as_mapping)
            .cloned()
            .unwrap_or_default();
        for (estilo, letra) in ESTILOS.iter().zip(&self.letras) {
            let mut look = Mapping::new();
            look.insert(cadena("fuente"), cadena(&letra.fuente));
            look.insert(cadena("tam"), Value::from(letra.tam.round()));
            texto.insert(cadena(estilo), Value::Mapping(look));
        }
        texto.insert(cadena("color"), cadena(&self.color));
        texto.insert(cadena("borde"), cadena(&self.borde));
        yaml.insert(cadena("texto"), Value::Mapping(texto));
        yaml.insert(cadena("apertura"), opcional(&self.apertura));
        yaml.insert(cadena("cierre"), opcional(&self.cierre));
        yaml.insert(cadena("duracion_imagen"), Value::from(self.duracion_imagen));
        yaml.insert(cadena("fundido"), Value::Bool(self.fundido));
        yaml.insert(
            cadena("destello"),
            self.destello.map_or(Value::Null, Value::from),
        );
        yaml.insert(cadena("musica"), opcional(&self.musica));
        yaml.insert(cadena("volumen_musica"), Value::from(self.volumen_musica));
        let escrito = serde_yaml::to_string(&Value::Mapping(yaml))
            .map_err(|e| Error::Kit(ruta.clone(), e.to_string()))?;
        std::fs::write(&ruta, escrito).map_err(|e| Error::Escribir(ruta, e))
    }

    /// Copies `origen` into the kit's folder for `hueco` and points the kit
    /// at it: a card as "apertura.png" or "cierre.mp4", the music as
    /// "musica.mp3", a font into its `fuentes`. The kit is saved first, so
    /// its folder is there.
    pub fn importar(&mut self, marcas: &Path, hueco: Hueco, origen: &Path) -> Result<(), Error> {
        let ext = origen
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_lowercase)
            .unwrap_or_default();
        let carpeta = marcas.join(&self.id);
        let (destino, nombre) = match hueco {
            Hueco::Apertura | Hueco::Cierre if !EXTENSIONES_TARJETA.contains(&ext.as_str()) => {
                return Err(Error::Kit(origen.to_path_buf(), "no es un vídeo ni una imagen".into()));
            }
            Hueco::Apertura => (carpeta.clone(), format!("apertura.{ext}")),
            Hueco::Cierre => (carpeta.clone(), format!("cierre.{ext}")),
            Hueco::Musica => (carpeta.clone(), format!("musica.{ext}")),
            Hueco::Fuente if !matches!(ext.as_str(), "ttf" | "otf") => {
                return Err(Error::Kit(origen.to_path_buf(), "no es una fuente .ttf u .otf".into()));
            }
            Hueco::Fuente => (
                carpeta.join("fuentes"),
                origen
                    .file_name()
                    .map_or_else(|| format!("fuente.{ext}"), |n| n.to_string_lossy().into_owned()),
            ),
        };
        std::fs::create_dir_all(&destino).map_err(|e| Error::Escribir(destino.clone(), e))?;
        let ruta = destino.join(&nombre);
        if hueco != Hueco::Fuente {
            // The card or music it replaces, under another extension.
            let viejo = match hueco {
                Hueco::Apertura => self.apertura.take(),
                Hueco::Cierre => self.cierre.take(),
                _ => self.musica.take(),
            };
            if let Some(viejo) = viejo.filter(|v| *v != nombre && !v.contains(['/', '\\'])) {
                std::fs::remove_file(carpeta.join(viejo)).ok();
            }
        }
        if origen != ruta {
            std::fs::copy(origen, &ruta).map_err(|e| Error::Escribir(ruta.clone(), e))?;
        }
        match hueco {
            Hueco::Apertura => self.apertura = Some(nombre),
            Hueco::Cierre => self.cierre = Some(nombre),
            Hueco::Musica => self.musica = Some(nombre),
            Hueco::Fuente => {}
        }
        Ok(())
    }

    /// The kit's file in `hueco`, as a path, when it has one.
    pub fn archivo(&self, marcas: &Path, hueco: Hueco) -> Option<PathBuf> {
        let nombre = match hueco {
            Hueco::Apertura => self.apertura.as_ref(),
            Hueco::Cierre => self.cierre.as_ref(),
            Hueco::Musica => self.musica.as_ref(),
            Hueco::Fuente => None,
        }?;
        Some(marcas.join(&self.id).join(nombre))
    }
}

/// The name a kit goes by in a list: its `nombre`, or its folder's when
/// the kit has none or cannot be read.
pub fn nombre_visible(marcas: &Path, id: &str) -> String {
    leer_yaml(&marcas.join(id).join("kit.yaml"))
        .ok()
        .and_then(|yaml| {
            yaml.get("nombre")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| id.to_owned())
}

/// A folder name for a kit called `nombre`: lower case, letters and digits,
/// words joined by a hyphen; "marca" when nothing is left.
fn carpeta_de(nombre: &str) -> String {
    let mut id = String::new();
    for c in nombre.trim().to_lowercase().chars() {
        let c = match c {
            'á' | 'à' | 'ä' => 'a',
            'é' | 'è' | 'ë' => 'e',
            'í' | 'ì' | 'ï' => 'i',
            'ó' | 'ò' | 'ö' => 'o',
            'ú' | 'ù' | 'ü' => 'u',
            'ñ' => 'n',
            c => c,
        };
        if c.is_ascii_alphanumeric() {
            id.push(c);
        } else if !id.is_empty() && !id.ends_with('-') {
            id.push('-');
        }
    }
    let id = id.trim_end_matches('-');
    if id.is_empty() || id.starts_with('_') {
        "marca".to_owned()
    } else {
        id.to_owned()
    }
}

fn leer_yaml(ruta: &Path) -> Result<Mapping, Error> {
    let texto = std::fs::read_to_string(ruta).map_err(|e| Error::Leer(ruta.to_path_buf(), e))?;
    match serde_yaml::from_str::<Value>(&texto) {
        Ok(Value::Mapping(yaml)) => Ok(yaml),
        Ok(Value::Null) => Ok(Mapping::new()),
        Ok(_) => Err(Error::Kit(ruta.to_path_buf(), "no es una lista de claves".into())),
        Err(e) => Err(Error::Kit(ruta.to_path_buf(), e.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kit::Kit;

    fn marcas(nombre: &str) -> PathBuf {
        let marcas = std::env::temp_dir().join(format!("plantilla-{nombre}-{}", std::process::id()));
        std::fs::remove_dir_all(&marcas).ok();
        std::fs::create_dir_all(&marcas).unwrap();
        marcas
    }

    #[test]
    fn a_name_makes_a_folder() {
        assert_eq!(carpeta_de("Ayuntamiento de Andoain"), "ayuntamiento-de-andoain");
        assert_eq!(carpeta_de("  Ñandú · 2026 "), "nandu-2026");
        assert_eq!(carpeta_de("…"), "marca");
    }

    /// A new kit takes its folder from the name typed, with what it holds.
    #[test]
    fn a_new_kit_moves_to_its_name() {
        let marcas = std::env::temp_dir().join(format!("komunta-plantilla-{}", std::process::id()));
        std::fs::remove_dir_all(&marcas).ok();
        std::fs::create_dir_all(marcas.join("ayuntamiento")).unwrap();
        let mut kit = Plantilla::nueva(&marcas, "Plantilla nueva");
        std::fs::create_dir_all(marcas.join(&kit.id)).unwrap();
        std::fs::write(marcas.join(&kit.id).join("apertura.png"), b"png").unwrap();
        kit.nombre = "Ayuntamiento".to_owned();
        kit.a_su_carpeta(&marcas).unwrap();
        assert_eq!(kit.id, "ayuntamiento-2");
        assert!(marcas.join("ayuntamiento-2").join("apertura.png").is_file());
        assert!(!marcas.join("plantilla-nueva").exists());
        kit.a_su_carpeta(&marcas).unwrap();
        assert_eq!(kit.id, "ayuntamiento-2");
        std::fs::remove_dir_all(&marcas).ok();
    }

    #[test]
    fn a_kit_is_listed_by_its_own_name() {
        let marcas = marcas("lista");
        let mut plantilla = Plantilla::nueva(&marcas, "Plantilla nueva");
        plantilla.nombre = "Fiesta de verano".into();
        plantilla.guardar(&marcas).unwrap();
        assert_eq!(nombre_visible(&marcas, &plantilla.id), "Fiesta de verano");
        assert_eq!(nombre_visible(&marcas, "no-existe"), "no-existe");
        std::fs::remove_dir_all(&marcas).ok();
    }

    #[test]
    fn a_new_kit_does_not_take_a_folder_in_use() {
        let marcas = marcas("nueva");
        std::fs::create_dir_all(marcas.join("fiesta")).unwrap();
        assert_eq!(Plantilla::nueva(&marcas, "Fiesta").id, "fiesta-2");
        std::fs::remove_dir_all(&marcas).ok();
    }

    #[test]
    fn a_saved_kit_loads_as_the_engine_reads_it() {
        let marcas = marcas("guardar");
        let mut plantilla = Plantilla::nueva(&marcas, "Fiesta");
        plantilla.letras[0].fuente = "Arial Black".into();
        plantilla.letras[1].tam = 90.0;
        plantilla.color = "#FFD700".into();
        plantilla.fundido = false;
        plantilla.duracion_imagen = 3.0;
        plantilla.guardar(&marcas).unwrap();
        let tarjeta = marcas.join("logo.png");
        std::fs::write(&tarjeta, b"png").unwrap();
        plantilla.importar(&marcas, Hueco::Apertura, &tarjeta).unwrap();
        plantilla.guardar(&marcas).unwrap();

        assert_eq!(Plantilla::leer(&marcas, &plantilla.id).unwrap(), plantilla);
        let kit = Kit::cargar(&marcas, &plantilla.id, 0.0).unwrap();
        assert_eq!(kit.nombre, "Fiesta");
        assert_eq!(kit.texto.normal.familia, "Arial Black");
        assert_eq!(kit.texto.enfasis.tam, 90.0);
        assert_eq!(kit.texto.color, "#ffd700");
        assert_eq!(
            kit.apertura("16x9"),
            Some(marcas.join("fiesta").join("apertura.png").as_path())
        );
        assert!(!kit.fundido);
        std::fs::remove_dir_all(&marcas).ok();
    }

    #[test]
    fn saving_keeps_the_keys_the_editor_does_not_know() {
        let marcas = marcas("claves");
        std::fs::create_dir_all(marcas.join("vieja")).unwrap();
        std::fs::write(
            marcas.join("vieja").join("kit.yaml"),
            "nombre: Vieja\ndescripcion: La de siempre\ntexto:\n  normal: {fuente: Bebas Neue, tam: 50}\n",
        )
        .unwrap();
        let mut plantilla = Plantilla::leer(&marcas, "vieja").unwrap();
        assert_eq!(plantilla.letras[0].fuente, "Bebas Neue");
        assert_eq!(plantilla.letras[2].fuente, "Montserrat Extra Bold");
        plantilla.nombre = "Nueva".into();
        plantilla.guardar(&marcas).unwrap();
        let escrito = std::fs::read_to_string(marcas.join("vieja").join("kit.yaml")).unwrap();
        assert!(escrito.contains("descripcion: La de siempre"), "{escrito}");
        assert!(escrito.contains("nombre: Nueva"));
        std::fs::remove_dir_all(&marcas).ok();
    }

    #[test]
    fn a_card_must_be_a_picture_or_a_video() {
        let marcas = marcas("tarjeta");
        let mut plantilla = Plantilla::nueva(&marcas, "Prueba");
        let texto = marcas.join("notas.txt");
        std::fs::write(&texto, b"x").unwrap();
        assert!(plantilla.importar(&marcas, Hueco::Cierre, &texto).is_err());
        assert_eq!(plantilla.cierre, None);
        std::fs::remove_dir_all(&marcas).ok();
    }
}
