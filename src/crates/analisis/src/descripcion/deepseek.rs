//! DeepSeek looking at the strips of frames through its Chat Completions
//! API: the sheets as images, the table of ids as text, the answer in
//! JSON. Describing needs no thinking, so it is turned off, which makes
//! the answer faster and cheaper. Only `deepseek-flash` sees pictures; the
//! caller keeps the others away.

use std::path::PathBuf;
use std::time::Duration;

use base64::Engine;
use serde_json::{Value, json};

const API: &str = "https://api.deepseek.com/chat/completions";
/// Room for every clip's description in one answer.
const MAX_TOKENS: u32 = 32_000;
/// How many sheets one request takes: DeepSeek publishes no limit, so a
/// moderate number a request.
pub const HOJAS_POR_PETICION: usize = 20;
const SISTEMA: &str = "Responde únicamente con un objeto JSON válido, sin texto alrededor.";

/// Why DeepSeek gave no description.
#[derive(Clone, Debug, PartialEq)]
pub enum ErrorDeepSeek {
    /// The answer stopped at `max_tokens`.
    Cortado,
    /// The API failed: its status, when it answered, and what it said.
    Api(Option<u16>, String),
}

impl std::fmt::Display for ErrorDeepSeek {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ErrorDeepSeek::Cortado => write!(f, "deepseek: la respuesta se cortó por larga"),
            ErrorDeepSeek::Api(Some(402), _) => write!(f, "deepseek: no queda saldo en la cuenta"),
            ErrorDeepSeek::Api(Some(codigo), texto) => write!(f, "deepseek: {codigo}: {texto}"),
            ErrorDeepSeek::Api(None, texto) => write!(f, "deepseek: {texto}"),
        }
    }
}

/// DeepSeek's API with a key, and the model to ask.
pub struct DeepSeek {
    clave: String,
    modelo: String,
    agente: ureq::Agent,
}

impl DeepSeek {
    /// The API with `clave`, asking `modelo`.
    pub fn new(clave: String, modelo: String) -> Self {
        let agente = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(20))
            .timeout_read(Duration::from_secs(5 * 60))
            .build();
        Self { clave, modelo, agente }
    }

    /// Shows DeepSeek the JPEG `hojas` and asks `texto`; returns what it
    /// wrote.
    pub fn describir(&self, hojas: &[PathBuf], texto: &str) -> Result<String, ErrorDeepSeek> {
        let respuesta: Value = self
            .agente
            .post(API)
            .set("Authorization", &format!("Bearer {}", self.clave))
            .send_json(cuerpo(&self.modelo, hojas, texto)?)
            .map_err(fallo)?
            .into_json()
            .map_err(|e| ErrorDeepSeek::Api(None, e.to_string()))?;
        texto_de(&respuesta)
    }
}

/// What goes to the API: the sheets, then the question, answered in JSON
/// with no thinking.
fn cuerpo(modelo: &str, hojas: &[PathBuf], texto: &str) -> Result<Value, ErrorDeepSeek> {
    let mut contenido = hojas
        .iter()
        .map(|hoja| {
            let datos = std::fs::read(hoja).map_err(|e| ErrorDeepSeek::Api(None, e.to_string()))?;
            let datos = base64::engine::general_purpose::STANDARD.encode(datos);
            Ok(json!({"type": "image_url", "image_url": {"url": format!("data:image/jpeg;base64,{datos}")}}))
        })
        .collect::<Result<Vec<_>, ErrorDeepSeek>>()?;
    contenido.push(json!({"type": "text", "text": texto}));
    Ok(json!({
        "model": modelo,
        "max_tokens": MAX_TOKENS,
        "thinking": {"type": "disabled"},
        "response_format": {"type": "json_object"},
        "messages": [
            {"role": "system", "content": SISTEMA},
            {"role": "user", "content": contenido},
        ],
    }))
}

/// What the model wrote; an answer cut short by the token limit is a
/// failure.
fn texto_de(respuesta: &Value) -> Result<String, ErrorDeepSeek> {
    let eleccion = &respuesta["choices"][0];
    if eleccion["finish_reason"] == "length" {
        return Err(ErrorDeepSeek::Cortado);
    }
    Ok(eleccion["message"]["content"].as_str().unwrap_or_default().to_owned())
}

fn fallo(error: ureq::Error) -> ErrorDeepSeek {
    match error {
        ureq::Error::Status(codigo, respuesta) => {
            let cuerpo = respuesta.into_string().unwrap_or_default();
            let mensaje = serde_json::from_str::<Value>(&cuerpo)
                .ok()
                .and_then(|v| v["error"]["message"].as_str().map(str::to_owned))
                .unwrap_or(cuerpo);
            ErrorDeepSeek::Api(Some(codigo), mensaje.chars().take(300).collect())
        }
        ureq::Error::Transport(error) => ErrorDeepSeek::Api(None, error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sheets_go_first_as_pictures_and_the_question_last_with_no_thinking() {
        let hoja = std::env::temp_dir().join(format!("analisis-deepseek-{}.jpg", std::process::id()));
        std::fs::write(&hoja, b"jpg").unwrap();
        let cuerpo = cuerpo("deepseek-flash", &[hoja.clone(), hoja], "describe").unwrap();
        let contenido = &cuerpo["messages"][1]["content"];
        let tipos: Vec<&str> = contenido.as_array().unwrap().iter().filter_map(|p| p["type"].as_str()).collect();
        assert_eq!(tipos, ["image_url", "image_url", "text"]);
        assert_eq!(contenido[0]["image_url"]["url"], "data:image/jpeg;base64,anBn");
        assert_eq!(contenido[2]["text"], "describe");
        assert_eq!(cuerpo["thinking"], json!({"type": "disabled"}));
        assert_eq!(cuerpo["response_format"], json!({"type": "json_object"}));
        assert_eq!(cuerpo["messages"][0]["role"], "system");
    }

    #[test]
    fn a_missing_sheet_is_an_api_failure_not_a_panic() {
        let error = cuerpo("deepseek-flash", &[PathBuf::from("no-existe.jpg")], "x").unwrap_err();
        assert!(matches!(error, ErrorDeepSeek::Api(None, _)));
    }

    #[test]
    fn an_answer_cut_by_the_limit_is_a_failure_and_no_balance_is_said_plainly() {
        let cortada = json!({"choices": [{"finish_reason": "length", "message": {"content": "{"}}]});
        assert_eq!(texto_de(&cortada), Err(ErrorDeepSeek::Cortado));
        let buena = json!({"choices": [{"finish_reason": "stop", "message": {"content": "{}"}}]});
        assert_eq!(texto_de(&buena).unwrap(), "{}");
        assert_eq!(
            ErrorDeepSeek::Api(Some(402), "Insufficient Balance".into()).to_string(),
            "deepseek: no queda saldo en la cuenta"
        );
    }
}
