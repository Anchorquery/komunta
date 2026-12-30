//! The montage's quality check: the rules of the Python engine's
//! `motor/revision.py` that need no AI and no rendered video, run on the
//! timeline ([`Linea`]) the plan lays out. Each warning says whether the
//! AI could put it right and, if so, carries the instruction to send it
//! (the second pass).
//!
//! Left out: faces and bright backgrounds under captions (they looked at
//! frames of the render) and overlapping B-roll, which [`Linea`] already
//! trims away.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::entrada::{Palabra, Plan, Trabajo};
use crate::linea::{Linea, a_media_frase};

/// Longest stretch of someone talking to camera without B-roll.
pub const MAX_PERSONA_SIN_RECURSO: f64 = 6.0;
/// Shortest caption worth reading.
pub const SUBTITULO_MIN: f64 = 0.7;
/// Longest caption read at a glance.
pub const SUBTITULO_MAX: f64 = 5.5;
/// A voice-over gap shorter than this is not worth a warning.
const TOLERANCIA_SOLO_AUDIO: f64 = 0.15;
/// How much of what is said a warning quotes, in letters.
const CITA_MAX: usize = 140;

/// What a warning is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tipo {
    /// Someone talking too long with nothing over them.
    SinRecurso,
    /// Voice-over with no picture: the audio clip's own picture shows.
    VozEnOffSinImagen,
    /// A caption gone before it can be read.
    SubtituloCorto,
    /// A caption too long to read at a glance.
    SubtituloLargo,
    /// Speech left without a caption in a captioned video.
    VozSinSubtitulo,
    /// The same B-roll more than once.
    RecursoRepetido,
    /// A take that starts or ends in the middle of a sentence.
    FraseCortada,
    /// What a caption says, written again as a title or a highlight.
    TextoRepetido,
    /// B-roll the description rules out: unusable, or someone else talking.
    RecursoImpropio,
    /// B-roll with no reason to be where it is.
    RecursoSinMotivo,
    /// A file of the material that could not be used.
    Descartado,
    /// Something the AI noted in its plan for a person to check.
    NotaIa,
    /// A note that the video is not whole: a part of the script with no
    /// recording, a file missing.
    NotaIaImportante,
}

/// One thing the check found.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Aviso {
    /// What it is about.
    pub tipo: Tipo,
    /// For the team.
    pub texto: String,
    /// For the AI, when it can put it right.
    pub instruccion: Option<String>,
    /// How bad it is; the score adds these up.
    pub peso: f64,
}

impl Aviso {
    fn nuevo(tipo: Tipo, texto: String, instruccion: Option<String>, peso: f64) -> Aviso {
        Aviso {
            tipo,
            texto,
            instruccion,
            peso: redondear(peso, 2),
        }
    }

    /// Whether a second pass of the AI could fix it.
    pub fn corregible(&self) -> bool {
        self.instruccion.is_some()
    }
}

/// Every warning for the plan of `trabajo`, laid out as `linea`.
pub fn revisar(trabajo: &Trabajo, linea: &Linea) -> Vec<Aviso> {
    let mut avisos = Vec::new();
    // A video only captioned has its captions to look at: what is said, how
    // long and how many times is the speaker's.
    if trabajo.plan.entero() {
        avisos.extend(subtitulos(linea));
        avisos.extend(voz_sin_subtitulo(trabajo, linea));
        return avisos;
    }
    avisos.extend(frases_cortadas(trabajo));
    avisos.extend(textos_repetidos(trabajo));
    avisos.extend(recursos_fuera_de_lugar(trabajo));
    avisos.extend(sin_recurso(linea));
    avisos.extend(voz_en_off_sin_imagen(trabajo, linea));
    avisos.extend(subtitulos(linea));
    avisos.extend(voz_sin_subtitulo(trabajo, linea));
    avisos.extend(descartados(trabajo));
    avisos.extend(repetidos(linea));
    avisos
}

/// Lower is better. Only what the AI can fix counts: the rest is the same
/// in any version of the plan.
pub fn puntuacion(avisos: &[Aviso]) -> f64 {
    let suma: f64 = avisos.iter().filter(|a| a.corregible()).map(|a| a.peso).sum();
    redondear(suma, 2)
}

/// The message asking the AI to fix what it can, and nothing else.
pub fn mensaje_correccion(avisos: &[Aviso]) -> String {
    let puntos: Vec<&str> = avisos.iter().filter_map(|a| a.instruccion.as_deref()).collect();
    format!(
        "Revisión automática del vídeo montado con tu plan. Corrige SOLO estos puntos, sin cambiar \
         lo demás, y devuelve el plan completo en JSON con el mismo formato:\n- {}",
        puntos.join("\n- ")
    )
}

