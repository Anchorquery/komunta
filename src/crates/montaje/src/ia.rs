//! Which AI does what, as the team chose in Settings - who plans, who
//! describes, which whisper hears each language - and how those choices
//! go over the montage's settings for a run ([`crate::Datos::ajustes`]).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::proveedores::Proveedor;

/// The AIs that can plan, by the settings' name for each.
pub const CEREBROS: [&str; 9] = [
    "claude_code",
    "anthropic",
    "google",
    "openai",
    "deepseek",
    "codex",
    "gemini_cli",
    "ollama",
    "manual",
];

/// Who describes the clips to the planner: an API with its key, or a
/// command-line AI on the subscription signed in, with none.
pub const DESCRIPCIONES: [&str; 9] = [
    "auto",
    "google",
    "anthropic",
    "deepseek",
    "codex",
    "gemini_cli",
    "claude_code",
    "ollama",
    "ninguno",
];

/// How hard Codex thinks: "" leaves it as Codex is set.
pub const ESFUERZOS_CODEX: [&str; 5] = ["", "low", "medium", "high", "xhigh"];

/// How hard DeepSeek thinks over the plan: not at all, a little, much or
/// as much as it can.
pub const ESFUERZOS_DEEPSEEK: [&str; 4] = ["none", "low", "high", "max"];

/// How hard GPT thinks over the plan: what gpt-5.5 takes, from none to
/// xhigh. The o-series takes only low to high, and is held to them.
pub const ESFUERZOS_OPENAI: [&str; 5] = ["none", "low", "medium", "high", "xhigh"];

/// How hard Gemini thinks over the plan: "" leaves it as the model is set.
/// "minimal" is not offered: 3.8 Flash and 3.1 Pro refuse it.
pub const ESFUERZOS_GOOGLE: [&str; 4] = ["", "low", "medium", "high"];

/// How hard Claude thinks over the plan.
pub const ESFUERZOS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// The whisper models the montage offers, by their ggml id: the ones that
/// hear Spanish and Basque well enough for a montage.
const WHISPER: [&str; 6] = [
    "tiny",
    "base",
    "small",
    "large-v3-turbo-q5_0",
    "large-v3-q5_0",
    "large-v3-eu",
];

/// The whisper that hears Spanish when none is chosen.
pub const WHISPER_ES: &str = "large-v3-q5_0";
/// The whisper that hears Basque when none is chosen: the Basque
/// fine-tune.
pub const WHISPER_EU: &str = "large-v3-eu";

/// Whether the montage offers the whisper Komunta keeps as `id`.
pub fn whisper_ofrecido(id: &str) -> bool {
    WHISPER.contains(&id)
}

/// The team's AI choices. Each None is the settings' own.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Ia {
    /// The planner, by its name in [`CEREBROS`].
    pub cerebro: Option<String>,
    /// Who takes over, in order, when the planner fails.
    pub respaldo: Option<Vec<String>>,
    /// The model per API provider, by the provider's id, and Codex's
    /// under "codex".
    pub modelos: BTreeMap<String, String>,
    /// Claude's effort, for the Anthropic API.
    pub esfuerzo: Option<String>,
    /// Who describes the clips ([`DESCRIPCIONES`]).
    pub descripcion: Option<String>,
    /// How hard Codex thinks, planning or describing ([`ESFUERZOS_CODEX`]).
    pub esfuerzo_codex: Option<String>,
    /// How hard DeepSeek thinks over the plan ([`ESFUERZOS_DEEPSEEK`]).
    pub esfuerzo_deepseek: Option<String>,
    /// How hard GPT thinks over the plan ([`ESFUERZOS_OPENAI`]).
    pub esfuerzo_openai: Option<String>,
    /// How hard Gemini thinks over the plan ([`ESFUERZOS_GOOGLE`]).
    pub esfuerzo_google: Option<String>,
    /// The whisper that hears Spanish, by its ggml id.
    pub transcripcion_es: Option<String>,
    /// The whisper that hears Basque, by its ggml id.
    pub transcripcion_eu: Option<String>,
    /// "auto", "cpu" or "gpu" for montage and automatic captions.
    pub transcripcion_dispositivo: Option<String>,
    /// Whether the plan goes back to the planner once with what the
    /// review finds that it can fix; None is yes.
    pub segunda_pasada: Option<bool>,
}

