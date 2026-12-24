// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! The agent's generative tools, family `generativa`: a video clip from
//! words or from a frame, a picture, a bigger picture or video, smoother
//! motion and a picture without its background - made on this computer
//! by ComfyUI (`crates/generativo`), and by Google's API only when the
//! call says so, which costs money and has a card of its own. What comes out lands in `<project>/generado` and is
//! brought into the project's media, so each call asks first, saying
//! where it will run.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use asistente::{Clase, Herramienta, Salida, Tipo};
use concat_api::Request;
use concat_mcp::Backend;
use concat_project::model::Project;
use generativo::{Config, Formato, Generador, Motor, Pedido};
use serde_json::{Value, json};

use super::asistente_ia;
use super::asistente_vivo::Vivo;

/// How the local AI is: ComfyUI, the card, the flows and what they lack.
pub const ESTADO: &str = "ia_local_estado";
/// A video clip from words, or from a frame or a picture and words.
pub const VIDEO: &str = "generar_video";
/// A picture from words.
pub const IMAGEN: &str = "generar_imagen";
/// A bigger picture or video.
pub const AMPLIAR: &str = "ampliar_resolucion";
/// Frames made between frames: smoother, or slow motion.
pub const INTERPOLAR: &str = "interpolar_fotogramas";
/// A picture without its background.
pub const FONDO: &str = "quitar_fondo_imagen";

/// Words read aloud by a voice on this computer.
pub const VOZ: &str = "voz_en_off";

const FAMILIA: &str = "generativa";

/// The longest side of a frame handed to a video model as its start.
const LADO_PARTIDA: u32 = 1280;

/// Whether `nombre` is one of these tools.
pub fn es_generativa(nombre: &str) -> bool {
    [ESTADO, VIDEO, IMAGEN, AMPLIAR, INTERPOLAR, FONDO, VOZ].contains(&nombre)
}