/// Takes cut in the middle of a sentence, at either end. A word the
/// analysis marks as a filler can go; so can the join of two takes that
/// follow on in the same clip.
fn frases_cortadas(trabajo: &Trabajo) -> Vec<Aviso> {
    let tomas = &trabajo.plan.tomas;
    let mut avisos = Vec::new();
    for (k, toma) in tomas.iter().enumerate() {
        let (Some(desde), Some(hasta)) = (toma.desde, toma.hasta) else {
            continue;
        };
        let palabras = palabras(trabajo, &toma.clip);
        let voz = trabajo
            .analisis
            .clips
            .iter()
            .find(|c| c.id == toma.clip)
            .and_then(|c| c.voz.as_deref())
            .unwrap_or_default();
        // Whether the sentence goes on from word `i` to the next.
        let sigue = |i: usize| {
            palabras
                .get(i)
                .zip(palabras.get(i + 1))
                .is_some_and(|(a, b)| a_media_frase(a, b, voz))
        };
        let sobra = |i: usize| palabras.get(i).is_some_and(|p| p.coletilla);
        let sigue_en = |otra: Option<&crate::entrada::Toma>, vecina: usize| {
            otra.is_some_and(|o| o.clip == toma.clip && (o.desde == Some(vecina) || o.hasta == Some(vecina)))
        };
        let dicho = |a: usize, b: usize| {
            let texto: Vec<&str> = palabras.iter().take(b + 1).skip(a).map(|p| p.txt.trim()).collect();
            texto.join(" ")
        };
        if let Some(antes) = desde.checked_sub(1)
            && sigue(antes)
            && !sobra(antes)
            && !sigue_en(k.checked_sub(1).and_then(|n| tomas.get(n)), antes)
        {
            let inicio = (0..antes).rev().find(|i| !sigue(*i)).map_or(0, |i| i + 1);
            avisos.push(Aviso::nuevo(
                Tipo::FraseCortada,
                format!("La toma {k} ({}) empieza a mitad de frase: falta «{}».", toma.clip, dicho(inicio, antes)),
                Some(format!(
                    "La toma {k} ({}) empieza a mitad de frase: antes dice «{}». Empiézala en la palabra \
                     {inicio}, o al principio de la frase siguiente, y ajusta sus subtítulos.",
                    toma.clip,
                    dicho(inicio, antes)
                )),
                PESO_FRASE,
            ));
        }
        let despues = hasta + 1;
        if sigue(hasta) && !sobra(despues) && !sigue_en(tomas.get(k + 1), despues) {
            let fin = (despues..palabras.len()).find(|i| !sigue(*i)).unwrap_or(despues);
            avisos.push(Aviso::nuevo(
                Tipo::FraseCortada,
                format!("La toma {k} ({}) acaba a mitad de frase: falta «{}».", toma.clip, dicho(despues, fin)),
                Some(format!(
                    "La toma {k} ({}) acaba a mitad de frase: sigue «{}». Acábala en la palabra {fin}, o al \
                     final de la frase anterior, y ajusta sus subtítulos.",
                    toma.clip,
                    dicho(despues, fin)
                )),
                PESO_FRASE,
            ));
        }
    }
    avisos
}

/// A sentence cut short is the worst the check finds.
const PESO_FRASE: f64 = 3.0;

/// Captions over the same words of a take, one saying what the other
/// already says.
fn textos_repetidos(trabajo: &Trabajo) -> Vec<Aviso> {
    let escrito = |s: &crate::entrada::Subtitulo| -> Vec<String> {
        s.texto
            .split(|c: char| !c.is_alphanumeric())
            .filter(|p| !p.is_empty())
            .map(str::to_lowercase)
            .collect()
    };
    let subtitulos = &trabajo.plan.subtitulos;
    let mut avisos = Vec::new();
    for (n, a) in subtitulos.iter().enumerate() {
        let (Some(a0), Some(a1), corto) = (a.desde, a.hasta, escrito(a)) else {
            continue;
        };
        let otra = subtitulos.iter().enumerate().find(|(m, b)| {
            let largo = escrito(b);
            *m != n
                && b.toma == a.toma
                && b.desde.is_some_and(|b0| b0 <= a1)
                && b.hasta.is_some_and(|b1| a0 <= b1)
                && !corto.is_empty()
                && (corto.len() < largo.len() || (corto.len() == largo.len() && *m < n))
                && largo.windows(corto.len()).any(|v| v == corto)
        });
        if let Some((m, _)) = otra {
            avisos.push(Aviso::nuevo(
                Tipo::TextoRepetido,
                format!("«{}» sale dos veces: es parte del subtítulo {m}.", a.texto),
                Some(format!(
                    "El subtítulo {n} («{}») repite lo que ya dice el {m}: quítalo y corrige los índices \
                     \"subtitulo\" de los recursos.",
                    a.texto
                )),
                2.0,
            ));
        }
    }
    avisos
}

