// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! The agent's export: the project on screen written to a file, by the
//! export sheet itself ([`super::export`]) as if its button had been
//! pressed. The agent only says what to write and where; the sheet's codec
//! and bitrate, the one export at a time, the progress and the Cancel are
//! the sheet's. A file already there is never written over: the new one
//! takes the next free name, and the answer says which.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use asistente::{Clase, Herramienta, Salida, Tipo};
use concat_api::ApiError;
use serde_json::{Value, json};

use super::Msg;
use super::asistente_vivo::Vivo;
use super::export::{ExportMsg, Failure, Order, Outcome};
use crate::i18n::tf;
use crate::studio::Studio;

/// Writes the video: a file outside the project, so it asks first.
pub const EXPORTAR: &str = "exportar_video";

/// How often an export under way looks at Stop.
const VISTAZO: Duration = Duration::from_millis(200);

/// Whether `nombre` is this tool.
pub fn es_de_exportar(nombre: &str) -> bool {
    nombre == EXPORTAR
}

/// The tool, as the agent sees it.
pub fn herramientas() -> Vec<Herramienta> {
    vec![Herramienta::nueva(
        EXPORTAR,
        "Exporta a un archivo .mp4 el vídeo abierto, tal como está la línea de tiempo, con el códec y la \
         calidad elegidos en la hoja Exportar, y espera a que acabe (puede tardar minutos). Úsala solo si la \
         persona pide exportar. Sin argumentos usa el nombre y la carpeta de esa hoja. Nunca escribe encima \
         de un archivo: si el nombre está cogido, usa el siguiente libre. Devuelve en «archivos» la ruta \
         de lo que ha escrito: díselas a la persona.",
        json!({
            "type": "object",
            "properties": {
                "nombre": {"type": "string", "description": "el del archivo, sin carpeta; el del proyecto por defecto"},
                "carpeta": {"type": "string", "description": "dónde, con su ruta entera; se crea si no existe"},
                "todos_los_formatos": {
                    "type": "boolean",
                    "description": "un archivo por cada formato del montaje abierto (vertical, horizontal…), \
                                    no solo la línea de tiempo abierta; false por defecto"
                },
                "subtitulos_srt": {
                    "type": "boolean",
                    "description": "también los subtítulos en un .srt junto al vídeo; false por defecto"
                }
            }
        }),
        Clase::Archivo,
        "proyecto",
    )]
}

/// Whether the export can start, before the person is asked: the name and
/// the folder can be a file's, there is something to write, and no other
/// export is under way.
pub fn comprobar(vivo: &Vivo, argumentos: &Value) -> Result<(), String> {
    previstos(vivo, argumentos).map(|_| ())
}

/// What a call to approve will do, in the person's words: the files it
/// will write. `None` when that cannot be known.
pub fn detalle(vivo: &Vivo, nombre: &str, argumentos: &Value) -> Option<String> {
    if !es_de_exportar(nombre) {
        return None;
    }
    let archivos = previstos(vivo, argumentos).ok()?;
    let frase = match archivos.as_slice() {
        [uno] => tf("asistente.approve.export", &[uno]),
        varios => tf("asistente.approve.exportMany", &[&varios.len(), &varios.join(", ")]),
    };
    let con_srt = argumentos["subtitulos_srt"].as_bool().unwrap_or(false);
    Some(if con_srt { tf("asistente.approve.exportWithSrt", &[&frase]) } else { frase })
}

/// Exports, and waits for the end; gives up when `parada` is set, or when
/// the project is closed: a run of several opens its timelines one by one.
pub fn ejecutar(vivo: &Vivo, argumentos: &Value, parada: &AtomicBool) -> Salida {
    let pedido = match pedido(argumentos) {
        Ok(pedido) => pedido,
        Err(motivo) => return Salida::mal(Tipo::Error, motivo),
    };
    let con_srt = pedido.srt;
    let epoch = crate::host::project_epoch();
    // A window busy for too long is given up on, and the request still
    // waits for it: an export the AI was told had failed must not start.
    let caducado = Arc::new(AtomicBool::new(false));
    let tarde = Arc::clone(&caducado);
    let encargo = vivo.en_ventana(move |studio, _| {
        if tarde.load(Ordering::Relaxed) {
            return Err(ApiError::failed("la exportación ya no se esperaba"));
        }
        let mut hoja = std::mem::take(&mut studio.export);
        let encargo = hoja.request(studio, &pedido);
        studio.export = hoja;
        encargo.map_err(ApiError::invalid)
    });
    let (numero, resultado) = match encargo {
        Ok(encargo) => encargo,
        Err(error) => {
            caducado.store(true, Ordering::Relaxed);
            return Salida::mal(Tipo::Error, format!("no se exportó nada: {}", error.message));
        }
    };
    let parar = || parada.load(Ordering::Relaxed) || crate::host::project_epoch() != epoch;
    contar(esperar(&resultado, parar, || cancelar(numero)), con_srt)
}

