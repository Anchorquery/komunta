// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! `ia-local.json`: lo que el instalador (`scripts/ia-local`) deja escrito
//! para que Komunta sepa dónde está la IA local.
//!
//! Está en `<datos de Komunta>/ia-local/ia-local.json`
//! (`%LOCALAPPDATA%\app.komunta.editor\ia-local\` en Windows,
//! `~/.local/share/app.komunta.editor/ia-local/` en Linux), o donde diga la
//! variable `KOMUNTA_IA_LOCAL`. Sin archivo vale todo por defecto: ComfyUI
//! en `127.0.0.1:8188`, Ollama en `127.0.0.1:11434` y Google de respaldo.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// La variable que apunta a otro `ia-local.json`.
pub const VARIABLE: &str = "KOMUNTA_IA_LOCAL";

/// La configuración de la IA local.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Config {
    /// El perfil de tarjeta que eligió el instalador: `8gb`, `12gb`,
    /// `16gb`, `24gb` o `cpu`.
    pub perfil: Option<String>,
    /// ComfyUI.
    pub comfy: Comfy,
    /// Qué flujo usar para cada cosa, por su id; lo que no se diga lo
    /// elige Komunta según los modelos que haya.
    pub flujos: Preferidos,
    /// Ollama, el cerebro local del agente.
    pub ollama: Ollama,
    /// Si el agente habla con el modelo de Ollama en vez de con una API.
    pub agente_local: bool,
    /// A qué API se recurre cuando lo local no puede.
    pub respaldo: Respaldo,
}

/// Dónde está ComfyUI.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Comfy {
    /// Su dirección.
    pub url: String,
    /// Su carpeta (la que tiene `main.py` y `models`), para saber qué
    /// modelos hay sin preguntarle.
    pub carpeta: Option<PathBuf>,
    /// Cómo arrancarlo si no está en marcha: un programa o script.
    pub arrancar: Option<PathBuf>,
}

impl Default for Comfy {
    fn default() -> Self {
        Self {
            url: "http://127.0.0.1:8188".into(),
            carpeta: None,
            arrancar: None,
        }
    }
}

/// El flujo preferido para cada cosa.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Preferidos {
    /// Texto a vídeo.
    pub video_texto: Option<String>,
    /// Imagen a vídeo.
    pub video_imagen: Option<String>,
    /// Texto a imagen.
    pub imagen: Option<String>,
}

/// Ollama.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Ollama {
    /// Su dirección.
    pub url: String,
    /// El modelo del agente, como lo nombra Ollama (`qwen3.5:9b`).
    pub modelo: Option<String>,
}

impl Default for Ollama {
    fn default() -> Self {
        Self {
            url: "http://127.0.0.1:11434".into(),
            modelo: None,
        }
    }
}

/// La API de respaldo.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Respaldo {
    /// `google` o `ninguna`.
    pub api: String,
    /// El modelo de vídeo de Google.
    pub modelo_video: String,
    /// El modelo de imagen de Google.
    pub modelo_imagen: String,
}

impl Default for Respaldo {
    fn default() -> Self {
        Self {
            api: "google".into(),
            modelo_video: "gemini-omni-1.2-flash".into(),
            modelo_imagen: "gemini-nano-banana-3".into(),
        }
    }
}

impl Respaldo {
    /// Si hay respaldo por API.
    pub fn activo(&self) -> bool {
        self.api.eq_ignore_ascii_case("google")
    }
}

impl Config {
    /// Dónde está el archivo, con `datos` la carpeta de datos de Komunta.
    pub fn ruta(datos: &Path) -> PathBuf {
        std::env::var_os(VARIABLE)
            .map(PathBuf::from)
            .unwrap_or_else(|| datos.join("ia-local").join("ia-local.json"))
    }

    /// La carpeta de los flujos propios del equipo, junto al archivo.
    pub fn carpeta_flujos(ruta: &Path) -> PathBuf {
        ruta.parent().unwrap_or(Path::new(".")).join("flujos")
    }

