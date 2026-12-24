// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! Ajustes › Montaje e IA, la sección «IA local»: lo que dejó el
//! instalador de `scripts/ia-local` (`ia-local.json`), con qué piensa el
//! agente, a qué API se recurre cuando lo local no puede y botones para
//! arrancar ComfyUI, abrirlo y abrir la carpeta de flujos propios.
//!
//! Publicar no llama a la red: el estado se lee del archivo y de la
//! carpeta de modelos de ComfyUI.

use std::path::{Path, PathBuf};

use generativo::config::Config;
use slint::{ModelRc, SharedString, VecModel};

use crate::i18n::{t, tf};
use crate::platform;
use crate::studio::Studio;
use crate::ui::MontajeSettingsData;

/// Dónde está `ia-local.json` para este Komunta.
fn ruta(studio: &Studio) -> PathBuf {
    Config::ruta(&studio.host.dirs.data)
}

/// La configuración, o la de por defecto si el archivo falta o está mal.
fn config(studio: &Studio) -> (Config, Option<String>) {
    match Config::cargar(&ruta(studio)) {
        Ok(config) => (config, None),
        Err(error) => (Config::default(), Some(error)),
    }
}

/// Los `ajustes` del montaje con el Ollama de `ia-local.json`, salvo lo que
/// ya digan ellos.
pub fn con_ollama(mut ajustes: serde_json::Value) -> serde_json::Value {
    let config = concat_host::dirs::AppDirs::locate()
        .and_then(|dirs| Config::cargar(&Config::ruta(&dirs.data)))
        .unwrap_or_default();
    let propios = &mut ajustes["ia"]["ollama"];
    if propios["url"].is_null() {
        propios["url"] = config.ollama.url.into();
    }
    if propios["modelo"].is_null() {
        propios["modelo"] = config.ollama.modelo.into();
    }
    ajustes
}

/// La sección como la dibuja la ventana, en `datos`.
pub fn publicar(studio: &Studio, datos: &mut MontajeSettingsData) {
    let ruta = ruta(studio);
    let instalado = ruta.exists();
    let (config, error) = config(studio);
    datos.local_installed = instalado;
    datos.local_status = match error {
        Some(error) => error.into(),
        None if !instalado => t("montaje.localNotInstalled").into(),
        None => estado(&config, &ruta).into(),
    };
    datos.local_agent = i32::from(config.agente_local);
    let ollama = config
        .ollama
        .modelo
        .clone()
        .unwrap_or_else(|| t("montaje.localNoModel"));
    datos.local_agents = strings([
        t("montaje.localAgentApi"),
        tf("montaje.localAgentOllama", &[&ollama]),
    ]);
    datos.local_fallback = i32::from(!config.respaldo.activo());
    super::montaje_ia_instalar::publicar(studio, &config, instalado, datos);
    datos.local_fallbacks = strings([
        t("montaje.localFallbackGoogle"),
        t("montaje.localFallbackNone"),
    ]);
}

/// Una línea: perfil, flujos con sus modelos y modelo del agente.
fn estado(config: &Config, ruta: &Path) -> String {
    let perfil = config.perfil.clone().unwrap_or_else(|| "?".into());
    let flujos = generativo::flujo::todos(Some(&Config::carpeta_flujos(ruta)));
    let listos = match config.modelos() {
        Some(modelos) => flujos
            .iter()
            .filter(|f| f.faltan(&modelos).is_empty())
            .count(),
        None => 0,
    };
    let agente = config
        .ollama
        .modelo
        .clone()
        .unwrap_or_else(|| t("montaje.localNoModel"));
    tf(
        "montaje.localStatus",
        &[&perfil, &listos, &flujos.len(), &agente],
    )
}

/// Una elección: `local-agent` o `local-fallback`. Se guarda en
/// `ia-local.json`; el agente la lee al empezar cada conversación.
pub fn elegido(campo: &str, indice: i32, studio: &mut Studio) {
    if campo == "local-profile" {
        super::montaje_ia_instalar::elegido(indice);
        return;
    }
    let ruta = ruta(studio);
    let (mut config, error) = config(studio);
    if let Some(error) = error {
        studio.notify(&error, true);
        return;
    }
    match campo {
        "local-agent" => config.agente_local = indice == 1,
        "local-fallback" => {
            config.respaldo.api = if indice == 1 { "ninguna" } else { "google" }.into()
        }
        _ => return,
    }
    if let Err(error) = config.guardar(&ruta) {
        studio.notify(&error, true);
    }
}

/// Un botón: `local-start`, `local-use`, `local-open` o `local-flows`. Devuelve si era
/// de esta sección.
pub fn accion(nombre: &str, studio: &mut Studio) -> bool {
    let (config, _) = config(studio);
    if super::montaje_ia_instalar::accion(nombre, studio, &config) {
        return true;
    }
    let resultado = match nombre {
        "local-start" => match config.comfy.arrancar.as_deref() {
            Some(programa) => generativo::arrancar(programa)
                .map(|_| studio.notify(&t("montaje.localStarting"), false))
                .map_err(|error| error.to_string()),
            None => Err(t("montaje.localNoStarter")),
        },
        "local-use" => {
            let titulo = t("montaje.localUse");
            crate::host::after_dialog(
                move || platform::pick_folder(&titulo, ""),
                |studio, _, _, carpeta| usar(studio, &carpeta),
            );
            Ok(())
        }
        "local-open" => platform::open_link(&config.comfy.url),
        "local-flows" => {
            let carpeta = Config::carpeta_flujos(&ruta(studio));
            let _ = std::fs::create_dir_all(&carpeta);
            platform::reveal(&carpeta.to_string_lossy())
        }
        _ => return false,
    };
    if let Err(error) = resultado {
        studio.notify(&error, true);
    }
    true
}

/// Apunta `ia-local.json` al ComfyUI que la persona ya tiene en `carpeta`.
/// Los flujos preferidos se olvidan: eran los de otra instalación.
fn usar(studio: &mut Studio, carpeta: &Path) {
    let ruta = ruta(studio);
    let resultado = Config::cargar(&ruta).and_then(|mut config| {
        config.usar_comfy(carpeta)?;
        config.flujos = Default::default();
        config.guardar(&ruta)
    });
    match resultado {
        Ok(()) => studio.notify(&tf("montaje.localFound", &[&carpeta.display()]), false),
        Err(error) => studio.notify(&error, true),
    }
}

fn strings<const N: usize>(items: [String; N]) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        items
            .into_iter()
            .map(SharedString::from)
            .collect::<Vec<_>>(),
    ))
}