/// Stop, in the chat: the export the agent asked for is cancelled, an
/// outside agent's too, which has no other way to hear of it. One started
/// by the person goes on.
pub fn parar(studio: &mut Studio) {
    if studio.export.has_order() {
        studio.handle(Msg::Export(ExportMsg::Cancel));
    }
}

/// Cancels the order `numero`, if it is still the one under way. Not tied
/// to the project: closing it is one reason to cancel.
fn cancelar(numero: u64) {
    crate::host::on_ui(move |studio, _, _| {
        if studio.export.is_asked(numero) {
            studio.handle(Msg::Export(ExportMsg::Cancel));
        }
    });
}

/// How the export ended, asking for its end once when `parar` says so;
/// `None` if nobody is left to tell.
fn esperar(acabado: &Receiver<Outcome>, parar: impl Fn() -> bool, cancelar: impl Fn()) -> Option<Outcome> {
    let mut cancelado = false;
    loop {
        match acabado.recv_timeout(VISTAZO) {
            Ok(acabado) => return Some(acabado),
            Err(RecvTimeoutError::Disconnected) => return None,
            Err(RecvTimeoutError::Timeout) => {
                if !cancelado && parar() {
                    cancelado = true;
                    cancelar();
                }
            }
        }
    }
}

/// The end of the export as the AI hears it: always which files are there.
fn contar(acabado: Option<Outcome>, con_srt: bool) -> Salida {
    let Some(Outcome { files, failure }) = acabado else {
        return Salida::mal(Tipo::Error, "la exportación se cortó sin decir cómo acabó: mira en la hoja Exportar");
    };
    let escritos = if files.is_empty() {
        "no se escribió ningún archivo".to_owned()
    } else {
        format!("sí quedaron escritos: {}", files.join(", "))
    };
    match failure {
        None => {
            let mut valor = json!({"archivos": files});
            if con_srt {
                let subtitulos: Vec<String> = files
                    .iter()
                    .map(|archivo| Path::new(archivo).with_extension("srt"))
                    .filter(|srt| srt.exists())
                    .map(|srt| srt.display().to_string())
                    .collect();
                if subtitulos.is_empty() {
                    valor["aviso"] = json!("no hay .srt: el vídeo no tiene subtítulos, o no se pudo escribir");
                }
                valor["subtitulos"] = json!(subtitulos);
            }
            Salida::bien(valor)
        }
        Some(Failure::Cancelled) => Salida::mal(Tipo::Cancelado, format!("la exportación se paró; {escritos}")),
        Some(Failure::Failed(motivo)) => {
            let tipo = if files.is_empty() { Tipo::Error } else { Tipo::Parcial };
            Salida::mal(tipo, format!("la exportación falló: {motivo}; {escritos}"))
        }
    }
}

/// The files the call would write now.
fn previstos(vivo: &Vivo, argumentos: &Value) -> Result<Vec<String>, String> {
    let pedido = pedido(argumentos)?;
    vivo.en_ventana(move |studio, _| {
        let studio: &Studio = studio;
        let archivos = studio.export.planned(studio, &pedido).map_err(ApiError::invalid)?;
        Ok(archivos.iter().map(|archivo| archivo.display().to_string()).collect())
    })
    .map_err(|error| error.message)
}

