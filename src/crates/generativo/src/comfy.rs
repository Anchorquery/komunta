// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! Cliente de la API HTTP de ComfyUI: lo justo para lanzar un flujo y
//! recoger lo que hace.
//!
//! - `GET /system_stats`: si está en marcha, su versión y su tarjeta.
//! - `POST /upload/image`: sube una imagen o un vídeo a su carpeta `input`.
//! - `POST /prompt`: encola un grafo; si no es válido contesta 400 con los
//!   errores de cada nodo, que se devuelven en palabras.
//! - `GET /history/{id}`: vacío mientras espera o trabaja; luego su estado
//!   y sus salidas.
//! - `GET /view`: baja un archivo de salida.
//! - `POST /queue` (`delete`) y `POST /interrupt`: parar.
//!
//! Bloqueante, como el resto de llamadas del agente: va en su hilo.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// Cuánto espera a que ComfyUI conteste a una conexión.
const CONECTAR: Duration = Duration::from_secs(3);

/// Lo más que tarda una respuesta (no una generación: esa se espera
/// preguntando).
const LEER: Duration = Duration::from_secs(120);

/// Un ComfyUI en una dirección.
#[derive(Clone)]
pub struct Comfy {
    url: String,
    agente: ureq::Agent,
}

/// Lo que dice de sí mismo.
#[derive(Clone, Debug, PartialEq)]
pub struct Sistema {
    /// Su versión.
    pub version: String,
    /// La tarjeta con la que trabaja (`cpu` si ninguna).
    pub dispositivo: String,
    /// Su memoria, en GB.
    pub vram_gb: f64,
    /// La que tiene libre, en GB.
    pub vram_libre_gb: f64,
}

/// Un archivo que hizo un flujo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Salida {
    /// Su nombre.
    pub archivo: String,
    /// Su subcarpeta dentro de `output`.
    pub subcarpeta: String,
    /// `output` o `temp`.
    pub tipo: String,
}

/// Cómo va un trabajo encolado.
#[derive(Clone, Debug, PartialEq)]
pub enum Estado {
    /// Aún en cola o trabajando.
    Pendiente,
    /// Hecho, con lo que dejó.
    Hecho(Vec<Salida>),
    /// Falló, por esto.
    Fallo(String),
}

impl Comfy {
    /// Un cliente para el ComfyUI de `url` (`http://127.0.0.1:8188`).
    pub fn new(url: &str) -> Self {
        Self {
            url: url.trim_end_matches('/').to_owned(),
            agente: ureq::AgentBuilder::new()
                .timeout_connect(CONECTAR)
                .timeout_read(LEER)
                .build(),
        }
    }

    /// Su dirección.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Si está en marcha, lo que dice de sí mismo.
    pub fn sistema(&self) -> Result<Sistema, String> {
        let respuesta: Value = self
            .agente
            .get(&format!("{}/system_stats", self.url))
            .call()
            .map_err(|error| self.explicar(error))?
            .into_json()
            .map_err(|error| format!("ComfyUI contestó algo que no se entiende: {error}"))?;
        Ok(leer_sistema(&respuesta))
    }

