//! The second pass: the plan goes back to the planner with what the
//! quality check found that it can fix ([`crate::revision`]), and the
//! answer is kept only when the check scores it better. The engine's
//! `segunda_pasada`.
//!
//! The planner gets the whole prompt again with its plan and the list:
//! a command-line AI keeps no conversation, and the same request works
//! for an API, after a restart or from the script pane's button. What is
//! said stays as it was chosen ([`super::voz`]), unless the plan had no
//! voice of its own.

use std::path::Path;

use serde_json::Value;

use super::cadena::Cadena;
use super::cerebro::{Fallo, Material};
use super::{Encargo, Voz, aviso, hojas, leer_json, pedido};
use crate::avance::Avance;

/// What the check says of the job's plan: its score (lower is better,
/// zero is nothing to fix) and the message asking to fix it.
pub struct Nota {
    /// [`crate::revision::puntuacion`].
    pub puntos: f64,
    /// [`crate::revision::mensaje_correccion`].
    pub mensaje: String,
}

/// How a second pass went.
#[derive(Clone, Debug, PartialEq)]
pub struct Repaso {
    /// The score before.
    pub antes: f64,
    /// The new plan's score.
    pub despues: f64,
    /// The new plan was better and is now the job's.
    pub mejor: bool,
    /// The planner that answered.
    pub cerebro: String,
}

/// Asks for the job's plan to be fixed where `revisar` finds fault, when
/// it finds any; keeps the answer as a new version only when it scores
/// better, and the plan as it was otherwise. None when there was nothing
/// to fix or no planner to ask (`ia.modo` manual).
pub fn repasar(
    encargo: &Encargo,
    revisar: &dyn Fn(&Path) -> Option<Nota>,
    mut avisar: impl FnMut(Avance),
) -> Result<Option<Repaso>, Fallo> {
    let trabajo = encargo.trabajo;
    let Some(antes) = revisar(trabajo).filter(|n| n.puntos > 0.0) else {
        return Ok(None);
    };
    let Some(mut cadena) = Cadena::crear(&encargo.entorno)? else {
        return Ok(None);
    };
    aviso(&mut avisar, 0.0, "Segunda pasada: corrigiendo lo que señala la revisión".into());
    let inventario = leer_json(&trabajo.join("inventario.json"))?;
    let analisis = leer_json(&trabajo.join("analisis.json"))?;
    let hojas = hojas(trabajo)?;
    let ruta_plan = trabajo.join("ia").join("plan.json");
    let previo = std::fs::read_to_string(&ruta_plan)?;
    let mut base = pedido::construir(trabajo, &inventario, &analisis, &hojas, encargo.plantilla, encargo.reglas);
    let voz = serde_json::from_str(&previo).ok().and_then(|plan| Voz::de_plan(trabajo, &plan));
    if let Some(voz) = &voz {
        base = format!("{base}\n\n{}", voz.seccion());
    }
    let pregunta = pedido_repaso(&base, &previo, &antes.mensaje);
    let material = Material { analisis: &analisis, inventario: &inventario };
    if let Err(fallo) = cadena.plan_como(trabajo, &pregunta, &hojas, material, voz.as_ref(), "repaso_") {
        std::fs::write(&ruta_plan, &previo)?;
        return Err(fallo);
    }
    let despues = revisar(trabajo).map_or(f64::INFINITY, |n| n.puntos);
    let cerebro = cadena.nombre().to_owned();
    let mejor = despues < antes.puntos;
    if mejor {
        let nota = format!("Segunda pasada ({cerebro}): revisión {:.2} → {despues:.2}", antes.puntos);
        crate::versiones::guardar(trabajo, "segunda_pasada", Some(&nota), &[])?;
        aviso(&mut avisar, 1.0, nota);
    } else {
        std::fs::write(&ruta_plan, &previo)?;
        aviso(&mut avisar, 1.0, "Segunda pasada sin mejora: se conserva el plan".into());
    }
    Ok(Some(Repaso { antes: antes.puntos, despues, mejor, cerebro }))
}

/// The prompt, the plan as it stands and what to fix in it.
fn pedido_repaso(pedido: &str, plan: &str, mensaje: &str) -> String {
    let plan = serde_json::from_str::<Value>(plan)
        .ok()
        .and_then(|v| serde_json::to_string(&v).ok())
        .unwrap_or_else(|| plan.to_owned());
    format!("{pedido}\n\n## Tu plan actual\n{plan}\n\n## {mensaje}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_second_request_carries_the_plan_and_what_to_fix() {
        let pedido = pedido_repaso("PEDIDO", "{ \"tomas\": [] }", "Revisión automática: corrige esto.");
        assert!(pedido.starts_with("PEDIDO\n\n## Tu plan actual\n{\"tomas\":[]}"), "{pedido}");
        assert!(pedido.ends_with("## Revisión automática: corrige esto."));
    }
}
