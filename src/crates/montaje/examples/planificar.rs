//! Asks for the plan of an analysed job as the app does: the settings of
//! a montage folder (the app's, or the old engine's), the keys from the
//! system's credential store, the folder's `.env` or the environment. `--ia manual` calls no one: it leaves the prompt in
//! `ia/pedido.md`, or takes the `ia/plan.json` already there. `--solo` asks
//! that planner alone, with no fallback.
//!
//! ```text
//! cargo run -p montaje --example planificar -- <montage folder> <job> [--ia <modo>] [--plantilla <id>] [--reglas <file>] [--solo]
//! ```

use std::path::PathBuf;

use montaje::ia::Ia;
use montaje::llavero::{self, LlaveroSistema};
use montaje::Datos;
use montaje::plan::{self, Encargo, Entorno};

const USO: &str = "planificar <montage folder> <job> [--ia <modo>] [--plantilla <id>] [--reglas <file>] [--solo] [--imagenes] [--mirar <orden>]";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut argumentos = std::env::args().skip(1);
    let datos = Datos { carpeta: PathBuf::from(argumentos.next().ok_or(USO)?) };
    let trabajo = std::path::absolute(argumentos.next().ok_or(USO)?)?;
    let (mut ia, mut plantilla, mut reglas) = (Ia::default(), "mensaje_a_camara".to_owned(), String::new());
    let (mut solo, mut solo_imagenes) = (false, false);
    let mut fotos: Option<PathBuf> = None;
    while let Some(bandera) = argumentos.next() {
        if bandera == "--solo" {
            solo = true;
            continue;
        }
        // Only the pictures, over the plan the job already has.
        if bandera == "--imagenes" {
            solo_imagenes = true;
            continue;
        }
        let valor = argumentos.next().ok_or(USO)?;
        match bandera.as_str() {
            "--ia" => ia.cerebro = Some(valor),
            "--plantilla" => plantilla = valor,
            // Only looks at the montage the job already has. The value is a
            // program: <project> <folder> <second>... writes f000.png on.
            "--mirar" => fotos = Some(valor.into()),
            "--reglas" => reglas = std::fs::read_to_string(valor)?,
            _ => return Err(USO.into()),
        }
    }
    let mut config = datos.ajustes(&ia);
    if solo {
        config["ia"]["respaldo"] = serde_json::json!([]);
    }
    let encargo = Encargo {
        trabajo: &trabajo,
        plantilla: &plantilla,
        reglas: &reglas,
        entorno: Entorno {
            config,
            claves: llavero::claves(&LlaveroSistema, &datos.carpeta.join(".env")),
            cuota: datos.carpeta_cache(),
            parada: Default::default(),
        },
        imagenes_aparte: true,
    };
    let inicio = std::time::Instant::now();
    if let Some(receta) = montaje::receta::de_serie().iter().find(|r| r.integro && r.id == plantilla) {
        plan::subtitular(&encargo, receta, |avance| eprintln!("[{}] {}", avance.fase, avance.mensaje))?;
        eprintln!("{:.1} s", inicio.elapsed().as_secs_f64());
        return Ok(());
    }
    if !solo_imagenes && fotos.is_none() {
        match plan::preparar(&encargo, |avance| eprintln!("[{}] {}", avance.fase, avance.mensaje))? {
            plan::Resultado::Plan { cerebro, .. } => eprintln!("plan de {cerebro}"),
            plan::Resultado::Esperando(pedido) => eprintln!("esperando plan: {}", pedido.display()),
        }
    }
    let recetas = montaje::receta::de_serie();
    let receta = recetas.iter().find(|r| r.id == plantilla).cloned().unwrap_or_default();
    // Without a planner to ask, only what the review says of the plan.
    let pedir = encargo.entorno.config["ia"]["modo"] != "manual";
    if pedir && fotos.is_none() && let Some(hecho) = plan::ilustrar(&encargo, &receta, |avance| eprintln!("[{}] {}", avance.fase, avance.mensaje))? {
        eprintln!("{} planos en {} tramos, de {}", hecho.planos, hecho.tramos, hecho.cerebro);
    }
    if let Some(orden) = &fotos {
        let fotografo = |trabajo: &std::path::Path, segundos: &[f64]| fotografiar(orden, trabajo, &receta, segundos);
        let avisar = |avance: montaje::avance::Avance| eprintln!("[{}] {}", avance.fase, avance.mensaje);
        if let Some(mirada) = plan::mirada::mirar(&encargo, &receta, false, &fotografo, avisar)? {
            eprintln!("{mirada:#?}");
        }
    }
    if let Some(nota) = montaje::nota_revision(&trabajo, &receta, false) {
        eprintln!("revisión: {:.2}\n{}", nota.puntos, nota.mensaje);
    }
    eprintln!("{:.1} s", inicio.elapsed().as_secs_f64());
    Ok(())
}

/// The montage laid out in the job's `mirada` folder, and its frames taken
/// by `orden`.
fn fotografiar(
    orden: &std::path::Path,
    trabajo: &std::path::Path,
    receta: &montaje::Receta,
    segundos: &[f64],
) -> Result<Vec<PathBuf>, String> {
    let proyecto = trabajo.join("mirada").join("proyecto");
    let encargo = montaje::Encargo { trabajo: trabajo.into(), receta: receta.clone(), ..Default::default() };
    let opciones = encargo.opciones(&proyecto).map_err(|e| e.to_string())?;
    let (project, settings) = montaje::montar(trabajo, "mirada", receta, &opciones).map_err(|e| e.to_string())?;
    montaje::escribir(&proyecto, &settings, &project).map_err(|e| e.to_string())?;
    let salida = trabajo.join("mirada").join("fotogramas");
    let estado = std::process::Command::new("python")
        .arg("-I")
        .arg(orden)
        .arg(&proyecto)
        .arg(&salida)
        .args(segundos.iter().map(f64::to_string))
        .status()
        .map_err(|e| e.to_string())?;
    if !estado.success() {
        return Err("no se pudieron sacar los fotogramas".into());
    }
    Ok((0..segundos.len()).map(|n| salida.join(format!("f{n:03}.png"))).collect())
}