    /// Sube `ruta` a la carpeta `input` de ComfyUI; el nombre con el que
    /// la ven sus nodos `LoadImage` y `LoadVideo`.
    pub fn subir(&self, ruta: &Path) -> Result<String, String> {
        let datos = std::fs::read(ruta)
            .map_err(|error| format!("no se puede leer {}: {error}", ruta.display()))?;
        let nombre = ruta
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "entrada".into());
        let nombre = format!("komunta_{nombre}");
        let (tipo, cuerpo) = multiparte(&nombre, &datos);
        let respuesta: Value = self
            .agente
            .post(&format!("{}/upload/image", self.url))
            .set("Content-Type", &tipo)
            .send_bytes(&cuerpo)
            .map_err(|error| self.explicar(error))?
            .into_json()
            .map_err(|error| format!("ComfyUI contestó algo que no se entiende: {error}"))?;
        let subido = respuesta["name"].as_str().unwrap_or(&nombre).to_owned();
        Ok(match respuesta["subfolder"].as_str() {
            Some(sub) if !sub.is_empty() => format!("{sub}/{subido}"),
            _ => subido,
        })
    }

    /// Los archivos que ve en `carpeta` de sus modelos (`vae`), estén en
    /// el disco que estén; con `/` también en Windows.
    pub fn modelos(&self, carpeta: &str) -> Result<Vec<String>, String> {
        let archivos: Vec<String> = self
            .agente
            .get(&format!("{}/models/{carpeta}", self.url))
            .call()
            .map_err(|error| self.explicar(error))?
            .into_json()
            .map_err(|error| format!("ComfyUI contestó algo que no se entiende: {error}"))?;
        Ok(archivos.into_iter().map(|a| a.replace('\\', "/")).collect())
    }

    /// Suelta los modelos que tiene en la tarjeta, para quien la necesite.
    pub fn soltar(&self) {
        let _ = self
            .agente
            .post(&format!("{}/free", self.url))
            .send_json(json!({"unload_models": true, "free_memory": true}));
    }

    /// Encola el grafo `prompt`; su id.
    pub fn encolar(&self, prompt: &Value) -> Result<String, String> {
        let respuesta = self
            .agente
            .post(&format!("{}/prompt", self.url))
            .send_json(json!({"prompt": prompt, "client_id": "komunta"}));
        let cuerpo: Value = match respuesta {
            Ok(respuesta) => respuesta
                .into_json()
                .map_err(|error| format!("ComfyUI contestó algo que no se entiende: {error}"))?,
            Err(ureq::Error::Status(_, respuesta)) => {
                let texto = respuesta.into_string().unwrap_or_default();
                return Err(errores_de_validacion(&texto));
            }
            Err(error) => return Err(self.explicar(error)),
        };
        cuerpo["prompt_id"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("ComfyUI no dio id al trabajo: {cuerpo}"))
    }

    /// Cómo va el trabajo `id`.
    pub fn estado(&self, id: &str) -> Result<Estado, String> {
        let historia: Value = self
            .agente
            .get(&format!("{}/history/{id}", self.url))
            .call()
            .map_err(|error| self.explicar(error))?
            .into_json()
            .map_err(|error| format!("ComfyUI contestó algo que no se entiende: {error}"))?;
        Ok(leer_estado(&historia[id]))
    }

    /// Espera a que acabe el trabajo `id`, preguntando cada `cada`. Si se
    /// pulsa Parar (`parada`) o pasa `limite`, lo quita de la cola o lo
    /// interrumpe.
    pub fn esperar(
        &self,
        id: &str,
        parada: &AtomicBool,
        limite: Duration,
        cada: Duration,
    ) -> Result<Vec<Salida>, String> {
        let inicio = Instant::now();
        loop {
            if parada.load(Ordering::Relaxed) {
                self.cancelar(id);
                return Err("parado: ComfyUI deja ese trabajo".into());
            }
            if inicio.elapsed() > limite {
                self.cancelar(id);
                return Err(format!(
                    "ComfyUI tardaba más de {} minutos y se ha parado",
                    limite.as_secs() / 60
                ));
            }
            match self.estado(id)? {
                Estado::Pendiente => std::thread::sleep(cada),
                Estado::Hecho(salidas) if salidas.is_empty() => {
                    return Err("ComfyUI acabó sin dejar ningún archivo".into());
                }
                Estado::Hecho(salidas) => return Ok(salidas),
                Estado::Fallo(motivo) => return Err(motivo),
            }
        }
    }

    /// Quita `id` de la cola y, si ya estaba trabajando, lo interrumpe.
    pub fn cancelar(&self, id: &str) {
        let url = &self.url;
        let _ = self
            .agente
            .post(&format!("{url}/queue"))
            .send_json(json!({"delete": [id]}));
        let _ = self
            .agente
            .post(&format!("{url}/interrupt"))
            .send_json(json!({"prompt_id": id}));
    }

    /// Baja `salida` a la carpeta `destino`, sin pisar lo que haya; dónde
    /// quedó.
    pub fn bajar(&self, salida: &Salida, destino: &Path) -> Result<PathBuf, String> {
        let respuesta = self
            .agente
            .get(&format!("{}/view", self.url))
            .query("filename", &salida.archivo)
            .query("subfolder", &salida.subcarpeta)
            .query("type", &salida.tipo)
            .call()
            .map_err(|error| self.explicar(error))?;
        let mut datos = Vec::new();
        respuesta
            .into_reader()
            .read_to_end(&mut datos)
            .map_err(|error| format!("no se pudo bajar {}: {error}", salida.archivo))?;
        std::fs::create_dir_all(destino)
            .map_err(|error| format!("no se puede crear {}: {error}", destino.display()))?;
        let ruta = libre(destino, &salida.archivo);
        std::fs::write(&ruta, datos)
            .map_err(|error| format!("no se puede escribir {}: {error}", ruta.display()))?;
        Ok(ruta)
    }

    fn explicar(&self, error: ureq::Error) -> String {
        match error {
            ureq::Error::Transport(_) => format!(
                "ComfyUI no contesta en {}: arráncalo (scripts/ia-local, «arrancar-comfyui») o revisa ia-local.json",
                self.url
            ),
            ureq::Error::Status(codigo, respuesta) => {
                let texto = respuesta.into_string().unwrap_or_default();
                format!(
                    "ComfyUI respondió con un error ({codigo}): {}",
                    recortar(&texto, 400)
                )
            }
        }
    }
}