/// What a call asks for; what it leaves out, or empty, is the sheet's.
fn pedido(argumentos: &Value) -> Result<Order, String> {
    let texto = |clave: &str| {
        let texto = argumentos[clave].as_str().unwrap_or_default().trim();
        (!texto.is_empty()).then(|| texto.to_owned())
    };
    let carpeta = texto("carpeta");
    if let Some(carpeta) = &carpeta {
        let ruta = Path::new(carpeta);
        if !ruta.is_absolute() {
            return Err(format!("«{carpeta}» no es una ruta entera: da la carpeta desde su unidad o desde la raíz"));
        }
        if ruta.exists() && !ruta.is_dir() {
            return Err(format!("«{carpeta}» es un archivo, no una carpeta: el nombre va en «nombre»"));
        }
    }
    let marca = |clave: &str| argumentos[clave].as_bool().unwrap_or(false);
    Ok(Order {
        name: texto("nombre"),
        folder: carpeta,
        all: marca("todos_los_formatos"),
        srt: marca("subtitulos_srt"),
    })
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::path::PathBuf;
    use std::sync::mpsc;

    use super::*;

    /// A scratch folder of its own, gone when the test ends.
    struct Prueba(PathBuf);

    impl Prueba {
        fn nueva(nombre: &str) -> Self {
            let ruta = std::env::temp_dir().join(format!("komunta-exportar-{nombre}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&ruta);
            std::fs::create_dir_all(&ruta).unwrap();
            Self(ruta)
        }

        fn archivo(&self, nombre: &str) -> String {
            let ruta = self.0.join(nombre);
            std::fs::write(&ruta, b"").unwrap();
            ruta.display().to_string()
        }
    }

    impl Drop for Prueba {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn an_export_always_asks_first() {
        let herramientas = herramientas();
        assert!(herramientas.iter().all(|h| es_de_exportar(&h.nombre) && h.clase.pide_aprobacion()));
        assert!(herramientas.iter().all(|h| !h.idempotente), "a second call writes a second file");
    }

    #[test]
    fn what_the_call_leaves_out_is_the_sheet_s() {
        assert_eq!(pedido(&json!({})), Ok(Order::default()));
        assert_eq!(pedido(&json!({"nombre": "  ", "carpeta": ""})), Ok(Order::default()));
        let prueba = Prueba::nueva("pedido");
        let carpeta = prueba.0.display().to_string();
        let todo = json!({"nombre": " Boda ", "carpeta": carpeta, "todos_los_formatos": true, "subtitulos_srt": true});
        let esperado = Order {
            name: Some("Boda".into()),
            folder: Some(carpeta),
            all: true,
            srt: true,
        };
        assert_eq!(pedido(&todo), Ok(esperado));
    }

    #[test]
    fn a_folder_is_a_whole_path_and_not_a_file_s() {
        assert!(pedido(&json!({"carpeta": "Vídeos/boda"})).is_err());
        let prueba = Prueba::nueva("carpeta");
        assert!(pedido(&json!({"carpeta": prueba.archivo("boda.mp4")})).is_err());
        let nueva = prueba.0.join("por-crear").display().to_string();
        assert!(pedido(&json!({"carpeta": nueva})).is_ok());
    }

    #[test]
    fn stop_cancels_once_and_still_hears_the_end() {
        let (envio, espera) = mpsc::channel();
        let veces = Cell::new(0);
        let fin = Outcome {
            files: Vec::new(),
            failure: Some(Failure::Cancelled),
        };
        let cancelar = || {
            veces.set(veces.get() + 1);
            envio.send(fin.clone()).unwrap();
        };
        assert_eq!(esperar(&espera, || true, cancelar), Some(fin.clone()));
        assert_eq!(veces.get(), 1);
    }

    #[test]
    fn an_export_that_ends_is_not_cancelled_and_one_lost_is_told() {
        let (envio, espera) = mpsc::channel();
        let fin = Outcome {
            files: vec!["/v/a.mp4".into()],
            failure: None,
        };
        envio.send(fin.clone()).unwrap();
        assert_eq!(esperar(&espera, || true, || panic!("it had ended")), Some(fin));
        drop(envio);
        assert_eq!(esperar(&espera, || false, || ()), None);
        assert_eq!(contar(None, false).fallo, Some(Tipo::Error));
    }

    #[test]
    fn the_answer_says_which_files_are_there() {
        let prueba = Prueba::nueva("contar");
        let (video, srt) = (prueba.archivo("boda.mp4"), prueba.archivo("boda.srt"));
        let hecho = |failure| {
            Some(Outcome {
                files: vec![video.clone()],
                failure,
            })
        };
        assert_eq!(contar(hecho(None), false).valor, json!({"archivos": [video]}));
        assert_eq!(contar(hecho(None), true).valor, json!({"archivos": [video], "subtitulos": [srt]}));

        let parcial = contar(hecho(Some(Failure::Failed("disco lleno".into()))), false);
        assert_eq!(parcial.fallo, Some(Tipo::Parcial));
        let motivo = parcial.valor.as_str().unwrap();
        assert!(motivo.contains("disco lleno") && motivo.contains("boda.mp4"), "{motivo}");

        let nada = Outcome {
            files: Vec::new(),
            failure: Some(Failure::Failed("disco lleno".into())),
        };
        assert_eq!(contar(Some(nada), false).fallo, Some(Tipo::Error));
        assert_eq!(contar(hecho(Some(Failure::Cancelled)), false).fallo, Some(Tipo::Cancelado));
    }
}
