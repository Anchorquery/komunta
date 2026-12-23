// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! El respaldo por API: Google, con la misma clave que ya usa Komunta para
//! el montaje y el agente. Solo se llama cuando lo local no puede (ComfyUI
//! apagado o sin el modelo) y el agente lo trata como gasto: pide permiso.
//!
//! - Vídeo: Gemini Omni (`gemini-omni-1.2-flash` por defecto) por la API
//!   Interactions, de 3 a 15 s, 16:9 o 9:16. Sin capa gratuita.
//! - Imagen: Nano Banana (`gemini-nano-banana-3` por defecto) por
//!   `generateContent` con `responseModalities: IMAGE`.
//!
//! Los modelos se cambian en `ia-local.json` (`respaldo`), porque Google
//! los renueva a menudo.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine;
use serde_json::{Value, json};

const BASE: &str = "https://generativelanguage.googleapis.com/v1beta";

/// Lo que más tarda Google en devolver un vídeo.
const ESPERA_VIDEO: Duration = Duration::from_secs(600);

/// Lo que más tarda en devolver una imagen.
const ESPERA_IMAGEN: Duration = Duration::from_secs(180);

/// El cuerpo de un pedido de vídeo a Gemini Omni.
pub fn cuerpo_video(
    modelo: &str,
    prompt: &str,
    imagen: Option<(&str, &[u8])>,
    segundos: f64,
    vertical: bool,
) -> Value {
    let duracion = segundos.round().clamp(3.0, 15.0) as u32;
    let entrada = match imagen {
        Some((mime, datos)) => json!([
            {"type": "image", "mime_type": mime, "data": base64::engine::general_purpose::STANDARD.encode(datos)},
            {"type": "text", "text": prompt}
        ]),
        None => json!(prompt),
    };
    json!({
        "model": modelo,
        "input": entrada,
        "response_format": {
            "type": "video",
            "duration": duracion,
            "aspect_ratio": if vertical { "9:16" } else { "16:9" },
            "resolution": "720p"
        }
    })
}

/// El cuerpo de un pedido de imagen a Nano Banana.
pub fn cuerpo_imagen(prompt: &str, aspecto: &str) -> Value {
    json!({
        "contents": [{"parts": [{"text": prompt}]}],
        "generationConfig": {
            "responseModalities": ["TEXT", "IMAGE"],
            "imageConfig": {"aspectRatio": aspecto}
        }
    })
}

/// Lo que trae una respuesta: los bytes o dónde bajarlos.
#[derive(Debug, PartialEq, Eq)]
pub enum Medio {
    /// Los bytes, ya decodificados, y su tipo.
    Datos(Vec<u8>, String),
    /// Una dirección de la que bajarlo con la clave.
    Uri(String),
}

/// El vídeo de una respuesta de Interactions: el primer elemento con
/// `type: video` que tenga `data` o `uri`, esté donde esté (la forma de
/// `steps` ha cambiado entre versiones).
pub fn buscar_video(respuesta: &Value) -> Option<Medio> {
    match respuesta {
        Value::Object(mapa) => {
            if mapa.get("type").and_then(Value::as_str) == Some("video") {
                if let Some(datos) = mapa.get("data").and_then(Value::as_str) {
                    let mime = mapa
                        .get("mime_type")
                        .and_then(Value::as_str)
                        .unwrap_or("video/mp4");
                    return base64::engine::general_purpose::STANDARD
                        .decode(datos)
                        .ok()
                        .map(|bytes| Medio::Datos(bytes, mime.to_owned()));
                }
                if let Some(uri) = mapa.get("uri").and_then(Value::as_str) {
                    return Some(Medio::Uri(uri.to_owned()));
                }
            }
            mapa.values().find_map(buscar_video)
        }
        Value::Array(lista) => lista.iter().find_map(buscar_video),
        _ => None,
    }
}

