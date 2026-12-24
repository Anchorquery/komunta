// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! A model on this computer, through Ollama: it plans, and it describes
//! the material, with no key, no charge and nothing leaving the computer.
//! `ia.ollama` says where it is (`url`), which model (`modelo`) and how
//! much it reads at once (`contexto`, in tokens).

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use analisis::descripcion::Mirador;
use base64::Engine;
use serde_json::{Value, json};

use super::cadena::Entorno;
use super::cerebro::{Conector, Fallo, fallo_http};

/// Its name in the settings.
pub const NOMBRE: &str = "ollama";
const URL: &str = "http://127.0.0.1:11434";
/// What a 9B model reads at once on a 12 GB card.
const CONTEXTO: u64 = 32_768;
/// What is left of the context for the answer.
const RESPUESTA: u64 = 6_000;
/// About what a sheet of frames takes, in tokens.
const POR_HOJA: u64 = 1_500;
/// Letters to a token, on the safe side for Spanish and Basque.
const LETRAS_POR_TOKEN: usize = 3;
const SISTEMA: &str = "Responde únicamente con un objeto JSON válido, sin texto alrededor.";
const SIN_IMAGENES: &str = "(No tienes las hojas de contacto a la vista: guíate por las descripciones, las \
transcripciones y los tiempos del pedido.)\n\n";

/// Ollama with a model.
#[derive(Clone)]
pub struct Ollama {
    url: String,
    modelo: Option<String>,
    contexto: u64,
    parada: Arc<AtomicBool>,
    agente: ureq::Agent,
    mensajes: Vec<Value>,
    uso: Vec<Value>,
}

impl Ollama {
    /// Ollama as `ia.ollama` sets it.
    pub fn new(entorno: &Entorno) -> Self {
        let opciones = entorno.opciones(NOMBRE);
        let texto = |clave: &str| opciones[clave].as_str().map(str::trim).filter(|t| !t.is_empty());
        Self {
            url: texto("url").unwrap_or(URL).trim_end_matches('/').to_owned(),
            modelo: texto("modelo").map(str::to_owned),
            contexto: opciones["contexto"].as_u64().unwrap_or(CONTEXTO),
            parada: Arc::clone(&entorno.parada),
            agente: ureq::AgentBuilder::new()
                .timeout_connect(Duration::from_secs(5))
                .timeout(entorno.limite())
                .build(),
            mensajes: Vec::new(),
            uso: Vec::new(),
        }
    }

    fn modelo(&self) -> Result<&str, Fallo> {
        self.modelo
            .as_deref()
            .ok_or_else(|| Fallo::Otro("ollama: no hay ningún modelo elegido (Ajustes › IA local)".into()))
    }

    /// Whether the model sees pictures, as Ollama says.
    fn ve_imagenes(&self) -> Result<bool, Fallo> {
        let ficha: Value = self
            .agente
            .post(&format!("{}/api/show", self.url))
            .send_json(json!({"model": self.modelo()?}))
            .map_err(|error| self.explicar(error))?
            .into_json()
            .map_err(|error| Fallo::Otro(format!("ollama: {error}")))?;
        Ok(ficha["capabilities"]
            .as_array()
            .is_some_and(|sabe| sabe.iter().any(|c| c == "vision")))
    }

    fn explicar(&self, error: ureq::Error) -> Fallo {
        match error {
            ureq::Error::Status(404, _) => Fallo::Otro(format!(
                "ollama: el modelo {} no está bajado en este ordenador",
                self.modelo.as_deref().unwrap_or_default()
            )),
            ureq::Error::Transport(_) => {
                Fallo::Otro(format!("ollama: no responde en {}: ábrelo y vuelve a probar", self.url))
            }
            otro => fallo_http(NOMBRE, otro),
        }
    }

    /// The tokens the conversation takes, roughly, and no less.
    fn ocupa(&self) -> u64 {
        self.mensajes
            .iter()
            .map(|mensaje| {
                let letras = mensaje["content"].as_str().unwrap_or_default().chars().count();
                let hojas = mensaje["images"].as_array().map_or(0, Vec::len);
                (letras / LETRAS_POR_TOKEN) as u64 + hojas as u64 * POR_HOJA
            })
            .sum()
    }

    fn llamar(&mut self) -> Result<String, Fallo> {
        // Ollama drops the start of what does not fit without a word, and
        // the plan would be made without its rules.
        if self.ocupa() + RESPUESTA > self.contexto {
            return Err(Fallo::Otro(format!(
                "ollama: el material no cabe en lo que el modelo lee de una vez ({} tokens): usa menos material, o \
                 sube ia.ollama.contexto si la tarjeta da para más",
                self.contexto
            )));
        }
        let respuesta = self
            .agente
            .post(&format!("{}/api/chat", self.url))
            .send_json(json!({
                "model": self.modelo()?,
                "messages": self.mensajes,
                "format": "json",
                "think": false,
                "stream": true,
                // The card is let go soon: the montage and ComfyUI want it.
                "keep_alive": "1m",
                "options": {"num_ctx": self.contexto},
            }))
            .map_err(|error| self.explicar(error))?;
        let (texto, uso) = juntar(BufReader::new(respuesta.into_reader()), &self.parada)?;
        self.uso.push(uso);
        self.mensajes.push(json!({"role": "assistant", "content": texto}));
        Ok(texto)
    }
}

