//! A job's `estado.json`: where it stands ("analizando", "planificando",
//! "esperando_plan", "esperando_cuota"...) and what was chosen for it -
//! template, brand kit, planner - as the engine's `pipeline.py` keeps it.
//! Written whole into a temporary file and moved into place, so no one reads
//! half of it.

use std::io;
use std::path::Path;

use chrono::{DateTime, FixedOffset, SecondsFormat};
use serde_json::{Map, Value, json};

/// The state of what waits for Gemini's quota: a job with no plan, or the
/// drop box folder that asked for it. Its "reanudar" says until when.
pub const ESPERANDO_CUOTA: &str = "esperando_cuota";

/// When a quota comes back.
pub type Renovacion = DateTime<FixedOffset>;

/// The job's state; `{"estado": "nuevo"}` when it has none yet.
pub fn leer(trabajo: &Path) -> Map<String, Value> {
    std::fs::read_to_string(trabajo.join("estado.json"))
        .ok()
        .and_then(|texto| serde_json::from_str(&texto).ok())
        .unwrap_or_else(|| {
            let mut nuevo = Map::new();
            nuevo.insert("estado".into(), json!("nuevo"));
            nuevo
        })
}

/// Sets the job's state to `estado` and the fields of `extra`, keeping the
/// rest.
pub fn guardar(trabajo: &Path, estado: &str, extra: Map<String, Value>) -> io::Result<()> {
    let mut datos = leer(trabajo);
    datos.insert("estado".into(), json!(estado));
    let ahora = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string();
    datos.insert("actualizado".into(), json!(ahora));
    datos.extend(extra);
    std::fs::create_dir_all(trabajo)?;
    let provisional = trabajo.join("estado.json.tmp");
    let texto = serde_json::to_string_pretty(&datos).map_err(io::Error::other)?;
    std::fs::write(&provisional, texto)?;
    std::fs::rename(provisional, trabajo.join("estado.json"))
}

/// Keeps the state, setting only the fields of `extra`.
pub fn anotar(trabajo: &Path, extra: Map<String, Value>) -> io::Result<()> {
    let estado = leer(trabajo)["estado"].as_str().unwrap_or("nuevo").to_owned();
    guardar(trabajo, &estado, extra)
}

/// Sets the job to wait for the quota until `reanudar`, with the fields of
/// `extra`.
pub fn esperar_cuota(trabajo: &Path, reanudar: Renovacion, mut extra: Map<String, Value>) -> io::Result<()> {
    extra.insert("reanudar".into(), json!(reanudar.to_rfc3339_opts(SecondsFormat::Secs, false)));
    guardar(trabajo, ESPERANDO_CUOTA, extra)
}

/// Until when the job waits for the quota; None when that is not what it
/// waits for, or its date cannot be read.
pub fn cuota_hasta(trabajo: &Path) -> Option<Renovacion> {
    let datos = leer(trabajo);
    if datos.get("estado")?.as_str()? != ESPERANDO_CUOTA {
        return None;
    }
    DateTime::parse_from_rfc3339(datos.get("reanudar")?.as_str()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_state_changes_and_what_was_there_stays() {
        let trabajo = std::env::temp_dir().join(format!("komunta-estado-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&trabajo);
        assert_eq!(leer(&trabajo)["estado"], "nuevo");
        let mut marca = Map::new();
        marca.insert("marca".into(), json!("andoain"));
        guardar(&trabajo, "analizando", marca).unwrap();
        guardar(&trabajo, "planificando", Map::new()).unwrap();
        let mut cerebro = Map::new();
        cerebro.insert("cerebro_usado".into(), json!("google"));
        anotar(&trabajo, cerebro).unwrap();
        let estado = leer(&trabajo);
        assert_eq!((estado["estado"].as_str(), estado["marca"].as_str()), (Some("planificando"), Some("andoain")));
        assert_eq!(estado["cerebro_usado"], "google");
        assert!(!trabajo.join("estado.json.tmp").exists());
        let _ = std::fs::remove_dir_all(&trabajo);
    }

    #[test]
    fn the_quota_is_waited_for_only_while_that_is_the_state() {
        let trabajo = std::env::temp_dir().join(format!("komunta-estado-cuota-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&trabajo);
        assert_eq!(cuota_hasta(&trabajo), None);
        let renovacion = DateTime::parse_from_rfc3339("2026-12-24T09:05:00+01:00").unwrap();
        esperar_cuota(&trabajo, renovacion, Map::new()).unwrap();
        assert_eq!(leer(&trabajo)["estado"], ESPERANDO_CUOTA);
        assert_eq!(cuota_hasta(&trabajo), Some(renovacion));
        // The date stays in the file, but it is not waited for any more.
        guardar(&trabajo, "planificando", Map::new()).unwrap();
        assert_eq!(cuota_hasta(&trabajo), None);
        let _ = std::fs::remove_dir_all(&trabajo);
    }
}
