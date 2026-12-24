// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! A long conversation made short: past a size, the turns before the last
//! few are put in a summary the AI writes, and the conversation goes on
//! from there. Every step sends the whole conversation, so without this a
//! session of an afternoon grows slower and dearer turn by turn until the
//! model's window refuses it.
//!
//! The size is an estimate - about four letters a token, a frame at what
//! Gemini counts one - because no provider gives a count before it is
//! asked. The summary rides at the front of the first turn kept, as a note
//! of Komunta's, so the messages still go person, AI, person.

use serde_json::Value;

use crate::conversacion::{Conversacion, Mensaje, Parte, Rol};
use crate::proveedor::{Modo, Pedido, Proveedor};

/// Past this many tokens, the old turns are summarised.
pub const UMBRAL: usize = 48_000;

/// The person's last turns kept whole.
pub const TURNOS_ENTEROS: usize = 2;

/// About what a frame shown to the AI costs.
const TOKENS_IMAGEN: usize = 260;

/// The most of a tool's result the summary is asked over, in letters.
const RECORTE: usize = 400;

/// What the AI is told to write.
const INSTRUCCION: &str = "Resume esta conversación entre una persona y el asistente de edición \
de vídeo de Komunta, para que el asistente pueda seguir sin ella. En español, en 15 líneas como \
mucho: qué ha pedido la persona, qué se ha hecho ya en el proyecto (clips, títulos, efectos, \
montaje, con los ids y tiempos que importen), qué ha quedado a medias o rechazado, y las \
preferencias que ha dicho. Solo el resumen, sin saludo.";

/// The note the summary goes in.
const CABECERA: &str = "[Nota de Komunta, no escrita por la persona] Resumen de lo hablado antes en esta sesión:";

/// About how many tokens the conversation is.
pub fn estimar(conversacion: &Conversacion) -> usize {
    conversacion.mensajes.iter().map(tokens_de).sum()
}

fn tokens_de(mensaje: &Mensaje) -> usize {
    let letras: usize = mensaje
        .partes
        .iter()
        .map(|parte| match parte {
            Parte::Texto(texto) => texto.chars().count(),
            Parte::Llamada {
                nombre, argumentos, ..
            } => nombre.len() + argumentos.to_string().len(),
            Parte::Resultado {
                nombre,
                valor,
                imagen,
                ..
            } => {
                nombre.len()
                    + valor.to_string().len()
                    + imagen.as_ref().map_or(0, |_| TOKENS_IMAGEN * 4)
            }
        })
        .sum();
    letras.div_ceil(4)
}

/// Summarises the turns before the last [`TURNOS_ENTEROS`] when the
/// conversation is past `umbral` tokens. Whether it did; a failure of the
/// AI leaves the conversation as it was.
pub fn compactar(
    conversacion: &mut Conversacion,
    proveedor: &mut dyn Proveedor,
    umbral: usize,
    parar: &dyn Fn() -> bool,
) -> Result<bool, String> {
    if estimar(conversacion) <= umbral {
        return Ok(false);
    }
    let Some(corte) = corte(&conversacion.mensajes, TURNOS_ENTEROS) else {
        return Ok(false);
    };
    let transcripcion = transcribir(&conversacion.mensajes[..corte]);
    let pedido = [Mensaje::del_usuario(transcripcion)];
    let respuesta = proveedor.responder(&Pedido {
        sistema: INSTRUCCION,
        mensajes: &pedido,
        herramientas: &[],
        modo: Modo::Ninguna,
        parar,
        avisar: &|_| {},
    })?;
    let resumen = respuesta.texto();
    if resumen.trim().is_empty() {
        return Err("el resumen de la conversación salió vacío".to_owned());
    }
    let antes = estimar(conversacion);
    conversacion.mensajes.drain(..corte);
    if let Some(primero) = conversacion.mensajes.first_mut() {
        primero
            .partes
            .insert(0, Parte::Texto(format!("{CABECERA}\n{}\n\n", resumen.trim())));
    }
    log::info!(
        "asistente: conversation summarised, {antes} → {} tokens",
        estimar(conversacion)
    );
    Ok(true)
}