impl Conector for Ollama {
    fn nombre(&self) -> &'static str {
        NOMBRE
    }

    fn primera(&mut self, _: &Path, pedido: &str, hojas: &[PathBuf]) -> Result<String, Fallo> {
        self.mensajes = vec![json!({"role": "system", "content": SISTEMA})];
        // The sheets go when the model sees and they fit beside the prompt.
        let letras = (pedido.chars().count() / LETRAS_POR_TOKEN) as u64;
        let caben = letras + hojas.len() as u64 * POR_HOJA + RESPUESTA + 100 <= self.contexto;
        self.mensajes.push(if hojas.is_empty() {
            json!({"role": "user", "content": pedido})
        } else if caben && self.ve_imagenes()? {
            json!({"role": "user", "content": pedido, "images": imagenes(hojas)?})
        } else {
            json!({"role": "user", "content": format!("{SIN_IMAGENES}{pedido}")})
        });
        self.llamar()
    }

    fn corregir(&mut self, _: &Path, mensaje: &str) -> Result<String, Fallo> {
        self.mensajes.push(json!({"role": "user", "content": mensaje}));
        self.llamar()
    }

    fn uso(&self) -> &[Value] {
        &self.uso
    }
}

/// Describing the material: a few sheets a request, since a small model
/// loses track of many.
impl Mirador for Ollama {
    fn nombre(&self) -> &'static str {
        NOMBRE
    }

    fn hojas_por_peticion(&self) -> usize {
        4
    }

    fn mirar(&self, hojas: &[PathBuf], instruccion: &str) -> Result<String, String> {
        let mut uno = self.clone();
        if !uno.ve_imagenes().map_err(|fallo| fallo.to_string())? {
            return Err(format!(
                "ollama: {} no ve imágenes: elige un modelo que las vea para describir el material",
                uno.modelo.as_deref().unwrap_or_default()
            ));
        }
        uno.mensajes = vec![
            json!({"role": "system", "content": SISTEMA}),
            json!({
                "role": "user",
                "content": instruccion,
                "images": imagenes(hojas).map_err(|error| error.to_string())?,
            }),
        ];
        uno.llamar().map_err(|fallo| fallo.to_string())
    }
}

fn imagenes(hojas: &[PathBuf]) -> std::io::Result<Vec<String>> {
    hojas
        .iter()
        .map(|hoja| Ok(base64::engine::general_purpose::STANDARD.encode(std::fs::read(hoja)?)))
        .collect()
}

