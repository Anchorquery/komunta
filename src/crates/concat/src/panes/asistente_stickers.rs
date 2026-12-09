// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! The agent's stickers: a library of pictures with a transparent
//! background in `<datos>/stickers` - the team drops PNGs there, or the
//! agent makes one - and the tools to list them, set one over the video
//! with a pop ([`animacion::sticker`]), and make a new one with Gemini's
//! image model, drawn on green and keyed out here.

use std::path::{Path, PathBuf};
use std::time::Duration;

use analisis::descripcion::google::Gemini;
use animacion::movimiento::{self, Efecto};
use animacion::sticker::{self, Sitio};
use asistente::{Clase, Herramienta, Salida, Tipo};
use base64::Engine as _;
use concat_host::AppDirs;
use concat_project::Command;
use image::RgbaImage;
use montaje::llavero::{self, LlaveroSistema};
use serde_json::{Value, json};

use super::asistente_recetas::Lienzo;
use crate::panes::montaje::env_viejo_de;
use crate::prefs::Preferences;

const STICKER_LISTA: &str = "sticker_lista";
const STICKER_PONER: &str = "sticker_poner";
const STICKER_GENERAR: &str = "sticker_generar";

/// The pictures the library takes.
const EXTENSIONES: [&str; 3] = ["png", "webp", "gif"];

/// Gemini's image models, the newest first: one Google does not know or
/// has no quota for gives way to the next.
const MODELOS_IMAGEN: [&str; 2] = ["gemini-3-pro-image-preview", "gemini-2.5-flash-image"];

/// How long a picture may take to come.
const ESPERA: Duration = Duration::from_secs(120);

/// The tools, as the agent sees them.
pub fn herramientas() -> Vec<Herramienta> {
    vec![
        Herramienta::nueva(
            STICKER_LISTA,
            "Lista los stickers de la biblioteca (imágenes con fondo transparente: emojis, flechas, logos) \
             por su nombre, para ponerlos con sticker_poner.",
            json!({"type": "object", "properties": {}}),
            Clase::Lectura,
            "medios",
        ),
        Herramienta::nueva(
            STICKER_PONER,
            "Pone un sticker de la biblioteca encima del vídeo durante un momento, en un sitio del cuadro, \
             entrando con un «pop». Va en una pista nueva por encima de todo.",
            json!({
                "type": "object",
                "properties": {
                    "nombre": {"type": "string", "description": "el de sticker_lista"},
                    "tiempo": {"type": "number", "minimum": 0, "description": "segundo de la línea de tiempo en que aparece"},
                    "duracion": {"type": "number", "minimum": sticker::DURACION_MIN, "description": "segundos; 2 por defecto"},
                    "sitio": {"type": "string", "enum": Sitio::NOMBRES, "description": "arriba-derecha por defecto"},
                    "tamano": {
                        "type": "number", "minimum": sticker::TAMANO.0, "maximum": sticker::TAMANO.1,
                        "description": "parte del tamaño encajado en el cuadro; 0.3 por defecto"
                    }
                },
                "required": ["nombre", "tiempo"]
            }),
            Clase::Edicion,
            "medios",
        ),
        Herramienta::nueva(
            STICKER_GENERAR,
            "Crea un sticker nuevo con el modelo de imagen de Gemini (gasta de la clave de Google) y lo guarda en \
             la biblioteca con fondo transparente. Descríbelo en pocas palabras: qué es y su estilo. Después, \
             ponlo con sticker_poner.",
            json!({
                "type": "object",
                "properties": {
                    "descripcion": {"type": "string", "description": "qué dibujar, p. ej. «un corazón rojo brillante, estilo emoji»"},
                    "nombre": {"type": "string", "description": "con qué nombre guardarlo, sin extensión"}
                },
                "required": ["descripcion", "nombre"]
            }),
            Clase::Gasto,
            "medios",
        ),
    ]
}

/// Whether `nombre` is one of these tools.
pub fn es_de_stickers(nombre: &str) -> bool {
    [STICKER_LISTA, STICKER_PONER, STICKER_GENERAR].contains(&nombre)
}

/// What a call to approve will do, in the person's words.
pub fn detalle(nombre: &str, argumentos: &Value) -> Option<String> {
    (nombre == STICKER_GENERAR).then(|| {
        crate::i18n::tf(
            "asistente.approve.sticker",
            &[&argumentos["descripcion"].as_str().unwrap_or_default()],
        )
    })
}