/// The tools, as the agent sees them.
pub fn herramientas() -> Vec<Herramienta> {
    let fuente = json!({
        "type": "object",
        "description": "de dónde sale: un clip de la línea de tiempo, un archivo, o (solo imágenes de partida) el fotograma de un segundo",
        "properties": {
            "clipId": {"type": "string"},
            "archivo": {"type": "string", "description": "ruta entera"},
            "tiempo": {"type": "number", "description": "segundo de la línea de tiempo"}
        }
    });
    let motor = json!({
        "type": "string",
        "enum": ["local", "google"],
        "description": "local por defecto. google cobra: solo si lo local ha fallado o la persona lo pide"
    });
    vec![
        Herramienta::nueva(
            ESTADO,
            "Dice cómo está la IA local: si ComfyUI está en marcha, su tarjeta y memoria, qué flujos hay \
             (vídeo, imagen, ampliar, interpolar, quitar fondo) con los modelos que les faltan, el modelo local \
             del agente y si hay respaldo por API. Míralo antes de generar si no sabes qué hay.",
            json!({"type": "object", "properties": {}}),
            Clase::Lectura,
            FAMILIA,
        ),
        Herramienta::nueva(
            VIDEO,
            "Genera un clip de vídeo con IA (Wan 2.2, en local) y lo trae a Medios del \
             proyecto; luego ponlo en la línea de tiempo con clip_add. De un texto, o de una imagen de partida y un \
             texto que diga cómo se mueve (imagen a vídeo: sirve el fotograma actual del proyecto). Escribe el prompt en \
             inglés, concreto: sujeto, acción, entorno, luz, plano y movimiento de cámara. De 1 a 5 s; tarda: unos 10 minutos por 2 s en una tarjeta de 12 GB.",
            json!({
                "type": "object",
                "properties": {
                    "prompt": {"type": "string", "description": "en inglés: sujeto, acción, entorno, luz, cámara"},
                    "negativo": {"type": "string", "description": "lo que no debe salir (opcional)"},
                    "segundos": {"type": "number", "minimum": 1, "maximum": 5, "description": "5 por defecto"},
                    "formato": {"type": "string", "enum": ["horizontal", "vertical", "cuadrado"], "description": "el del proyecto si no se dice"},
                    "partida": fuente,
                    "semilla": {"type": "integer", "description": "para repetir un resultado"},
                    "flujo": {"type": "string", "description": "id de un flujo concreto (ia_local_estado los lista)"},
                    "motor": motor
                },
                "required": ["prompt"]
            }),
            Clase::Archivo,
            FAMILIA,
        ),
        Herramienta::nueva(
            IMAGEN,
            "Genera una imagen con IA (en local) y la trae a Medios: un \
             fondo, un recurso, una portada, una imagen de partida para generar_video. Prompt en inglés y concreto; si \
             lleva texto escrito, ponlo entre comillas.",
            json!({
                "type": "object",
                "properties": {
                    "prompt": {"type": "string"},
                    "formato": {"type": "string", "enum": ["horizontal", "vertical", "cuadrado"]},
                    "semilla": {"type": "integer"},
                    "flujo": {"type": "string"},
                    "motor": motor
                },
                "required": ["prompt"]
            }),
            Clase::Archivo,
            FAMILIA,
        ),
        Herramienta::nueva(
            AMPLIAR,
            "Amplía una imagen o un vídeo con IA (Real-ESRGAN, en local) a 2× o 4× y trae el resultado a Medios. \
             Para material de poca resolución o un clip generado que se va a ver a pantalla completa.",
            json!({
                "type": "object",
                "properties": {
                    "fuente": fuente,
                    "factor": {"type": "number", "enum": [2, 4], "description": "2 por defecto"}
                },
                "required": ["fuente"]
            }),
            Clase::Archivo,
            FAMILIA,
        ),
        Herramienta::nueva(
            INTERPOLAR,
            "Inventa fotogramas entre los de un vídeo con IA (FILM, en local) y trae el resultado a Medios: más \
             fluido a la misma duración, o cámara lenta suave si camara_lenta es true.",
            json!({
                "type": "object",
                "properties": {
                    "fuente": fuente,
                    "multiplicador": {"type": "integer", "minimum": 2, "maximum": 8, "description": "2 por defecto"},
                    "camara_lenta": {"type": "boolean"}
                },
                "required": ["fuente"]
            }),
            Clase::Archivo,
            FAMILIA,
        ),
        Herramienta::nueva(
            FONDO,
            "Quita el fondo de una imagen con IA (BiRefNet, en local) y trae un PNG transparente a Medios: logos, \
             productos, personas para poner encima de otro plano. Para el vídeo de una persona ya está el recorte de \
             clip_mask, sin esto.",
            json!({
                "type": "object",
                "properties": {"fuente": fuente},
                "required": ["fuente"]
            }),
            Clase::Archivo,
            FAMILIA,
        ),
        Herramienta::nueva(
            VOZ,
            "Lee un texto en voz alta con una voz de este ordenador y trae el audio a Medios: una voz en off. \
             Devuelve su duración; ponlo en la línea de tiempo con clip_add. Escribe el texto como se dice: números, \
             siglas y abreviaturas en letra, y frases cortas. No imita la voz de nadie.",
            json!({
                "type": "object",
                "properties": {
                    "texto": {"type": "string"},
                    "idioma": {"type": "string", "enum": ["es", "eu", "en"], "description": "el del texto"},
                    "velocidad": {"type": "number", "minimum": 0.5, "maximum": 2, "description": "1 por defecto"}
                },
                "required": ["texto", "idioma"]
            }),
            Clase::Archivo,
            FAMILIA,
        ),
    ]
}

/// What a call to approve will do, in the person's words.
pub fn detalle(nombre: &str, argumentos: &Value) -> Option<String> {
    let texto = |clave: &str| argumentos[clave].as_str().unwrap_or_default().to_owned();
    let donde = match motor(argumentos) {
        Motor::Local => "en este ordenador, con ComfyUI",
        Motor::Google => "por la API de Google, con coste",
    };
    let que = match nombre {
        VIDEO => format!(
            "Generar un vídeo de {} s ({donde}) y traerlo a Medios: «{}»",
            argumentos["segundos"].as_f64().unwrap_or(5.0),
            recortar(&texto("prompt"))
        ),
        IMAGEN => format!(
            "Generar una imagen ({donde}) y traerla a Medios: «{}»",
            recortar(&texto("prompt"))
        ),
        AMPLIAR => format!(
            "Ampliar a {}× ({donde}) y traer el resultado a Medios",
            argumentos["factor"].as_f64().unwrap_or(2.0)
        ),
        INTERPOLAR => format!("Añadir fotogramas con IA ({donde}) y traer el resultado a Medios"),
        VOZ => format!(
            "Leer en voz alta en este ordenador y traer el audio a Medios: «{}»",
            recortar(&texto("texto"))
        ),
        FONDO => format!("Quitar el fondo de la imagen ({donde}) y traer el PNG a Medios"),
        _ => return None,
    };
    Some(que)
}

