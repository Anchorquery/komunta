// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! Ajustes › Montaje e IA › IA local, la parte que instala: la tarjeta y
//! el perfil que le toca, el espacio, y los botones Instalar (o reanudar),
//! Cancelar, Añadir voz en euskera y Desinstalar.
//!
//! El trabajo lo hace `instalar.ps1` (o `instalar.sh`), que el instalador
//! de Komunta deja junto al programa: aquí se lanza sin consola, se leen
//! sus pasos y se mide lo bajado en disco. Cancelar mata el script con lo
//! que lanzó; lo bajado se queda y la siguiente vez sigue donde iba.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use generativo::config::Config;
use generativo::instalador::{self, Encargo, Evento, Perfiles, Tarjeta};
use slint::{ModelRc, SharedString, VecModel};

use crate::i18n::{t, tf};
use crate::studio::Studio;
use crate::ui::MontajeSettingsData;

/// Lo que pasa con la instalación entre publicaciones.
#[derive(Default)]
struct Estado {
    /// El perfil elegido en la lista; ninguno es el recomendado.
    elegido: Option<String>,
    /// El proceso del script en marcha.
    proceso: Option<u32>,
    /// Lo que se le pidió, para medir lo bajado.
    encargo: Option<Encargo>,
    /// La carpeta donde instala.
    carpeta: PathBuf,
    /// Pasos vistos y el último.
    pasos: usize,
    paso: String,
    /// La última línea del script.
    linea: String,
    /// Se pidió cancelar.
    cancelado: bool,
    /// Cómo terminó lo último.
    resultado: Option<Result<String, String>>,
    /// Desinstalar pide un segundo clic.
    confirmar_borrado: bool,
    borrando: bool,
}

fn estado() -> std::sync::MutexGuard<'static, Estado> {
    static ESTADO: OnceLock<Mutex<Estado>> = OnceLock::new();
    ESTADO
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|envenenado| envenenado.into_inner())
}

/// La carpeta de scripts y sus perfiles, leídos una vez.
fn perfiles() -> Option<&'static (PathBuf, Perfiles)> {
    static PERFILES: OnceLock<Option<(PathBuf, Perfiles)>> = OnceLock::new();
    PERFILES
        .get_or_init(|| {
            let scripts = instalador::scripts()?;
            match Perfiles::leer(&scripts) {
                Ok(perfiles) => Some((scripts, perfiles)),
                Err(error) => {
                    log::warn!("ia local: {error}");
                    None
                }
            }
        })
        .as_ref()
}

/// La tarjeta, preguntada una vez a `nvidia-smi`.
fn tarjeta() -> Option<&'static Tarjeta> {
    static TARJETA: OnceLock<Option<Tarjeta>> = OnceLock::new();
    TARJETA.get_or_init(instalador::tarjeta).as_ref()
}

/// La carpeta de la instalación: la de `ia-local.json` si ya la hay, o la
/// de por defecto.
fn carpeta(config: &Config) -> PathBuf {
    config
        .comfy
        .carpeta
        .as_deref()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(instalador::carpeta_por_defecto)
}

fn voz_instalada(studio: &Studio) -> bool {
    studio
        .host
        .dirs
        .data
        .join("tts-models")
        .join(concat_speech::tts::MAIDER_ID)
        .join("tokens.txt")
        .is_file()
}

/// El perfil de la lista: el elegido, el instalado o el recomendado.
fn perfil(config: &Config, elegido: Option<&str>) -> String {
    elegido
        .map(str::to_owned)
        .or_else(|| config.perfil.clone())
        .unwrap_or_else(|| {
            tarjeta()
                .map_or("cpu", |t| instalador::perfil_para(t.vram_gb))
                .to_owned()
        })
}