    /// La configuración en `ruta`; la de por defecto si no hay archivo.
    pub fn cargar(ruta: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(ruta) {
            Ok(texto) => serde_json::from_str(texto.trim_start_matches('\u{feff}'))
                .map_err(|error| format!("{} está mal escrito: {error}", ruta.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(format!("no se puede leer {}: {error}", ruta.display())),
        }
    }

    /// Escribe la configuración en `ruta` (la página de Ajustes la cambia).
    pub fn guardar(&self, ruta: &Path) -> Result<(), String> {
        if let Some(carpeta) = ruta.parent() {
            std::fs::create_dir_all(carpeta)
                .map_err(|error| format!("no se puede crear {}: {error}", carpeta.display()))?;
        }
        let texto = serde_json::to_string_pretty(self).map_err(|error| error.to_string())?;
        std::fs::write(ruta, texto)
            .map_err(|error| format!("no se puede escribir {}: {error}", ruta.display()))
    }

    /// La carpeta `models` de ComfyUI, si se sabe.
    pub fn modelos(&self) -> Option<PathBuf> {
        self.comfy
            .carpeta
            .as_ref()
            .map(|carpeta| carpeta.join("models"))
    }

    /// El modelo de Ollama como lo nombra genai (`ollama::qwen3.5:9b`),
    /// si el agente debe ir en local.
    pub fn modelo_agente(&self) -> Option<String> {
        if !self.agente_local {
            return None;
        }
        self.ollama
            .modelo
            .as_deref()
            .map(|modelo| format!("ollama::{modelo}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_file_is_every_default() {
        let config = Config::cargar(Path::new("/no/existe/ia-local.json")).unwrap();
        assert_eq!(config, Config::default());
        assert_eq!(config.comfy.url, "http://127.0.0.1:8188");
        assert!(config.respaldo.activo());
        assert_eq!(config.modelo_agente(), None);
    }

    #[test]
    fn what_the_installer_writes_reads_and_missing_fields_take_defaults() {
        let texto = r#"{
            "perfil": "16gb",
            "comfy": {"carpeta": "C:/IA/ComfyUI"},
            "flujos": {"video_texto": "wan22_14b_texto"},
            "ollama": {"modelo": "qwen3.5:9b"},
            "agente_local": true,
            "respaldo": {"api": "ninguna"}
        }"#;
        let config: Config = serde_json::from_str(texto).unwrap();
        assert_eq!(config.comfy.url, "http://127.0.0.1:8188");
        assert_eq!(
            config.modelos().unwrap(),
            Path::new("C:/IA/ComfyUI").join("models")
        );
        assert_eq!(
            config.flujos.video_texto.as_deref(),
            Some("wan22_14b_texto")
        );
        assert_eq!(
            config.modelo_agente().as_deref(),
            Some("ollama::qwen3.5:9b")
        );
        assert!(!config.respaldo.activo());
        assert_eq!(config.respaldo.modelo_video, "gemini-omni-1.2-flash");
    }

    #[test]
    fn a_file_with_a_byte_order_mark_still_reads() {
        let ruta = std::env::temp_dir().join(format!("komunta-bom-{}.json", std::process::id()));
        std::fs::write(&ruta, "\u{feff}{\"perfil\": \"8gb\"}").unwrap();
        let config = Config::cargar(&ruta).unwrap();
        let _ = std::fs::remove_file(&ruta);
        assert_eq!(config.perfil.as_deref(), Some("8gb"));
    }

    #[test]
    fn what_is_saved_reads_back_the_same() {
        let ruta = std::env::temp_dir().join(format!(
            "komunta-guardar-{}/ia-local.json",
            std::process::id()
        ));
        let mut config = Config::default();
        config.agente_local = true;
        config.ollama.modelo = Some("qwen3.5:9b".into());
        config.respaldo.api = "ninguna".into();
        config.guardar(&ruta).unwrap();
        assert_eq!(Config::cargar(&ruta).unwrap(), config);
        let _ = std::fs::remove_dir_all(ruta.parent().unwrap());
    }

    #[test]
    fn the_team_s_flows_sit_beside_the_file() {
        let ruta = Path::new("/datos/ia-local/ia-local.json");
        assert_eq!(
            Config::carpeta_flujos(ruta),
            Path::new("/datos/ia-local/flujos")
        );
    }
}
