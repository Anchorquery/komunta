// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! The montage looked at before it is handed over.
//!
//! Everything before this reads words about the pictures. Here the job is
//! laid out as it will be seen, captions and all, frames are taken of
//! every shot, and the AI says which of a short list of faults each one
//! has. The program does the rest: a shot that fails gives way to the next
//! one that had been thought of for that stretch, or to the person who
//! speaks, and only what changed is looked at again. What cannot be put
//! right this way is said in the plan's notes, for a person to see. The AI
//! is not asked whether the video is good: it finds faults, taste is the
//! team's.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use analisis::hojas::{Celda, Medidas};
use serde_json::Value;

use super::cadena::Cadena;
use super::imagenes::{self, Eleccion};
use super::{Encargo, Fallo, aviso, cerebro, leer_json};
use crate::avance::Avance;
use crate::entrada::Trabajo;
use crate::linea::Linea;
use crate::receta::Receta;

/// Takes the frames of the job's montage at these seconds, in order: the
/// job's folder, the seconds, and the files. Whoever can draw a project
/// gives it; this crate cannot.
pub type Fotografo<'a> = dyn Fn(&Path, &[f64]) -> Result<Vec<PathBuf>, String> + 'a;

/// How many times the montage is looked at, at most.
const VUELTAS: usize = 3;
/// A stretch of the person shorter than this is not worth a frame.
const PERSONA_MIN: f64 = 0.8;

const INSTRUCCIONES: &str = r##"Eres quien revisa un vídeo antes de enseñárselo al cliente. Ya está montado. Ves dos fotogramas de cada plano, tal y
como saldrá, con sus textos encima. Cada plano lleva su nombre escrito arriba.

- Los planos R son recursos: imágenes que se ven mientras la persona sigue hablando.
- Los planos C son la persona que habla a cámara.

Mira cada plano y di qué se ve. De cada plano R di también qué relación tiene con el vídeo, "relacion":
- "nombra": enseña lo que se está diciendo.
- "acompana": no lo enseña, pero es del mundo de este vídeo: su lugar, su gente, su acto, su tema.
- "ajena": parece de otro vídeo. Otro sitio, otra gente u otro asunto que nada tiene que ver con lo que se cuenta ni con
  el resto de los planos, o que contradice lo que se está diciendo. Compara cada plano con los demás para verlo.

Di después si tiene alguno de estos fallos. Solo estos:
- "movido" (R): se ve borroso, desenfocado o barrido por el movimiento de la cámara.
- "descartable" (R): se grabó sin querer o no es para el público: el suelo, un dedo, alguien preparando la cámara, o una
  persona hablando a cámara como si diera su propio mensaje. Gente de espaldas, de lejos o andando, una calle o un
  edificio corrientes son planos válidos, y algo que asoma por el borde (una señal, una rama, un hombro) no es un
  fallo.
- "repetido" (R): es el mismo plano que otro R cercano: lo mismo, desde el mismo sitio y con el mismo encuadre. La misma
  persona o el mismo lugar vistos de otra manera no es un fallo.
- "tapa_cara" (R o C): un texto o un gráfico cae encima de los ojos o la boca de alguien importante.
- "texto_ilegible" (R o C): un texto se sale del cuadro, pisa a otro texto o no se distingue del fondo.
- "encuadre" (R o C): a la persona principal se le corta la cara.

No opines sobre lo demás: ni el ritmo, ni el gusto, ni la elección de las frases. La mayoría de los planos estarán bien.
Cambiar un plano que estaba bien es peor que dejar pasar uno flojo: ante la duda, no es un fallo, y pon "seguro": true
solo si lo estás viendo claramente en los fotogramas.

## Formato de respuesta
Devuelve SOLO un JSON con TODOS los planos de la lista, en orden:
{
  "planos": [
    {"plano": "C1", "se_ve": "mujer hablando en una plaza", "fallos": []},
    {"plano": "R1", "se_ve": "una calle borrosa", "relacion": "acompana", "fallos": [
      {"fallo": "movido", "seguro": true, "por_que": "los dos fotogramas están barridos"}
    ]}
  ]
}
"##;

