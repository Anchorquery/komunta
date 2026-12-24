// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! The conversation kept with its project, in the project's own folder
//! ([`archivo`]): it travels when the folder is moved or copied, and one
//! project's never shows up in another.
//!
//! What is kept is what was said and which tools were used, not the
//! messages as they went to the AI: a tool's result is a timeline that
//! will have changed by the next time, a picture is a megabyte of base64,
//! and a provider's own form of a message ([`Mensaje::crudo`]) is only
//! good for the session it was made in. Anything that looks like a key, or
//! like data, is struck out on the way ([`limpiar`]), and only the latest
//! of a long conversation is kept.
//!
//! Reading never fails: a file that cannot be understood is put aside and
//! the conversation starts empty, so it cannot keep a project from opening.

use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::conversacion::{Conversacion, Mensaje, Parte, Rol};
use crate::paso::nota_del_arnes;
use crate::plan::{self, Estado, PLAN_ESCRIBIR, Tarea};

/// The shape of the file this version writes, and the newest it reads.
const VERSION: u64 = 1;

/// The biggest file read, in bytes: several times what [`escribir`] can
/// write.
const TOPE_ARCHIVO: u64 = 2 * 1024 * 1024;

/// The longest one message or line is kept, in characters.
const LARGO_TEXTO: usize = 8_000;

/// The most characters kept of the messages, and as many of the lines:
/// the newest ones.
const LARGO_TOTAL: usize = 100_000;

/// The most lines of the chat kept: the newest ones.
const LINEAS: usize = 400;

/// The most tools of a turn, tasks of a plan and families kept.
const ELEMENTOS: usize = 40;

/// How much of a call's arguments is kept, in characters.
const LARGO_ARGUMENTOS: usize = 160;

/// A run of base64 letters this long is data, not words.
const LARGO_DATOS: usize = 256;

/// The shortest key struck out.
const LARGO_CLAVE: usize = 20;

/// How the keys of the services the app speaks to begin, and a few more a
/// person may paste.
const PREFIJOS_DE_CLAVE: [&str; 14] = [
    "sk-", "sk_", "AIza", "gsk_", "xai-", "hf_", "r8_", "pplx-", "ghp_", "gho_", "github_pat_", "glpat-", "AKIA", "eyJ",
];

/// Google's newer keys and its tokens, a dot before what is secret.
const PREFIJOS_CON_PUNTO: [&str; 2] = ["AQ.", "ya29."];

/// What the AI is given for a turn that never got its answer.
const SIN_RESPUESTA: &str = "El turno acabó sin respuesta.";

/// A line of the chat, as the window drew it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Linea {
    /// Who said it, by the window's own number.
    pub quien: u8,
    /// What it says.
    pub texto: String,
    /// The small print under it.
    pub meta: String,
}

/// A conversation as it is read back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Guardada {
    /// What the AI goes on from.
    pub conversacion: Conversacion,
    /// What the person saw.
    pub lineas: Vec<Linea>,
}

/// Where the conversation of the project in the folder `proyecto` is.
pub fn archivo(proyecto: &Path) -> PathBuf {
    proyecto.join("asistente").join("conversacion.json")
}

/// Writes the conversation of the project in `proyecto`, whole or not at
/// all; one with nothing in it leaves no file. A project folder that is no
/// longer there is not made again.
pub fn escribir(proyecto: &Path, conversacion: &Conversacion, lineas: &[Linea]) -> std::io::Result<()> {
    if !proyecto.is_dir() {
        return Err(Error::new(ErrorKind::NotFound, "the project's folder is gone"));
    }
    let ruta = archivo(proyecto);
    if lineas.is_empty() && conversacion.mensajes.is_empty() {
        return match std::fs::remove_file(&ruta) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    }
    if let Some(carpeta) = ruta.parent() {
        std::fs::create_dir_all(carpeta)?;
    }
    let nueva = ruta.with_extension("json.tmp");
    std::fs::write(&nueva, a_json(conversacion, lineas).to_string())?;
    std::fs::rename(&nueva, &ruta)
}