/// La parte que instala, como la dibuja la ventana.
pub fn publicar(
    studio: &Studio,
    config: &Config,
    instalado: bool,
    datos: &mut MontajeSettingsData,
) {
    let estado = estado();
    let Some((_, perfiles)) = perfiles() else {
        datos.local_can_install = false;
        datos.local_card = t("montaje.localNoScripts").into();
        return;
    };
    datos.local_can_install = true;
    datos.local_card = match tarjeta() {
        Some(tarjeta) => tf(
            "montaje.localCard",
            &[
                &tarjeta.nombre,
                &tarjeta.vram_gb,
                &instalador::perfil_para(tarjeta.vram_gb),
            ],
        ),
        None => t("montaje.localNoCard"),
    }
    .into();

    let actual = perfil(config, estado.elegido.as_deref());
    let recomendado = tarjeta().map(|t| instalador::perfil_para(t.vram_gb));
    datos.local_profile = instalador::ORDEN
        .iter()
        .position(|p| *p == actual)
        .unwrap_or(0) as i32;
    datos.local_profiles = strings(instalador::ORDEN.iter().map(|id| {
        let total: u64 = perfiles.modelos(id).iter().filter_map(|m| m.bytes).sum();
        let descripcion = perfiles
            .perfiles
            .get(*id)
            .map_or("", |p| p.descripcion.as_str());
        let marca = if Some(*id) == recomendado {
            format!(" · {}", t("montaje.localRecommended"))
        } else {
            String::new()
        };
        format!("{descripcion} · {} GB{marca}", instalador::gb(total))
    }));

    // Lo que falta por bajar de ese perfil, y lo libre en ese disco.
    let carpeta = carpeta(config);
    let modelos = perfiles.modelos(&actual);
    let (hay, total) = instalador::bajado(&carpeta, &modelos);
    let falta = total.saturating_sub(hay)
        + if instalado {
            0
        } else {
            instalador::EXTRA_BYTES
        };
    let libre = concat_host::machine::free_space(&carpeta);
    datos.local_space_low = libre.is_some_and(|libre| libre < falta);
    datos.local_space = match libre {
        Some(libre) => tf(
            "montaje.localSpace",
            &[
                &instalador::gb(falta),
                &carpeta.display(),
                &instalador::gb(libre),
            ],
        ),
        None => tf(
            "montaje.localSpaceUnknown",
            &[&instalador::gb(falta), &carpeta.display()],
        ),
    }
    .into();

    datos.local_install_label = if instalado || hay > 0 {
        t("montaje.localResume")
    } else {
        t("montaje.localInstall")
    }
    .into();
    datos.local_voice_installed = voz_instalada(studio);
    datos.local_uninstall_label = if estado.confirmar_borrado {
        t("montaje.localUninstallConfirm")
    } else {
        t("montaje.localUninstall")
    }
    .into();
    datos.local_removable = instalado && !estado.borrando;

    // El trabajo en marcha.
    datos.local_running = estado.proceso.is_some() || estado.borrando;
    datos.local_cancellable = estado.proceso.is_some();
    datos.local_step = if estado.borrando {
        t("montaje.localRemoving")
    } else if estado.proceso.is_some() {
        tf("montaje.localStep", &[&estado.pasos.max(1), &estado.paso])
    } else {
        String::new()
    }
    .into();
    datos.local_line = estado.linea.as_str().into();
    let fraccion = estado
        .proceso
        .and(perfiles.paquete_del_paso(&estado.paso))
        .map(|paquete| {
            let modelos: Vec<_> = paquete.modelos.iter().collect();
            let (hay, total) = instalador::bajado(&estado.carpeta, &modelos);
            if total == 0 {
                0.0
            } else {
                hay as f32 / total as f32
            }
        });
    datos.local_has_progress = fraccion.is_some();
    datos.local_progress = fraccion.unwrap_or(0.0);
    match &estado.resultado {
        Some(Ok(texto)) => {
            datos.local_result = texto.as_str().into();
            datos.local_failed = false;
        }
        Some(Err(texto)) => {
            datos.local_result = texto.as_str().into();
            datos.local_failed = true;
        }
        None => datos.local_result = SharedString::new(),
    }
}

/// La elección de perfil en la lista.
pub fn elegido(indice: i32) {
    let mut estado = estado();
    estado.elegido = instalador::ORDEN
        .get(indice.max(0) as usize)
        .map(|p| (*p).to_owned());
    estado.confirmar_borrado = false;
}

/// Los botones de esta parte: devuelve si era uno de ellos.
pub fn accion(nombre: &str, studio: &mut Studio, config: &Config) -> bool {
    match nombre {
        "local-install" => {
            let perfil = perfil(config, estado().elegido.as_deref());
            let voz = voz_instalada(studio);
            lanzar(studio, config, Encargo::Instalar { perfil, voz });
        }
        "local-voice" => lanzar(studio, config, Encargo::SoloVoz),
        "local-cancel" => {
            let mut estado = estado();
            if let Some(proceso) = estado.proceso {
                estado.cancelado = true;
                std::thread::spawn(move || instalador::parar(proceso));
            }
        }
        "local-uninstall" => desinstalar(studio, config),
        _ => return false,
    }
    true
}

