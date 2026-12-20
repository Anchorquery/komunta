//! Gemini planning by API key. The conversation is kept here, not by
//! Google, so it can go on with another model when the chosen one runs
//! out of today's quota or is overloaded: each model has a quota of its
//! own, counted in the cache shared with the description. The engine's
//! `Google` in `cerebros/apis.py`.

use std::path::{Path, PathBuf};

use analisis::descripcion::cuota::Cuota;
use analisis::descripcion::google::{ErrorGemini, Gemini, con_reintentos, texto_de};
use base64::Engine;
use serde_json::{Value, json};

use super::cadena::Entorno;
use super::cerebro::{Conector, Fallo};

const MODELO: &str = "gemini-flash-latest";

/// Gemini by API key.
pub struct Google {
    gemini: Option<Gemini>,
    modelos: Vec<String>,
    cuota: Cuota,
    /// How hard it thinks (`ia.google.razonamiento`): low, medium or high;
    /// None leaves each model as it is set.
    razonamiento: Option<String>,
    historial: Vec<Value>,
    uso: Vec<Value>,
}

impl Google {
    /// Gemini as `ia.google` sets it, with key `clave`.
    pub fn new(entorno: &Entorno, clave: Option<String>) -> Self {
        Self {
            gemini: clave.map(|clave| Gemini::new(clave, entorno.limite())),
            modelos: modelos(entorno.opciones("google")),
            cuota: Cuota::en(entorno.cuota.clone()),
            razonamiento: entorno.opciones("google")["razonamiento"]
                .as_str()
                .filter(|r| !r.is_empty())
                .map(str::to_owned),
            historial: Vec::new(),
            uso: Vec::new(),
        }
    }

    fn enviar(&mut self, partes: Vec<Value>) -> Result<String, Fallo> {
        let gemini = self.gemini.as_ref().ok_or_else(|| Fallo::Otro("google: no hay clave de API".into()))?;
        let turno = json!({"role": "user", "parts": partes});
        let mut turnos = self.historial.clone();
        turnos.push(turno.clone());
        let razonamiento = self.razonamiento.as_deref();
        let respuesta = con_reintentos(
            &self.cuota,
            &self.modelos,
            |modelo| gemini.conversar(modelo, &turnos, ajustes(modelo, razonamiento)),
            std::thread::sleep,
        )
        .map_err(|error| match error {
            ErrorGemini::CuotaAgotada(renovacion) => Fallo::Cuota(renovacion),
            otro => Fallo::Otro(otro.to_string()),
        })?;
        let texto = texto_de(&respuesta);
        self.historial.push(turno);
        self.historial.push(json!({"role": "model", "parts": [{"text": texto}]}));
        self.uso.push(respuesta["usageMetadata"].clone());
        Ok(texto)
    }
}

impl Conector for Google {
    fn nombre(&self) -> &'static str {
        "google"
    }

    fn primera(&mut self, _: &Path, pedido: &str, hojas: &[PathBuf]) -> Result<String, Fallo> {
        let mut partes = Vec::new();
        for hoja in hojas {
            let datos = base64::engine::general_purpose::STANDARD.encode(std::fs::read(hoja)?);
            partes.push(json!({"inlineData": {"mimeType": "image/jpeg", "data": datos}}));
        }
        partes.push(json!({"text": pedido}));
        self.historial.clear();
        self.enviar(partes)
    }

    fn corregir(&mut self, _: &Path, mensaje: &str) -> Result<String, Fallo> {
        self.enviar(vec![json!({"text": mensaje})])
    }

    fn uso(&self) -> &[Value] {
        &self.uso
    }
}

/// What a request to `modelo` is set to: JSON out and, when the team chose
/// a level, how much the model thinks.
fn ajustes(modelo: &str, nivel: Option<&str>) -> Value {
    let mut ajustes = json!({"responseMimeType": "application/json"});
    if let Some(pensamiento) = nivel.and_then(|nivel| pensamiento(modelo, nivel)) {
        ajustes["thinkingConfig"] = pensamiento;
    }
    ajustes
}

/// How much `modelo` thinks at `nivel`. Gemini 2 takes a budget of thought
/// tokens (-1 lets it decide how many); later models take a level, and
/// "low", "medium" and "high" are the ones every one of them accepts. The
/// two are never mixed: a model refuses the other's.
fn pensamiento(modelo: &str, nivel: &str) -> Option<Value> {
    if modelo.starts_with("gemini-2") {
        let presupuesto = match nivel {
            "low" => 1024,
            "medium" => 8192,
            "high" => -1,
            _ => return None,
        };
        return Some(json!({"thinkingBudget": presupuesto}));
    }
    matches!(nivel, "low" | "medium" | "high").then(|| json!({"thinkingLevel": nivel}))
}

/// The model chosen and, behind it, `respaldo`'s, once each: the engine's
/// `modelos_google`.
fn modelos(opciones: &Value) -> Vec<String> {
    let principal = opciones["modelo"].as_str().unwrap_or(MODELO);
    let respaldo = opciones["respaldo"].as_array().into_iter().flatten().filter_map(Value::as_str);
    let mut modelos: Vec<String> = Vec::new();
    for modelo in std::iter::once(principal).chain(respaldo) {
        if !modelo.is_empty() && !modelos.iter().any(|m| m == modelo) {
            modelos.push(modelo.to_owned());
        }
    }
    modelos
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_model_is_told_how_much_to_think_the_way_its_generation_takes() {
        let pensamiento = |modelo, nivel| ajustes(modelo, nivel)["thinkingConfig"].clone();
        assert_eq!(pensamiento("gemini-flash-latest", Some("high")), json!({"thinkingLevel": "high"}));
        assert_eq!(pensamiento("gemini-3.8-flash", Some("low")), json!({"thinkingLevel": "low"}));
        assert_eq!(pensamiento("gemini-2.5-flash", Some("low")), json!({"thinkingBudget": 1024}));
        assert_eq!(pensamiento("gemini-2.5-pro", Some("high")), json!({"thinkingBudget": -1}));
    }

    #[test]
    fn with_no_level_chosen_or_one_it_does_not_know_nothing_is_set() {
        for nivel in [None, Some("minimal"), Some("")] {
            for modelo in ["gemini-flash-latest", "gemini-2.5-flash"] {
                assert_eq!(ajustes(modelo, nivel), json!({"responseMimeType": "application/json"}));
            }
        }
    }

    #[test]
    fn the_chosen_model_goes_first_then_the_backups_once() {
        let opciones = json!({"modelo": "b", "respaldo": ["a", "b", ""]});
        assert_eq!(modelos(&opciones), ["b", "a"]);
        assert_eq!(modelos(&Value::Null), [MODELO]);
    }
}