impl Ia {
    /// The plan is reviewed and corrected once by itself.
    pub fn repasa(&self) -> bool {
        self.segunda_pasada != Some(false)
    }

    /// Saved processing device; old and unknown settings mean automatic mode.
    pub fn whisper_device(&self) -> &str {
        match self.transcripcion_dispositivo.as_deref() {
            Some("cpu") => "cpu",
            Some("gpu") => "gpu",
            _ => "auto",
        }
    }

    /// The whisper models that hear Spanish and Basque, by their ggml ids:
    /// the chosen ones, or [`WHISPER_ES`] and [`WHISPER_EU`].
    pub fn whisper(&self) -> (&str, &str) {
        (
            self.transcripcion_es.as_deref().unwrap_or(WHISPER_ES),
            self.transcripcion_eu.as_deref().unwrap_or(WHISPER_EU),
        )
    }

    /// The plan is made on this computer and the team named nobody to take
    /// over: nothing goes to the cloud behind its back.
    pub fn solo_local(&self) -> bool {
        self.cerebro.as_deref() == Some("ollama") && self.respaldo.is_none()
    }

    /// The model chosen for `proveedor`, or its default.
    pub fn modelo(&self, proveedor: Proveedor) -> &str {
        self.modelos
            .get(proveedor.id())
            .map(String::as_str)
            .unwrap_or_else(|| proveedor.modelo_por_defecto())
    }

