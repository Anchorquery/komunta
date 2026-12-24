// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! Vídeo e imágenes hechos con IA para Komunta, en este ordenador primero.
//!
//! - [`comfy`]: cliente de la API HTTP de ComfyUI (encolar, esperar,
//!   subir y bajar archivos, interrumpir).
//! - [`flujo`]: los flujos de ComfyUI en formato API, con huecos
//!   (`$PROMPT`, `$SEMILLA`...) que se rellenan en cada pedido. Los de
//!   serie están en `flujos/`; el equipo puede añadir los suyos.
//! - [`config`]: `ia-local.json`, lo que deja escrito el instalador
//!   (`scripts/ia-local`): dónde está ComfyUI, qué perfil de tarjeta,
//!   qué modelo de Ollama y si se puede tirar de API.
//! - [`respaldo`]: Google (Gemini Omni para vídeo, Nano Banana para
//!   imagen) cuando ComfyUI no está o no tiene el modelo.
//! - `tramos`: ampliar un vídeo largo por partes, para que quepa en la
//!   memoria.
//! - [`Generador`]: junta todo: elige flujo, calcula tamaños y
//!   fotogramas, sube lo que haga falta, espera y deja los archivos en la
//!   carpeta pedida.

pub mod comfy;
pub mod config;
pub mod flujo;
mod generador;
pub mod instalador;
pub mod respaldo;
mod tramos;

pub use config::Config;
pub use flujo::Flujo;
pub use tramos::Medida;
pub use generador::{Fase, Formato, Generador, Hecho, Motor, Pedido, Via, arrancar, fotogramas};