/// The conversation of the project in `proyecto`: empty when it has none,
/// or when its file cannot be understood, which is then put aside as
/// `conversacion.apartada.json`.
pub fn leer(proyecto: &Path) -> Guardada {
    let ruta = archivo(proyecto);
    let leida = match std::fs::metadata(&ruta) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Guardada::default(),
        Err(error) => Err(error.to_string()),
        Ok(datos) if datos.len() > TOPE_ARCHIVO => Err(format!("{} bytes is too big", datos.len())),
        Ok(_) => std::fs::read(&ruta).map_err(|error| error.to_string()).and_then(|bytes| de_json(&bytes)),
    };
    leida.unwrap_or_else(|motivo| {
        log::warn!("asistente: {} was not read, and is put aside: {motivo}", ruta.display());
        if let Err(error) = std::fs::rename(&ruta, ruta.with_extension("apartada.json")) {
            log::warn!("asistente: it could not be put aside: {error}");
        }
        Guardada::default()
    })
}

/// The latest of what was said, about `letras` characters of it, for an
/// agent that was not there; empty when nothing was.
pub fn lo_hablado(conversacion: &Conversacion, letras: usize) -> String {
    let lineas: Vec<String> = condensar(&conversacion.mensajes)
        .into_iter()
        .map(|(rol, texto)| match rol {
            Rol::Usuario => format!("Persona: {texto}"),
            Rol::Modelo => format!("Asistente: {texto}"),
        })
        .collect();
    let desde = las_ultimas(&lineas, letras, |linea| linea.chars().count());
    lineas[desde..].join("\n")
}

fn a_json(conversacion: &Conversacion, lineas: &[Linea]) -> Value {
    let mensajes = condensar(&conversacion.mensajes);
    // A turn is kept whole or not at all: the person's words, then the AI's.
    let turnos: Vec<&[(Rol, String)]> = mensajes.chunks(2).collect();
    let desde = las_ultimas(&turnos, LARGO_TOTAL, |turno| {
        turno.iter().map(|(_, texto)| texto.chars().count()).sum()
    });
    let mensajes: Vec<Value> = turnos[desde..]
        .iter()
        .flat_map(|turno| turno.iter())
        .map(|(rol, texto)| json!({"rol": nombre_de(*rol), "texto": texto}))
        .collect();

    let lineas: Vec<Linea> = lineas[lineas.len().saturating_sub(LINEAS)..]
        .iter()
        .map(|linea| Linea {
            quien: linea.quien,
            texto: recortar(&limpiar(&linea.texto), LARGO_TEXTO),
            meta: recortar(&linea.meta, LARGO_ARGUMENTOS),
        })
        .collect();
    let desde = las_ultimas(&lineas, LARGO_TOTAL, |linea| linea.texto.chars().count());
    let lineas: Vec<Value> = lineas[desde..]
        .iter()
        .map(|linea| json!({"quien": linea.quien, "texto": linea.texto, "meta": linea.meta}))
        .collect();

    let plan: Vec<Value> = conversacion
        .plan
        .iter()
        .take(ELEMENTOS)
        .map(|tarea| {
            let estado = match tarea.estado {
                Estado::Pendiente => "pendiente",
                Estado::EnCurso => "en_curso",
                Estado::Hecha => "hecha",
            };
            json!({"texto": recortar(&limpiar(&tarea.texto), LARGO_TEXTO / 10), "estado": estado})
        })
        .collect();
    let familias: Vec<&String> = conversacion.familias.iter().take(ELEMENTOS).collect();
    json!({
        "version": VERSION,
        "mensajes": mensajes,
        "plan": plan,
        "familias": familias,
        "lineas": lineas,
    })
}

/// The conversation in `bytes`. What is missing is empty and what is not
/// as expected is skipped; only a file that is not a conversation, or is a
/// newer version's, is an error.
fn de_json(bytes: &[u8]) -> Result<Guardada, String> {
    let valor: Value = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    if !valor.is_object() {
        return Err("it is not a conversation".to_owned());
    }
    let version = valor["version"].as_u64().unwrap_or(VERSION);
    if version > VERSION {
        return Err(format!("version {version} is newer than this Komunta's"));
    }
    let lista = |clave: &str| valor[clave].as_array().map(Vec::as_slice).unwrap_or_default();
    let mensajes = lista("mensajes").iter().filter_map(|mensaje| {
        let rol = match mensaje["rol"].as_str()? {
            "usuario" => Rol::Usuario,
            "modelo" => Rol::Modelo,
            _ => return None,
        };
        Some((rol, mensaje["texto"].as_str()?.to_owned()))
    });
    let lineas = lista("lineas")
        .iter()
        .filter_map(|linea| {
            Some(Linea {
                quien: linea["quien"].as_u64().and_then(|quien| u8::try_from(quien).ok())?,
                texto: linea["texto"].as_str()?.to_owned(),
                meta: linea["meta"].as_str().unwrap_or_default().to_owned(),
            })
        })
        .collect();
    // Task by task, so one that does not read does not take the rest.
    let plan: Vec<Tarea> = lista("plan")
        .iter()
        .filter_map(|tarea| plan::leer(&json!({"tareas": [tarea]})).ok())
        .flatten()
        .collect();
    Ok(Guardada {
        conversacion: Conversacion {
            mensajes: por_turnos(mensajes),
            plan,
            familias: lista("familias").iter().filter_map(|f| f.as_str().map(str::to_owned)).collect(),
        },
        lineas,
    })
}