/// Lanza el script para `encargo`, si no hay otro en marcha.
fn lanzar(studio: &mut Studio, config: &Config, encargo: Encargo) {
    let Some((scripts, _)) = perfiles() else {
        return;
    };
    let carpeta = carpeta(config);
    let orden = instalador::orden(scripts, &carpeta, &studio.host.dirs.data, &encargo);
    {
        let mut estado = estado();
        if estado.proceso.is_some() || estado.borrando {
            return;
        }
        *estado = Estado {
            elegido: estado.elegido.take(),
            encargo: Some(encargo),
            carpeta,
            ..Estado::default()
        };
    }
    let trabajo = instalador::Trabajo::lanzar(orden, |evento| {
        let paso = matches!(evento, Evento::Paso(_));
        {
            let mut estado = estado();
            match evento {
                Evento::Paso(texto) => {
                    estado.pasos += 1;
                    estado.paso = texto;
                    estado.linea.clear();
                }
                Evento::Linea(texto) => {
                    log::info!("ia local: {texto}");
                    estado.linea = texto;
                }
                Evento::Fin(_) => {}
            }
        }
        if paso {
            crate::host::on_ui(|_, _, _| {});
        }
    });
    let trabajo = match trabajo {
        Ok(trabajo) => trabajo,
        Err(error) => {
            estado().resultado = Some(Err(error));
            return;
        }
    };
    estado().proceso = Some(trabajo.id());
    // Un hilo propio, no uno de los trabajadores de la app: puede tardar horas.
    std::thread::spawn(move || {
        let (fin_tx, fin_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = fin_tx.send(trabajo.esperar());
        });
        // Mientras baja, la barra se mueve cada dos segundos.
        let resultado = loop {
            match fin_rx.recv_timeout(std::time::Duration::from_secs(2)) {
                Ok(resultado) => break resultado,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    crate::host::on_ui(|_, _, _| {});
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    break Err("el instalador se perdió".to_owned());
                }
            }
        };
        crate::host::on_ui(move |studio, _, _| terminado(studio, resultado));
    });
}

/// El script terminó.
fn terminado(studio: &mut Studio, resultado: Result<(), String>) {
    let mut estado = estado();
    let encargo = estado.encargo.take();
    estado.proceso = None;
    let texto = match (resultado, estado.cancelado) {
        (_, true) => Err(t("montaje.localCancelled")),
        (Ok(()), _) => Ok(match encargo {
            Some(Encargo::SoloVoz) => t("montaje.localVoiceDone"),
            _ => t("montaje.localDone"),
        }),
        (Err(error), _) => Err(tf("montaje.localFailed", &[&error, &estado.linea])),
    };
    match &texto {
        Ok(mensaje) => studio.notify(mensaje, false),
        Err(mensaje) => studio.notify(mensaje, true),
    }
    estado.resultado = Some(texto);
}

/// Primer clic: pide confirmación. Segundo: borra la carpeta de la
/// instalación (solo si es la del instalador), `ia-local.json` y la voz.
/// Los flujos propios del equipo y Ollama se quedan.
fn desinstalar(studio: &mut Studio, config: &Config) {
    let mut actual = estado();
    if actual.proceso.is_some() || actual.borrando {
        return;
    }
    if !actual.confirmar_borrado {
        actual.confirmar_borrado = true;
        return;
    }
    actual.confirmar_borrado = false;
    actual.borrando = true;
    actual.resultado = None;
    drop(actual);
    let carpeta = config
        .comfy
        .carpeta
        .as_deref()
        .and_then(instalador::carpeta_instalada);
    let json = Config::ruta(&studio.host.dirs.data);
    let voz = studio
        .host
        .dirs
        .data
        .join("tts-models")
        .join(concat_speech::tts::MAIDER_ID);
    let modelo_ollama = config.ollama.modelo.clone();
    std::thread::spawn(move || {
        let liberado = carpeta.as_deref().map_or(0, instalador::tamano) + instalador::tamano(&voz);
        let mut errores = Vec::new();
        for ruta in carpeta.iter().chain([&voz]) {
            if ruta.exists()
                && let Err(error) = std::fs::remove_dir_all(ruta)
            {
                errores.push(format!("{}: {error}", ruta.display()));
            }
        }
        if let Err(error) = std::fs::remove_file(&json)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            errores.push(format!("{}: {error}", json.display()));
        }
        // El modelo de Ollama ocupa varios GB; Ollama en sí se queda.
        if let Some(modelo) = modelo_ollama {
            let _ = std::process::Command::new("ollama")
                .args(["rm", &modelo])
                .output();
        }
        crate::host::on_ui(move |studio, _, _| {
            let mut estado = estado();
            estado.borrando = false;
            let resultado = if errores.is_empty() {
                Ok(tf("montaje.localRemoved", &[&instalador::gb(liberado)]))
            } else {
                Err(tf("montaje.localRemoveFailed", &[&errores.join("; ")]))
            };
            match &resultado {
                Ok(mensaje) => studio.notify(mensaje, false),
                Err(mensaje) => studio.notify(mensaje, true),
            }
            estado.resultado = Some(resultado);
        });
    });
}

fn strings(items: impl Iterator<Item = String>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        items.map(SharedString::from).collect::<Vec<_>>(),
    ))
}