/// B-roll that should not be there: marked as unusable, someone else
/// talking to camera, or placed with no word on why.
fn recursos_fuera_de_lugar(trabajo: &Trabajo) -> Vec<Aviso> {
    let analisis = &trabajo.analisis;
    let mut avisos = Vec::new();
    for (n, r) in trabajo.plan.recursos.iter().enumerate() {
        let uso = analisis
            .clips
            .iter()
            .find(|c| c.id == r.clip)
            .and_then(|c| c.uso.as_deref())
            .or_else(|| analisis.imagenes.iter().find(|i| i.id == r.clip).and_then(|i| i.uso.as_deref()));
        let pega = match uso {
            Some("no_usar") => Some("está marcado como no usable"),
            Some("toma_a_camara") => Some("es una persona hablando a cámara"),
            _ => None,
        };
        if let Some(pega) = pega {
            avisos.push(Aviso::nuevo(
                Tipo::RecursoImpropio,
                format!("El recurso {} {pega}.", r.clip),
                Some(format!(
                    "El recurso {n} ({}) {pega}: cámbialo por uno que enseñe lo que se dice ahí o quítalo.",
                    r.clip
                )),
                3.0,
            ));
        } else if r.motivo.as_deref().is_none_or(|m| m.trim().chars().count() < MOTIVO_MIN) {
            avisos.push(Aviso::nuevo(
                Tipo::RecursoSinMotivo,
                format!("El recurso {} no dice por qué va ahí.", r.clip),
                Some(format!(
                    "El recurso {n} ({}) no tiene \"motivo\": di qué se dice ahí y qué se ve en él. Si no \
                     enseña lo que se dice, quítalo.",
                    r.clip
                )),
                1.0,
            ));
        }
    }
    avisos
}

/// The fewest letters that say anything as a reason.
const MOTIVO_MIN: usize = 8;

/// For the team only: asked to fill these stretches, the AI covers the
/// speaker with whatever is left.
fn sin_recurso(linea: &Linea) -> Vec<Aviso> {
    tramos_sin_recurso(linea)
        .into_iter()
        .map(|(a, b)| {
            Aviso::nuevo(
                Tipo::SinRecurso,
                format!("Persona hablando {:.1} s seguidos sin recurso ({a:.1}–{b:.1} s).", b - a),
                None,
                0.0,
            )
        })
        .collect()
}

fn voz_en_off_sin_imagen(trabajo: &Trabajo, linea: &Linea) -> Vec<Aviso> {
    huecos_solo_audio(linea)
        .into_iter()
        .map(|(a, b)| {
            let d = b - a;
            Aviso::nuevo(
                Tipo::VozEnOffSinImagen,
                format!(
                    "VOZ EN OFF SIN IMAGEN {d:.1} s ({a:.1}–{b:.1} s): se vería la imagen del \
                     clip de audio."
                ),
                Some(format!(
                    "La voz en off queda sin imagen entre {a:.1} y {b:.1} s. Cubre ese tramo con \
                     recursos encadenados: {}.",
                    palabras_en_tramo(trabajo, linea, a, b)
                )),
                3.0 + d,
            )
        })
        .collect()
}

/// Captions too short or too long to read, by the time their words are
/// on screen (an emphasised one shows them after its flash). Piled ones
/// stay on screen to the end of their group, so their own length says
/// nothing, and neither does that of one shown word by word. They are
/// named by their index in the plan.
fn subtitulos(linea: &Linea) -> Vec<Aviso> {
    let mut avisos = Vec::new();
    for s in &linea.subtitulos {
        if s.apilar.is_some() || !s.palabras.is_empty() {
            continue;
        }
        let (n, d, texto) = (s.indice, s.visible(), &s.texto);
        if d < SUBTITULO_MIN {
            avisos.push(Aviso::nuevo(
                Tipo::SubtituloCorto,
                format!("Subtítulo {n} «{texto}» dura solo {d:.1} s."),
                Some(format!(
                    "El subtítulo {n} («{texto}») dura {d:.1} s: amplía su rango de palabras o \
                     únelo al siguiente."
                )),
                1.0,
            ));
        }
        if d > SUBTITULO_MAX {
            avisos.push(Aviso::nuevo(
                Tipo::SubtituloLargo,
                format!("Subtítulo {n} «{texto}» dura {d:.1} s (largo para leer de un vistazo)."),
                Some(format!(
                    "El subtítulo {n} («{texto}») dura {d:.1} s: divídelo en dos subtítulos \
                     consecutivos (parte el texto por donde tenga sentido y reparte sus palabras \
                     desde/hasta)."
                )),
                1.0,
            ));
        }
    }
    avisos
}

fn descartados(trabajo: &Trabajo) -> Vec<Aviso> {
    trabajo
        .inventario
        .descartados
        .iter()
        .map(|d| {
            Aviso::nuevo(
                Tipo::Descartado,
                format!("Archivo descartado: {} — {}", d.archivo, d.motivo),
                None,
                0.0,
            )
        })
        .collect()
}

/// The AI's own notes on its plan, for the team to read, the important
/// ones first: they are not the check's findings, so they weigh nothing
/// and the AI is not asked to fix them.
pub fn notas(plan: &Plan) -> Vec<Aviso> {
    let mut avisos: Vec<Aviso> = plan
        .notas
        .iter()
        .map(|nota| nota.trim())
        .filter(|nota| !nota.is_empty())
        .map(|nota| match importante(nota) {
            Some(nota) => Aviso::nuevo(Tipo::NotaIaImportante, nota.to_owned(), None, 0.0),
            None => Aviso::nuevo(Tipo::NotaIa, nota.to_owned(), None, 0.0),
        })
        .collect();
    avisos.sort_by_key(|a| a.tipo != Tipo::NotaIaImportante);
    avisos
}