/// What can be wrong with a shot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tipo {
    NoPega,
    Movido,
    Descartable,
    Repetido,
    Negro,
    TapaCara,
    TextoIlegible,
    Encuadre,
}

impl Tipo {
    const TODOS: [(&'static str, Tipo, &'static str); 8] = [
        ("no_pega", Tipo::NoPega, "la imagen no pega con lo que se dice"),
        ("movido", Tipo::Movido, "la imagen está movida o desenfocada"),
        ("descartable", Tipo::Descartable, "el plano no es para enseñar"),
        ("repetido", Tipo::Repetido, "se ve casi lo mismo que en otro plano cercano"),
        ("negro", Tipo::Negro, "no se ve nada"),
        ("tapa_cara", Tipo::TapaCara, "un texto tapa la cara"),
        ("texto_ilegible", Tipo::TextoIlegible, "un texto no se lee bien"),
        ("encuadre", Tipo::Encuadre, "el encuadre corta la cara"),
    ];

    fn de(nombre: &str) -> Option<Tipo> {
        Self::TODOS.iter().find(|(id, ..)| *id == nombre).map(|(_, tipo, _)| *tipo)
    }

    fn dicho(self) -> &'static str {
        Self::TODOS.iter().find(|(_, tipo, _)| *tipo == self).map_or("", |(.., dicho)| dicho)
    }

    /// Another picture there could do away with it. One with a face under
    /// the words can: they were put where they cover the least, so in this
    /// one there was no room.
    fn es_de_imagen(self) -> bool {
        self != Tipo::TextoIlegible
    }

    /// It is in the words over the picture.
    fn es_de_texto(self) -> bool {
        matches!(self, Tipo::TapaCara | Tipo::TextoIlegible)
    }

    /// The clip is no good anywhere, not only there.
    fn es_del_clip(self) -> bool {
        matches!(self, Tipo::Movido | Tipo::Descartable | Tipo::Negro)
    }
}

/// A shot of the montage, as it is looked at.
#[derive(Clone, Debug, PartialEq)]
struct Plano {
    /// `R3` or `C2`.
    nombre: String,
    t: f64,
    dur: f64,
    /// The clip seen, when it is not the person who speaks.
    clip: Option<String>,
    dicho: String,
}

/// A fault found.
#[derive(Clone, Debug, PartialEq)]
struct Defecto {
    /// Which of the shots looked at.
    plano: usize,
    tipo: Tipo,
    seguro: bool,
    por_que: String,
}

/// How looking at the montage went.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mirada {
    /// How many times it was looked at.
    pub vueltas: usize,
    /// How many shots, the first time.
    pub planos: usize,
    /// What was changed, in words.
    pub cambios: Vec<String>,
    /// What is left for a person to see.
    pub pendientes: Vec<String>,
    /// The planner that looked.
    pub cerebro: String,
}

/// Looks at the montage of the job's plan under `receta`, for a horizontal
/// or upright frame, and changes the shots that fail; see the module. The
/// plan it leaves is kept as a new version when anything changed. None
/// when there is no planner to ask.
pub fn mirar(
    encargo: &Encargo,
    receta: &Receta,
    horizontal: bool,
    fotografo: &Fotografo,
    mut avisar: impl FnMut(Avance),
) -> Result<Option<Mirada>, Fallo> {
    let Some(mut cadena) = Cadena::crear(&encargo.entorno)? else {
        return Ok(None);
    };
    let hecho = mirar_con(&mut cadena, encargo.trabajo, receta, horizontal, fotografo, &mut avisar);
    if let Err(fallo) = &hecho {
        // The video is as good as the plan, but nobody has looked at it.
        let mut plan = leer_json(&encargo.trabajo.join("ia").join("plan.json"))?;
        let motivo: String = fallo.to_string().chars().take(200).collect();
        super::anotar(&mut plan, std::iter::once(format!("IMPORTANTE: no se ha podido revisar el montaje mirándolo: {motivo}")));
        cerebro::escribir_plan(encargo.trabajo, &plan)?;
    }
    hecho.map(Some)
}

