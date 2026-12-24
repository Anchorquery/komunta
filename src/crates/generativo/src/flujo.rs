// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! Los flujos de ComfyUI que Komunta sabe lanzar.
//!
//! Un flujo es un archivo JSON con dos partes:
//!
//! ```json
//! { "komunta": { "id": "...", "tipo": "video", "entrada": "texto", ... },
//!   "prompt":  { "1": { "class_type": "UNETLoader", "inputs": { ... } }, ... } }
//! ```
//!
//! `prompt` es el flujo tal como lo exporta ComfyUI con «Exportar (API)».
//! Donde va un valor que cambia en cada pedido hay un hueco: una cadena
//! entera como `"$PROMPT"` o `"$SEMILLA"`, que [`Flujo::rellenar`] cambia
//! por el valor con su tipo (número o texto). Un hueco que el pedido no
//! rellena es un error antes de llegar a ComfyUI.
//!
//! Los de serie (`flujos/*.json`) están validados contra ComfyUI 0.47
//! (nodos nativos, sin nodos de terceros). El equipo puede poner los
//! suyos en `<datos>/ia-local/flujos`: uno con el mismo `id` sustituye al
//! de serie.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

/// Lo que hace un flujo.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Tipo {
    /// Hace un clip de vídeo.
    Video,
    /// Hace una imagen.
    Imagen,
    /// Amplía una imagen o un vídeo.
    Ampliar,
    /// Inventa fotogramas intermedios.
    Interpolar,
    /// Quita el fondo de una imagen.
    Fondo,
}

/// De qué parte un flujo.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Entrada {
    /// Solo de un texto.
    Texto,
    /// De una imagen (y un texto, si es de vídeo).
    Imagen,
    /// De un vídeo.
    Video,
}

/// Lo que Komunta necesita saber de un flujo para usarlo.
#[derive(Clone, Debug, Deserialize)]
pub struct Meta {
    /// Su nombre corto, único.
    pub id: String,
    /// Lo que hace.
    pub tipo: Tipo,
    /// De qué parte.
    pub entrada: Entrada,
    /// Su nombre para la persona.
    pub nombre: String,
    /// La memoria de vídeo con la que va bien, en GB.
    #[serde(default)]
    pub vram_gb: u32,
    /// Fotogramas por segundo del vídeo que hace.
    #[serde(default)]
    pub fps: Option<f64>,
    /// Su tamaño natural en horizontal: ancho y alto.
    #[serde(default)]
    pub lados: Option<[u32; 2]>,
    /// Lo más largo que hace, en segundos.
    #[serde(default)]
    pub maximo_segundos: Option<f64>,
    /// Los fotogramas van de N en N, más uno (Wan: 4).
    #[serde(default)]
    pub multiplo_fotogramas: Option<u32>,
    /// Los archivos que necesita, relativos a `ComfyUI/models`.
    #[serde(default)]
    pub modelos: Vec<String>,
    /// La licencia de sus modelos.
    #[serde(default)]
    pub licencia: Option<String>,
}

/// Un flujo: lo que es y el grafo que se manda a ComfyUI.
#[derive(Clone, Debug)]
pub struct Flujo {
    /// Lo que es.
    pub meta: Meta,
    /// El grafo en formato API, con sus huecos.
    pub prompt: Value,
    /// De dónde salió: `None` si es de serie.
    pub origen: Option<PathBuf>,
}

/// Los flujos de serie, tal cual están en `flujos/`.
const DE_SERIE: [(&str, &str); 10] = [
    (
        "wan22_5b_texto",
        include_str!("../flujos/wan22_5b_texto.json"),
    ),
    (
        "wan22_5b_imagen",
        include_str!("../flujos/wan22_5b_imagen.json"),
    ),
    (
        "wan22_14b_texto",
        include_str!("../flujos/wan22_14b_texto.json"),
    ),
    (
        "wan22_14b_imagen",
        include_str!("../flujos/wan22_14b_imagen.json"),
    ),
    (
        "z_image_turbo",
        include_str!("../flujos/z_image_turbo.json"),
    ),
    (
        "flux2_klein_4b",
        include_str!("../flujos/flux2_klein_4b.json"),
    ),
    (
        "ampliar_imagen",
        include_str!("../flujos/ampliar_imagen.json"),
    ),
    (
        "ampliar_video",
        include_str!("../flujos/ampliar_video.json"),
    ),
    (
        "interpolar_video",
        include_str!("../flujos/interpolar_video.json"),
    ),
    ("quitar_fondo", include_str!("../flujos/quitar_fondo.json")),
];

impl Flujo {
    /// Un flujo leído de su JSON.
    pub fn leer(texto: &str, origen: Option<PathBuf>) -> Result<Self, String> {
        #[derive(Deserialize)]
        struct Archivo {
            komunta: Meta,
            prompt: Value,
        }
        let archivo: Archivo =
            serde_json::from_str(texto).map_err(|error| format!("flujo mal escrito: {error}"))?;
        if !archivo.prompt.is_object() {
            return Err(format!(
                "el flujo {} no tiene «prompt» como objeto",
                archivo.komunta.id
            ));
        }
        Ok(Self {
            meta: archivo.komunta,
            prompt: archivo.prompt,
            origen,
        })
    }