/// The messages in the order every provider takes - the person first, then
/// one each, the AI last - whatever the file says: two in a row from the
/// same side become one.
fn por_turnos(leidos: impl Iterator<Item = (Rol, String)>) -> Vec<Mensaje> {
    let mut juntos: Vec<(Rol, String)> = Vec::new();
    for (rol, texto) in leidos {
        if texto.trim().is_empty() || (juntos.is_empty() && rol == Rol::Modelo) {
            continue;
        }
        match juntos.last_mut() {
            Some((ultimo, dicho)) if *ultimo == rol => {
                dicho.push_str("\n\n");
                dicho.push_str(&texto);
            }
            _ => juntos.push((rol, texto)),
        }
    }
    if juntos.last().is_some_and(|(rol, _)| *rol == Rol::Usuario) {
        juntos.push((Rol::Modelo, nota_del_arnes(SIN_RESPUESTA)));
    }
    juntos
        .into_iter()
        .map(|(rol, texto)| Mensaje {
            rol,
            partes: vec![Parte::Texto(texto)],
            crudo: None,
        })
        .collect()
}

fn nombre_de(rol: Rol) -> &'static str {
    match rol {
        Rol::Usuario => "usuario",
        Rol::Modelo => "modelo",
    }
}

/// A turn as it is kept.
#[derive(Default)]
struct Turno<'a> {
    pedido: String,
    usos: Vec<Uso<'a>>,
    dicho: Vec<String>,
}

/// A tool a turn used.
struct Uso<'a> {
    id: &'a str,
    nombre: &'a str,
    argumentos: &'a Value,
    /// Whether it failed, once its result has come.
    fallo: Option<bool>,
}

/// The conversation turn by turn, two messages each: the person's words,
/// with a note of the tools the turn used, and all the AI said in it.
fn condensar(mensajes: &[Mensaje]) -> Vec<(Rol, String)> {
    let mut turnos: Vec<Turno> = Vec::new();
    for mensaje in mensajes {
        let texto = mensaje.texto();
        if mensaje.rol == Rol::Usuario && !texto.trim().is_empty() {
            turnos.push(Turno {
                pedido: texto.trim().to_owned(),
                ..Turno::default()
            });
        }
        let Some(turno) = turnos.last_mut() else {
            continue;
        };
        if mensaje.rol == Rol::Modelo && !texto.trim().is_empty() {
            turno.dicho.push(texto.trim().to_owned());
        }
        for parte in &mensaje.partes {
            match parte {
                Parte::Texto(_) => {}
                Parte::Llamada { id, nombre, argumentos } => turno.usos.push(Uso {
                    id,
                    nombre,
                    argumentos,
                    fallo: None,
                }),
                Parte::Resultado { id, nombre, error, .. } => {
                    let suyo = turno
                        .usos
                        .iter_mut()
                        .find(|uso| uso.fallo.is_none() && uso.id == id.as_str() && uso.nombre == nombre.as_str());
                    if let Some(uso) = suyo {
                        uso.fallo = Some(*error);
                    }
                }
            }
        }
    }
    turnos.iter().flat_map(Turno::mensajes).collect()
}

impl Turno<'_> {
    fn mensajes(&self) -> [(Rol, String); 2] {
        let mut pedido = recortar(&limpiar(&self.pedido), LARGO_TEXTO);
        // The plan is kept on its own.
        let usos: Vec<String> =
            self.usos.iter().filter(|uso| uso.nombre != PLAN_ESCRIBIR).map(Uso::en_una_linea).collect();
        if !usos.is_empty() {
            let mas = match usos.len().saturating_sub(ELEMENTOS) {
                0 => String::new(),
                mas => format!("; y {mas} más"),
            };
            let usos = usos[..usos.len().min(ELEMENTOS)].join("; ");
            pedido.push_str("\n\n");
            pedido.push_str(&nota_del_arnes(&format!("Herramientas usadas para esto: {usos}{mas}.")));
        }
        let dicho = if self.dicho.is_empty() {
            nota_del_arnes(SIN_RESPUESTA)
        } else {
            recortar(&limpiar(&self.dicho.join("\n\n")), LARGO_TEXTO)
        };
        [(Rol::Usuario, pedido), (Rol::Modelo, dicho)]
    }
}

