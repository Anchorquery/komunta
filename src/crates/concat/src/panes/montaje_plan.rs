// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! A montage's plan asked for, once its material is analysed and
//! described: the planner Settings and the montage's settings choose, the
//! keys from the system's credential store (see `montaje::plan`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use analisis::trabajo::{self, Archivo};
use montaje::avance::{Avance, Parada};
use montaje::ia::Ia;
use montaje::plan::{self, Encargo, Entorno, Resultado};
use montaje::{Datos, Pedido, estado};
use serde_json::{Map, json};

use crate::i18n::{t, tf};

/// Plans the job of `pedido` with the providers' `claves`, telling
/// `avisar` how it goes. Returns its folder once `ia/plan.json` is there.
/// When the settings say so, the plan then goes back once with what the
/// review finds to fix, laid out for a `horizontal` or upright main frame
/// (see [`plan::repasar`]); a second pass that fails leaves the first plan.
/// A failure is said in a sentence; a cancelled run, empty. When it is
/// Gemini's quota, the job's `estado.json` also says when it renews
/// ([`estado::cuota_hasta`]), for whoever can wait for it.
pub(crate) fn planificar(
    datos: &Datos,
    claves: HashMap<String, String>,
    pedido: &Pedido,
    ia: &Ia,
    parada: &Parada,
    horizontal: bool,
    mut avisar: impl FnMut(Avance),
) -> Result<PathBuf, String> {
    let carpeta = datos.trabajos().join(&pedido.id);
    analizado(&carpeta)?;
    anotar(&carpeta, pedido).map_err(|e| e.to_string())?;
    let integro = pedido.receta.integro;
    // Its only question has rules of its own.
    let reglas = if integro { pedido.peticion.clone() } else { pedido.reglas() };
    let encargo = Encargo {
        trabajo: &carpeta,
        plantilla: &pedido.receta.id,
        reglas: &reglas,
        entorno: Entorno {
            config: super::montaje_ia_local::con_ollama(datos.ajustes(ia)),
            claves,
            cuota: datos.carpeta_cache(),
            parada: parada.bandera(),
        },
        imagenes_aparte: true,
    };
    let hecho = if integro {
        plan::subtitular(&encargo, &pedido.receta, &mut avisar)
    } else {
        plan::preparar(&encargo, &mut avisar)
    };
    match hecho {
        Ok(Resultado::Plan { .. }) if integro => Ok(carpeta),
        Ok(Resultado::Plan { cerebro, .. }) => {
            log::info!("montaje: planned by {cerebro}");
            match plan::ilustrar(&encargo, &pedido.receta_final(&carpeta), &mut avisar) {
                Ok(hecho) => log::info!("montaje: pictures {hecho:?}"),
                Err(_) if parada.cancelada() => return Err(String::new()),
                Err(fallo) => return Err(sin_plan(&carpeta, &fallo)),
            }
            if ia.repasa() && !parada.cancelada() {
                let revisar = |trabajo: &Path| {
                    montaje::nota_revision(trabajo, &pedido.receta_final(trabajo), horizontal)
                };
                match plan::repasar(&encargo, &revisar, &mut avisar) {
                    Ok(Some(repaso)) => log::info!("montaje: second pass {repaso:?}"),
                    Ok(None) => log::info!("montaje: nothing for a second pass"),
                    Err(fallo) => log::warn!("montaje: second pass failed, first plan kept: {fallo}"),
                }
            }
            Ok(carpeta)
        }
        Ok(Resultado::Esperando(pedido)) => Err(tf("montaje.planWaiting", &[&pedido.display()])),
        Err(_) if parada.cancelada() => Err(String::new()),
        Err(fallo) => Err(sin_plan(&carpeta, &fallo)),
    }
}

/// A failure to plan the job in `carpeta`, in a sentence; when it is a
/// spent quota, the job also says when it renews.
fn sin_plan(carpeta: &Path, fallo: &plan::Fallo) -> String {
    log::warn!("montaje: no plan: {fallo}");
    if let plan::Fallo::Cuota(renovacion) = fallo
        && let Err(error) = estado::esperar_cuota(carpeta, *renovacion, Map::new())
    {
        log::warn!("montaje: when the quota renews was not kept: {error}");
    }
    fallo.to_string()
}

/// The montage `encargo`'s plan back to the planner once with what the
/// review finds that it can fix: the script pane's "Corregir con IA". The
/// new plan is kept, as a new version, only when the review scores it
/// better; None when there was nothing to fix or no planner to ask.
pub(crate) fn corregir(
    datos: &Datos,
    claves: HashMap<String, String>,
    encargo: &montaje::Encargo,
    ia: &Ia,
    parada: &Parada,
) -> Result<Option<plan::Repaso>, String> {
    let reglas = encargo.reglas();
    let pedido = Encargo {
        trabajo: &encargo.trabajo,
        plantilla: &encargo.receta.id,
        reglas: &reglas,
        entorno: Entorno {
            config: super::montaje_ia_local::con_ollama(datos.ajustes(ia)),
            claves,
            cuota: datos.carpeta_cache(),
            parada: parada.bandera(),
        },
        imagenes_aparte: false,
    };
    let revisar = |trabajo: &Path| encargo.nota(trabajo);
    plan::repasar(&pedido, &revisar, |_| {}).map_err(|fallo| fallo.to_string())
}

/// Some video the job lists is in its analysis: the plan is made with the
/// ones that are, and the rest are logged.
fn analizado(carpeta: &Path) -> Result<(), String> {
    let (Ok(videos), Ok(archivo)) = (trabajo::videos(carpeta), Archivo::abrir(carpeta)) else {
        return Err(t("montaje.notAnalysed"));
    };
    let pendientes = archivo.pendientes(&videos);
    if videos.is_empty() || pendientes.len() == videos.len() {
        return Err(t("montaje.notAnalysed"));
    }
    for video in pendientes {
        log::warn!("montaje: {} was not analysed and is left out of the plan", video.id);
    }
    Ok(())
}

/// What was asked for the job, in its `estado.json`: the template,
/// language and material, the brand kit and planner.
fn anotar(carpeta: &Path, pedido: &Pedido) -> std::io::Result<()> {
    let mut extra = Map::new();
    extra.insert("plantilla".into(), json!(pedido.receta.id));
    extra.insert("idioma".into(), json!(pedido.idioma));
    extra.insert("entrada".into(), json!(pedido.material.display().to_string()));
    if let Some(marca) = &pedido.marca {
        extra.insert("marca".into(), json!(marca));
    }
    if let Some(cerebro) = &pedido.cerebro {
        extra.insert("cerebro".into(), json!(cerebro));
    }
    estado::guardar(carpeta, "analizando", extra)
}
