//! DeepSeek planning through its Chat Completions API: the OpenAI protocol
//! at DeepSeek's address. The conversation is kept here and sent whole on
//! each call; its prefix is cached by DeepSeek by itself. The engine's
//! `DeepSeek` in `cerebros/apis.py`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine;
use serde_json::{Value, json};

use super::cadena::Entorno;
use super::cerebro::{Conector, Fallo, fallo_http};

const API: &str = "https://api.deepseek.com/chat/completions";
const MODELO: &str = "deepseek-flash";
/// How hard it thinks when `ia.deepseek.razonamiento` says nothing: "none",
/// "low", "high" or "max".
const RAZONAMIENTO: &str = "high";
/// The most it may write, thinking included; only what it writes is charged.
const MAX_TOKENS: u64 = 128_000;
/// The models that see pictures; `deepseek-v4-pro` reads text only.
const CON_IMAGENES: [&str; 2] = ["deepseek-flash", "deepseek-v4-flash"];

/// Whether `modelo` can look at pictures.
pub fn ve_imagenes(modelo: &str) -> bool {
    CON_IMAGENES.contains(&modelo)
}

/// `modelo` when it sees pictures, else the one that does: for what only
/// works with them, like describing the material.
pub fn con_imagenes(modelo: String) -> String {
    if ve_imagenes(&modelo) { modelo } else { MODELO.to_owned() }
}
const SISTEMA: &str = "Responde únicamente con un objeto JSON válido, sin texto alrededor.";
const SIN_IMAGENES: &str = "(Este modelo no puede ver imágenes: guíate por las descripciones, las transcripciones y los \
tiempos del pedido, no por las hojas de contacto.)\n\n";

/// DeepSeek by API key.
pub struct DeepSeek {
    clave: Option<String>,
    modelo: String,
    razonamiento: String,
    max_tokens: u64,
    agente: ureq::Agent,
    mensajes: Vec<Value>,
    uso: Vec<Value>,
}

impl DeepSeek {
    /// DeepSeek as `ia.deepseek` sets it, with key `clave`.
    pub fn new(entorno: &Entorno, clave: Option<String>) -> Self {
        let opciones = entorno.opciones("deepseek");
        let agente = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(20))
            .timeout(entorno.limite())
            .build();
        Self {
            clave,
            modelo: opciones["modelo"].as_str().unwrap_or(MODELO).to_owned(),
            razonamiento: opciones["razonamiento"]
                .as_str()
                .filter(|r| !r.is_empty())
                .unwrap_or(RAZONAMIENTO)
                .to_owned(),
            max_tokens: opciones["max_tokens"].as_u64().unwrap_or(MAX_TOKENS),
            agente,
            mensajes: Vec::new(),
            uso: Vec::new(),
        }
    }

    /// What goes to the API: the whole conversation, answered in JSON.
    /// "none" turns thinking off with `thinking`, which the API reads
    /// before `reasoning_effort`; any other level is that effort.
    fn cuerpo(&self) -> Value {
        let mut cuerpo = json!({
            "model": self.modelo,
            "messages": self.mensajes,
            "max_tokens": self.max_tokens,
            "response_format": {"type": "json_object"},
        });
        if self.razonamiento == "none" {
            cuerpo["thinking"] = json!({"type": "disabled"});
        } else {
            cuerpo["reasoning_effort"] = self.razonamiento.clone().into();
        }
        cuerpo
    }

    fn llamar(&mut self) -> Result<String, Fallo> {
        let clave = self.clave.as_deref().ok_or_else(|| Fallo::Otro("deepseek: no hay clave de API".into()))?;
        let respuesta: Value = self
            .agente
            .post(API)
            .set("Authorization", &format!("Bearer {clave}"))
            .send_json(self.cuerpo())
            .map_err(|e| fallo_http("deepseek", e))?
            .into_json()
            .map_err(|e| Fallo::Otro(format!("deepseek: {e}")))?;
        self.uso.push(respuesta["usage"].clone());
        let texto = texto_de(&respuesta)?;
        // Its reasoning is not sent back: without tools it would be ignored.
        self.mensajes.push(json!({"role": "assistant", "content": texto}));
        Ok(texto)
    }
}