/// Runs the tool `nombre` with `argumentos` on `lienzo`.
pub fn ejecutar(lienzo: &mut dyn Lienzo, nombre: &str, argumentos: &Value) -> Salida {
    let biblioteca = match Biblioteca::del_sistema() {
        Ok(biblioteca) => biblioteca,
        Err(motivo) => return Salida::mal(Tipo::Error, motivo),
    };
    let resultado = match nombre {
        STICKER_LISTA => Ok(json!({"stickers": biblioteca.nombres(), "carpeta": biblioteca.carpeta})),
        STICKER_PONER => poner(lienzo, &biblioteca, argumentos),
        STICKER_GENERAR => generar(&biblioteca, argumentos),
        otra => Err(format!("no hay ninguna herramienta «{otra}»")),
    };
    match resultado {
        Ok(valor) => Salida::bien(valor),
        Err(motivo) => Salida::mal(Tipo::Error, motivo),
    }
}

/// The library folder, and the key a new sticker is made with.
struct Biblioteca {
    carpeta: PathBuf,
    clave_google: Option<String>,
}

impl Biblioteca {
    /// The app's library, found the way the app finds its folders: the
    /// tools run on the agent's thread, with no window at hand.
    fn del_sistema() -> Result<Biblioteca, String> {
        let dirs = AppDirs::locate().map_err(|error| error.to_string())?;
        let prefs = Preferences::load(&dirs);
        let clave = llavero::clave(montaje::Proveedor::Google, &LlaveroSistema, &env_viejo_de(&prefs.montaje));
        Ok(Biblioteca {
            carpeta: carpeta(&dirs),
            clave_google: clave,
        })
    }

    /// The stickers' names, by name.
    fn nombres(&self) -> Vec<String> {
        archivos(&self.carpeta)
            .iter()
            .filter_map(|ruta| ruta.file_stem())
            .map(|nombre| nombre.to_string_lossy().into_owned())
            .collect()
    }
}

/// Where the stickers are kept.
pub fn carpeta(dirs: &AppDirs) -> PathBuf {
    dirs.data.join("stickers")
}

/// The pictures in `carpeta`, by name.
fn archivos(carpeta: &Path) -> Vec<PathBuf> {
    let mut archivos: Vec<PathBuf> = std::fs::read_dir(carpeta)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entrada| entrada.path())
        .filter(|ruta| {
            ruta.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| EXTENSIONES.contains(&e.to_lowercase().as_str()))
        })
        .collect();
    archivos.sort();
    archivos
}

/// The sticker named `nombre` in `carpeta`, its case aside.
fn buscar(carpeta: &Path, nombre: &str) -> Option<PathBuf> {
    let nombre = nombre.trim().to_lowercase();
    archivos(carpeta).into_iter().find(|ruta| {
        ruta.file_stem()
            .is_some_and(|stem| stem.to_string_lossy().to_lowercase() == nombre)
    })
}

/// A sticker over the video: brought into the bin, put on a lane of its
/// own above everything, sized, placed and popped in.
fn poner(lienzo: &mut dyn Lienzo, biblioteca: &Biblioteca, argumentos: &Value) -> Result<Value, String> {
    let nombre = argumentos["nombre"].as_str().ok_or("falta «nombre»: mira sticker_lista")?;
    let archivo = buscar(&biblioteca.carpeta, nombre).ok_or_else(|| {
        format!(
            "no hay ningún sticker «{nombre}»; los que hay: {}",
            biblioteca.nombres().join(", ")
        )
    })?;
    let tiempo = argumentos["tiempo"].as_f64().ok_or("falta «tiempo», en segundos")?;
    let duracion = argumentos["duracion"].as_f64().unwrap_or(2.0);
    let tamano = argumentos["tamano"].as_f64().unwrap_or(0.3);
    let sitio_nombre = argumentos["sitio"].as_str().unwrap_or("arriba-derecha");
    let sitio = Sitio::por_nombre(sitio_nombre)
        .ok_or_else(|| format!("«{sitio_nombre}» no es un sitio: {}", Sitio::NOMBRES.join(", ")))?;
    let medio = lienzo.importar(&archivo)?;
    let pista = lienzo
        .aplicar(Command::AddTrack { bottom: false })?
        .ok_or("no se pudo añadir una pista")?;
    let clip_id = lienzo
        .aplicar(Command::AddClip {
            media_id: medio,
            track_id: pista.clone(),
            start: tiempo,
            ripple: false,
        })?
        .ok_or("no se pudo poner el sticker")?;
    let clip = clip_de(lienzo, &clip_id)?;
    let comandos = sticker::colocar(&clip, duracion, tamano, sitio)?;
    lienzo.aplicar(Command::Batch { commands: comandos })?;
    let clip = clip_de(lienzo, &clip_id)?;
    let pop = movimiento::efecto(&clip, Efecto::Rebote, clip.start, clip.start + clip.duration, 1.0)?;
    lienzo.aplicar(Command::Batch { commands: pop })?;
    Ok(json!({"clipId": clip_id, "pista": pista, "desde": clip.start, "hasta": clip.start + clip.duration}))
}