impl Uso<'_> {
    fn en_una_linea(&self) -> String {
        let argumentos = recortar(&limpiar(&self.argumentos.to_string()), LARGO_ARGUMENTOS);
        let fallo = if self.fallo == Some(true) { " (falló)" } else { "" };
        format!("{} {argumentos}{fallo}", self.nombre)
    }
}

/// Where the last of `cosas` that together stay within `tope` begin; the
/// very last one always does.
fn las_ultimas<T>(cosas: &[T], tope: usize, medida: impl Fn(&T) -> usize) -> usize {
    let mut suma = 0;
    let mut desde = cosas.len();
    for (i, cosa) in cosas.iter().enumerate().rev() {
        suma += medida(cosa);
        if suma > tope && desde < cosas.len() {
            break;
        }
        desde = i;
    }
    desde
}

/// `texto` cut at `largo` characters, with an ellipsis where it was.
fn recortar(texto: &str, largo: usize) -> String {
    match texto.char_indices().nth(largo) {
        Some((corte, _)) => format!("{}…", &texto[..corte]),
        None => texto.to_owned(),
    }
}

/// `texto` with the keys in it struck out, and the runs of base64.
pub fn limpiar(texto: &str) -> String {
    let mut limpio = String::with_capacity(texto.len());
    for tramo in tramos(texto, es_de_datos) {
        if tramo.len() >= LARGO_DATOS && tramo.starts_with(es_de_datos) {
            limpio.push_str("[datos]");
            continue;
        }
        for trozo in tramos(tramo, es_de_clave) {
            let tras_un_punto =
                trozo.len() >= LARGO_CLAVE && PREFIJOS_CON_PUNTO.iter().any(|prefijo| limpio.ends_with(prefijo));
            limpio.push_str(if tras_un_punto || parece_clave(trozo) { "[clave]" } else { trozo });
        }
    }
    limpio
}

fn es_de_datos(c: char) -> bool {
    es_de_clave(c) || matches!(c, '+' | '/' | '=')
}

fn es_de_clave(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_')
}

/// Whether a run of letters begins as a key does, and has a key's length
/// and some digit: "sk-" also begins the odd word.
fn parece_clave(trozo: &str) -> bool {
    trozo.len() >= LARGO_CLAVE
        && trozo.contains(|c: char| c.is_ascii_digit())
        && PREFIJOS_DE_CLAVE.iter().any(|prefijo| trozo.starts_with(prefijo))
}