/// A note that says the video is not whole, without its "IMPORTANTE:"
/// mark: the AI is asked to mark them, and a part of the script left
/// unrecorded is one even when it forgets.
fn importante(nota: &str) -> Option<&str> {
    let marca = "importante:";
    if nota.get(..marca.len()).is_some_and(|m| m.eq_ignore_ascii_case(marca)) {
        return Some(nota[marca.len()..].trim());
    }
    let minusculas = nota.to_lowercase();
    let sin_grabar = ["no existe una grabación", "no está grabad", "no hay grabación", "sin grabar", "falta la grabación", "falta una grabación"];
    sin_grabar.iter().any(|f| minusculas.contains(f)).then_some(nota)
}

/// Stretches of speech with no caption over them, in a video captioned
/// throughout (most of what is said has a caption): a script whose
/// captions miss a sentence leaves it unread.
fn voz_sin_subtitulo(trabajo: &Trabajo, linea: &Linea) -> Vec<Aviso> {
    tramos_sin_subtitulo(trabajo, linea)
        .into_iter()
        .map(|(a, b)| {
            let d = b - a;
            let dicho = palabras_en_tramo(trabajo, linea, a, b);
            Aviso::nuevo(
                Tipo::VozSinSubtitulo,
                format!("Voz sin subtítulo {d:.1} s ({a:.1}–{b:.1} s): {dicho}."),
                Some(format!(
                    "Entre {a:.1} y {b:.1} s se oye {dicho} sin subtítulo. Añade las líneas que \
                     faltan, en el idioma de los demás subtítulos, ancladas a esas palabras."
                )),
                1.0 + d / 3.0,
            )
        })
        .collect()
}

/// Where speech goes uncaptioned, to a tenth of a second: runs of at least
/// [`PALABRAS_SIN_SUBTITULO`] spoken words (fillers aside) that no caption
/// overlaps. None when captions cover less than half the words: then they
/// are key phrases or titles, not the speech.
pub fn tramos_sin_subtitulo(trabajo: &Trabajo, linea: &Linea) -> Vec<(f64, f64)> {
    let dichas = palabras_en_linea(trabajo, linea);
    let con_subtitulo: Vec<bool> = dichas
        .iter()
        .map(|&(a, b)| linea.subtitulos.iter().any(|s| s.ini < b && s.fin > a))
        .collect();
    let cubiertas = con_subtitulo.iter().filter(|c| **c).count();
    if dichas.is_empty() || cubiertas * 2 < dichas.len() {
        return Vec::new();
    }
    let mut tramos = Vec::new();
    let mut tramo: Vec<(f64, f64)> = Vec::new();
    for (palabra, cubierta) in dichas.iter().zip(&con_subtitulo) {
        if !cubierta {
            tramo.push(*palabra);
            continue;
        }
        cerrar_tramo(&mut tramo, &mut tramos);
    }
    cerrar_tramo(&mut tramo, &mut tramos);
    tramos
}

/// Fewest uncaptioned words in a row worth a warning.
const PALABRAS_SIN_SUBTITULO: usize = 3;

fn cerrar_tramo(tramo: &mut Vec<(f64, f64)>, tramos: &mut Vec<(f64, f64)>) {
    if tramo.len() >= PALABRAS_SIN_SUBTITULO {
        tramos.push((decima(tramo[0].0), decima(tramo[tramo.len() - 1].1)));
    }
    tramo.clear();
}

/// Each spoken word heard on the timeline (fillers aside), as its start
/// and end there, in order.
fn palabras_en_linea(trabajo: &Trabajo, linea: &Linea) -> Vec<(f64, f64)> {
    let mut dichas: Vec<(f64, f64)> = linea
        .trozos
        .iter()
        .filter(|tr| !tr.plano)
        .flat_map(|tr| {
            palabras(trabajo, &tr.clip)
                .iter()
                .filter(move |p| !p.coletilla && (tr.ini..=tr.fin).contains(&p.ini))
                .map(move |p| (tr.t + p.ini - tr.ini, tr.t + p.fin.min(tr.fin) - tr.ini))
        })
        .collect();
    dichas.sort_by(|a, b| a.0.total_cmp(&b.0));
    dichas
}

fn repetidos(linea: &Linea) -> Vec<Aviso> {
    let mut veces: BTreeMap<&str, usize> = BTreeMap::new();
    for r in &linea.recursos {
        *veces.entry(r.clip.as_str()).or_default() += 1;
    }
    veces
        .into_iter()
        .filter(|(_, n)| *n > 1)
        .map(|(clip, n)| {
            Aviso::nuevo(
                Tipo::RecursoRepetido,
                format!("Recurso repetido: {clip}."),
                Some(format!(
                    "El recurso {clip} aparece {n} veces: sustituye las repeticiones por otros \
                     recursos sin usar."
                )),
                1.0,
            )
        })
        .collect()
}