    /// These choices as dotted settings: `{"ia.respaldo": [...],
    /// "ia.google.modelo": ...}`. The planner is not among them: it is
    /// `ia.modo`, set apart.
    pub fn cambios(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut ajustes = serde_json::Map::new();
        let mut poner = |clave: String, valor: serde_json::Value| {
            ajustes.insert(clave, valor);
        };
        if let Some(respaldo) = &self.respaldo {
            poner("ia.respaldo".into(), respaldo.clone().into());
        } else if self.solo_local() {
            poner("ia.respaldo".into(), serde_json::json!([]));
        }
        for (proveedor, modelo) in &self.modelos {
            poner(format!("ia.{proveedor}.modelo"), modelo.clone().into());
        }
        if let Some(esfuerzo) = &self.esfuerzo {
            poner("ia.anthropic.esfuerzo".into(), esfuerzo.clone().into());
        }
        if let Some(esfuerzo) = self.esfuerzo_codex.as_ref().filter(|e| !e.is_empty()) {
            poner("ia.codex.esfuerzo".into(), esfuerzo.clone().into());
        }
        if let Some(esfuerzo) = &self.esfuerzo_deepseek {
            poner("ia.deepseek.razonamiento".into(), esfuerzo.clone().into());
        }
        if let Some(esfuerzo) = &self.esfuerzo_openai {
            poner("ia.openai.razonamiento".into(), esfuerzo.clone().into());
        }
        if let Some(esfuerzo) = self.esfuerzo_google.as_ref().filter(|e| !e.is_empty()) {
            poner("ia.google.razonamiento".into(), esfuerzo.clone().into());
        }
        match self.descripcion.as_deref() {
            Some("ninguno") => poner("descripcion.modo".into(), "ninguno".into()),
            Some(proveedor) => {
                poner("descripcion.modo".into(), "auto".into());
                poner("descripcion.proveedor".into(), proveedor.into());
            }
            None => {}
        }
        ajustes
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    #[test]
    fn planning_on_this_computer_leaves_the_cloud_out_unless_it_is_asked_for() {
        let mut ia = Ia {
            cerebro: Some("ollama".into()),
            ..Ia::default()
        };
        assert_eq!(ia.cambios()["ia.respaldo"], json!([]));
        ia.respaldo = Some(vec!["google".into()]);
        assert_eq!(ia.cambios()["ia.respaldo"], json!(["google"]));
        assert!(!Ia::default().cambios().contains_key("ia.respaldo"));
    }

    #[test]
    fn old_settings_keep_automatic_processing_and_explicit_choices_are_persisted() {
        let old: Ia = serde_json::from_str(r#"{"cerebro":"codex"}"#).unwrap();
        assert_eq!(old.whisper_device(), "auto");
        for choice in ["cpu", "gpu"] {
            let chosen = Ia {
                transcripcion_dispositivo: Some(choice.into()),
                ..old.clone()
            };
            let restored: Ia =
                serde_json::from_str(&serde_json::to_string(&chosen).unwrap()).unwrap();
            assert_eq!(restored.whisper_device(), choice);
            assert_eq!(restored.cerebro.as_deref(), Some("codex"));
        }
    }

    #[test]
    fn nothing_chosen_changes_nothing() {
        assert!(Ia::default().cambios().is_empty());
        assert_eq!(
            Ia::default().modelo(Proveedor::Anthropic),
            "claude-opus-5-5"
        );
    }

    #[test]
    fn choices_become_the_settings_names() {
        let ia = Ia {
            cerebro: Some("anthropic".into()),
            respaldo: Some(vec!["google".into()]),
            modelos: BTreeMap::from([("anthropic".into(), "claude-sonnet-5-5".into())]),
            esfuerzo: Some("medium".into()),
            descripcion: Some("google".into()),
            esfuerzo_codex: Some("low".into()),
            esfuerzo_deepseek: None,
            esfuerzo_openai: None,
            esfuerzo_google: None,
            transcripcion_es: Some("large-v3-turbo-q5_0".into()),
            transcripcion_eu: None,
            transcripcion_dispositivo: None,
            segunda_pasada: None,
        };
        assert_eq!(
            Value::Object(ia.cambios()),
            json!({
                "ia.respaldo": ["google"],
                "ia.anthropic.modelo": "claude-sonnet-5-5",
                "ia.anthropic.esfuerzo": "medium",
                "ia.codex.esfuerzo": "low",
                "descripcion.modo": "auto",
                "descripcion.proveedor": "google"
            })
        );
        assert_eq!(ia.modelo(Proveedor::Anthropic), "claude-sonnet-5-5");
        assert_eq!(ia.whisper(), ("large-v3-turbo-q5_0", WHISPER_EU));
    }

    #[test]
    fn deepseek_s_thinking_goes_to_its_own_setting() {
        let ia = Ia {
            esfuerzo_deepseek: Some("none".into()),
            ..Ia::default()
        };
        assert_eq!(
            Value::Object(ia.cambios()),
            json!({"ia.deepseek.razonamiento": "none"})
        );
    }

    #[test]
    fn gpt_and_gemini_think_as_their_own_settings_and_gemini_s_own_level_sets_nothing() {
        let ia = Ia {
            esfuerzo_openai: Some("xhigh".into()),
            esfuerzo_google: Some("medium".into()),
            ..Ia::default()
        };
        assert_eq!(
            Value::Object(ia.cambios()),
            json!({"ia.openai.razonamiento": "xhigh", "ia.google.razonamiento": "medium"})
        );
        let del_modelo = Ia {
            esfuerzo_google: Some(String::new()),
            ..Ia::default()
        };
        assert!(del_modelo.cambios().is_empty());
    }

    #[test]
    fn no_description_turns_it_off() {
        let ia = Ia {
            descripcion: Some("ninguno".into()),
            ..Ia::default()
        };
        assert_eq!(
            Value::Object(ia.cambios()),
            json!({"descripcion.modo": "ninguno"})
        );
    }

    #[test]
    fn an_empty_fallback_is_said_outright() {
        let ia = Ia {
            respaldo: Some(Vec::new()),
            ..Ia::default()
        };
        assert_eq!(Value::Object(ia.cambios()), json!({"ia.respaldo": []}));
    }

    #[test]
    fn english_only_whispers_are_not_offered() {
        assert!(whisper_ofrecido(WHISPER_ES));
        assert!(whisper_ofrecido(WHISPER_EU));
        assert!(!whisper_ofrecido("base.en"));
    }

    #[test]
    fn the_saved_planner_keeps_its_place_in_settings() {
        let ia: Ia = serde_json::from_str(r#"{"cerebro": "codex"}"#).unwrap();
        assert_eq!(ia.cerebro.as_deref(), Some("codex"));
        assert_eq!(ia.respaldo, None);
    }
}