impl Conector for DeepSeek {
    fn nombre(&self) -> &'static str {
        "deepseek"
    }

    fn primera(&mut self, _: &Path, pedido: &str, hojas: &[PathBuf]) -> Result<String, Fallo> {
        self.mensajes = vec![
            json!({"role": "system", "content": SISTEMA}),
            json!({"role": "user", "content": usuario(ve_imagenes(&self.modelo), pedido, hojas)?}),
        ];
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

/// The first message: the contact sheets, each under its name, and then
/// the prompt; a model that cannot see them gets the prompt with a warning.
fn usuario(ve_imagenes: bool, pedido: &str, hojas: &[PathBuf]) -> std::io::Result<Value> {
    if hojas.is_empty() {
        return Ok(json!(pedido));
    }
    if !ve_imagenes {
        return Ok(json!(format!("{SIN_IMAGENES}{pedido}")));
    }
    let mut contenido = Vec::new();
    for hoja in hojas {
        let nombre = hoja.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let datos = base64::engine::general_purpose::STANDARD.encode(std::fs::read(hoja)?);
        contenido.push(json!({"type": "text", "text": format!("Hoja {nombre}:")}));
        contenido.push(json!({"type": "image_url", "image_url": {"url": format!("data:image/jpeg;base64,{datos}")}}));
    }
    contenido.push(json!({"type": "text", "text": pedido}));
    Ok(Value::Array(contenido))
}

/// What the model wrote; an answer cut short by the token limit is a
/// failure, not a plan, and so is a blank one: JSON mode replaces with
/// spaces what it cannot take for JSON.
fn texto_de(respuesta: &Value) -> Result<String, Fallo> {
    let eleccion = &respuesta["choices"][0];
    if eleccion["finish_reason"] == "length" {
        return Err(Fallo::Otro(
            "deepseek: la respuesta se cortó por el límite de tokens (ia.deepseek.max_tokens)".into(),
        ));
    }
    let texto = eleccion["message"]["content"].as_str().unwrap_or_default();
    if texto.trim().is_empty() {
        return Err(Fallo::Otro("deepseek: la respuesta llegó en blanco (no era JSON)".into()));
    }
    Ok(texto.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hojas(nombre: &str) -> Vec<PathBuf> {
        let carpeta = std::env::temp_dir().join(format!("komunta-deepseek-{nombre}-{}", std::process::id()));
        std::fs::create_dir_all(&carpeta).unwrap();
        let hoja = carpeta.join("hoja_01.jpg");
        std::fs::write(&hoja, b"jpg").unwrap();
        vec![hoja]
    }

    fn con(opciones: Value) -> DeepSeek {
        let entorno = Entorno { config: json!({"ia": {"deepseek": opciones}}), ..Entorno::default() };
        DeepSeek::new(&entorno, Some("clave".into()))
    }

    #[test]
    fn the_flash_model_sees_each_sheet_under_its_name_and_then_reads_the_prompt() {
        let hojas = hojas("flash");
        let mensaje = usuario(true, "pedido JSON", &hojas).unwrap();
        let tipos: Vec<&str> = mensaje.as_array().unwrap().iter().filter_map(|p| p["type"].as_str()).collect();
        assert_eq!(tipos, ["text", "image_url", "text"]);
        assert_eq!(mensaje[0]["text"], "Hoja hoja_01.jpg:");
        assert_eq!(mensaje[1]["image_url"]["url"], "data:image/jpeg;base64,anBn");
        assert_eq!(mensaje[2]["text"], "pedido JSON");
    }

    #[test]
    fn the_pro_model_gets_text_only_with_a_warning_and_no_sheets_means_no_warning() {
        let hojas = hojas("pro");
        let mensaje = usuario(false, "pedido JSON", &hojas).unwrap();
        let texto = mensaje.as_str().unwrap();
        assert!(texto.starts_with("(Este modelo no puede ver imágenes"));
        assert!(texto.ends_with("pedido JSON"));
        assert_eq!(usuario(false, "pedido JSON", &[]).unwrap(), json!("pedido JSON"));
    }

    #[test]
    fn the_body_asks_for_json_with_the_models_own_thinking() {
        let mut ia = con(json!({"modelo": "deepseek-v4-pro", "razonamiento": "max"}));
        ia.mensajes = vec![json!({"role": "user", "content": "hola"})];
        let cuerpo = ia.cuerpo();
        assert_eq!(cuerpo["model"], "deepseek-v4-pro");
        assert_eq!(cuerpo["reasoning_effort"], "max");
        assert_eq!(cuerpo["response_format"], json!({"type": "json_object"}));
        assert_eq!(cuerpo["max_tokens"], MAX_TOKENS);
        assert_eq!(cuerpo["messages"][0]["content"], "hola");
        let por_defecto = con(json!({})).cuerpo();
        assert_eq!((por_defecto["model"].clone(), por_defecto["reasoning_effort"].clone()), (json!("deepseek-flash"), json!("high")));
    }

    #[test]
    fn no_thinking_is_asked_for_with_the_switch_not_with_an_effort() {
        let cuerpo = con(json!({"razonamiento": "none"})).cuerpo();
        assert_eq!(cuerpo["thinking"], json!({"type": "disabled"}));
        assert!(cuerpo.get("reasoning_effort").is_none());
        assert!(con(json!({"razonamiento": "low"})).cuerpo().get("thinking").is_none());
    }

    #[test]
    fn a_blank_answer_is_a_failure() {
        let en_blanco = json!({"choices": [{"finish_reason": "stop", "message": {"content": "   "}}]});
        let Err(Fallo::Otro(motivo)) = texto_de(&en_blanco) else { panic!("debía fallar") };
        assert!(motivo.contains("en blanco"));
    }

    #[test]
    fn an_answer_cut_by_the_token_limit_is_a_failure() {
        let cortada = json!({"choices": [{"finish_reason": "length", "message": {"content": "{\"tomas\": ["}}]});
        let Err(Fallo::Otro(motivo)) = texto_de(&cortada) else { panic!("debía fallar") };
        assert!(motivo.contains("límite de tokens"));
        let buena = json!({"choices": [{"finish_reason": "stop", "message": {"content": "{}", "reasoning_content": "pienso"}}]});
        assert_eq!(texto_de(&buena).unwrap(), "{}");
    }

    #[test]
    fn a_model_that_cannot_see_is_swapped_where_pictures_are_needed() {
        assert_eq!(con_imagenes("deepseek-v4-pro".into()), "deepseek-flash");
        assert_eq!(con_imagenes("deepseek-v4-flash".into()), "deepseek-v4-flash");
        assert!(ve_imagenes("deepseek-flash") && !ve_imagenes("deepseek-v4-pro"));
    }

    #[test]
    fn without_a_key_it_says_so_instead_of_calling() {
        let entorno = Entorno { config: json!({"ia": {}}), ..Entorno::default() };
        let mut ia = DeepSeek::new(&entorno, None);
        assert_eq!(ia.corregir(Path::new("."), "x"), Err(Fallo::Otro("deepseek: no hay clave de API".into())));
    }
}
