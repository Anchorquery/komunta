// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! A montage looked at before it is handed over: its plan laid out as a
//! draft project, the frames taken as the export would draw them, and the
//! planner told to find faults in them (see `montaje::plan::mirada`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine as _;
use concat_api::Api;
use concat_host::AppDirs;
use montaje::avance::{Avance, Parada};
use montaje::ia::Ia;
use montaje::plan::{self, Entorno};
use montaje::{Datos, Encargo};

use crate::panes::montaje_textos::{self, encajado};

/// Looks at the montage of `encargo`'s plan and changes the shots that
/// fail. When it cannot, the plan stays as it was with a note that says so.
pub(crate) fn mirar(
    dirs: &AppDirs,
    datos: &Datos,
    claves: HashMap<String, String>,
    encargo: &Encargo,
    ia: &Ia,
    parada: &Parada,
    avisar: impl FnMut(Avance),
) {
    if parada.cancelada() {
        return;
    }
    let reglas = encargo.reglas();
    let pedido = plan::Encargo {
        trabajo: &encargo.trabajo,
        plantilla: &encargo.receta.id,
        reglas: &reglas,
        entorno: Entorno {
            config: super::montaje_ia_local::con_ollama(datos.ajustes(ia)),
            claves,
            cuota: datos.carpeta_cache(),
            parada: parada.bandera(),
        },
        imagenes_aparte: true,
    };
    let fotografo = |_: &Path, segundos: &[f64]| fotografiar(dirs, encargo, parada, segundos);
    match plan::mirada::mirar(&pedido, &encargo.receta, encargo.horizontal(), &fotografo, avisar) {
        Ok(hecho) => log::info!("montaje: looked at {hecho:?}"),
        Err(fallo) => log::warn!("montaje: not looked at, plan kept: {fallo}"),
    }
    // The sheets stay, to see what the planner saw; the frames are in them.
    let _ = std::fs::remove_dir_all(carpeta(encargo).join("fotogramas"));
}

fn carpeta(encargo: &Encargo) -> PathBuf {
    encargo.trabajo.join("mirada")
}

/// The frames of the montage as its plan is now at these seconds.
fn fotografiar(dirs: &AppDirs, encargo: &Encargo, parada: &Parada, segundos: &[f64]) -> Result<Vec<PathBuf>, String> {
    let proyecto = carpeta(encargo).join("proyecto");
    let fotogramas = carpeta(encargo).join("fotogramas");
    std::fs::create_dir_all(&fotogramas).map_err(|error| error.to_string())?;
    let opciones = encargo.opciones(&proyecto).map_err(|error| error.to_string())?;
    let (mut project, settings) =
        montaje::montar(&encargo.trabajo, "mirada", &encargo.receta, &opciones).map_err(|error| error.to_string())?;
    // Its captions where they will be, for the review not to blame them for
    // a place they no longer have.
    montaje_textos::colocar(dirs, &mut project, 1, &carpeta(encargo), parada);
    montaje::escribir(&proyecto, &settings, &project).map_err(|error| error.to_string())?;

    let mut api = Api::with_dirs(dirs.clone(), Arc::new(|_| {}));
    let ruta = proyecto.to_string_lossy().into_owned();
    api.open_draft(&ruta).map_err(|error| error.message)?;
    let tamano = encajado(settings.width, settings.height);
    let mut rutas = Vec::with_capacity(segundos.len());
    for (n, segundo) in segundos.iter().enumerate() {
        if parada.cancelada() {
            return Err("cancelado".to_owned());
        }
        let foto = api.picture(&ruta, *segundo, Some(tamano)).map_err(|error| error.message)?;
        let png = base64::engine::general_purpose::STANDARD.decode(foto.png).map_err(|error| error.to_string())?;
        let destino = fotogramas.join(format!("f{n:03}.png"));
        std::fs::write(&destino, png).map_err(|error| error.to_string())?;
        rutas.push(destino);
    }
    Ok(rutas)
}