/// Stretches of someone talking with no picture over them, to a tenth of a
/// second. Shots (no speech) count as picture.
pub fn tramos_sin_recurso(linea: &Linea) -> Vec<(f64, f64)> {
    let mut cubiertos: Vec<(f64, f64)> = linea
        .recursos
        .iter()
        .map(|r| (r.t, r.t + r.dur))
        .chain(
            linea
                .trozos
                .iter()
                .filter(|tr| tr.plano)
                .map(|tr| (tr.t, tr.t + tr.fin - tr.ini)),
        )
        .collect();
    cubiertos.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.total_cmp(&y.1)));
    cubiertos.push((linea.duracion_voz, linea.duracion_voz));
    let mut huecos = Vec::new();
    let mut t: f64 = 0.0;
    for (a, b) in cubiertos {
        if a - t > MAX_PERSONA_SIN_RECURSO {
            huecos.push((decima(t), decima(a)));
        }
        t = t.max(b);
    }
    huecos
}

/// Stretches of voice-over (speech heard under someone else's picture)
/// that no B-roll covers, to a tenth of a second.
pub fn huecos_solo_audio(linea: &Linea) -> Vec<(f64, f64)> {
    let mut cubiertos: Vec<(f64, f64)> = linea.recursos.iter().map(|r| (r.t, r.t + r.dur)).collect();
    cubiertos.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.total_cmp(&y.1)));
    let mut huecos = Vec::new();
    for tr in linea.trozos.iter().filter(|tr| tr.solo_audio) {
        let (mut t, fin) = (tr.t, tr.t + tr.fin - tr.ini);
        for &(a, b) in &cubiertos {
            if b <= t || a >= fin {
                continue;
            }
            if a - t > TOLERANCIA_SOLO_AUDIO {
                huecos.push((decima(t), decima(a)));
            }
            t = t.max(b);
        }
        if fin - t > TOLERANCIA_SOLO_AUDIO {
            huecos.push((decima(t), decima(fin)));
        }
    }
    huecos
}

/// What is said between `a` and `b` on the timeline, as the plan names it:
/// «toma 2 (IMG_8443), palabras 0–8: "EH Bildu…"».
pub fn palabras_en_tramo(trabajo: &Trabajo, linea: &Linea, a: f64, b: f64) -> String {
    let tomas = &trabajo.plan.tomas;
    let mut por_toma: BTreeMap<usize, Vec<&Palabra>> = BTreeMap::new();
    for tr in &linea.trozos {
        let Some(toma) = tomas.get(tr.toma) else {
            continue;
        };
        let dichas = palabras(trabajo, &toma.clip).iter().filter(|p| {
            let en_linea = tr.t + p.ini - tr.ini;
            (tr.ini..=tr.fin).contains(&p.ini) && (a..=b).contains(&en_linea)
        });
        por_toma.entry(tr.toma).or_default().extend(dichas);
    }
    let partes: Vec<String> = por_toma
        .into_iter()
        .filter_map(|(k, ps)| {
            let (primera, ultima) = (ps.first()?, ps.last()?);
            let texto: String = ps
                .iter()
                .map(|p| p.txt.as_str())
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(CITA_MAX)
                .collect();
            Some(format!(
                "toma {k} ({}), palabras {}–{}: «{texto}»",
                tomas[k].clip, primera.i, ultima.i
            ))
        })
        .collect();
    if partes.is_empty() {
        "sin palabras".to_owned()
    } else {
        partes.join("; ")
    }
}

/// The transcribed words of a clip; none if it has no speech.
fn palabras<'a>(trabajo: &'a Trabajo, clip: &str) -> &'a [Palabra] {
    trabajo
        .analisis
        .clips
        .iter()
        .find(|c| c.id == clip)
        .and_then(|c| c.transcripcion.as_ref())
        .map(|t| t.palabras.as_slice())
        .unwrap_or_default()
}

/// `x` to a tenth.
fn decima(x: f64) -> f64 {
    redondear(x, 1)
}