/// `system_stats` en lo que importa.
fn leer_sistema(respuesta: &Value) -> Sistema {
    let gb = |bytes: &Value| bytes.as_f64().unwrap_or(0.0) / 1_073_741_824.0;
    let tarjeta = &respuesta["devices"][0];
    Sistema {
        version: respuesta["system"]["comfyui_version"]
            .as_str()
            .unwrap_or("?")
            .to_owned(),
        dispositivo: tarjeta["name"].as_str().unwrap_or("cpu").to_owned(),
        vram_gb: gb(&tarjeta["vram_total"]),
        vram_libre_gb: gb(&tarjeta["vram_free"]),
    }
}

/// La entrada de un trabajo en `/history`, en un [`Estado`].
fn leer_estado(entrada: &Value) -> Estado {
    if entrada.is_null() {
        return Estado::Pendiente;
    }
    let estado = &entrada["status"];
    if estado["status_str"] == "error" {
        let motivo = estado["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|mensaje| mensaje[0] == "execution_error")
            .map(|mensaje| {
                let datos = &mensaje[1];
                format!(
                    "ComfyUI falló en el nodo {} ({}): {}",
                    datos["node_id"].as_str().unwrap_or("?"),
                    datos["node_type"].as_str().unwrap_or("?"),
                    recortar(
                        datos["exception_message"]
                            .as_str()
                            .unwrap_or("sin mensaje")
                            .trim(),
                        600
                    )
                )
            })
            .unwrap_or_else(|| "ComfyUI falló sin decir por qué".into());
        return Estado::Fallo(motivo);
    }
    if estado["completed"] == false && estado["status_str"] != "success" {
        return Estado::Pendiente;
    }
    let mut salidas = Vec::new();
    for nodo in entrada["outputs"]
        .as_object()
        .into_iter()
        .flat_map(|o| o.values())
    {
        for lista in nodo.as_object().into_iter().flat_map(|o| o.values()) {
            for archivo in lista.as_array().into_iter().flatten() {
                let (Some(nombre), tipo) = (
                    archivo["filename"].as_str(),
                    archivo["type"].as_str().unwrap_or("output"),
                ) else {
                    continue;
                };
                if tipo != "output" {
                    continue;
                }
                let salida = Salida {
                    archivo: nombre.to_owned(),
                    subcarpeta: archivo["subfolder"].as_str().unwrap_or_default().to_owned(),
                    tipo: tipo.to_owned(),
                };
                if !salidas.contains(&salida) {
                    salidas.push(salida);
                }
            }
        }
    }
    Estado::Hecho(salidas)
}

/// El 400 de `/prompt`, en palabras: el error y lo que dice cada nodo.
fn errores_de_validacion(texto: &str) -> String {
    let Ok(cuerpo) = serde_json::from_str::<Value>(texto) else {
        return format!("ComfyUI no acepta el flujo: {}", recortar(texto, 400));
    };
    let mut partes = vec![
        cuerpo["error"]["message"]
            .as_str()
            .unwrap_or("el flujo no es válido")
            .to_owned(),
    ];
    for (nodo, errores) in cuerpo["node_errors"].as_object().into_iter().flatten() {
        let clase = errores["class_type"].as_str().unwrap_or("?");
        for error in errores["errors"].as_array().into_iter().flatten() {
            let detalle = error["details"]
                .as_str()
                .or_else(|| error["message"].as_str())
                .unwrap_or("?");
            partes.push(format!("nodo {nodo} ({clase}): {detalle}"));
        }
    }
    let texto = partes.join("; ");
    let falta_modelo = texto.contains("not in") || texto.contains("Value not in list");
    if falta_modelo {
        format!(
            "ComfyUI no acepta el flujo: {texto}. Suele ser un modelo sin descargar: ejecuta el instalador de scripts/ia-local con tu perfil"
        )
    } else {
        format!("ComfyUI no acepta el flujo: {texto}")
    }
}

/// El cuerpo `multipart/form-data` de una subida, y su tipo.
fn multiparte(nombre: &str, datos: &[u8]) -> (String, Vec<u8>) {
    let frontera = format!("komunta{:016x}", datos.len() as u64 ^ 0x9e37_79b9_7f4a_7c15);
    let mut cuerpo = Vec::with_capacity(datos.len() + 512);
    let nombre = nombre.replace(['"', '\r', '\n'], "_");
    cuerpo.extend_from_slice(
        format!(
            "--{frontera}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"{nombre}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    cuerpo.extend_from_slice(datos);
    for (campo, valor) in [("overwrite", "true"), ("type", "input")] {
        cuerpo.extend_from_slice(
            format!("\r\n--{frontera}\r\nContent-Disposition: form-data; name=\"{campo}\"\r\n\r\n{valor}").as_bytes(),
        );
    }
    cuerpo.extend_from_slice(format!("\r\n--{frontera}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={frontera}"), cuerpo)
}

/// Una ruta en `carpeta` para `nombre` que no pise nada: `nombre`, o
/// `base (2).ext`, `base (3).ext`...
pub fn libre(carpeta: &Path, nombre: &str) -> PathBuf {
    let ruta = carpeta.join(nombre);
    if !ruta.exists() {
        return ruta;
    }
    let camino = Path::new(nombre);
    let base = camino
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let extension = camino
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    (2..)
        .map(|n| carpeta.join(format!("{base} ({n}){extension}")))
        .find(|ruta| !ruta.exists())
        .unwrap_or(ruta)
}

fn recortar(texto: &str, maximo: usize) -> String {
    if texto.chars().count() <= maximo {
        return texto.to_owned();
    }
    let corto: String = texto.chars().take(maximo).collect();
    format!("{corto}…")
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    use super::*;

    #[test]
    fn system_stats_reads_into_the_card_and_its_memory() {
        let respuesta = json!({
            "system": {"comfyui_version": "0.47.0"},
            "devices": [{"name": "cuda:0 NVIDIA GeForce RTX 4070", "vram_total": 12_884_901_888u64, "vram_free": 6_442_450_944u64}]
        });
        let sistema = leer_sistema(&respuesta);
        assert_eq!(sistema.version, "0.47.0");
        assert!(sistema.dispositivo.contains("4070"));
        assert!((sistema.vram_gb - 12.0).abs() < 0.01);
        assert!((sistema.vram_libre_gb - 6.0).abs() < 0.01);
    }

    #[test]
    fn history_is_pending_until_there_and_then_its_output_files() {
        assert_eq!(leer_estado(&Value::Null), Estado::Pendiente);
        let hecho = json!({
            "status": {"status_str": "success", "completed": true, "messages": []},
            "outputs": {
                "11": {"images": [{"filename": "k_00001_.mp4", "subfolder": "komunta", "type": "output"}], "animated": [true]},
                "12": {"images": [{"filename": "vista.png", "subfolder": "", "type": "temp"}]}
            }
        });
        assert_eq!(
            leer_estado(&hecho),
            Estado::Hecho(vec![Salida {
                archivo: "k_00001_.mp4".into(),
                subcarpeta: "komunta".into(),
                tipo: "output".into()
            }])
        );
    }

    #[test]
    fn a_failed_job_says_which_node_and_why() {
        let fallo = json!({
            "status": {"status_str": "error", "completed": false, "messages": [
                ["execution_start", {}],
                ["execution_error", {"node_id": "1", "node_type": "UNETLoader", "exception_message": "CUDA out of memory\n"}]
            ]},
            "outputs": {}
        });
        let Estado::Fallo(motivo) = leer_estado(&fallo) else {
            panic!("a failure");
        };
        assert!(
            motivo.contains("UNETLoader") && motivo.contains("out of memory"),
            "{motivo}"
        );
    }

    #[test]
    fn a_rejected_flow_names_each_node_and_points_at_the_installer_for_a_model() {
        let cuerpo = json!({
            "error": {"type": "prompt_outputs_failed_validation", "message": "Prompt outputs failed validation"},
            "node_errors": {"1": {"class_type": "UNETLoader", "errors": [
                {"message": "Value not in list", "details": "unet_name: 'wan.safetensors' not in []"}
            ]}}
        });
        let texto = errores_de_validacion(&cuerpo.to_string());
        assert!(texto.contains("nodo 1 (UNETLoader)"), "{texto}");
        assert!(texto.contains("instalador"), "{texto}");
    }

    #[test]
    fn a_free_name_never_overwrites() {
        let carpeta = std::env::temp_dir().join(format!("komunta-libre-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&carpeta);
        std::fs::create_dir_all(&carpeta).unwrap();
        assert_eq!(libre(&carpeta, "a.mp4"), carpeta.join("a.mp4"));
        std::fs::write(carpeta.join("a.mp4"), b"").unwrap();
        std::fs::write(carpeta.join("a (2).mp4"), b"").unwrap();
        assert_eq!(libre(&carpeta, "a.mp4"), carpeta.join("a (3).mp4"));
        let _ = std::fs::remove_dir_all(&carpeta);
    }

    /// A ComfyUI of a few lines: answers each request with the next
    /// canned reply and keeps what it was asked.
    fn servidor(respuestas: Vec<(u16, Vec<u8>)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let oyente = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", oyente.local_addr().unwrap());
        let hilo = std::thread::spawn(move || {
            let mut pedidos = Vec::new();
            for (codigo, cuerpo) in respuestas {
                let (flujo, _) = oyente.accept().unwrap();
                let mut lector = BufReader::new(flujo.try_clone().unwrap());
                let mut linea = String::new();
                lector.read_line(&mut linea).unwrap();
                let mut largo = 0usize;
                loop {
                    let mut cabecera = String::new();
                    lector.read_line(&mut cabecera).unwrap();
                    if cabecera.trim().is_empty() {
                        break;
                    }
                    if let Some(valor) = cabecera
                        .to_ascii_lowercase()
                        .strip_prefix("content-length:")
                    {
                        largo = valor.trim().parse().unwrap();
                    }
                }
                let mut datos = vec![0; largo];
                lector.read_exact(&mut datos).unwrap();
                pedidos.push(format!(
                    "{} {}",
                    linea.trim(),
                    String::from_utf8_lossy(&datos)
                ));
                let mut flujo = flujo;
                write!(
                    flujo,
                    "HTTP/1.1 {codigo} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    cuerpo.len()
                )
                .unwrap();
                flujo.write_all(&cuerpo).unwrap();
            }
            pedidos
        });
        (url, hilo)
    }

    #[test]
    fn a_job_is_queued_waited_for_and_its_file_brought_down() {
        let historia = json!({"abc": {
            "status": {"status_str": "success", "completed": true},
            "outputs": {"9": {"images": [{"filename": "k.png", "subfolder": "", "type": "output"}]}}
        }});
        let (url, hilo) = servidor(vec![
            (
                200,
                br#"{"prompt_id": "abc", "number": 0, "node_errors": {}}"#.to_vec(),
            ),
            (200, b"{}".to_vec()),
            (200, historia.to_string().into_bytes()),
            (200, b"PNGDATA".to_vec()),
        ]);
        let comfy = Comfy::new(&url);
        let id = comfy
            .encolar(&json!({"1": {"class_type": "SaveImage", "inputs": {}}}))
            .unwrap();
        assert_eq!(id, "abc");
        let salidas = comfy
            .esperar(
                &id,
                &AtomicBool::new(false),
                Duration::from_secs(10),
                Duration::from_millis(10),
            )
            .unwrap();
        let carpeta = std::env::temp_dir().join(format!("komunta-bajar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&carpeta);
        let ruta = comfy.bajar(&salidas[0], &carpeta).unwrap();
        assert_eq!(std::fs::read(&ruta).unwrap(), b"PNGDATA");
        let _ = std::fs::remove_dir_all(&carpeta);
        let pedidos = hilo.join().unwrap();
        assert!(
            pedidos[0].starts_with("POST /prompt")
                && pedidos[0].contains("\"client_id\":\"komunta\"")
        );
        assert!(pedidos[1].starts_with("GET /history/abc"));
        assert!(
            pedidos[3].starts_with("GET /view?filename=k.png&subfolder=&type=output"),
            "{}",
            pedidos[3]
        );
    }

    #[test]
    fn a_stopped_job_is_taken_off_the_queue_and_interrupted() {
        let (url, hilo) = servidor(vec![(200, b"{}".to_vec()), (200, b"{}".to_vec())]);
        let comfy = Comfy::new(&url);
        let error = comfy
            .esperar(
                "abc",
                &AtomicBool::new(true),
                Duration::from_secs(10),
                Duration::from_millis(10),
            )
            .unwrap_err();
        assert!(error.contains("parado"));
        let pedidos = hilo.join().unwrap();
        assert!(
            pedidos[0].starts_with("POST /queue") && pedidos[0].contains("\"delete\":[\"abc\"]")
        );
        assert!(pedidos[1].starts_with("POST /interrupt"));
    }

    #[test]
    fn nobody_listening_points_at_how_to_start_it() {
        let oyente = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", oyente.local_addr().unwrap());
        drop(oyente);
        let error = Comfy::new(&url).sistema().unwrap_err();
        assert!(
            error.contains("no contesta") && error.contains("arrancar-comfyui"),
            "{error}"
        );
    }

    /// Against a real ComfyUI: `KOMUNTA_COMFY_PRUEBA=http://127.0.0.1:8188
    /// cargo test -p generativo -- --ignored`. Needs RealESRGAN_x4plus.pth
    /// in its `models/upscale_models`; runs on a CPU in seconds.
    #[test]
    #[ignore = "needs a ComfyUI running"]
    fn a_real_comfyui_enlarges_a_picture() {
        let url = std::env::var("KOMUNTA_COMFY_PRUEBA")
            .unwrap_or_else(|_| "http://127.0.0.1:8188".into());
        let comfy = Comfy::new(&url);
        let sistema = comfy.sistema().unwrap();
        eprintln!("ComfyUI {} en {}", sistema.version, sistema.dispositivo);
        let carpeta = std::env::temp_dir().join(format!("komunta-real-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&carpeta);
        std::fs::create_dir_all(&carpeta).unwrap();
        // An 8×8 PNG, red.
        let png = base64::Engine::decode(
            &base64::engine::general_purpose::STANDARD,
            "iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAACXBIWXMAAAABAAAAAQBPJcTWAAAAEklEQVR4nGP4y8CAFWEXHbQSAPZwP0G2GkFNAAAAAElFTkSuQmCC",
        )
        .unwrap();
        let entrada = carpeta.join("rojo.png");
        std::fs::write(&entrada, png).unwrap();
        let nombre = comfy.subir(&entrada).unwrap();
        let flujo = crate::flujo::todos(None)
            .into_iter()
            .find(|f| f.meta.id == "ampliar_imagen")
            .unwrap();
        let mut valores = std::collections::BTreeMap::new();
        valores.insert("IMAGEN".into(), json!(nombre));
        valores.insert("ESCALA".into(), json!(0.5));
        valores.insert("PREFIJO".into(), json!("komunta/prueba"));
        let id = comfy.encolar(&flujo.rellenar(&valores).unwrap()).unwrap();
        let salidas = comfy
            .esperar(
                &id,
                &AtomicBool::new(false),
                Duration::from_secs(300),
                Duration::from_millis(250),
            )
            .unwrap();
        let ruta = comfy.bajar(&salidas[0], &carpeta).unwrap();
        assert!(std::fs::metadata(&ruta).unwrap().len() > 0);
        eprintln!("hecho: {}", ruta.display());
    }
}