/// Where the kept part starts: the person's words that open the
/// `enteros`-th turn from the end. `None` when there is nothing before it.
fn corte(mensajes: &[Mensaje], enteros: usize) -> Option<usize> {
    let aperturas: Vec<usize> = mensajes
        .iter()
        .enumerate()
        .filter(|(_, mensaje)| abre_turno(mensaje))
        .map(|(i, _)| i)
        .collect();
    let corte = *aperturas.iter().rev().nth(enteros.saturating_sub(1))?;
    (corte > 0).then_some(corte)
}

/// Whether a message is the person's words starting a turn, not the
/// results of tools.
fn abre_turno(mensaje: &Mensaje) -> bool {
    mensaje.rol == Rol::Usuario
        && mensaje
            .partes
            .iter()
            .all(|parte| matches!(parte, Parte::Texto(_)))
}

/// The messages as plain text for the AI to summarise: no pictures, the
/// tools' results cut short.
fn transcribir(mensajes: &[Mensaje]) -> String {
    let mut texto = String::new();
    for mensaje in mensajes {
        for parte in &mensaje.partes {
            let linea = match (parte, mensaje.rol) {
                (Parte::Texto(dicho), Rol::Usuario) => format!("Persona: {dicho}"),
                (Parte::Texto(dicho), Rol::Modelo) => format!("Asistente: {dicho}"),
                (
                    Parte::Llamada {
                        nombre, argumentos, ..
                    },
                    _,
                ) => format!("Herramienta {nombre} {}", recortar(argumentos)),
                (
                    Parte::Resultado {
                        nombre,
                        valor,
                        error,
                        ..
                    },
                    _,
                ) => {
                    let como = if *error { "falló" } else { "dio" };
                    format!("{nombre} {como}: {}", recortar(valor))
                }
            };
            texto.push_str(linea.trim());
            texto.push('\n');
        }
    }
    texto
}