fn mirar_con(
    cadena: &mut Cadena,
    trabajo: &Path,
    receta: &Receta,
    horizontal: bool,
    fotografo: &Fotografo,
    avisar: &mut impl FnMut(Avance),
) -> Result<Mirada, Fallo> {
    let carpeta = trabajo.join("mirada");
    let mut mirada = Mirada::default();
    let mut vetos = Vetos::default();
    // After the first time, only the clips that came in are looked at.
    let mut nuevos: Option<HashSet<String>> = None;
    for vuelta in 0..VUELTAS {
        let montado = Trabajo::leer(trabajo).map_err(|e| Fallo::Otro(e.to_string()))?;
        let disponibles = imagenes::disponibles(&montado.plan, &montado.analisis);
        let (montado, linea) =
            crate::linea_final(montado, receta, horizontal).map_err(|e| Fallo::Otro(e.to_string()))?;
        let mut planos = planos(&montado, &linea);
        if let Some(nuevos) = &nuevos {
            planos.retain(|plano| plano.clip.as_ref().is_some_and(|clip| nuevos.contains(clip)));
        }
        if planos.is_empty() {
            break;
        }
        aviso(avisar, vuelta as f64 / VUELTAS as f64, format!("Mirando el montaje: {} planos", planos.len()));
        let segundos: Vec<f64> =
            planos.iter().flat_map(|p| [p.t + p.dur * 0.25, p.t + p.dur * 0.75]).collect();
        let fotos = fotografo(trabajo, &segundos).map_err(Fallo::Otro)?;
        if fotos.len() != segundos.len() {
            return Err(Fallo::Otro(format!("se pidieron {} fotogramas y hay {}", segundos.len(), fotos.len())));
        }
        let celdas: Vec<Celda> = planos
            .iter()
            .zip(fotos.chunks(2))
            .map(|(plano, fotos)| Celda {
                etiqueta: format!("{}  {}", plano.nombre, reloj(plano.t)),
                fotogramas: fotos.to_vec(),
            })
            .collect();
        let hojas = analisis::hojas::generar_en(&carpeta.join(format!("vuelta_{}", vuelta + 1)), &celdas, medidas(horizontal))?;
        let pedido = pedido(&planos, &dicho(&montado, &linea, 0.0, linea.duracion_voz));
        let etiqueta = format!("mirada{}_", vuelta + 1);
        std::fs::write(trabajo.join("ia").join(format!("pedido_mirada{}.md", vuelta + 1)), &pedido)?;
        let nombres: Vec<String> = planos.iter().map(|p| p.nombre.clone()).collect();
        let mut defectos = cadena.mirada(trabajo, &pedido, &hojas, &etiqueta, &|respuesta| leer(respuesta, &nombres))?;
        // Black is measured: the AI may take it for a title card.
        let negros = (0..planos.len()).filter(|n| fotos[n * 2..n * 2 + 2].iter().all(|f| analisis::hojas::casi_negra(f)));
        defectos.extend(negros.map(|plano| Defecto { plano, tipo: Tipo::Negro, seguro: true, por_que: String::new() }));
        mirada.vueltas = vuelta + 1;
        mirada.planos = mirada.planos.max(planos.len());
        mirada.cerebro = cadena.nombre().to_owned();

        let ultima = vuelta + 1 == VUELTAS;
        let mut plan = leer_json(&trabajo.join("ia").join("plan.json"))?;
        let eleccion = Eleccion::leer(trabajo, &disponibles);
        let mut entran = HashSet::new();
        let mut hechos = HashSet::new();
        let mut textos = Vec::new();
        for defecto in &defectos {
            let plano = &planos[defecto.plano];
            let clip = plano.clip.as_deref().filter(|_| defecto.seguro && defecto.tipo.es_de_imagen());
            let Some(clip) = clip else {
                // One caption over several shots is one thing to see.
                let sigue = textos.last().is_some_and(|&(antes, tipo): &(usize, Tipo)| {
                    tipo == defecto.tipo && antes + 1 == defecto.plano
                });
                if defecto.tipo.es_de_texto() {
                    textos.push((defecto.plano, defecto.tipo));
                }
                if !sigue {
                    mirada.pendientes.push(pendiente(plano, defecto));
                }
                continue;
            };
            // Two faults of a shot are put right by one change.
            if !hechos.insert(defecto.plano) {
                continue;
            }
            match cambiar(&mut plan, eleccion.as_ref(), clip, defecto.tipo, &mut vetos, ultima) {
                Cambio::Por(otro) => {
                    mirada.cambios.push(format!("{}: {clip} → {otro} ({})", reloj(plano.t), defecto.tipo.dicho()));
                    entran.insert(otro);
                }
                Cambio::Quitado => {
                    mirada.cambios.push(format!("{}: sin {clip} ({})", reloj(plano.t), defecto.tipo.dicho()));
                }
                Cambio::Ninguno => mirada.pendientes.push(pendiente(plano, defecto)),
            }
        }
        if !hechos.is_empty() {
            cerebro::escribir_plan(trabajo, &plan)?;
        }
        if entran.is_empty() {
            break;
        }
        nuevos = Some(entran);
    }
    if !mirada.pendientes.is_empty() {
        let mut plan = leer_json(&trabajo.join("ia").join("plan.json"))?;
        super::anotar(&mut plan, mirada.pendientes.iter().cloned());
        cerebro::escribir_plan(trabajo, &plan)?;
    }
    let nota = format!(
        "Montaje mirado ({}): {} planos, {} cambios, {} por ver",
        mirada.cerebro,
        mirada.planos,
        mirada.cambios.len(),
        mirada.pendientes.len()
    );
    crate::versiones::guardar(trabajo, "mirada", Some(&nota), &mirada.cambios)?;
    aviso(avisar, 1.0, nota);
    Ok(mirada)
}