/// Runs the tool `nombre` on the project at `ruta` through `vivo`.
pub fn ejecutar(
    vivo: &mut Vivo,
    ruta: &str,
    nombre: &str,
    argumentos: &Value,
    parada: &AtomicBool,
) -> Salida {
    if nombre == VOZ {
        return leer(vivo, ruta, argumentos, parada);
    }
    let clave = vivo
        .en_ventana(|studio, _| Ok(asistente_ia::clave_google(studio)))
        .ok()
        .flatten();
    let generador = match generador(clave) {
        Ok(generador) => generador,
        Err(motivo) => return Salida::mal(Tipo::Error, motivo),
    };
    if nombre == ESTADO {
        return Salida::bien(generador.estado());
    }
    let destino = Path::new(ruta).join("generado");
    let pedido = match pedido(vivo, nombre, argumentos, &destino) {
        Ok(pedido) => pedido,
        Err(motivo) => return Salida::mal(Tipo::Error, motivo),
    };
    let hecho = match generador.generar(&pedido, motor(argumentos), &destino, parada, &|_| {}) {
        Ok(hecho) => hecho,
        Err(motivo) if motivo.starts_with("parado") => return Salida::mal(Tipo::Cancelado, motivo),
        Err(motivo) => {
            return Salida::mal(Tipo::Error, motivo)
                .con_sugerencia("mira ia_local_estado para ver qué falta, o díselo a la persona");
        }
    };
    let mut medios = Vec::new();
    let mut no_traidos = Vec::new();
    for archivo in &hecho.archivos {
        let pedido = Request::MediaImport {
            path: ruta.to_owned(),
            file: archivo.display().to_string(),
        };
        match vivo.call(pedido) {
            Ok(vista) => medios.push(json!({
                "archivo": archivo.display().to_string(),
                "mediaId": vista.get("createdId").or_else(|| vista.get("created_id")).cloned().unwrap_or(Value::Null),
            })),
            Err(error) => no_traidos.push(json!({"archivo": archivo.display().to_string(), "motivo": error.message})),
        }
    }
    Salida::bien(json!({
        "medios": medios,
        "no_traidos": no_traidos,
        "motor": hecho.motor,
        "modelo": hecho.modelo,
        "segundos_tardados": hecho.segundos.round(),
        "semilla": hecho.semilla,
        "siguiente": "para verlo en el vídeo, ponlo con clip_add (mediaId) y míralo con ver_fotograma",
    }))
}

/// The model and the voice that read `idioma`.
fn voz_de(idioma: &str) -> Option<(&'static str, i32)> {
    use concat_speech::tts;
    let modelo = match idioma {
        "es" => tts::DAVEFX_ID,
        "eu" => tts::MAIDER_ID,
        // Kokoro's Heart, its most natural voice.
        "en" => return Some(("kokoro-int8-multi-lang-v1_0", 3)),
        _ => return None,
    };
    tts::vits_voice(modelo).map(|voz| (modelo, voz))
}