/// `x` to `digitos` decimals, rounding as Python's `round` does (half to
/// even on the exact decimal value), so the numbers match the old
/// engine's.
fn redondear(x: f64, digitos: usize) -> f64 {
    format!("{x:.digitos$}").parse().unwrap_or(x)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entrada::{
        Analisis, ClipAnalisis, Descartado, Inventario, Plan, Toma, Transcripcion,
    };
    use crate::linea::{PalabraSub, RecursoLinea, Sub, Trozo};

    fn trozo(t: f64, dur: f64) -> Trozo {
        Trozo {
            clip: "habla".into(),
            ruta: String::new(),
            ini: 0.0,
            fin: dur,
            t,
            toma: 0,
            plano: false,
            imagen: false,
            audio: None,
            solo_audio: false,
            efecto: None,
        }
    }

    fn recurso(clip: &str, t: f64, dur: f64) -> RecursoLinea {
        RecursoLinea {
            clip: clip.into(),
            ruta: String::new(),
            imagen: false,
            t,
            dur,
            desde: 0.0,
            efecto: None,
            garabato: None,
            garabato_pos: [0.5, 0.45],
        }
    }

    fn sub(texto: &str, ini: f64, fin: f64) -> Sub {
        Sub {
            indice: 0,
            texto: texto.into(),
            estilo: "normal".into(),
            posicion: "auto".into(),
            ini,
            fin,
            apilar: None,
            apilar_arriba: false,
            destello: None,
            palabras: Vec::new(),
        }
    }

    fn linea(trozos: Vec<Trozo>, recursos: Vec<RecursoLinea>) -> Linea {
        let duracion_voz = trozos.iter().map(|t| t.t + t.fin - t.ini).fold(0.0, f64::max);
        Linea {
            trozos,
            subtitulos: Vec::new(),
            recursos,
            musica: None,
            duracion_voz,
        }
    }

    /// One take of "habla", a word a second: "w0".."w19".
    fn trabajo() -> Trabajo {
        let palabras = (0..20)
            .map(|i| Palabra {
                i,
                ini: i as f64,
                fin: i as f64 + 0.8,
                txt: format!("w{i}"),
                coletilla: false,
            })
            .collect();
        Trabajo {
            plan: Plan {
                tomas: vec![Toma {
                    clip: "habla".into(),
                    ..Toma::default()
                }],
                ..Plan::default()
            },
            analisis: Analisis {
                clips: vec![ClipAnalisis {
                    id: "habla".into(),
                    duracion: 20.0,
                    transcripcion: Some(Transcripcion { palabras }),
                    ..ClipAnalisis::default()
                }],
                ..Analisis::default()
            },
            inventario: Inventario::default(),
            ritmo: Default::default(),
        }
    }

    #[test]
    fn talking_too_long_without_broll_is_a_stretch() {
        let l = linea(vec![trozo(0.0, 20.0)], vec![recurso("a", 8.0, 2.0)]);
        assert_eq!(tramos_sin_recurso(&l), vec![(0.0, 8.0), (10.0, 20.0)]);
    }

    #[test]
    fn a_shot_counts_as_picture() {
        let mut plano = trozo(5.0, 3.0);
        plano.plano = true;
        let l = linea(vec![trozo(0.0, 5.0), plano, trozo(8.0, 4.0)], Vec::new());
        assert!(tramos_sin_recurso(&l).is_empty());
    }

    #[test]
    fn voice_over_gaps_are_what_broll_leaves_uncovered() {
        let mut off = trozo(0.0, 6.0);
        off.solo_audio = true;
        let l = linea(vec![off], vec![recurso("a", 1.0, 2.0), recurso("b", 3.1, 2.9)]);
        assert_eq!(huecos_solo_audio(&l), vec![(0.0, 1.0)]);
    }

    #[test]
    fn the_quote_says_which_words_of_which_take() {
        let t = trabajo();
        let l = linea(vec![trozo(0.0, 20.0)], Vec::new());
        assert_eq!(
            palabras_en_tramo(&t, &l, 2.0, 4.0),
            "toma 0 (habla), palabras 2–4: «w2 w3 w4»"
        );
        assert_eq!(palabras_en_tramo(&t, &l, 30.0, 40.0), "sin palabras");
    }

    #[test]
    fn a_long_stretch_is_told_but_not_filled_for_its_own_sake() {
        let t = trabajo();
        let l = linea(vec![trozo(0.0, 20.0)], vec![recurso("a", 0.0, 13.0)]);
        let avisos = revisar(&t, &l);
        assert_eq!(avisos.len(), 1);
        assert_eq!(avisos[0].tipo, Tipo::SinRecurso);
        assert_eq!(avisos[0].texto, "Persona hablando 7.0 s seguidos sin recurso (13.0–20.0 s).");
        assert!(!avisos[0].corregible());
        assert_eq!(puntuacion(&avisos), 0.0);
    }

    #[test]
    fn a_take_cut_in_the_middle_of_a_sentence_is_told_with_what_is_missing() {
        let mut t = trabajo();
        let palabras = &mut t.analisis.clips[0].transcripcion.as_mut().unwrap().palabras;
        for (i, p) in palabras.iter_mut().enumerate() {
            p.fin = p.ini + 1.0;
            if i % 5 == 4 {
                p.txt.push('.');
            }
        }
        let cortes = |t: &Trabajo| -> Vec<String> { frases_cortadas(t).into_iter().map(|a| a.texto).collect() };
        t.plan.tomas[0].desde = Some(5);
        t.plan.tomas[0].hasta = Some(9);
        assert!(cortes(&t).is_empty());
        t.plan.tomas[0].desde = Some(7);
        t.plan.tomas[0].hasta = Some(12);
        assert_eq!(
            cortes(&t),
            [
                "La toma 0 (habla) empieza a mitad de frase: falta «w5 w6».",
                "La toma 0 (habla) acaba a mitad de frase: falta «w13 w14.».",
            ]
        );
        let instruccion = frases_cortadas(&t)[1].instruccion.clone().unwrap();
        assert!(instruccion.contains("Acábala en la palabra 14"), "{instruccion}");
        // Two takes that follow on, a filler, or a pause the detector hears.
        let mut otra = t.plan.tomas[0].clone();
        (otra.desde, otra.hasta) = (Some(13), Some(14));
        t.plan.tomas.push(otra);
        t.analisis.clips[0].transcripcion.as_mut().unwrap().palabras[6].coletilla = true;
        assert!(cortes(&t).is_empty(), "{:?}", cortes(&t));
        t.plan.tomas.truncate(1);
        t.analisis.clips[0].voz = Some(vec![[0.0, 12.5], [13.0, 20.0]]);
        assert!(cortes(&t).is_empty(), "{:?}", cortes(&t));
    }

    #[test]
    fn a_highlight_that_repeats_its_caption_is_told_once() {
        use crate::entrada::Subtitulo;
        let mut t = trabajo();
        let linea = |texto: &str, desde, hasta| Subtitulo {
            texto: texto.into(),
            desde: Some(desde),
            hasta: Some(hasta),
            ..Subtitulo::default()
        };
        t.plan.subtitulos = vec![linea("¿Qué futuro queremos?", 0, 3), linea("FUTURO", 1, 1), linea("Otro futuro", 6, 8)];
        let avisos = textos_repetidos(&t);
        assert_eq!(avisos.len(), 1, "{avisos:?}");
        assert!(avisos[0].texto.starts_with("«FUTURO» sale dos veces"));
        t.plan.subtitulos = vec![linea("Hola", 0, 1), linea("hola", 0, 1)];
        assert_eq!(textos_repetidos(&t).len(), 1);
    }

    #[test]
    fn broll_needs_a_reason_and_a_clip_meant_for_it() {
        use crate::entrada::Recurso;
        let mut t = trabajo();
        for (id, uso) in [("plaza", "recurso"), ("alcalde", "toma_a_camara"), ("movido", "no_usar")] {
            t.analisis.clips.push(ClipAnalisis {
                id: id.into(),
                uso: Some(uso.into()),
                ..ClipAnalisis::default()
            });
        }
        let r = |clip: &str, motivo: &str| Recurso {
            clip: clip.into(),
            motivo: Some(motivo.into()),
            ..Recurso::default()
        };
        let razon = "dice «la plaza» y se ve la plaza";
        t.plan.recursos = vec![r("plaza", razon), r("plaza", " "), r("alcalde", razon), r("movido", razon)];
        let tipos: Vec<Tipo> = recursos_fuera_de_lugar(&t).iter().map(|a| a.tipo).collect();
        assert_eq!(tipos, [Tipo::RecursoSinMotivo, Tipo::RecursoImpropio, Tipo::RecursoImpropio]);
    }

    #[test]
    fn the_use_is_read_from_a_description_or_the_lack_of_one() {
        let analisis: Analisis = serde_json::from_str(
            r#"{"clips": [{"id": "a", "descripcion": {"uso": "no_usar", "momentos": []}}, {"id": "b", "descripcion": null}, {"id": "c"}],
                "imagenes": [{"id": "d", "descripcion": {"uso": "recurso"}}]}"#,
        )
        .unwrap();
        let usos: Vec<Option<&str>> = analisis.clips.iter().map(|c| c.uso.as_deref()).collect();
        assert_eq!(usos, [Some("no_usar"), None, None]);
        assert_eq!(analisis.imagenes[0].uso.as_deref(), Some("recurso"));
    }

    #[test]
    fn captions_out_of_reading_length_are_flagged_unless_piled() {
        let mut l = linea(vec![trozo(0.0, 20.0)], vec![recurso("a", 0.0, 20.0)]);
        let mut apilado = sub("pila", 0.0, 0.3);
        apilado.apilar = Some("1".into());
        l.subtitulos = vec![sub("hola", 0.0, 0.5), sub("bien", 1.0, 3.0), sub("largo", 4.0, 10.0), apilado];
        let tipos: Vec<Tipo> = revisar(&trabajo(), &l).iter().map(|a| a.tipo).collect();
        assert_eq!(tipos, vec![Tipo::SubtituloCorto, Tipo::SubtituloLargo]);
    }

    #[test]
    fn a_caption_shown_word_by_word_is_not_too_long() {
        let mut l = linea(vec![trozo(0.0, 20.0)], vec![recurso("a", 0.0, 20.0)]);
        let mut largo = sub("uno dos", 4.0, 10.0);
        largo.palabras = vec![
            PalabraSub { texto: "uno".into(), ini: 4.0 },
            PalabraSub { texto: "dos".into(), ini: 7.0 },
        ];
        l.subtitulos = vec![largo];
        assert!(revisar(&trabajo(), &l).is_empty());
    }

    #[test]
    fn an_emphasis_is_read_after_its_flash() {
        let mut l = linea(vec![trozo(0.0, 20.0)], vec![recurso("a", 0.0, 20.0)]);
        let mut enfasis = sub("ETORKIZUNA.", 2.0, 2.6);
        enfasis.estilo = "enfasis".into();
        enfasis.indice = 7;
        l.subtitulos = vec![enfasis];
        let avisos = revisar(&trabajo(), &l);
        assert_eq!(avisos[0].tipo, Tipo::SubtituloCorto, "{avisos:?}");
        assert!(avisos[0].texto.starts_with("Subtítulo 7 "), "{}", avisos[0].texto);
    }

    #[test]
    fn speech_a_captioned_video_leaves_uncaptioned_is_a_stretch() {
        let mut l = linea(vec![trozo(0.0, 20.0)], vec![recurso("a", 0.0, 20.0)]);
        l.subtitulos = vec![sub("uno", 0.0, 5.0), sub("dos", 5.0, 10.0), sub("tres", 10.0, 14.9), sub("y", 18.0, 19.0)];
        let t = trabajo();
        assert_eq!(tramos_sin_subtitulo(&t, &l), vec![(15.0, 17.8)]);
        let avisos = revisar(&t, &l);
        assert_eq!(avisos.len(), 1, "{avisos:?}");
        assert_eq!(avisos[0].tipo, Tipo::VozSinSubtitulo);
        let instruccion = avisos[0].instruccion.as_deref().unwrap_or_default();
        assert!(instruccion.contains("palabras 15–17: «w15 w16 w17»"), "{instruccion}");
    }

    #[test]
    fn key_phrases_or_two_words_without_caption_are_no_stretch() {
        let t = trabajo();
        let mut l = linea(vec![trozo(0.0, 20.0)], vec![recurso("a", 0.0, 20.0)]);
        l.subtitulos = vec![sub("título", 0.0, 3.0), sub("clave", 12.0, 14.0)];
        assert!(tramos_sin_subtitulo(&t, &l).is_empty());
        l.subtitulos = vec![sub("todo", 0.0, 4.0), sub("casi", 4.0, 8.0), sub("todo", 8.0, 12.0), sub("fin", 14.0, 20.0)];
        assert!(tramos_sin_subtitulo(&t, &l).is_empty());
    }

    #[test]
    fn repeated_broll_is_named_once() {
        let l = linea(
            vec![trozo(0.0, 6.0)],
            vec![recurso("a", 0.0, 2.0), recurso("b", 2.0, 2.0), recurso("a", 4.0, 2.0)],
        );
        let avisos = revisar(&trabajo(), &l);
        assert_eq!(avisos.len(), 1);
        assert_eq!(avisos[0].texto, "Recurso repetido: a.");
        assert!(avisos[0].instruccion.as_deref().unwrap().contains("aparece 2 veces"));
    }

    #[test]
    fn a_set_aside_file_is_told_but_not_scored() {
        let mut t = trabajo();
        t.inventario.descartados.push(Descartado {
            archivo: "roto.mov".into(),
            motivo: "no se pudo abrir".into(),
        });
        let l = linea(vec![trozo(0.0, 4.0)], Vec::new());
        let avisos = revisar(&t, &l);
        assert_eq!(avisos[0].texto, "Archivo descartado: roto.mov — no se pudo abrir");
        assert!(!avisos[0].corregible());
        assert_eq!(puntuacion(&avisos), 0.0);
    }

    #[test]
    fn the_correction_asks_only_for_what_can_be_fixed() {
        let avisos = vec![
            Aviso::nuevo(Tipo::Descartado, "x".into(), None, 0.0),
            Aviso::nuevo(Tipo::RecursoRepetido, "y".into(), Some("Cambia a.".into()), 1.0),
            Aviso::nuevo(Tipo::SinRecurso, "z".into(), Some("Añade b.".into()), 2.25),
        ];
        assert!(mensaje_correccion(&avisos).ends_with(":\n- Cambia a.\n- Añade b."));
        assert_eq!(puntuacion(&avisos), 3.25);
    }

    #[test]
    fn tenths_round_half_to_even_like_python() {
        assert_eq!(decima(0.25), 0.2);
        assert_eq!(decima(0.35), 0.3);
        assert_eq!(decima(12.34), 12.3);
    }

    #[test]
    fn the_ais_notes_are_shown_and_weigh_nothing() {
        let plan = Plan {
            notas: vec![
                "No existe una grabación del bloque de voz en off.".into(),
                "  ".into(),
            ],
            ..Plan::default()
        };
        let avisos = notas(&plan);
        assert_eq!(avisos.len(), 1);
        assert_eq!(avisos[0].tipo, Tipo::NotaIaImportante);
        assert_eq!(avisos[0].texto, "No existe una grabación del bloque de voz en off.");
        assert!(!avisos[0].corregible());
        assert_eq!(puntuacion(&avisos), 0.0);
    }

    #[test]
    fn important_notes_come_first_without_their_mark() {
        let plan = Plan {
            notas: vec![
                "No se aporta música.".into(),
                "IMPORTANTE: falta el archivo del cierre.".into(),
            ],
            ..Plan::default()
        };
        let avisos = notas(&plan);
        assert_eq!(avisos[0].tipo, Tipo::NotaIaImportante);
        assert_eq!(avisos[0].texto, "falta el archivo del cierre.");
        assert_eq!((avisos[1].tipo, avisos[1].texto.as_str()), (Tipo::NotaIa, "No se aporta música."));
    }

    #[test]
    fn a_plan_keeps_its_notes_when_read() {
        let plan: Plan =
            serde_json::from_str(r#"{"tomas": [], "notas": ["Falta una toma."]}"#).unwrap();
        assert_eq!(plan.notas, vec!["Falta una toma.".to_string()]);
    }
}