/// La imagen de una respuesta de `generateContent`: la primera parte con
/// `inlineData` que no sea un pensamiento.
pub fn buscar_imagen(respuesta: &Value) -> Option<Medio> {
    respuesta["candidates"]
        .as_array()?
        .iter()
        .flat_map(|candidato| {
            candidato["content"]["parts"]
                .as_array()
                .into_iter()
                .flatten()
        })
        .filter(|parte| parte["thought"] != true)
        .find_map(|parte| {
            let datos = parte["inlineData"]["data"].as_str()?;
            let mime = parte["inlineData"]["mimeType"]
                .as_str()
                .unwrap_or("image/png");
            base64::engine::general_purpose::STANDARD
                .decode(datos)
                .ok()
                .map(|bytes| Medio::Datos(bytes, mime.to_owned()))
        })
}

/// Pide un vídeo a Google y lo deja en `destino` con el nombre `base`.
pub fn video(
    clave: &str,
    modelo: &str,
    prompt: &str,
    imagen: Option<&Path>,
    segundos: f64,
    vertical: bool,
    destino: &Path,
    base: &str,
) -> Result<PathBuf, String> {
    let leida = match imagen {
        Some(ruta) => Some((
            mime_de(ruta),
            std::fs::read(ruta)
                .map_err(|error| format!("no se puede leer {}: {error}", ruta.display()))?,
        )),
        None => None,
    };
    let cuerpo = cuerpo_video(
        modelo,
        prompt,
        leida
            .as_ref()
            .map(|(mime, datos)| (*mime, datos.as_slice())),
        segundos,
        vertical,
    );
    let agente = agente(ESPERA_VIDEO);
    let respuesta = pedir(&agente, &format!("{BASE}/interactions"), clave, &cuerpo)?;
    let medio = buscar_video(&respuesta)
        .ok_or_else(|| format!("Google no devolvió ningún vídeo: {}", resumen(&respuesta)))?;
    guardar(&agente, clave, medio, destino, base, "mp4")
}

/// Pide una imagen a Google y la deja en `destino` con el nombre `base`.
pub fn imagen(
    clave: &str,
    modelo: &str,
    prompt: &str,
    aspecto: &str,
    destino: &Path,
    base: &str,
) -> Result<PathBuf, String> {
    let agente = agente(ESPERA_IMAGEN);
    let url = format!("{BASE}/models/{modelo}:generateContent");
    let respuesta = pedir(&agente, &url, clave, &cuerpo_imagen(prompt, aspecto))?;
    let medio = buscar_imagen(&respuesta)
        .ok_or_else(|| format!("Google no devolvió ninguna imagen: {}", resumen(&respuesta)))?;
    guardar(&agente, clave, medio, destino, base, "png")
}

fn agente(lectura: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(lectura)
        .build()
}

fn pedir(agente: &ureq::Agent, url: &str, clave: &str, cuerpo: &Value) -> Result<Value, String> {
    match agente
        .post(url)
        .set("x-goog-api-key", clave)
        .send_json(cuerpo)
    {
        Ok(respuesta) => respuesta
            .into_json()
            .map_err(|error| format!("Google contestó algo que no se entiende: {error}")),
        Err(ureq::Error::Status(codigo, respuesta)) => {
            let texto = respuesta.into_string().unwrap_or_default();
            let motivo = serde_json::from_str::<Value>(&texto)
                .ok()
                .and_then(|v| v["error"]["message"].as_str().map(str::to_owned))
                .unwrap_or(texto);
            Err(match codigo {
                401 | 403 => format!("Google no acepta la clave ({codigo}): {motivo}"),
                429 => format!("Google dice que se ha superado el límite: {motivo}"),
                _ => format!("Google respondió con un error ({codigo}): {motivo}"),
            })
        }
        Err(error) => Err(format!("no se pudo contactar con Google: {error}")),
    }
}

