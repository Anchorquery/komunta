// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! The assistant's hands with no window: the editor's MCP tools and the
//! animation recipes, run on a project this process opens itself, so a
//! golden task runs where it can break nothing. The window's other tools -
//! the script, the montage, a folder, the stickers - need the window and
//! are not offered; a task that wants them is not a golden task yet.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use animacion::seguir::Caja;
use asistente::{Ejecutor, Herramienta, Imagen, Salida, Tipo};
use base64::Engine;
use concat_api::{Api, ApiError, Request, Response};
use concat_mcp::Backend;
use concat_mcp::tools::{Context, Toolbox};
use concat_project::Command;
use concat_project::model::Project;
use serde_json::{Value, json};

use crate::doradas::tarea::Uso;
use crate::panes::asistente_catalogo as catalogo;
use crate::panes::asistente_recetas::{self as recetas, Lienzo};
use crate::panes::asistente_vivo::{con_ruta, texto_de, valor_de};

/// The longest side of a frame shown to the AI, as in the window.
const LADO_FOTOGRAMA: u32 = 768;

/// A project open in an API of its own: the backend the MCP tools call,
/// and the canvas the recipes edit.
pub struct Mesa {
    api: Api,
    ruta: String,
    /// The app's data folder, where the models are.
    datos: PathBuf,
    parada: Arc<AtomicBool>,
}

impl Mesa {
    /// The project at `ruta`, opened in `api`.
    pub fn abrir(mut api: Api, ruta: &Path, datos: PathBuf) -> Result<Mesa, String> {
        let ruta = ruta.to_string_lossy().into_owned();
        api.open(&ruta).map_err(|error| error.message)?;
        Ok(Mesa {
            api,
            ruta,
            datos,
            parada: Arc::default(),
        })
    }
}

impl Backend for Mesa {
    fn call(&mut self, request: Request) -> Result<Value, ApiError> {
        match self.api.dispatch(request) {
            Response::Result(reply) => serde_json::to_value(&reply)
                .map_err(|error| ApiError::failed(format!("the reply did not encode: {error}"))),
            Response::Error(error) => Err(error),
        }
    }

    fn describe(&self) -> Value {
        json!({ "mode": "golden", "project": self.ruta })
    }

    fn finish(&mut self) {
        self.api.finish();
    }
}

impl Lienzo for Mesa {
    fn proyecto(&mut self) -> Result<Project, String> {
        self.api.open(&self.ruta).map(|vista| vista.project).map_err(|error| error.message)
    }

    fn aplicar(&mut self, comando: Command) -> Result<Option<String>, String> {
        self.api
            .apply(&self.ruta, comando)
            .map(|vista| vista.created_id)
            .map_err(|error| error.message)
    }

    fn fotograma(&mut self, tiempo: f64) -> Result<Imagen, String> {
        let vista = self.api.open(&self.ruta).map_err(|error| error.message)?;
        let (ancho, alto) = (vista.settings.width.max(1), vista.settings.height.max(1));
        let escala = f64::from(LADO_FOTOGRAMA) / f64::from(ancho.max(alto));
        let lado = |n: u32| ((f64::from(n) * escala).round() as u32).max(2) & !1;
        let imagen = self
            .api
            .picture(&self.ruta, tiempo, Some((lado(ancho), lado(alto))))
            .map_err(|error| error.message)?;
        let datos = base64::engine::general_purpose::STANDARD
            .decode(imagen.png)
            .map_err(|error| error.to_string())?;
        Ok(Imagen {
            mime: "image/png".into(),
            datos,
            nota: format!("fotograma en {tiempo:.2} s"),
        })
    }

    fn caras(&mut self, _tiempo: f64) -> Result<Vec<Caja>, String> {
        Err("las tareas doradas no buscan caras: una tarea con seguir_cara se prueba en la ventana".to_owned())
    }

    fn importar(&mut self, archivo: &Path) -> Result<String, String> {
        self.api
            .import(&self.ruta, &archivo.to_string_lossy())
            .map_err(|error| error.message)?
            .created_id
            .ok_or_else(|| format!("{} no entró en el proyecto", archivo.display()))
    }

    fn planos(&mut self, foto: &Path, cuantos: usize) -> Result<Vec<PathBuf>, String> {
        let carpeta = Path::new(&self.ruta).join("planos");
        concat_host::depth::planos(&self.datos, foto, cuantos, &carpeta, &self.parada, &mut |_| {})
    }
}

/// The tools a golden task runs with, and what the turn did with them.
pub struct Banco {
    caja: Toolbox,
    mesa: Mesa,
    /// The tools run, as the checks read them.
    pub uso: Uso,
}

impl Banco {
    /// The tools on the project `mesa` holds.
    pub fn new(mesa: Mesa) -> Banco {
        Banco {
            caja: Toolbox::new(),
            mesa,
            uso: Uso::default(),
        }
    }

    /// The project as the turn left it.
    pub fn proyecto(&mut self) -> Result<Project, String> {
        self.mesa.proyecto()
    }

    /// The timeline as `timeline_read` gives it, for the standing
    /// instruction, as the window does.
    pub fn linea_de_tiempo(&mut self) -> Option<Value> {
        let salida = self.mcp("timeline_read", json!({}));
        salida.ok().then_some(salida.valor)
    }

    /// Done: what is running stops.
    pub fn cerrar(mut self) {
        self.mesa.finish();
    }

    fn mcp(&mut self, nombre: &str, argumentos: Value) -> Salida {
        let argumentos = con_ruta(argumentos, &self.mesa.ruta);
        let parada = Arc::clone(&self.mesa.parada);
        let contexto = Context {
            backend: &mut self.mesa,
            cancelled: &parada,
            progress: None,
        };
        match self.caja.call(nombre, argumentos, contexto) {
            Some(resultado) if resultado.is_error => {
                Salida::mal(Tipo::Error, texto_de(resultado.structured, &resultado.content))
            }
            Some(resultado) => Salida::bien(valor_de(resultado.structured, &resultado.content)),
            None => Salida::mal(Tipo::Error, format!("no hay ninguna herramienta «{nombre}»")),
        }
    }
}

impl Ejecutor for Banco {
    fn herramientas(&self) -> Vec<Herramienta> {
        let mut todas = catalogo::herramientas(&self.caja);
        todas.extend(recetas::herramientas());
        todas
    }

    fn ejecutar(&mut self, nombre: &str, argumentos: Value) -> Salida {
        let salida = if recetas::es_receta(nombre) {
            recetas::ejecutar(&mut self.mesa, nombre, &argumentos)
        } else if catalogo::ofrecida(nombre).is_some() {
            self.mcp(nombre, argumentos)
        } else {
            Salida::mal(Tipo::Error, format!("no hay ninguna herramienta «{nombre}» en las tareas doradas"))
        };
        let lista = if salida.ok() { &mut self.uso.bien } else { &mut self.uso.mal };
        lista.push(nombre.to_owned());
        salida
    }
}