/// `texto` parted wherever `es` stops or starts being true.
fn tramos(texto: &str, es: fn(char) -> bool) -> Vec<&str> {
    let mut tramos = Vec::new();
    let mut inicio = 0;
    let mut antes = None;
    for (i, c) in texto.char_indices() {
        let ahora = es(c);
        if antes.is_some_and(|antes| antes != ahora) {
            tramos.push(&texto[inicio..i]);
            inicio = i;
        }
        antes = Some(ahora);
    }
    if inicio < texto.len() {
        tramos.push(&texto[inicio..]);
    }
    tramos
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::herramienta::Imagen;

    /// A project's folder of its own, gone when the test ends.
    struct Proyecto(PathBuf);

    impl Proyecto {
        fn nuevo(nombre: &str) -> Self {
            let ruta = std::env::temp_dir().join(format!("komunta-guardado-{nombre}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&ruta);
            std::fs::create_dir_all(&ruta).unwrap();
            Self(ruta)
        }

        /// With `texto` where the conversation goes.
        fn con(nombre: &str, texto: &str) -> Self {
            let proyecto = Self::nuevo(nombre);
            let ruta = archivo(&proyecto.0);
            std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
            std::fs::write(ruta, texto).unwrap();
            proyecto
        }
    }

    impl Drop for Proyecto {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn del_modelo(texto: &str) -> Mensaje {
        Mensaje {
            rol: Rol::Modelo,
            partes: vec![Parte::Texto(texto.into())],
            crudo: None,
        }
    }

    /// A turn with a tool in it, as the loop leaves it.
    fn turno(pedido: &str, respuesta: &str) -> Vec<Mensaje> {
        vec![
            Mensaje::del_usuario(pedido),
            Mensaje {
                rol: Rol::Modelo,
                partes: vec![
                    Parte::Texto("Lo miro.".into()),
                    Parte::Llamada {
                        id: "1".into(),
                        nombre: "ver_fotograma".into(),
                        argumentos: json!({"tiempo": 2.5}),
                    },
                ],
                crudo: Some(json!({"thoughtSignature": "firma-del-proveedor"})),
            },
            Mensaje {
                rol: Rol::Usuario,
                partes: vec![Parte::Resultado {
                    id: "1".into(),
                    nombre: "ver_fotograma".into(),
                    valor: json!({"ok": false, "error": "resultado-entero"}),
                    error: true,
                    imagen: Some(Imagen {
                        mime: "image/jpeg".into(),
                        datos: vec![7; 4096],
                        nota: "t=2.5".into(),
                    }),
                }],
                crudo: None,
            },
            del_modelo(respuesta),
        ]
    }

    fn linea(quien: u8, texto: &str) -> Linea {
        Linea {
            quien,
            texto: texto.into(),
            meta: String::new(),
        }
    }

    #[test]
    fn a_conversation_comes_back_as_what_was_said_and_done() {
        let proyecto = Proyecto::nuevo("vuelta");
        let conversacion = Conversacion {
            mensajes: turno("mira el título", "No se ve bien."),
            plan: vec![Tarea {
                texto: "Mirar".into(),
                estado: Estado::EnCurso,
            }],
            familias: ["medios".to_owned()].into(),
        };
        let lineas = [linea(0, "mira el título"), linea(1, "No se ve bien.")];
        escribir(&proyecto.0, &conversacion, &lineas).unwrap();

        let texto = std::fs::read_to_string(archivo(&proyecto.0)).unwrap();
        for ajeno in ["firma-del-proveedor", "resultado-entero", "image/jpeg"] {
            assert!(!texto.contains(ajeno), "{ajeno} was kept: {texto}");
        }
        let leida = leer(&proyecto.0);
        assert_eq!(leida.lineas, lineas);
        assert_eq!(leida.conversacion.plan, conversacion.plan);
        assert_eq!(leida.conversacion.familias, conversacion.familias);
        let mensajes = &leida.conversacion.mensajes;
        assert_eq!(mensajes.iter().map(|m| m.rol).collect::<Vec<_>>(), [Rol::Usuario, Rol::Modelo]);
        assert!(mensajes[0].texto().starts_with("mira el título\n\n[Nota de Komunta"));
        assert!(mensajes[0].texto().contains(r#"ver_fotograma {"tiempo":2.5} (falló)"#), "{}", mensajes[0].texto());
        assert_eq!(mensajes[1].texto(), "Lo miro.\n\nNo se ve bien.");
    }

    #[test]
    fn keeping_it_again_changes_nothing() {
        let proyecto = Proyecto::nuevo("otra-vez");
        let conversacion = Conversacion {
            mensajes: turno("mira el título", "Hecho."),
            ..Conversacion::default()
        };
        escribir(&proyecto.0, &conversacion, &[]).unwrap();
        let primera = leer(&proyecto.0);
        escribir(&proyecto.0, &primera.conversacion, &primera.lineas).unwrap();
        assert_eq!(leer(&proyecto.0), primera);
    }

    #[test]
    fn each_project_has_its_own_and_an_empty_one_leaves_no_file() {
        let (boda, corto) = (Proyecto::nuevo("boda"), Proyecto::nuevo("corto"));
        escribir(&boda.0, &Conversacion::default(), &[linea(0, "la boda")]).unwrap();
        assert_eq!(leer(&corto.0), Guardada::default());
        assert_eq!(leer(&boda.0).lineas, [linea(0, "la boda")]);

        escribir(&boda.0, &Conversacion::default(), &[]).unwrap();
        assert!(!archivo(&boda.0).exists());
        escribir(&boda.0, &Conversacion::default(), &[]).unwrap();
    }

    #[test]
    fn a_folder_that_is_gone_is_not_made_again() {
        let proyecto = Proyecto::nuevo("borrado");
        std::fs::remove_dir_all(&proyecto.0).unwrap();
        assert!(escribir(&proyecto.0, &Conversacion::default(), &[linea(0, "hola")]).is_err());
        assert!(!proyecto.0.exists());
    }

    #[test]
    fn a_damaged_or_a_newer_file_is_put_aside_and_starts_empty() {
        for (nombre, texto) in [
            ("cortado", r#"{"version": 1, "mensajes": [{"rol": "usu"#),
            ("lista", "[1, 2]"),
            ("vacio", ""),
            ("nuevo", r#"{"version": 99, "mensajes": []}"#),
        ] {
            let proyecto = Proyecto::con(nombre, texto);
            assert_eq!(leer(&proyecto.0), Guardada::default(), "{nombre}");
            assert!(!archivo(&proyecto.0).exists(), "{nombre}");
            let apartada = archivo(&proyecto.0).with_extension("apartada.json");
            assert_eq!(std::fs::read_to_string(apartada).unwrap(), texto, "{nombre}");
        }
    }

    #[test]
    fn what_is_missing_or_wrong_does_not_take_the_rest() {
        let proyecto = Proyecto::con(
            "a-medias",
            r#"{"mensajes": [
                {"rol": "modelo", "texto": "sin pregunta"},
                {"rol": "usuario", "texto": "hola"},
                {"rol": "otro", "texto": "x"}, 7,
                {"rol": "usuario", "texto": "¿estás?"}
            ], "plan": [{"texto": ""}, {"texto": "Cortar"}], "lineas": [{"quien": "yo"}, {"quien": 0, "texto": "hola"}]}"#,
        );
        let leida = leer(&proyecto.0);
        let mensajes = &leida.conversacion.mensajes;
        assert_eq!(mensajes.len(), 2);
        assert_eq!(mensajes[0].texto(), "hola\n\n¿estás?");
        assert_eq!(mensajes[1].rol, Rol::Modelo, "the next words are the person's");
        assert_eq!(leida.conversacion.plan.len(), 1);
        assert_eq!(leida.lineas, [linea(0, "hola")]);
    }

    #[test]
    fn a_long_conversation_keeps_its_latest() {
        let proyecto = Proyecto::nuevo("larga");
        let largo = "palabra ".repeat(2_000);
        let mut conversacion = Conversacion::default();
        let mut lineas = Vec::new();
        for i in 0..60 {
            conversacion.mensajes.extend(turno(&format!("pedido {i}"), &largo));
            lineas.push(linea(1, &format!("{i} {largo}")));
        }
        escribir(&proyecto.0, &conversacion, &lineas).unwrap();
        assert!(std::fs::metadata(archivo(&proyecto.0)).unwrap().len() < TOPE_ARCHIVO / 4);
        let leida = leer(&proyecto.0);
        let mensajes = &leida.conversacion.mensajes;
        assert!(mensajes.len() >= 2 && mensajes.len() < 120);
        assert!(mensajes[mensajes.len() - 2].texto().starts_with("pedido 59"));
        assert!(mensajes[0].texto().starts_with("pedido "), "it starts with the person's words");
        assert!(leida.lineas.last().unwrap().texto.starts_with("59 "));
        assert!(leida.lineas.iter().all(|l| l.texto.chars().count() <= LARGO_TEXTO + 1));
    }

    #[test]
    fn keys_and_data_are_struck_out() {
        let clave = format!("AIza{}", "Sy0123456789".repeat(3));
        assert_eq!(limpiar(&format!("usa «{clave}».")), "usa «[clave]».");
        assert_eq!(limpiar(&format!("clave=sk-proj-{}", "a1".repeat(20))), "clave=[clave]");
        assert_eq!(limpiar(&format!("AQ.Ab8{}", "x1".repeat(20))), "AQ.[clave]");
        let datos = "iVBORw0KGgo/+".repeat(30);
        assert_eq!(limpiar(&format!("data:image/png;base64,{datos}")), "data:image/png;base64,[datos]");
        let llano = r"Pon E:\boda\clip_0123456789_final.mp4 en el 2,5 s, ¿vale? sk-ip";
        assert_eq!(limpiar(llano), llano);
    }

    #[test]
    fn what_was_said_is_told_from_the_latest_back() {
        let mut conversacion = Conversacion::default();
        assert_eq!(lo_hablado(&conversacion, 1_000), "");
        conversacion.mensajes.extend([Mensaje::del_usuario("uno"), del_modelo("dos")]);
        conversacion.mensajes.extend([Mensaje::del_usuario("tres"), del_modelo("cuatro")]);
        assert_eq!(
            lo_hablado(&conversacion, 1_000),
            "Persona: uno\nAsistente: dos\nPersona: tres\nAsistente: cuatro"
        );
        assert_eq!(lo_hablado(&conversacion, 30), "Persona: tres\nAsistente: cuatro");
    }
}