fn guardar(
    agente: &ureq::Agent,
    clave: &str,
    medio: Medio,
    destino: &Path,
    base: &str,
    defecto: &str,
) -> Result<PathBuf, String> {
    let (datos, extension) = match medio {
        Medio::Datos(datos, mime) => (datos, extension_de(&mime).unwrap_or(defecto).to_owned()),
        Medio::Uri(uri) => {
            let respuesta = agente
                .get(&uri)
                .set("x-goog-api-key", clave)
                .call()
                .map_err(|error| format!("no se pudo bajar lo que hizo Google: {error}"))?;
            let mut datos = Vec::new();
            respuesta
                .into_reader()
                .read_to_end(&mut datos)
                .map_err(|error| format!("no se pudo bajar lo que hizo Google: {error}"))?;
            (datos, defecto.to_owned())
        }
    };
    std::fs::create_dir_all(destino)
        .map_err(|error| format!("no se puede crear {}: {error}", destino.display()))?;
    let ruta = crate::comfy::libre(destino, &format!("{base}.{extension}"));
    std::fs::write(&ruta, datos)
        .map_err(|error| format!("no se puede escribir {}: {error}", ruta.display()))?;
    Ok(ruta)
}

fn mime_de(ruta: &Path) -> &'static str {
    match ruta
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .as_deref()
    {
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        _ => "image/png",
    }
}

fn extension_de(mime: &str) -> Option<&'static str> {
    Some(match mime {
        "video/mp4" => "mp4",
        "video/webm" => "webm",
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        _ => return None,
    })
}

/// Una respuesta sin lo pesado, para decir qué trajo.
fn resumen(respuesta: &Value) -> String {
    let texto = respuesta.to_string();
    texto.chars().take(400).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_video_request_clamps_the_length_and_puts_the_picture_first() {
        let cuerpo = cuerpo_video(
            "gemini-omni-1.2-flash",
            "un faro",
            Some(("image/png", b"abc")),
            30.0,
            true,
        );
        assert_eq!(cuerpo["response_format"]["duration"], 15);
        assert_eq!(cuerpo["response_format"]["aspect_ratio"], "9:16");
        assert_eq!(cuerpo["input"][0]["type"], "image");
        assert_eq!(cuerpo["input"][1]["text"], "un faro");
        let solo_texto = cuerpo_video("m", "un faro", None, 1.0, false);
        assert_eq!(solo_texto["input"], "un faro");
        assert_eq!(solo_texto["response_format"]["duration"], 3);
    }

    #[test]
    fn the_video_is_found_inline_or_by_its_uri_wherever_the_step_puts_it() {
        let datos = base64::engine::general_purpose::STANDARD.encode(b"MP4");
        let respuesta = json!({"steps": [
            {"type": "thought", "content": [{"type": "text", "text": "..."}]},
            {"type": "model_output", "content": [{"type": "video", "data": datos, "mime_type": "video/mp4"}]}
        ]});
        assert_eq!(
            buscar_video(&respuesta),
            Some(Medio::Datos(b"MP4".to_vec(), "video/mp4".into()))
        );
        let por_uri = json!({"outputs": [{"type": "video", "uri": "https://x/files/1:download"}]});
        assert_eq!(
            buscar_video(&por_uri),
            Some(Medio::Uri("https://x/files/1:download".into()))
        );
        assert_eq!(buscar_video(&json!({"steps": []})), None);
    }

    #[test]
    fn the_picture_skips_thoughts() {
        let png = base64::engine::general_purpose::STANDARD.encode(b"PNG");
        let respuesta = json!({"candidates": [{"content": {"parts": [
            {"thought": true, "inlineData": {"mimeType": "image/png", "data": "Ym9ycmFkb3I="}},
            {"text": "Aquí está"},
            {"inlineData": {"mimeType": "image/png", "data": png}}
        ]}}]});
        assert_eq!(
            buscar_imagen(&respuesta),
            Some(Medio::Datos(b"PNG".to_vec(), "image/png".into()))
        );
    }
}