/// Upright shots three across, two frames each; wide ones two across.
fn medidas(horizontal: bool) -> Medidas {
    if horizontal {
        Medidas { ancho: 480, alto: 270, por_celda: 2, columnas: 2, por_hoja: 8 }
    } else {
        Medidas { ancho: 270, alto: 480, por_celda: 2, columnas: 3, por_hoja: 6 }
    }
}

/// `1:07`.
fn reloj(t: f64) -> String {
    let segundos = t.max(0.0) as u64;
    format!("{}:{:02}", segundos / 60, segundos % 60)
}

/// The montage a shot at a time: the B-roll, and the person between.
fn planos(trabajo: &Trabajo, linea: &Linea) -> Vec<Plano> {
    let mut planos: Vec<Plano> = Vec::new();
    let mut poner = |a: f64, b: f64, clip: Option<&str>| {
        let letra = if clip.is_some() { 'R' } else { 'C' };
        let n = planos.iter().filter(|p| p.clip.is_some() == clip.is_some()).count() + 1;
        planos.push(Plano {
            nombre: format!("{letra}{n}"),
            t: a,
            dur: b - a,
            clip: clip.map(str::to_owned),
            dicho: dicho(trabajo, linea, a, b),
        });
    };
    let mut hasta = 0.0;
    for recurso in &linea.recursos {
        if recurso.t - hasta >= PERSONA_MIN {
            poner(hasta, recurso.t, None);
        }
        poner(recurso.t, recurso.t + recurso.dur, Some(&recurso.clip));
        hasta = recurso.t + recurso.dur;
    }
    if linea.duracion_voz - hasta >= PERSONA_MIN {
        poner(hasta, linea.duracion_voz, None);
    }
    planos
}

/// The words heard between `a` and `b`.
fn dicho(trabajo: &Trabajo, linea: &Linea, a: f64, b: f64) -> String {
    let mut dichas = Vec::new();
    for trozo in linea.trozos.iter().filter(|trozo| !trozo.plano) {
        let clip = trabajo.analisis.clips.iter().find(|c| c.id == trozo.clip);
        let palabras = clip.and_then(|c| c.transcripcion.as_ref()).map(|t| t.palabras.as_slice()).unwrap_or_default();
        for palabra in palabras {
            let medio = (palabra.ini + palabra.fin) / 2.0;
            let t = trozo.t + medio - trozo.ini;
            if (trozo.ini..=trozo.fin).contains(&medio) && (a..b).contains(&t) {
                dichas.push(palabra.txt.trim());
            }
        }
    }
    dichas.join(" ")
}