fn clip_de(lienzo: &mut dyn Lienzo, id: &str) -> Result<concat_project::model::Clip, String> {
    lienzo
        .proyecto()?
        .active()
        .clip(id)
        .cloned()
        .ok_or_else(|| format!("el clip {id} ya no está en la línea de tiempo"))
}

/// A new sticker drawn by Gemini on green, the green keyed out, saved in
/// the library under the name asked for.
fn generar(biblioteca: &Biblioteca, argumentos: &Value) -> Result<Value, String> {
    let descripcion = argumentos["descripcion"].as_str().ok_or("falta «descripcion»")?.trim();
    if descripcion.is_empty() {
        return Err("falta «descripcion»".to_owned());
    }
    let nombre = nombre_de_archivo(argumentos["nombre"].as_str().unwrap_or(descripcion));
    let clave = biblioteca
        .clave_google
        .clone()
        .ok_or("no hay clave de Google: ponla en Ajustes › Montaje e IA")?;
    let dibujo = dibujar(&clave, descripcion)?;
    let mut imagen = image::load_from_memory(&dibujo)
        .map_err(|error| format!("Gemini no devolvió una imagen legible: {error}"))?
        .to_rgba8();
    quitar_verde(&mut imagen);
    let imagen = recortar(&imagen).ok_or("el sticker salió vacío al quitar el fondo")?;
    std::fs::create_dir_all(&biblioteca.carpeta)
        .map_err(|error| format!("no se pudo crear {}: {error}", biblioteca.carpeta.display()))?;
    let ruta = libre(&biblioteca.carpeta, &nombre);
    imagen
        .save(&ruta)
        .map_err(|error| format!("no se pudo guardar {}: {error}", ruta.display()))?;
    let guardado = ruta.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or(nombre);
    Ok(json!({"nombre": guardado, "archivo": ruta, "ancho": imagen.width(), "alto": imagen.height()}))
}

/// The picture Gemini draws for `descripcion`, as the file it sends.
fn dibujar(clave: &str, descripcion: &str) -> Result<Vec<u8>, String> {
    let gemini = Gemini::new(clave.to_owned(), ESPERA);
    let pedido = json!({
        "contents": [{"role": "user", "parts": [{"text": instruccion(descripcion)}]}],
        "generationConfig": {"responseModalities": ["IMAGE"]}
    });
    let mut ultimo = String::new();
    for modelo in MODELOS_IMAGEN {
        match gemini.pedir(modelo, &pedido) {
            Ok(respuesta) => match imagen_de(&respuesta) {
                Some(datos) => return Ok(datos),
                None => ultimo = format!("{modelo} no devolvió ninguna imagen"),
            },
            Err(fallo) => {
                ultimo = format!("{modelo}: {}", fallo.texto.chars().take(300).collect::<String>());
                log::warn!("asistente: sticker with {modelo} failed: {ultimo}");
            }
        }
    }
    Err(format!("no se pudo crear el sticker ({ultimo})"))
}

/// What the image model is asked to draw: the sticker alone, on a flat
/// green nothing else in it uses, so the green can be keyed out.
fn instruccion(descripcion: &str) -> String {
    format!(
        "Dibuja un sticker para vídeo: {descripcion}. Un solo objeto centrado, con un borde blanco \
         grueso alrededor, colores vivos, sin texto salvo que se pida. Fondo liso de verde croma puro \
         (#00FF00) que llegue a todos los bordes, sin sombras sobre el fondo y sin usar verde en el sticker."
    )
}

/// The first picture in a `generateContent` answer, decoded.
fn imagen_de(respuesta: &Value) -> Option<Vec<u8>> {
    respuesta["candidates"][0]["content"]["parts"]
        .as_array()?
        .iter()
        .find_map(|parte| parte["inlineData"]["data"].as_str())
        .and_then(|datos| base64::engine::general_purpose::STANDARD.decode(datos).ok())
}

/// The green screen made transparent: pixels far greener than red and
/// blue go, those at its edge go part of the way and lose their green
/// cast, so no green rim is left.
pub fn quitar_verde(imagen: &mut RgbaImage) {
    for pixel in imagen.pixels_mut() {
        let [r, g, b, a] = pixel.0;
        let resto = r.max(b);
        let exceso = i32::from(g) - i32::from(resto);
        if exceso <= 20 {
            continue;
        }
        let transparente = ((exceso - 20) as f32 / 60.0).min(1.0);
        let alfa = f32::from(a) * (1.0 - transparente);
        pixel.0 = [r, resto, b, alfa.round() as u8];
    }
}

