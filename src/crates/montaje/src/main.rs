//! `montaje <trabajo> <salida> [opciones]`
//!
//! Turns a montage job folder into a project folder Komunta opens, outside
//! the app.
//!
//! Options:
//!   --receta <id>            recipe (default: the job's template, or
//!                            mensaje_a_camara)
//!   --recetas <carpeta>      the team's own recipes (JSON)
//!   --formatos <a,b>         frames, main first: vertical, 16x9, 1x1
//!                            (default: the recipe's)
//!   --marca <id>             brand kit (default: the job's)
//!   --marcas <carpeta>       the brand kits' folder (default: two
//!                            folders above the job)

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use montaje::{Formato, Kit, Opciones, Receta, escribir, montar, receta, sondeo};

fn main() -> ExitCode {
    match ejecutar() {
        Ok(ruta) => {
            println!("{}", ruta.display());
            ExitCode::SUCCESS
        }
        Err(mensaje) => {
            eprintln!("montaje: {mensaje}");
            ExitCode::FAILURE
        }
    }
}

const USO: &str = "uso: montaje <trabajo> <salida> [--receta id] [--recetas carpeta] \
[--formatos vertical,16x9,1x1] [--marca id] [--marcas carpeta]";

fn ejecutar() -> Result<PathBuf, String> {
    let mut posicionales = Vec::new();
    let mut opcion = std::collections::HashMap::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if let Some(nombre) = arg.strip_prefix("--") {
            let valor = args.next().ok_or(format!("falta el valor de --{nombre}"))?;
            opcion.insert(nombre.to_owned(), valor);
        } else {
            posicionales.push(PathBuf::from(arg));
        }
    }
    let [trabajo, salida] = posicionales.as_slice() else {
        return Err(USO.to_owned());
    };
    // The project keeps the paths it is given: whole ones, so it opens from
    // anywhere.
    let salida = &std::path::absolute(salida).map_err(|e| e.to_string())?;
    // What the engine chose for the job: template and brand kit.
    let estado: serde_json::Value = std::fs::read_to_string(trabajo.join("estado.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let raiz = trabajo
        .parent()
        .and_then(|p| p.parent())
        .map(PathBuf::from)
        .unwrap_or_default();

    let recetas = receta::cargar(&opcion.get("recetas").map(PathBuf::from).unwrap_or_default());
    let id_receta = opcion
        .get("receta")
        .cloned()
        .or_else(|| estado["plantilla"].as_str().map(str::to_owned))
        .unwrap_or_else(|| "mensaje_a_camara".to_owned());
    let receta = elegir_receta(trabajo, &recetas, &id_receta)?;

    let nombres: Vec<String> = match opcion.get("formatos") {
        Some(lista) => lista.split(',').map(|f| f.trim().to_owned()).collect(),
        None => std::iter::once(receta.formato.clone())
            .chain(receta.formatos_extra.iter().cloned())
            .collect(),
    };
    let formatos = nombres
        .iter()
        .map(|n| Formato::de(n).ok_or(format!("formato desconocido: {n}")))
        .collect::<Result<Vec<_>, _>>()?;

    let marcas = opcion
        .get("marcas")
        .map(PathBuf::from)
        .unwrap_or_else(|| raiz.join("marcas"));
    let id_marca = opcion
        .get("marca")
        .cloned()
        .or_else(|| estado["marca"].as_str().map(str::to_owned));
    let kit = match id_marca {
        // The engine's own default flare when the kit leaves it open.
        Some(id) => Kit::cargar(&marcas, &id, 0.45).map_err(|e| e.to_string())?,
        None => Kit::neutro(&marcas.join("_comun").join("fuentes")),
    };

    let opciones = Opciones {
        formatos,
        fps: 30,
        kit,
        carpeta: salida.clone(),
        sondear: sondeo::sondear,
        gigante: receta.gigante,
        encuadre: receta.encuadre,
    };
    let nombre = estado["nombre"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| {
            trabajo
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "Montaje".to_owned());
    let (project, settings) =
        montar(trabajo, &nombre, &receta, &opciones).map_err(|e| e.to_string())?;
    escribir(salida, &settings, &project).map_err(|e| e.to_string())
}

/// The recipe `id`; for "automatica", the one the AI chose, which its plan
/// names in "plantilla".
fn elegir_receta(trabajo: &Path, recetas: &[Receta], id: &str) -> Result<Receta, String> {
    let elegida = if id == receta::AUTOMATICA {
        let plan: serde_json::Value = std::fs::read_to_string(trabajo.join("ia").join("plan.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let plantilla = plan["plantilla"].as_str().unwrap_or_default();
        receta::elegida(recetas, plantilla)
            .ok_or(format!("el plan no dice qué receta eligió la IA («{plantilla}»)"))?
    } else {
        recetas.iter().find(|r| r.id == id).ok_or(format!("no hay receta «{id}»"))?
    };
    Ok(elegida.clone())
}