fn pedido(planos: &[Plano], voz: &str) -> String {
    let lista: Vec<String> = planos
        .iter()
        .map(|p| format!("- {} ({}, {:.1} s): se dice «{}»", p.nombre, reloj(p.t), p.dur, p.dicho))
        .collect();
    format!("{INSTRUCCIONES}\n## Todo lo que se dice\n{voz}\n\n## Los planos\n{}", lista.join("\n"))
}

/// The faults an answer finds in the shots called `nombres`, or what is
/// wrong with the answer.
fn leer(respuesta: &Value, nombres: &[String]) -> Result<Vec<Defecto>, Vec<String>> {
    let Some(lista) = respuesta["planos"].as_array() else {
        return Err(vec!["Falta \"planos\": la lista con todos los planos.".into()]);
    };
    let (mut defectos, mut errores, mut vistos) = (Vec::new(), Vec::new(), HashSet::new());
    for elemento in lista {
        let nombre = elemento["plano"].as_str().unwrap_or_default().trim();
        let Some(plano) = nombres.iter().position(|n| n == nombre) else {
            errores.push(format!("«{nombre}» no es ningún plano de la lista."));
            continue;
        };
        vistos.insert(plano);
        if nombre.starts_with('R') {
            match elemento["relacion"].as_str() {
                Some("nombra" | "acompana" | "acompaña") => {}
                Some("ajena") => {
                    let por_que = elemento["se_ve"].as_str().unwrap_or_default().trim().to_owned();
                    defectos.push(Defecto { plano, tipo: Tipo::NoPega, seguro: true, por_que });
                }
                _ => errores.push(format!("{nombre}: falta \"relacion\": \"nombra\", \"acompana\" o \"ajena\".")),
            }
        }
        for fallo in elemento["fallos"].as_array().into_iter().flatten() {
            let id = fallo["fallo"].as_str().unwrap_or_default();
            let Some(tipo) = Tipo::de(id).filter(|tipo| !matches!(tipo, Tipo::NoPega | Tipo::Negro)) else {
                errores.push(format!("{nombre}: «{id}» no es uno de los fallos."));
                continue;
            };
            defectos.push(Defecto {
                plano,
                tipo,
                seguro: fallo["seguro"].as_bool().unwrap_or(false),
                por_que: fallo["por_que"].as_str().unwrap_or_default().trim().to_owned(),
            });
        }
    }
    // What is wrong with the clip itself first: it says why it goes.
    defectos.sort_by_key(|d| (d.plano, !d.tipo.es_del_clip()));
    let faltan: Vec<&str> = (0..nombres.len()).filter(|n| !vistos.contains(n)).map(|n| nombres[n].as_str()).collect();
    if !faltan.is_empty() {
        errores.push(format!("Faltan planos por mirar: {}.", faltan.join(", ")));
    }
    if errores.is_empty() { Ok(defectos) } else { Err(errores) }
}

/// What is said of a fault the program cannot put right. What the AI is
/// sure of goes first in the team's list.
fn pendiente(plano: &Plano, defecto: &Defecto) -> String {
    let que = if defecto.por_que.is_empty() { String::new() } else { format!(": {}", defecto.por_que) };
    let (marca, duda) = if defecto.seguro { ("IMPORTANTE: ", "") } else { ("", "quizá ") };
    format!("{marca}en {} {duda}{}{que}", reloj(plano.t), defecto.tipo.dicho())
}

/// The clips that failed: everywhere, or over one stretch.
#[derive(Default)]
struct Vetos {
    clips: HashSet<String>,
    en: HashSet<(usize, String)>,
}

/// What became of a shot that failed.
#[derive(Debug, PartialEq)]
enum Cambio {
    Por(String),
    Quitado,
    Ninguno,
}