    /// Los huecos que tiene el grafo, sin repetir y por orden.
    pub fn huecos(&self) -> Vec<String> {
        let mut huecos = Vec::new();
        recorrer(&self.prompt, &mut |texto| {
            if es_hueco(texto) && !huecos.iter().any(|h| h == texto) {
                huecos.push(texto.to_owned());
            }
        });
        huecos.sort();
        huecos
    }

    /// El grafo con cada hueco cambiado por su valor de `valores` (con o
    /// sin el `$`). Falla, diciendo cuáles, si queda alguno sin valor.
    pub fn rellenar(&self, valores: &BTreeMap<String, Value>) -> Result<Value, String> {
        let mut faltan = Vec::new();
        let relleno = sustituir(&self.prompt, valores, &mut faltan);
        if faltan.is_empty() {
            Ok(relleno)
        } else {
            faltan.sort();
            faltan.dedup();
            Err(format!(
                "al flujo {} le faltan valores: {}",
                self.meta.id,
                faltan.join(", ")
            ))
        }
    }

    /// Los modelos que el flujo necesita y no están en `modelos` (la
    /// carpeta `ComfyUI/models`).
    pub fn faltan(&self, modelos: &Path) -> Vec<String> {
        self.meta
            .modelos
            .iter()
            .filter(|relativo| !modelos.join(relativo).is_file())
            .cloned()
            .collect()
    }
}

/// Los flujos de serie y, encima, los de `propios` (si hay carpeta): uno
/// propio con el mismo id que uno de serie lo sustituye. Un archivo propio
/// que no se puede leer se apunta en el registro y se salta.
pub fn todos(propios: Option<&Path>) -> Vec<Flujo> {
    let mut flujos: Vec<Flujo> = DE_SERIE
        .iter()
        .map(|(id, texto)| {
            Flujo::leer(texto, None).unwrap_or_else(|error| panic!("flujo de serie {id}: {error}"))
        })
        .collect();
    let Some(carpeta) = propios else {
        return flujos;
    };
    let Ok(entradas) = std::fs::read_dir(carpeta) else {
        return flujos;
    };
    let mut archivos: Vec<PathBuf> = entradas
        .flatten()
        .map(|entrada| entrada.path())
        .filter(|ruta| {
            ruta.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        })
        .collect();
    archivos.sort();
    for ruta in archivos {
        let leido = std::fs::read_to_string(&ruta)
            .map_err(|error| error.to_string())
            .and_then(|texto| Flujo::leer(&texto, Some(ruta.clone())));
        match leido {
            Ok(flujo) => {
                flujos.retain(|otro| otro.meta.id != flujo.meta.id);
                flujos.push(flujo);
            }
            Err(error) => log::warn!("generativo: {} no se usa: {error}", ruta.display()),
        }
    }
    flujos
}

/// Si `texto` es un hueco: `$` y luego mayúsculas, cifras o `_`.
fn es_hueco(texto: &str) -> bool {
    texto.strip_prefix('$').is_some_and(|nombre| {
        !nombre.is_empty()
            && nombre
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
    })
}

fn recorrer(valor: &Value, visita: &mut impl FnMut(&str)) {
    match valor {
        Value::String(texto) => visita(texto),
        Value::Array(lista) => lista.iter().for_each(|v| recorrer(v, visita)),
        Value::Object(mapa) => mapa.values().for_each(|v| recorrer(v, visita)),
        _ => {}
    }
}