/// The answer put together from the lines Ollama sends as it writes, and
/// what it counted; `parada` stops it between two of them.
fn juntar(lineas: impl BufRead, parada: &AtomicBool) -> Result<(String, Value), Fallo> {
    let mut texto = String::new();
    for linea in lineas.lines() {
        if parada.load(Ordering::Relaxed) {
            return Err(Fallo::Otro("ollama: cancelado".into()));
        }
        let linea = linea.map_err(|error| Fallo::Otro(format!("ollama: {error}")))?;
        if linea.trim().is_empty() {
            continue;
        }
        let trozo: Value =
            serde_json::from_str(&linea).map_err(|error| Fallo::Otro(format!("ollama: {error}")))?;
        if let Some(error) = trozo["error"].as_str() {
            return Err(Fallo::Otro(format!("ollama: {error}")));
        }
        texto.push_str(trozo["message"]["content"].as_str().unwrap_or_default());
        if trozo["done"] == true {
            if trozo["done_reason"] == "length" {
                return Err(Fallo::Otro("ollama: la respuesta se cortó por larga (ia.ollama.contexto)".into()));
            }
            if texto.trim().is_empty() {
                return Err(Fallo::Otro("ollama: la respuesta llegó en blanco".into()));
            }
            let uso = json!({"entrada": trozo["prompt_eval_count"], "salida": trozo["eval_count"]});
            return Ok((texto, uso));
        }
    }
    Err(Fallo::Otro("ollama: la respuesta se quedó a medias".into()))
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use super::*;

    /// An Ollama that gives `respuestas` in order, one a connection, and
    /// then what it was asked.
    fn falso(respuestas: Vec<&'static str>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let servidor = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", servidor.local_addr().unwrap());
        let hilo = std::thread::spawn(move || {
            respuestas
                .into_iter()
                .map(|respuesta| {
                    let (mut conexion, _) = servidor.accept().unwrap();
                    let mut lector = BufReader::new(conexion.try_clone().unwrap());
                    let (mut cabecera, mut largo) = (String::new(), 0);
                    loop {
                        let mut linea = String::new();
                        lector.read_line(&mut linea).unwrap();
                        if let Some(valor) = linea.to_lowercase().strip_prefix("content-length:") {
                            largo = valor.trim().parse().unwrap();
                        }
                        if linea.trim().is_empty() {
                            break;
                        }
                        cabecera.push_str(&linea);
                    }
                    let mut cuerpo = vec![0; largo];
                    lector.read_exact(&mut cuerpo).unwrap();
                    write!(
                        conexion,
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{respuesta}",
                        respuesta.len()
                    )
                    .unwrap();
                    format!("{cabecera}{}", String::from_utf8(cuerpo).unwrap())
                })
                .collect()
        });
        (url, hilo)
    }

    fn con(url: &str) -> Ollama {
        Ollama::new(&Entorno {
            config: json!({"ia": {"ollama": {"url": url, "modelo": "qwen3.5:9b"}}}),
            ..Entorno::default()
        })
    }

    const HECHO: &str = "{\"message\":{\"content\":\"{\\\"a\\\"\"},\"done\":false}\n\
                         {\"message\":{\"content\":\":1}\"},\"done\":true,\"done_reason\":\"stop\",\"eval_count\":7}\n";

    #[test]
    fn it_plans_with_the_sheets_in_sight_and_goes_on_with_the_conversation() {
        let hoja = std::env::temp_dir().join(format!("komunta-ollama-{}.jpg", std::process::id()));
        std::fs::write(&hoja, b"jpg").unwrap();
        let (url, hilo) = falso(vec!["{\"capabilities\":[\"completion\",\"vision\"]}", HECHO, HECHO]);
        let mut ia = con(&url);
        assert_eq!(ia.primera(Path::new("."), "pedido", &[hoja]).unwrap(), "{\"a\":1}");
        assert_eq!(ia.corregir(Path::new("."), "otra vez").unwrap(), "{\"a\":1}");
        assert_eq!(Conector::uso(&ia).len(), 2);
        let pedidos = hilo.join().unwrap();
        assert!(pedidos[0].starts_with("POST /api/show"));
        assert!(pedidos[1].starts_with("POST /api/chat"));
        let cuerpo: Value = serde_json::from_str(&pedidos[1][pedidos[1].find('{').unwrap()..]).unwrap();
        assert_eq!(cuerpo["messages"][1]["images"], json!(["anBn"]));
        assert_eq!(cuerpo["options"]["num_ctx"], CONTEXTO);
        assert_eq!(cuerpo["format"], "json");
        let cuerpo: Value = serde_json::from_str(&pedidos[2][pedidos[2].find('{').unwrap()..]).unwrap();
        assert_eq!(cuerpo["messages"].as_array().unwrap().len(), 4);
    }

    #[test]
    fn a_model_that_does_not_see_plans_from_the_words_and_does_not_describe() {
        let ciego = "{\"capabilities\":[\"completion\"]}";
        let (url, hilo) = falso(vec![ciego, HECHO, ciego]);
        let mut ia = con(&url);
        ia.primera(Path::new("."), "pedido", &[PathBuf::from("no-se-lee.jpg")]).unwrap();
        let motivo = ia.mirar(&[PathBuf::from("no-se-lee.jpg")], "describe").unwrap_err();
        assert!(motivo.contains("no ve imágenes"), "{motivo}");
        assert!(hilo.join().unwrap()[1].contains("No tienes las hojas"));
    }

    #[test]
    fn what_does_not_fit_is_said_instead_of_sent() {
        let mut ia = con("http://127.0.0.1:9");
        let largo = "a".repeat(CONTEXTO as usize * LETRAS_POR_TOKEN);
        let Err(Fallo::Otro(motivo)) = ia.primera(Path::new("."), &largo, &[]) else { panic!() };
        assert!(motivo.contains("no cabe"), "{motivo}");
    }

    #[test]
    fn an_answer_cut_stopped_or_blank_is_a_failure() {
        let leer = |texto: &str, parada: bool| match juntar(texto.as_bytes(), &AtomicBool::new(parada)) {
            Err(Fallo::Otro(motivo)) => motivo,
            otro => panic!("{otro:?}"),
        };
        assert!(leer("{\"message\":{\"content\":\"{\"},\"done\":true,\"done_reason\":\"length\"}", false).contains("larga"));
        assert!(leer("{\"message\":{\"content\":\" \"},\"done\":true}", false).contains("blanco"));
        assert!(leer("{\"message\":{\"content\":\"{\"},\"done\":false}", false).contains("a medias"));
        assert!(leer("{\"error\":\"sin memoria\"}", false).contains("sin memoria"));
        assert!(leer(HECHO, true).contains("cancelado"));
    }

    #[test]
    fn without_a_model_or_with_ollama_closed_it_says_what_to_do() {
        let mut sin = Ollama::new(&Entorno::default());
        let Err(Fallo::Otro(motivo)) = sin.corregir(Path::new("."), "x") else { panic!() };
        assert!(motivo.contains("ningún modelo"), "{motivo}");
        let cerrado = {
            let puerto = TcpListener::bind("127.0.0.1:0").unwrap();
            format!("http://{}", puerto.local_addr().unwrap())
        };
        let Err(Fallo::Otro(motivo)) = con(&cerrado).corregir(Path::new("."), "x") else { panic!() };
        assert!(motivo.contains("no responde"), "{motivo}");
    }
}
