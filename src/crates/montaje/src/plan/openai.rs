//! OpenAI planning through the Responses API; the correction follows on
//! from the last answer (`previous_response_id`). The engine's `OpenAI` in
//! `cerebros/apis.py`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine;
use serde_json::{Value, json};

use super::cadena::Entorno;
use super::cerebro::{Conector, Fallo, fallo_http};

const API: &str = "https://api.openai.com/v1/responses";
const MODELO: &str = "gpt-5.5";

/// OpenAI by API key.
pub struct OpenAi {
    clave: Option<String>,
    modelo: String,
    razonamiento: Option<String>,
    agente: ureq::Agent,
    previa: Option<String>,
    uso: Vec<Value>,
}

impl OpenAi {
    /// OpenAI as `ia.openai` sets it, with key `clave`.
    pub fn new(entorno: &Entorno, clave: Option<String>) -> Self {
        let opciones = entorno.opciones("openai");
        let agente = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(20))
            .timeout(entorno.limite())
            .build();
        Self {
            clave,
            modelo: opciones["modelo"].as_str().unwrap_or(MODELO).to_owned(),
            razonamiento: opciones["razonamiento"].as_str().filter(|r| !r.is_empty()).map(str::to_owned),
            agente,
            previa: None,
            uso: Vec::new(),
        }
    }

    fn llamar(&mut self, entrada: Value) -> Result<String, Fallo> {
        let clave = self.clave.as_deref().ok_or_else(|| Fallo::Otro("openai: no hay clave de API".into()))?;
        let mut cuerpo = json!({"model": self.modelo, "input": entrada,
            "text": {"format": {"type": "json_object"}}});
        if let Some(previa) = &self.previa {
            cuerpo["previous_response_id"] = previa.clone().into();
        }
        if let Some(razonamiento) = &self.razonamiento {
            cuerpo["reasoning"] = json!({"effort": nivel_para(&self.modelo, razonamiento)});
        }
        let respuesta: Value = self
            .agente
            .post(API)
            .set("Authorization", &format!("Bearer {clave}"))
            .send_json(cuerpo)
            .map_err(|e| fallo_http("openai", e))?
            .into_json()
            .map_err(|e| Fallo::Otro(format!("openai: {e}")))?;
        self.previa = respuesta["id"].as_str().map(str::to_owned);
        self.uso.push(respuesta["usage"].clone());
        Ok(texto_de(&respuesta))
    }
}

impl Conector for OpenAi {
    fn nombre(&self) -> &'static str {
        "openai"
    }

    fn primera(&mut self, _: &Path, pedido: &str, hojas: &[PathBuf]) -> Result<String, Fallo> {
        let mut contenido = vec![json!({"type": "input_text", "text": pedido})];
        for hoja in hojas {
            let datos = base64::engine::general_purpose::STANDARD.encode(std::fs::read(hoja)?);
            contenido.push(json!({"type": "input_image", "image_url": format!("data:image/jpeg;base64,{datos}")}));
        }
        self.previa = None;
        self.llamar(json!([{"role": "user", "content": contenido}]))
    }

    fn corregir(&mut self, _: &Path, mensaje: &str) -> Result<String, Fallo> {
        self.llamar(json!([{"role": "user", "content": mensaje}]))
    }

    fn uso(&self) -> &[Value] {
        &self.uso
    }
}

/// `nivel` as `modelo` takes it. gpt-5.5 takes none to xhigh; the o-series
/// (o1, o3, o4-mini) only low to high, so the nearest of those stands in.
fn nivel_para<'a>(modelo: &str, nivel: &'a str) -> &'a str {
    let serie_o = modelo.strip_prefix('o').and_then(|resto| resto.chars().next()).is_some_and(|c| c.is_ascii_digit());
    match nivel {
        "none" if serie_o => "low",
        "xhigh" if serie_o => "high",
        otro => otro,
    }
}

/// What the model wrote: the text of its output messages (the SDK's
/// `output_text`).
fn texto_de(respuesta: &Value) -> String {
    let partes = respuesta["output"].as_array().into_iter().flatten();
    partes
        .filter(|parte| parte["type"] == "message")
        .flat_map(|mensaje| mensaje["content"].as_array().into_iter().flatten())
        .filter(|contenido| contenido["type"] == "output_text")
        .filter_map(|contenido| contenido["text"].as_str())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_level_the_model_lacks_becomes_the_nearest_it_has() {
        assert_eq!(nivel_para("gpt-5.5", "none"), "none");
        assert_eq!(nivel_para("gpt-5.5", "xhigh"), "xhigh");
        assert_eq!(nivel_para("o4-mini", "none"), "low");
        assert_eq!(nivel_para("o3", "xhigh"), "high");
        assert_eq!(nivel_para("o3", "medium"), "medium");
        assert_eq!(nivel_para("omni-moderation", "high"), "high", "an `o` is not the o-series");
    }

    #[test]
    fn the_answer_is_the_text_of_its_messages() {
        let respuesta = json!({"output": [
            {"type": "reasoning", "summary": []},
            {"type": "message", "content": [{"type": "output_text", "text": "{\"a\""},
                                            {"type": "output_text", "text": ": 1}"}]},
        ]});
        assert_eq!(texto_de(&respuesta), "{\"a\": 1}");
    }
}