/// Reads the call's words aloud into the project, and brings the sound
/// into its media.
fn leer(vivo: &mut Vivo, ruta: &str, argumentos: &Value, parada: &AtomicBool) -> Salida {
    let idioma = argumentos["idioma"].as_str().unwrap_or_default();
    let Some((modelo, voz)) = voz_de(idioma) else {
        return Salida::mal(Tipo::Error, "idioma tiene que ser es, eu o en".to_owned());
    };
    let habla = vivo.en_ventana(|studio, _| {
        Ok((studio.host.dirs.clone(), Arc::clone(&studio.host.speech)))
    });
    let (dirs, habla) = match habla {
        Ok(habla) => habla,
        Err(error) => return Salida::mal(Tipo::Error, error.message),
    };
    let hay = concat_speech::tts::Speech::status(&dirs)
        .is_ok_and(|estado| estado.models.iter().any(|m| m.id == modelo && m.downloaded));
    if !hay {
        return Salida::mal(Tipo::Error, format!("la voz en «{idioma}» no está instalada ({modelo})"))
            .con_sugerencia("dile a la persona que la instale en Ajustes, en el apartado de voces; no la descargues tú");
    }
    let pedido = concat_speech::tts::SpeakRequest {
        model_id: modelo.to_owned(),
        voice: voz,
        reference: None,
        text: argumentos["texto"].as_str().unwrap_or_default().to_owned(),
        speed: argumentos["velocidad"].as_f64().unwrap_or(1.0) as f32,
        pauses: None,
        steps: None,
        project: ruta.to_owned(),
    };
    // The read stops at its next sentence once the person stops the turn.
    let hablado = std::thread::scope(|hilos| {
        let lectura = hilos.spawn(|| habla.speak(&dirs, &pedido, |_| {}));
        let mut avisado = false;
        while !lectura.is_finished() {
            if parada.load(Ordering::Relaxed) && !avisado {
                habla.cancel();
                avisado = true;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        lectura
            .join()
            .unwrap_or_else(|_| Err("la lectura se ha interrumpido".to_owned()))
    });
    let hablado = match hablado {
        Ok(hablado) => hablado,
        Err(motivo) if parada.load(Ordering::Relaxed) => return Salida::mal(Tipo::Cancelado, motivo),
        Err(motivo) => return Salida::mal(Tipo::Error, motivo),
    };
    match vivo.call(Request::MediaImport {
        path: ruta.to_owned(),
        file: hablado.path.clone(),
    }) {
        Ok(vista) => Salida::bien(json!({
            "archivo": hablado.path,
            "mediaId": vista.get("createdId").or_else(|| vista.get("created_id")).cloned().unwrap_or(Value::Null),
            "segundos": (hablado.duration * 100.0).round() / 100.0,
            "siguiente": "ponlo en la línea de tiempo con clip_add (mediaId)",
        })),
        Err(error) => Salida::mal(Tipo::Error, error.message),
    }
}

/// Who a call wants it made by.
fn motor(argumentos: &Value) -> Motor {
    if argumentos["motor"] == "google" { Motor::Google } else { Motor::Local }
}

/// The generator, with `ia-local.json` and the team's flows.
pub(super) fn generador(clave_google: Option<String>) -> Result<Generador, String> {
    let datos = concat_host::dirs::AppDirs::locate()?.data;
    let ruta = Config::ruta(&datos);
    let config = Config::cargar(&ruta)?;
    let flujos = generativo::flujo::todos(Some(&Config::carpeta_flujos(&ruta)));
    Ok(Generador::new(config, flujos, clave_google))
}

/// The request a call makes: its sources found, a frame painted to a file
/// when the start is a second of the timeline.
fn pedido(
    vivo: &mut Vivo,
    nombre: &str,
    argumentos: &Value,
    destino: &Path,
) -> Result<Pedido, String> {
    let texto = |clave: &str| {
        argumentos[clave]
            .as_str()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
    };
    let semilla = argumentos["semilla"].as_u64();
    let flujo = texto("flujo");
    match nombre {
        VIDEO => {
            let prompt = texto("prompt").ok_or("falta el prompt")?;
            let proyecto = vivo.proyecto_abierto()?;
            let imagen = match &argumentos["partida"] {
                Value::Object(_) => {
                    Some(fuente(vivo, &proyecto, &argumentos["partida"], destino, true)?.0)
                }
                _ => None,
            };
            Ok(Pedido::Video {
                prompt,
                negativo: texto("negativo"),
                imagen,
                segundos: argumentos["segundos"].as_f64().unwrap_or(5.0),
                formato: formato(argumentos, &proyecto),
                semilla,
                flujo,
            })
        }
        IMAGEN => {
            let proyecto = vivo.proyecto_abierto()?;
            Ok(Pedido::Imagen {
                prompt: texto("prompt").ok_or("falta el prompt")?,
                formato: formato(argumentos, &proyecto),
                semilla,
                flujo,
            })
        }
        AMPLIAR | INTERPOLAR | FONDO => {
            let proyecto = vivo.proyecto_abierto()?;
            let (archivo, fps) = fuente(
                vivo,
                &proyecto,
                &argumentos["fuente"],
                destino,
                nombre == FONDO,
            )?;
            Ok(match nombre {
                AMPLIAR => Pedido::Ampliar {
                    medida: medida(&archivo),
                    archivo,
                    factor: if argumentos["factor"].as_f64() == Some(4.0) {
                        4.0
                    } else {
                        2.0
                    },
                },
                INTERPOLAR => Pedido::Interpolar {
                    archivo,
                    multiplicador: argumentos["multiplicador"]
                        .as_u64()
                        .unwrap_or(2)
                        .clamp(2, 8) as u32,
                    fps: fps.unwrap_or(24.0),
                    camara_lenta: argumentos["camara_lenta"].as_bool().unwrap_or(false),
                },
                _ => Pedido::QuitarFondo { archivo },
            })
        }
        otro => Err(format!("{otro} no genera nada")),
    }
}

/// The file a source names and its frame rate, if known: a clip's media,
/// a file, or (when `fotograma` is allowed) the frame at a second of the
/// timeline, painted into `destino`.
fn fuente(
    vivo: &mut Vivo,
    proyecto: &Project,
    fuente: &Value,
    destino: &Path,
    fotograma: bool,
) -> Result<(PathBuf, Option<f64>), String> {
    if let Some(id) = fuente["clipId"].as_str() {
        let clip = proyecto
            .active()
            .clip(id)
            .ok_or_else(|| format!("no hay ningún clip {id} en la línea de tiempo"))?;
        let medio = proyecto
            .media
            .iter()
            .find(|medio| medio.id == clip.media_id)
            .ok_or_else(|| format!("el clip {id} no tiene archivo detrás (¿es un título?)"))?;
        return Ok((PathBuf::from(&medio.path), medio.frame_rate));
    }
    if let Some(archivo) = fuente["archivo"].as_str() {
        let ruta = PathBuf::from(archivo.trim());
        if !ruta.is_file() {
            return Err(format!("no existe {}", ruta.display()));
        }
        let fps = proyecto
            .media
            .iter()
            .find(|medio| Path::new(&medio.path) == ruta)
            .and_then(|medio| medio.frame_rate)
            .or_else(|| {
                concat_host::media::probe(archivo)
                    .ok()
                    .and_then(|info| info.video.map(|video| video.frame_rate))
            });
        return Ok((ruta, fps));
    }
    if let Some(tiempo) = fuente["tiempo"].as_f64().filter(|_| fotograma) {
        std::fs::create_dir_all(destino)
            .map_err(|error| format!("no se puede crear {}: {error}", destino.display()))?;
        let ruta =
            generativo::comfy::libre(destino, &format!("fotograma_{:.0}ms.png", tiempo * 1000.0));
        vivo.fotograma_a_archivo(tiempo, LADO_PARTIDA, &ruta)?;
        return Ok((ruta, None));
    }
    Err(if fotograma {
        "di de dónde sale: clipId, archivo o tiempo".into()
    } else {
        "di de dónde sale: clipId o archivo".into()
    })
}

/// How a video is, so that a long one is enlarged in stretches; None for
/// a picture, or what cannot be read.
fn medida(archivo: &Path) -> Option<generativo::Medida> {
    let info = concat_host::media::probe(&archivo.to_string_lossy()).ok()?;
    let video = info.video?;
    Some(generativo::Medida {
        ancho: video.width,
        alto: video.height,
        fps: video.frame_rate,
        segundos: info.duration?,
        audio: info.audio.is_some(),
    })
}

/// The frame a call asks for, or the project's own.
fn formato(argumentos: &Value, proyecto: &Project) -> Formato {
    if let Some(nombre) = argumentos["formato"].as_str() {
        return Formato::desde(nombre);
    }
    let video = &proyecto.active().video;
    match video.width.cmp(&video.height) {
        std::cmp::Ordering::Less => Formato::Vertical,
        std::cmp::Ordering::Equal => Formato::Cuadrado,
        std::cmp::Ordering::Greater => Formato::Horizontal,
    }
}

fn recortar(texto: &str) -> String {
    const MAXIMO: usize = 120;
    if texto.chars().count() <= MAXIMO {
        return texto.to_owned();
    }
    format!("{}…", texto.chars().take(MAXIMO).collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_is_of_the_family_and_what_writes_asks_first() {
        let herramientas = herramientas();
        assert_eq!(herramientas.len(), 7);
        for herramienta in &herramientas {
            assert!(es_generativa(&herramienta.nombre));
            assert_eq!(herramienta.familia, FAMILIA);
            assert_eq!(
                herramienta.clase.pide_aprobacion(),
                herramienta.nombre != ESTADO,
                "{}",
                herramienta.nombre
            );
        }
        assert!(!es_generativa("clip_add"));
    }

    #[test]
    fn the_approval_says_what_and_where() {
        let texto = detalle(VIDEO, &json!({"prompt": "a lighthouse", "segundos": 3})).unwrap();
        assert!(
            texto.contains("3 s") && texto.contains("a lighthouse"),
            "{texto}"
        );
        assert!(texto.contains("ComfyUI") && !texto.contains("Google"), "{texto}");
        let texto = detalle(VIDEO, &json!({"prompt": "x", "motor": "google"})).unwrap();
        assert!(texto.contains("Google, con coste"), "{texto}");
        assert!(
            detalle(AMPLIAR, &json!({"factor": 4}))
                .unwrap()
                .contains("4×")
        );
        assert!(detalle("clip_add", &json!({})).is_none());
    }

    #[test]
    fn a_long_prompt_is_cut_for_the_card() {
        let largo = "a".repeat(300);
        assert_eq!(recortar(&largo).chars().count(), 121);
        assert_eq!(recortar("corto"), "corto");
    }
}