/// A JSON value in at most [`RECORTE`] letters.
fn recortar(valor: &Value) -> String {
    let texto = valor.to_string();
    if texto.chars().count() <= RECORTE {
        return texto;
    }
    let corto: String = texto.chars().take(RECORTE).collect();
    format!("{corto}…")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Answers with a summary and keeps what it was asked.
    struct Resumidor {
        pedidos: Vec<String>,
        respuesta: Result<String, String>,
    }

    impl Proveedor for Resumidor {
        fn nombre(&self) -> String {
            "prueba".into()
        }

        fn responder(&mut self, pedido: &Pedido<'_>) -> Result<Mensaje, String> {
            assert_eq!(pedido.modo, Modo::Ninguna);
            assert!(pedido.herramientas.is_empty());
            self.pedidos.push(pedido.mensajes[0].texto());
            self.respuesta.clone().map(|texto| Mensaje {
                rol: Rol::Modelo,
                partes: vec![Parte::Texto(texto)],
                crudo: None,
            })
        }
    }

    fn del_modelo(texto: &str) -> Mensaje {
        Mensaje {
            rol: Rol::Modelo,
            partes: vec![Parte::Texto(texto.into())],
            crudo: None,
        }
    }

    /// Three turns: the first with a tool and its result.
    fn conversacion() -> Conversacion {
        let mut conversacion = Conversacion::default();
        conversacion.mensajes = vec![
            Mensaje::del_usuario("Corta el primer clip"),
            Mensaje {
                rol: Rol::Modelo,
                partes: vec![Parte::Llamada {
                    id: String::new(),
                    nombre: "clip_trim".into(),
                    argumentos: json!({"clip": "c1", "fin": 2.0}),
                }],
                crudo: None,
            },
            Mensaje {
                rol: Rol::Usuario,
                partes: vec![Parte::Resultado {
                    id: String::new(),
                    nombre: "clip_trim".into(),
                    valor: json!({"ok": true, "datos": "x".repeat(2000)}),
                    error: false,
                    imagen: None,
                }],
                crudo: None,
            },
            del_modelo("Cortado."),
            Mensaje::del_usuario("Pon un título"),
            del_modelo("Puesto."),
            Mensaje::del_usuario("¿Cuánto dura?"),
            del_modelo("17 segundos."),
        ];
        conversacion
    }

    #[test]
    fn a_short_conversation_is_left_alone() {
        let mut conversacion = conversacion();
        let mut ia = Resumidor {
            pedidos: Vec::new(),
            respuesta: Ok("nada".into()),
        };
        assert_eq!(compactar(&mut conversacion, &mut ia, usize::MAX, &|| false), Ok(false));
        assert!(ia.pedidos.is_empty());
        assert_eq!(conversacion, self::conversacion());
    }

    #[test]
    fn the_old_turns_become_a_note_on_the_first_turn_kept() {
        let mut conversacion = conversacion();
        let mut ia = Resumidor {
            pedidos: Vec::new(),
            respuesta: Ok("Se cortó el clip c1 a 2 s.".into()),
        };
        let antes = estimar(&conversacion);
        assert_eq!(compactar(&mut conversacion, &mut ia, 10, &|| false), Ok(true));
        // The last two turns are kept whole, the first is in the summary.
        assert_eq!(conversacion.mensajes.len(), 4);
        assert_eq!(conversacion.mensajes[0].rol, Rol::Usuario);
        let primero = conversacion.mensajes[0].texto();
        assert!(primero.starts_with(CABECERA), "{primero}");
        assert!(primero.contains("Se cortó el clip c1 a 2 s."));
        assert!(primero.ends_with("Pon un título"));
        assert!(estimar(&conversacion) < antes);
        // The AI saw the old turn, the tool's result cut short.
        let pedido = &ia.pedidos[0];
        assert!(pedido.contains("Persona: Corta el primer clip"));
        assert!(pedido.contains("Herramienta clip_trim"));
        assert!(pedido.contains("…"));
        assert!(!pedido.contains("Pon un título"));
    }

    #[test]
    fn a_failed_summary_changes_nothing() {
        let mut conversacion = conversacion();
        let mut ia = Resumidor {
            pedidos: Vec::new(),
            respuesta: Err("503".into()),
        };
        assert!(compactar(&mut conversacion, &mut ia, 10, &|| false).is_err());
        assert_eq!(conversacion, self::conversacion());
    }

    #[test]
    fn with_no_turn_before_the_kept_ones_there_is_nothing_to_summarise() {
        let mut conversacion = conversacion();
        conversacion.mensajes.drain(..4);
        let mut ia = Resumidor {
            pedidos: Vec::new(),
            respuesta: Ok("nada".into()),
        };
        assert_eq!(compactar(&mut conversacion, &mut ia, 0, &|| false), Ok(false));
        assert!(ia.pedidos.is_empty());
    }

    #[test]
    fn a_frame_counts_for_more_than_its_words() {
        let sin = Mensaje {
            rol: Rol::Usuario,
            partes: vec![Parte::Resultado {
                id: String::new(),
                nombre: "ver_fotograma".into(),
                valor: json!({"ok": true}),
                error: false,
                imagen: None,
            }],
            crudo: None,
        };
        let mut con = sin.clone();
        if let Parte::Resultado { imagen, .. } = &mut con.partes[0] {
            *imagen = Some(crate::herramienta::Imagen {
                mime: "image/jpeg".into(),
                datos: Vec::new(),
                nota: "fotograma".into(),
            });
        }
        assert!(tokens_de(&con) >= tokens_de(&sin) + TOKENS_IMAGEN);
    }
}