/// Takes `clip` out of the plan and puts there the best of what else had
/// been thought of for that stretch; nothing, when there is none left or
/// no one would look at it (`ultima`), unless the person cannot be seen
/// there.
fn cambiar(
    plan: &mut Value,
    eleccion: Option<&Eleccion>,
    clip: &str,
    tipo: Tipo,
    vetos: &mut Vetos,
    ultima: bool,
) -> Cambio {
    let Some(recursos) = plan["recursos"].as_array_mut() else {
        return Cambio::Ninguno;
    };
    let Some(cual) = recursos.iter().position(|r| r["clip"] == clip) else {
        return Cambio::Ninguno;
    };
    let Some((eleccion, n)) = eleccion.and_then(|e| Some((e, imagenes::tramo_de(&e.tramos, &recursos[cual])?))) else {
        // Not one of ours: someone put it there.
        return Cambio::Ninguno;
    };
    if tipo.es_del_clip() {
        vetos.clips.insert(clip.to_owned());
    }
    vetos.en.insert((n, clip.to_owned()));
    let usados: HashMap<&str, ()> = recursos.iter().filter_map(|r| Some((r["clip"].as_str()?, ()))).collect();
    let tramo = &eleccion.tramos[n];
    let mejor = eleccion.valoraciones.get(n).into_iter().flat_map(|v| &v.opciones).filter(|o| {
        o.encaje > 0
            && o.disponible + 0.05 >= tramo.dur
            && !usados.contains_key(o.clip.as_str())
            && !vetos.clips.contains(&o.clip)
            && !vetos.en.contains(&(n, o.clip.clone()))
    });
    // The first of the best: the AI lists them in the order it likes them.
    let mejor = mejor.fold(None, |mejor: Option<&crate::reparto::Opcion>, o| match mejor {
        Some(m) if m.encaje >= o.encaje => Some(m),
        _ => Some(o),
    });
    match mejor {
        Some(opcion) if !ultima || tramo.tapar => {
            let sigue = recursos.get(cual + 1).and_then(|r| imagenes::tramo_de(&eleccion.tramos, r)) == Some(n + 1);
            recursos[cual] = imagenes::recurso(&eleccion.tramos, n, opcion, sigue);
            Cambio::Por(opcion.clip.clone())
        }
        // A good picture is not lost for a caption.
        _ if tramo.tapar || tipo == Tipo::TapaCara => Cambio::Ninguno,
        _ => {
            recursos.remove(cual);
            Cambio::Quitado
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::cerebro::pruebas::{Guionizado, trabajo};
    use super::*;

    /// A job whose person speaks for some twelve seconds, `agua` and `pan`
    /// seen over the second and third stretches, with `rio` in reserve for
    /// the second.
    fn encargo(nombre: &str) -> PathBuf {
        let trabajo = trabajo(nombre);
        let dichas = "Abrimos hoy la huerta. Traed agua y un sombrero. Habrá pan para todos. Os esperamos aquí.";
        let palabras: Vec<Value> = (dichas.split(' ').enumerate())
            .map(|(i, txt)| json!({"i": i, "ini": i as f64 * 0.5, "fin": i as f64 * 0.5 + 0.45, "txt": txt}))
            .collect();
        let clip = |id: &str| json!({"id": id, "duracion": 5.0});
        let analisis = json!({"clips": [
            {"id": "voz", "duracion": 9.0, "transcripcion": {"palabras": palabras}},
            clip("agua"), clip("pan"), clip("rio"),
        ]});
        let videos: Vec<Value> = ["voz", "agua", "pan", "rio"]
            .iter()
            .map(|id| json!({"id": id, "ruta": format!("{id}.mp4")}))
            .collect();
        let tramo = |palabra: usize, t: f64, dur: f64| {
            json!({"toma": 0, "palabra": palabra, "t": t, "dur": dur, "texto": "", "empieza_frase": true, "tapar": false})
        };
        let opcion = |clip: &str, encaje: u8| json!({"clip": clip, "encaje": encaje, "desde_seg": 0.0, "motivo": clip});
        let escribir = |nombre: &str, valor: &Value| std::fs::write(trabajo.join(nombre), valor.to_string()).unwrap();
        escribir("analisis.json", &analisis);
        escribir("inventario.json", &json!({"videos": videos, "imagenes": [], "documentos": [], "audios": []}));
        escribir(
            "ia/imagenes.json",
            &json!({
                "tramos": [tramo(0, 0.0, 2.0), tramo(4, 2.0, 2.5), tramo(9, 4.5, 2.0), tramo(13, 6.5, 1.5)],
                "valoraciones": [
                    {"cara": true, "opciones": []},
                    {"cara": false, "opciones": [opcion("agua", 3), opcion("pan", 2), opcion("rio", 1)]},
                    {"cara": false, "opciones": [opcion("pan", 3)]},
                    {"cara": true, "opciones": []},
                ],
            }),
        );
        let recurso = |clip: &str, palabra: usize, dur: f64| json!({"clip": clip, "toma": 0, "palabra": palabra, "dur": dur});
        escribir(
            "ia/plan.json",
            &json!({"tomas": [{"clip": "voz", "desde": 0, "hasta": palabras.len() - 1}],
                "recursos": [recurso("agua", 4, 2.55), recurso("pan", 9, 2.0)]}),
        );
        trabajo
    }

    fn receta() -> Receta {
        Receta { subtitulos: crate::receta::ModoSubtitulos::Ninguno, ..Receta::default() }
    }

    fn respuesta(fallos: &[(&str, &str, bool)], planos: &[&str]) -> String {
        let planos: Vec<Value> = planos
            .iter()
            .map(|plano| {
                let suyos = fallos.iter().filter(|(p, ..)| p == plano);
                let fallos: Vec<Value> =
                    suyos.map(|(_, fallo, seguro)| json!({"fallo": fallo, "seguro": seguro, "por_que": "se ve"})).collect();
                let ajena = fallos.iter().any(|f| f["fallo"] == "ajena");
                let fallos: Vec<Value> = fallos.into_iter().filter(|f| f["fallo"] != "ajena").collect();
                let relacion = if ajena { "ajena" } else { "acompana" };
                json!({"plano": plano, "se_ve": "algo", "relacion": relacion, "fallos": fallos})
            })
            .collect();
        json!({"planos": planos}).to_string()
    }

    /// The montage looked at with these answers: what came of it, and the
    /// clips the plan ends with.
    fn mirado(trabajo: &Path, respuestas: &[String]) -> (Mirada, Vec<String>) {
        let guion = Guionizado::new("codex", respuestas.iter().map(|r| Ok(r.as_str())).collect());
        let mut cadena = Cadena::new(vec![Box::new(guion)]);
        let fotografo = |_: &Path, segundos: &[f64]| Ok(vec![PathBuf::from("falta.png"); segundos.len()]);
        let mirada = mirar_con(&mut cadena, trabajo, &receta(), false, &fotografo, &mut |_| {}).unwrap();
        let plan = leer_json(&trabajo.join("ia/plan.json")).unwrap();
        let clips = plan["recursos"].as_array().unwrap().iter().map(|r| r["clip"].as_str().unwrap().to_owned());
        (mirada, clips.collect())
    }

    const TODOS: [&str; 4] = ["C1", "R1", "R2", "C2"];

    #[test]
    fn a_montage_without_faults_stays_as_it_is() {
        let trabajo = encargo("mirada-bien");
        let (mirada, clips) = mirado(&trabajo, &[respuesta(&[], &TODOS)]);
        assert_eq!((mirada.vueltas, mirada.planos, clips), (1, 4, vec!["agua".to_owned(), "pan".to_owned()]));
        assert!(mirada.cambios.is_empty() && mirada.pendientes.is_empty());
        let pedido = std::fs::read_to_string(trabajo.join("ia/pedido_mirada1.md")).unwrap();
        assert!(pedido.contains("- R1 (0:02, 2.5 s): se dice «Traed agua y un sombrero.»"), "{pedido}");
        let _ = std::fs::remove_dir_all(&trabajo);
    }

    #[test]
    fn a_shot_that_fails_gives_way_to_the_next_and_only_that_is_looked_at_again() {
        let trabajo = encargo("mirada-cambia");
        let primera = respuesta(&[("R1", "movido", true), ("R1", "ajena", true)], &TODOS);
        let (mirada, clips) = mirado(&trabajo, &[primera, respuesta(&[], &["R1"])]);
        // Not `pan`, liked better there but seen right after.
        assert_eq!(clips, ["rio", "pan"]);
        assert_eq!(mirada.vueltas, 2);
        assert_eq!(mirada.cambios, ["0:02: agua → rio (la imagen está movida o desenfocada)"]);
        let plan = leer_json(&trabajo.join("ia/plan.json")).unwrap();
        assert_eq!(plan["recursos"][0]["dur"], json!(2.55), "still one shot into the next");
        let _ = std::fs::remove_dir_all(&trabajo);
    }

    #[test]
    fn with_nothing_left_to_put_there_the_person_is_seen() {
        let trabajo = encargo("mirada-quita");
        let respuestas =
            [respuesta(&[("R1", "movido", true)], &TODOS), respuesta(&[("R1", "ajena", true)], &["R1"])];
        let (mirada, clips) = mirado(&trabajo, &respuestas);
        assert_eq!(clips, ["pan"]);
        assert_eq!(mirada.cambios.len(), 2);
        assert!(mirada.cambios[1].starts_with("0:02: sin rio"), "{:?}", mirada.cambios);
        let _ = std::fs::remove_dir_all(&trabajo);
    }

    #[test]
    fn a_face_with_no_room_beside_it_gives_way_but_is_not_lost_for_a_caption() {
        let trabajo = encargo("mirada-cara");
        let respuestas =
            [respuesta(&[("R1", "tapa_cara", true)], &TODOS), respuesta(&[("R1", "tapa_cara", true)], &["R1"])];
        let (mirada, clips) = mirado(&trabajo, &respuestas);
        assert_eq!(clips, ["rio", "pan"]);
        assert_eq!(mirada.cambios, ["0:02: agua → rio (un texto tapa la cara)"]);
        assert_eq!(mirada.pendientes, ["IMPORTANTE: en 0:02 un texto tapa la cara: se ve"]);
        let _ = std::fs::remove_dir_all(&trabajo);
    }

    #[test]
    fn what_another_picture_would_not_mend_and_doubts_are_left_to_a_person() {
        let trabajo = encargo("mirada-notas");
        let primera = respuesta(&[("C1", "tapa_cara", true), ("R1", "texto_ilegible", true), ("R2", "texto_ilegible", true), ("R2", "movido", false)], &TODOS);
        let (mirada, clips) = mirado(&trabajo, &[primera]);
        assert_eq!(clips, ["agua", "pan"]);
        let notas = leer_json(&trabajo.join("ia/plan.json")).unwrap()["notas"].clone();
        assert_eq!(
            notas,
            json!([
                "IMPORTANTE: en 0:00 un texto tapa la cara: se ve",
                "IMPORTANTE: en 0:02 un texto no se lee bien: se ve",
                "en 0:04 quizá la imagen está movida o desenfocada: se ve",
            ])
        );
        assert_eq!(mirada.pendientes.len(), 3, "one caption over two shots is told once");
        let _ = std::fs::remove_dir_all(&trabajo);
    }

    #[test]
    fn an_answer_that_skips_shots_is_sent_back() {
        let nombres = ["C1".to_owned(), "R1".to_owned()];
        let errores = leer(
            &json!({"planos": [{"plano": "C1", "fallos": [{"fallo": "feo"}]}, {"plano": "R7"}]}),
            &nombres,
        )
        .unwrap_err();
        assert_eq!(
            errores,
            ["C1: «feo» no es uno de los fallos.", "«R7» no es ningún plano de la lista.",
                "Faltan planos por mirar: R1."]
        );
    }

    #[test]
    fn a_shot_someone_put_by_hand_is_not_touched() {
        let mut plan = json!({"recursos": [{"clip": "foto", "subtitulo": 3}]});
        let eleccion = Eleccion { tramos: Vec::new(), valoraciones: Vec::new() };
        let cambio = cambiar(&mut plan, Some(&eleccion), "foto", Tipo::Movido, &mut Vetos::default(), false);
        assert_eq!(cambio, Cambio::Ninguno);
        assert_eq!(plan["recursos"][0]["clip"], "foto");
    }
}