fn sustituir(valor: &Value, valores: &BTreeMap<String, Value>, faltan: &mut Vec<String>) -> Value {
    match valor {
        Value::String(texto) if es_hueco(texto) => {
            let nombre = &texto[1..];
            match valores.get(texto.as_str()).or_else(|| valores.get(nombre)) {
                Some(valor) => valor.clone(),
                None => {
                    faltan.push(texto.clone());
                    valor.clone()
                }
            }
        }
        Value::Array(lista) => Value::Array(
            lista
                .iter()
                .map(|v| sustituir(v, valores, faltan))
                .collect(),
        ),
        Value::Object(mapa) => Value::Object(
            mapa.iter()
                .map(|(clave, v)| (clave.clone(), sustituir(v, valores, faltan)))
                .collect(),
        ),
        otro => otro.clone(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn every_built_in_flow_reads_and_has_the_holes_its_kind_needs() {
        let flujos = todos(None);
        assert_eq!(flujos.len(), DE_SERIE.len());
        for flujo in &flujos {
            let huecos = flujo.huecos();
            assert!(
                huecos.contains(&"$PREFIJO".to_owned()),
                "{} saves under a prefix",
                flujo.meta.id
            );
            match (flujo.meta.tipo, flujo.meta.entrada) {
                (Tipo::Video, entrada) => {
                    for hueco in [
                        "$PROMPT",
                        "$NEGATIVO",
                        "$SEMILLA",
                        "$ANCHO",
                        "$ALTO",
                        "$FOTOGRAMAS",
                        "$FPS",
                    ] {
                        assert!(
                            huecos.contains(&hueco.to_owned()),
                            "{} has {hueco}",
                            flujo.meta.id
                        );
                    }
                    assert_eq!(
                        huecos.contains(&"$IMAGEN".to_owned()),
                        entrada == Entrada::Imagen
                    );
                    assert!(flujo.meta.fps.is_some() && flujo.meta.lados.is_some());
                }
                (Tipo::Imagen, _) => {
                    for hueco in ["$PROMPT", "$SEMILLA", "$ANCHO", "$ALTO"] {
                        assert!(
                            huecos.contains(&hueco.to_owned()),
                            "{} has {hueco}",
                            flujo.meta.id
                        );
                    }
                }
                (_, Entrada::Imagen) => assert!(huecos.contains(&"$IMAGEN".to_owned())),
                (_, Entrada::Video) => assert!(huecos.contains(&"$VIDEO".to_owned())),
                (_, Entrada::Texto) => {
                    panic!("{} edits something, so it needs an input", flujo.meta.id)
                }
            }
            assert!(
                !flujo.meta.modelos.is_empty(),
                "{} says what it needs",
                flujo.meta.id
            );
        }
    }

    #[test]
    fn every_node_names_a_class_and_every_link_points_at_a_node() {
        for flujo in todos(None) {
            let nodos = flujo.prompt.as_object().unwrap();
            for (id, nodo) in nodos {
                assert!(
                    nodo["class_type"].is_string(),
                    "{} node {id}",
                    flujo.meta.id
                );
                for entrada in nodo["inputs"].as_object().unwrap().values() {
                    if let Some([Value::String(destino), Value::Number(_)]) =
                        entrada.as_array().map(Vec::as_slice)
                    {
                        assert!(
                            nodos.contains_key(destino),
                            "{} node {id} links to {destino}",
                            flujo.meta.id
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn holes_are_filled_with_their_types_and_a_missing_one_is_named() {
        let flujo = Flujo::leer(
            r#"{"komunta": {"id": "x", "tipo": "imagen", "entrada": "texto", "nombre": "X"},
                "prompt": {"1": {"class_type": "A", "inputs": {"text": "$PROMPT", "seed": "$SEMILLA", "fijo": "$no"}}}}"#,
            None,
        )
        .unwrap();
        assert_eq!(
            flujo.huecos(),
            ["$PROMPT", "$SEMILLA"],
            "lower case is not a hole"
        );
        let mut valores = BTreeMap::new();
        valores.insert("PROMPT".to_owned(), json!("un faro"));
        let error = flujo.rellenar(&valores).unwrap_err();
        assert!(error.contains("$SEMILLA"), "{error}");
        valores.insert("$SEMILLA".to_owned(), json!(7));
        let relleno = flujo.rellenar(&valores).unwrap();
        assert_eq!(
            relleno["1"]["inputs"],
            json!({"text": "un faro", "seed": 7, "fijo": "$no"})
        );
    }

    #[test]
    fn a_flow_of_the_team_replaces_the_built_in_one_with_its_id() {
        let carpeta = std::env::temp_dir().join(format!("komunta-flujos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&carpeta);
        std::fs::create_dir_all(&carpeta).unwrap();
        std::fs::write(
            carpeta.join("mio.json"),
            r#"{"komunta": {"id": "z_image_turbo", "tipo": "imagen", "entrada": "texto", "nombre": "El nuestro"},
                "prompt": {"1": {"class_type": "SaveImage", "inputs": {"filename_prefix": "$PREFIJO"}}}}"#,
        )
        .unwrap();
        std::fs::write(carpeta.join("roto.json"), "{").unwrap();
        let flujos = todos(Some(&carpeta));
        let _ = std::fs::remove_dir_all(&carpeta);
        assert_eq!(
            flujos.len(),
            DE_SERIE.len(),
            "replaced, not added; the broken one skipped"
        );
        let nuestro = flujos
            .iter()
            .find(|f| f.meta.id == "z_image_turbo")
            .unwrap();
        assert_eq!(nuestro.meta.nombre, "El nuestro");
        assert!(nuestro.origen.is_some());
    }

    #[test]
    fn missing_models_are_listed_by_their_path_under_models() {
        let flujo = todos(None)
            .into_iter()
            .find(|f| f.meta.id == "ampliar_imagen")
            .unwrap();
        let carpeta = std::env::temp_dir().join(format!("komunta-modelos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&carpeta);
        assert_eq!(
            flujo.faltan(&carpeta),
            ["upscale_models/RealESRGAN_x4plus.pth"]
        );
        std::fs::create_dir_all(carpeta.join("upscale_models")).unwrap();
        std::fs::write(carpeta.join("upscale_models/RealESRGAN_x4plus.pth"), b"x").unwrap();
        assert!(flujo.faltan(&carpeta).is_empty());
        let _ = std::fs::remove_dir_all(&carpeta);
    }
}