/// The picture cut to what is not transparent; None when nothing is left.
pub fn recortar(imagen: &RgbaImage) -> Option<RgbaImage> {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for (x, y, pixel) in imagen.enumerate_pixels() {
        if pixel.0[3] > 8 {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
    }
    (x0 <= x1 && y0 <= y1)
        .then(|| image::imageops::crop_imm(imagen, x0, y0, x1 - x0 + 1, y1 - y0 + 1).to_image())
}

/// A name a file can have: letters, digits, `-` and `_`.
fn nombre_de_archivo(nombre: &str) -> String {
    let limpio: String = nombre
        .trim()
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' { c.to_lowercase().next().unwrap_or(c) } else { '_' })
        .collect();
    let limpio = limpio.trim_matches('_');
    if limpio.is_empty() { "sticker".to_owned() } else { limpio.chars().take(40).collect() }
}

/// `<carpeta>/<nombre>.png`, or the first `<nombre>-2.png`... not taken.
fn libre(carpeta: &Path, nombre: &str) -> PathBuf {
    let primero = carpeta.join(format!("{nombre}.png"));
    if !primero.exists() {
        return primero;
    }
    (2..)
        .map(|n| carpeta.join(format!("{nombre}-{n}.png")))
        .find(|ruta| !ruta.exists())
        .unwrap_or(primero)
}

#[cfg(test)]
mod tests {
    use image::Rgba;

    use super::*;

    #[test]
    fn the_green_goes_and_the_sticker_stays() {
        let mut imagen = RgbaImage::from_pixel(10, 10, Rgba([0, 255, 0, 255]));
        for x in 3..7 {
            for y in 4..6 {
                imagen.put_pixel(x, y, Rgba([220, 30, 40, 255]));
            }
        }
        // A rim pixel, half green: kept part of the way, its green gone.
        imagen.put_pixel(2, 4, Rgba([120, 170, 110, 255]));
        quitar_verde(&mut imagen);
        assert_eq!(imagen.get_pixel(0, 0).0[3], 0);
        assert_eq!(imagen.get_pixel(4, 4).0, [220, 30, 40, 255]);
        let borde = imagen.get_pixel(2, 4).0;
        assert!(borde[3] > 0 && borde[3] < 255, "{borde:?}");
        assert_eq!(borde[1], 120);
        let recortada = recortar(&imagen).unwrap();
        assert_eq!((recortada.width(), recortada.height()), (5, 2));
        assert!(recortar(&RgbaImage::from_pixel(4, 4, Rgba([0, 255, 0, 0]))).is_none());
    }

    #[test]
    fn the_library_lists_pictures_by_name_and_finds_them_in_any_case() {
        let carpeta = std::env::temp_dir().join(format!("komunta-stickers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&carpeta);
        std::fs::create_dir_all(&carpeta).unwrap();
        for nombre in ["Corazon.png", "flecha.webp", "notas.txt"] {
            std::fs::write(carpeta.join(nombre), b"x").unwrap();
        }
        let biblioteca = Biblioteca {
            carpeta: carpeta.clone(),
            clave_google: None,
        };
        assert_eq!(biblioteca.nombres(), ["Corazon", "flecha"]);
        assert_eq!(buscar(&carpeta, "corazon"), Some(carpeta.join("Corazon.png")));
        assert_eq!(buscar(&carpeta, "notas"), None);
        assert_eq!(libre(&carpeta, "flecha"), carpeta.join("flecha.png"));
        std::fs::write(carpeta.join("flecha.png"), b"x").unwrap();
        assert_eq!(libre(&carpeta, "flecha"), carpeta.join("flecha-2.png"));
        let _ = std::fs::remove_dir_all(&carpeta);
    }

    #[test]
    fn a_generated_sticker_gets_a_name_a_file_can_have() {
        assert_eq!(nombre_de_archivo("Corazón rojo!"), "corazón_rojo");
        assert_eq!(nombre_de_archivo("  ¿? "), "sticker");
    }

    #[test]
    fn the_picture_is_read_from_the_answer() {
        let datos = base64::engine::general_purpose::STANDARD.encode(b"png");
        let respuesta = json!({"candidates": [{"content": {"parts": [
            {"text": "Aquí está"},
            {"inlineData": {"mimeType": "image/png", "data": datos}}
        ]}}]});
        assert_eq!(imagen_de(&respuesta).as_deref(), Some(&b"png"[..]));
        assert_eq!(imagen_de(&json!({"candidates": []})), None);
    }
}
