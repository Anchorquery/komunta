//! The timeline the plan describes, in seconds: a port of
//! `construir_linea` in the Python engine's `motor/render.py`. Same plan,
//! same numbers - the golden test holds the two to it.

use std::collections::{HashMap, HashSet};

use serde::Serialize;

use crate::Error;
use crate::entrada::{ClipAnalisis, Palabra, Ritmo, Subtitulo, Toma, Trabajo};
use crate::subtitulado;

/// Air before each piece of speech.
pub const ACOLCHADO_INI: f64 = 0.08;
/// Air after each piece of speech.
pub const ACOLCHADO_FIN: f64 = 0.18;
/// The least air left on each side of a cut inside a take.
const AIRE_MIN: f64 = 0.03;
/// Pauses inside a take longer than this are squeezed...
pub const SILENCIO_MAX: f64 = 0.6;
/// ...down to this.
pub const SILENCIO_QUEDA: f64 = 0.25;
/// The shortest shot or B-roll worth showing.
pub const DUR_MIN_PLANO: f64 = 0.8;
/// The shortest time a caption's words stay on screen.
pub const LECTURA_MIN: f64 = 0.9;
/// How long an emphasised caption's words wait for its flash.
pub const RETRASO_ENFASIS: f64 = 0.45;
/// The shortest time a word that comes up on its own is on screen; one said
/// faster shares it with the next.
pub const PALABRA_MIN: f64 = 0.22;
/// The most a caption gives up to a neighbour too short to read.
const PRESTAMO_MAX: f64 = 0.4;

/// A piece of a source placed on the voice line.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Trozo {
    /// Inventory id.
    pub clip: String,
    /// Absolute path.
    pub ruta: String,
    /// Start in the source.
    pub ini: f64,
    /// End in the source.
    pub fin: f64,
    /// Start on the timeline.
    pub t: f64,
    /// Index of the take it comes from.
    pub toma: usize,
    /// A shot (cut by seconds), not speech.
    pub plano: bool,
    /// A still.
    pub imagen: bool,
    /// A shot's sound: "silencio" or "ambiente".
    pub audio: Option<String>,
    /// Speech heard under someone else's picture.
    pub solo_audio: bool,
    /// Look over the picture.
    pub efecto: Option<String>,
}

/// A word of a caption, and when it is said.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PalabraSub {
    /// The word as the caption writes it.
    pub texto: String,
    /// When it starts being said, on the timeline.
    pub ini: f64,
}

/// A caption with its times worked out.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Sub {
    /// Its index in the plan's captions (the first, when two were joined).
    pub indice: usize,
    /// The words.
    pub texto: String,
    /// "normal", "enfasis" or "clave".
    pub estilo: String,
    /// "auto", "arriba", "centro" or "abajo".
    pub posicion: String,
    /// Start on the timeline.
    pub ini: f64,
    /// End on the timeline.
    pub fin: f64,
    /// Pile group, if the caption piles up with its neighbours.
    pub apilar: Option<String>,
    /// Each new line of the pile goes above the last.
    pub apilar_arriba: bool,
    /// The word an emphasised caption shows huge, when the plan chose one.
    pub destello: Option<String>,
    /// Its words with their times, when they come up one by one; empty for
    /// a caption shown whole.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub palabras: Vec<PalabraSub>,
}

impl Sub {
    /// What a caption shown word by word puts on screen, as (start, end,
    /// words): one word each time, or a few when they are said too fast to
    /// read ([`PALABRA_MIN`]). Each ends where the next starts, the first
    /// starts with the caption and the last ends with it: no overlaps and
    /// no gaps. Empty for a caption shown whole.
    pub fn apariciones(&self) -> Vec<(f64, f64, String)> {
        let mut grupos: Vec<(f64, f64, String)> = Vec::new();
        for palabra in &self.palabras {
            // Its caption may have given or taken time since.
            let t = palabra.ini.max(self.ini).min(self.fin);
            let ini = match grupos.last_mut() {
                Some((desde, _, texto)) if t - *desde < PALABRA_MIN => {
                    texto.push(' ');
                    texto.push_str(&palabra.texto);
                    continue;
                }
                Some((_, fin, _)) => {
                    *fin = t;
                    t
                }
                None => self.ini,
            };
            grupos.push((ini, self.fin, palabra.texto.clone()));
        }
        if grupos.len() > 1
            && grupos.last().is_some_and(|(ini, fin, _)| fin - ini < PALABRA_MIN)
            && let Some((_, fin, texto)) = grupos.pop()
            && let Some(anterior) = grupos.last_mut()
        {
            anterior.1 = fin;
            anterior.2.push(' ');
            anterior.2.push_str(&texto);
        }
        grupos
    }

    /// How long after its start the words show: an emphasised caption
    /// waits for its flash, less when it is short. One shown word by word
    /// has no flash to wait for.
    pub fn retraso(&self) -> f64 {
        if self.estilo == "enfasis" && self.palabras.is_empty() {
            RETRASO_ENFASIS.min((self.fin - self.ini - LECTURA_MIN).max(0.0))
        } else {
            0.0
        }
    }

    /// How long its words are on screen.
    pub fn visible(&self) -> f64 {
        self.fin - self.ini - self.retraso()
    }

    /// Time it can give a neighbour and still be read.
    fn de_sobra(&self) -> f64 {
        if self.apilar.is_some() {
            return 0.0;
        }
        (self.fin - self.ini - LECTURA_MIN).clamp(0.0, PRESTAMO_MAX)
    }
}

/// B-roll with its times worked out.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RecursoLinea {
    /// Inventory id.
    pub clip: String,
    /// Absolute path.
    pub ruta: String,
    /// A still.
    pub imagen: bool,
    /// Start on the timeline.
    pub t: f64,
    /// Length.
    pub dur: f64,
    /// Start in the source.
    pub desde: f64,
    /// Look over the picture.
    pub efecto: Option<String>,
    /// Hand-drawn mark, if any.
    pub garabato: Option<String>,
    /// Where the mark goes, as fractions of the frame.
    pub garabato_pos: [f64; 2],
}

/// Background music.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MusicaLinea {
    /// Audio id.
    pub clip: String,
    /// Absolute path, when known.
    pub ruta: Option<String>,
    /// Gain under the voice.
    pub volumen: f64,
    /// Start in the track.
    pub desde_seg: f64,
}

/// Everything placed, in timeline seconds.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Linea {
    /// The voice line.
    pub trozos: Vec<Trozo>,
    /// Captions, in order, without overlaps.
    pub subtitulos: Vec<Sub>,
    /// B-roll, in order, without overlaps.
    pub recursos: Vec<RecursoLinea>,
    /// Music, if any.
    pub musica: Option<MusicaLinea>,
    /// Length of the voice line.
    pub duracion_voz: f64,
}

/// Where each kept piece of a take went: (source start, source end,
/// timeline start).
type Mapa = Vec<Vec<(f64, f64, f64)>>;

/// What the cut of a take listens to besides its words: where the voice
/// detector hears speech, and how tight the montage cuts.
#[derive(Clone, Copy, Debug, Default)]
pub struct Corte<'a> {
    /// Speech as the voice detector hears it, `[start, end]`.
    pub voz: &'a [[f64; 2]],
    /// How short the pauses are left.
    pub ritmo: Ritmo,
}

impl<'a> Corte<'a> {
    /// The cut of clip `c`'s takes under `ritmo`.
    pub fn de(c: &'a ClipAnalisis, ritmo: Ritmo) -> Corte<'a> {
        Corte {
            voz: c.voz.as_deref().unwrap_or_default(),
            ritmo,
        }
    }
}

impl Ritmo {
    /// The longest pause left as it is, what a longer one is squeezed to,
    /// and the air after the last word.
    fn pausas(self) -> (f64, f64, f64) {
        match self {
            Ritmo::Natural => (SILENCIO_MAX, SILENCIO_QUEDA, ACOLCHADO_FIN),
            Ritmo::Agil => (0.3, 0.12, 0.12),
        }
    }
}

/// The voice detector's stretches with the seams between them closed: it
/// cuts one sentence into pieces that touch.
fn juntar(voz: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut tramos: Vec<[f64; 2]> = voz.iter().copied().filter(|[a, b]| b > a).collect();
    tramos.sort_by(|x, y| x[0].total_cmp(&y[0]));
    let mut juntos: Vec<[f64; 2]> = Vec::new();
    for [a, b] in tramos {
        match juntos.last_mut() {
            Some(ultimo) if a - ultimo[1] < 0.15 => ultimo[1] = ultimo[1].max(b),
            _ => juntos.push([a, b]),
        }
    }
    juntos
}

/// Where the speech of word `p` really ends. The transcription often
/// stretches the word before a silence over the silence; the voice
/// detector hears where it stops. Only when what comes next (`siguiente`,
/// the next kept word) starts after that silence: inside a sentence the
/// words' own times are kept.
fn fin_hablado(p: &Palabra, siguiente: Option<f64>, voz: &[[f64; 2]]) -> f64 {
    let Some([_, fin_voz]) = voz
        .iter()
        .copied()
        .find(|[a, b]| *a - 0.1 <= p.ini && p.ini < *b)
    else {
        return p.fin;
    };
    let estirada = p.fin > fin_voz + 0.05;
    let callada = siguiente.is_none_or(|s| s >= fin_voz + 0.3);
    if estirada && callada {
        fin_voz.max(p.ini + 0.15)
    } else {
        p.fin
    }
}

/// Whether the speech goes on from word `a` to the next, `b`, with no
/// sentence end nor pause between them: a cut there is heard as a cut.
pub(crate) fn a_media_frase(a: &Palabra, b: &Palabra, voz: &[[f64; 2]]) -> bool {
    let acaba = a
        .txt
        .trim_end_matches(|c: char| c.is_whitespace() || "\"»”)".contains(c))
        .ends_with(['.', '?', '!', '…']);
    !acaba && b.ini - fin_hablado(a, Some(b.ini), &juntar(voz)) < PAUSA_DE_FRASE
}

/// A pause this long, in seconds, ends a phrase even with no full stop:
/// not every transcription writes them.
const PAUSA_DE_FRASE: f64 = 0.35;

/// The source intervals kept from a take, padded and with long pauses
/// squeezed; the end of speech before a pause is the one the voice
/// detector heard (see [`fin_hablado`]). The air left at a cut never
/// reaches into the words that were cut out.
pub fn trozos_de_toma(
    palabras: &[Palabra],
    desde: usize,
    hasta: usize,
    quitar: &[[usize; 2]],
    corte: Corte,
) -> Vec<(f64, f64)> {
    let fuera: HashSet<usize> = quitar.iter().flat_map(|[a, b]| *a..=*b).collect();
    let fin_rango = (hasta + 1).min(palabras.len());
    let utiles: Vec<&Palabra> = palabras
        .get(desde.min(fin_rango)..fin_rango)
        .unwrap_or_default()
        .iter()
        .filter(|p| !fuera.contains(&p.i))
        .collect();
    let Some(primera) = utiles.first() else {
        return Vec::new();
    };
    let voz = juntar(corte.voz);
    let (pausa_max, pausa_queda, cola) = corte.ritmo.pausas();
    let fin_de = |n: usize| fin_hablado(utiles[n], utiles.get(n + 1).map(|q| q.ini), &voz);
    let mut trozos = Vec::new();
    let mut ini = primera.ini - ACOLCHADO_INI;
    for n in 1..utiles.len() {
        let (ant, p) = (utiles[n - 1], utiles[n]);
        let fin_ant = fin_de(n - 1);
        let hueco = p.ini - fin_ant;
        let salto = p.i != ant.i + 1;
        if salto || hueco > pausa_max {
            let aire = if hueco > pausa_max {
                pausa_queda / 2.0
            } else {
                AIRE_MIN
            };
            let (mut tras, mut ante) = (aire, aire);
            if salto {
                let quitada = |i: usize| palabras.iter().find(|q| q.i == i);
                if let Some(q) = quitada(ant.i + 1) {
                    tras = aire.min((q.ini - fin_ant).max(AIRE_MIN));
                }
                if let Some(q) = p.i.checked_sub(1).and_then(quitada) {
                    let fin = fin_hablado(q, Some(p.ini), &voz);
                    ante = aire.min((p.ini - fin).max(AIRE_MIN));
                }
            }
            trozos.push((ini, fin_ant + tras));
            ini = p.ini - ante;
        }
    }
    trozos.push((ini, fin_de(utiles.len() - 1) + cola));
    trozos.into_iter().map(|(a, b)| (a.max(0.0), b)).collect()
}

/// The source intervals a take of words shows of its clip: all of it but
/// what was struck out for a whole one, the speech alone otherwise.
pub fn trozos_de(toma: &Toma, clip: &ClipAnalisis, ritmo: Ritmo) -> Vec<(f64, f64)> {
    let palabras = clip.transcripcion.as_ref().map_or(&[][..], |t| t.palabras.as_slice());
    if toma.entera {
        return trozos_enteros(palabras, &toma.quitar, clip.duracion);
    }
    let (desde, hasta) = (toma.desde.unwrap_or(0), toma.hasta.unwrap_or(0));
    trozos_de_toma(palabras, desde, hasta, &toma.quitar, Corte::de(clip, ritmo))
        .into_iter()
        .map(|(a, b)| (a, b.min(clip.duracion)))
        .collect()
}

/// A clip of `duracion` seconds without the words `quitar` names.
fn trozos_enteros(palabras: &[Palabra], quitar: &[[usize; 2]], duracion: f64) -> Vec<(f64, f64)> {
    let mut quitar = quitar.to_vec();
    quitar.sort_unstable();
    let mut trozos = Vec::new();
    let mut ini = 0.0;
    for [a, b] in quitar {
        if let (Some(primera), Some(ultima)) = (palabras.get(a), palabras.get(b)) {
            trozos.push((ini, primera.ini));
            ini = ultima.fin.max(ini);
        }
    }
    trozos.push((ini, duracion));
    trozos.retain(|(a, b)| b > a);
    trozos
}

/// A pile group's key, or None when the value says "no pile" (false, 0,
/// empty), as Python's truthiness does.
fn grupo(valor: Option<&serde_json::Value>) -> Option<String> {
    use serde_json::Value;
    match valor? {
        Value::Null | Value::Bool(false) => None,
        Value::String(texto) if texto.is_empty() => None,
        Value::String(texto) => Some(texto.clone()),
        Value::Number(n) if n.as_f64() == Some(0.0) => None,
        otro => Some(otro.to_string()),
    }
}

/// A word without its case and punctuation, to tell whether two are the
/// same.
fn pelada(palabra: &str) -> String {
    palabra
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// A caption's words, a lone sign ("¿", "-") kept with the word before it,
/// or with the first one.
fn fichas(texto: &str) -> Vec<String> {
    let mut fichas: Vec<String> = Vec::new();
    let mut suelto = String::new();
    for trozo in texto.split_whitespace() {
        if !pelada(trozo).is_empty() {
            fichas.push(format!("{suelto}{trozo}"));
            suelto.clear();
        } else if let Some(ultima) = fichas.last_mut() {
            ultima.push(' ');
            ultima.push_str(trozo);
        } else {
            suelto.push_str(trozo);
            suelto.push(' ');
        }
    }
    fichas
}

/// For each caption word, the spoken one it is: the longest run of words
/// the two share, in order.
fn emparejar(fichas: &[String], dichas: &[(String, f64, f64)]) -> Vec<Option<usize>> {
    let escritas: Vec<String> = fichas.iter().map(|f| pelada(f)).collect();
    let oidas: Vec<String> = dichas.iter().map(|(txt, _, _)| pelada(txt)).collect();
    let iguales = |i: usize, j: usize| !escritas[i].is_empty() && escritas[i] == oidas[j];
    let (n, m) = (escritas.len(), oidas.len());
    let mut comunes = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            comunes[i][j] = if iguales(i, j) {
                comunes[i + 1][j + 1] + 1
            } else {
                comunes[i + 1][j].max(comunes[i][j + 1])
            };
        }
    }
    let mut parejas = vec![None; n];
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if iguales(i, j) {
            parejas[i] = Some(j);
            i += 1;
            j += 1;
        } else if comunes[i + 1][j] >= comunes[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    parejas
}

/// When each word of a caption is said, from the `dichas` it covers (word,
/// start and end on the timeline). A word written otherwise than it was
/// heard falls between its neighbours, by its length. Empty when fewer than
/// half of the words are the ones said: the caption is a translation or a
/// rewriting, and is shown whole.
fn repartir(texto: &str, dichas: &[(String, f64, f64)]) -> Vec<PalabraSub> {
    let fichas = fichas(texto);
    let parejas = emparejar(&fichas, dichas);
    let halladas = parejas.iter().flatten().count();
    let (Some(primera), Some(ultima)) = (dichas.first(), dichas.last()) else {
        return Vec::new();
    };
    if halladas == 0 || halladas * 2 < fichas.len() {
        return Vec::new();
    }
    let letras = |n: usize| fichas[n].chars().count() as f64;
    let mut tiempos: Vec<f64> = Vec::with_capacity(fichas.len());
    while tiempos.len() < fichas.len() {
        let n = tiempos.len();
        let antes = tiempos.last().copied();
        if let Some(j) = parejas[n] {
            tiempos.push(antes.map_or(dichas[j].1, |t| dichas[j].1.max(t)));
            continue;
        }
        // A run of words not heard as written, up to the next that was: it
        // shares the time since the one before with it.
        let hasta = (n..fichas.len())
            .find(|k| parejas[*k].is_some())
            .unwrap_or(fichas.len());
        let (t0, mut hechas) = match antes {
            Some(t) => (t, letras(n - 1)),
            None => (primera.1, 0.0),
        };
        let t1 = parejas
            .get(hasta)
            .copied()
            .flatten()
            .map_or(ultima.2, |j| dichas[j].1)
            .max(t0);
        let total = hechas + (n..hasta).map(letras).sum::<f64>();
        for k in n..hasta {
            tiempos.push(t0 + (t1 - t0) * hechas / total);
            hechas += letras(k);
        }
    }
    fichas
        .into_iter()
        .zip(tiempos)
        .map(|(texto, ini)| PalabraSub { texto, ini })
        .collect()
}

/// Stretches or shortens a shot so its cut lands on the nearest beat, when
/// one is close.
fn al_pulso(t: f64, dur: f64, maximo: f64, pulsos: &[f64]) -> f64 {
    let fin = t + dur;
    let Some(candidato) = pulsos
        .iter()
        .copied()
        .min_by(|a, b| (a - fin).abs().total_cmp(&(b - fin).abs()))
    else {
        return dur;
    };
    let nueva = candidato - t;
    if (candidato - fin).abs() <= 0.4 && (DUR_MIN_PLANO..=maximo).contains(&nueva) {
        nueva
    } else {
        dur
    }
}

/// Builds the timeline a plan describes.
pub fn construir_linea(trabajo: &Trabajo) -> Result<Linea, Error> {
    let plan = &trabajo.plan;
    let inv = &trabajo.inventario;
    let clips: HashMap<&str, &ClipAnalisis> = trabajo
        .analisis
        .clips
        .iter()
        .map(|c| (c.id.as_str(), c))
        .collect();
    let imagenes: HashSet<&str> = inv.imagenes.iter().map(|i| i.id.as_str()).collect();
    let rutas: HashMap<&str, &str> = inv
        .videos
        .iter()
        .map(|v| (v.id.as_str(), v.ruta.as_str()))
        .chain(
            inv.imagenes
                .iter()
                .map(|i| (i.id.as_str(), i.ruta.as_str())),
        )
        .chain(inv.audios.iter().map(|a| (a.id.as_str(), a.ruta.as_str())))
        .collect();
    let ruta = |id: &str| -> Result<String, Error> {
        rutas
            .get(id)
            .map(|r| (*r).to_owned())
            .ok_or_else(|| Error::Falta(id.to_owned()))
    };
    let clip = |id: &str| -> Result<&ClipAnalisis, Error> {
        clips
            .get(id)
            .copied()
            .ok_or_else(|| Error::Falta(id.to_owned()))
    };
    let palabras_de = |id: &str| -> Result<&[Palabra], Error> {
        Ok(clip(id)?
            .transcripcion
            .as_ref()
            .map(|t| t.palabras.as_slice())
            .unwrap_or_default())
    };

    // The music only counts when the analysis knows the track.
    let musica = plan.musica.as_ref().and_then(|m| {
        let id = m.clip.as_deref()?;
        let audio = trabajo.analisis.audios.iter().find(|a| a.id == id)?;
        Some((m, audio))
    });
    let pulsos: Vec<f64> = musica
        .map(|(m, audio)| {
            let desde = m.desde_seg.unwrap_or(0.0);
            audio.pulsos.iter().map(|p| p - desde).collect()
        })
        .unwrap_or_default();

    let mut trozos = Vec::new();
    let mut mapa: Mapa = Vec::new();
    let mut t = 0.0;
    for (k, toma) in plan.tomas.iter().enumerate() {
        let mut m = Vec::new();
        if toma.es_plano() {
            let es_imagen = imagenes.contains(toma.clip.as_str());
            let total = if es_imagen {
                3600.0
            } else {
                clip(&toma.clip)?.duracion
            };
            let a = toma
                .desde_seg
                .unwrap_or(0.0)
                .min(total - DUR_MIN_PLANO)
                .max(0.0);
            let mut dur = toma.dur.unwrap_or(2.0).min(total - a);
            if toma.al_ritmo.unwrap_or(true) {
                dur = al_pulso(t, dur, total - a, &pulsos);
            }
            trozos.push(Trozo {
                clip: toma.clip.clone(),
                ruta: ruta(&toma.clip)?,
                ini: a,
                fin: a + dur,
                t,
                toma: k,
                plano: true,
                imagen: es_imagen,
                audio: Some(toma.audio.clone().unwrap_or_else(|| "silencio".to_owned())),
                solo_audio: false,
                efecto: toma.efecto.clone(),
            });
            m.push((a, a + dur, t));
            t += dur;
            mapa.push(m);
            continue;
        }
        let c = clip(&toma.clip)?;
        for (a, b) in trozos_de(toma, c, trabajo.ritmo) {
            trozos.push(Trozo {
                clip: toma.clip.clone(),
                ruta: ruta(&toma.clip)?,
                ini: a,
                fin: b,
                t,
                toma: k,
                plano: false,
                imagen: false,
                audio: None,
                solo_audio: toma.solo_audio,
                efecto: toma.efecto.clone(),
            });
            m.push((a, b, t));
            t += b - a;
        }
        mapa.push(m);
    }
    let duracion_voz = t;

    let toma_de = |k: usize| mapa.get(k).ok_or(Error::Toma(k));
    let inicio_toma =
        |k: usize| -> Result<f64, Error> { Ok(toma_de(k)?.first().map_or(0.0, |(_, _, t0)| *t0)) };
    let fin_toma = |k: usize| -> Result<f64, Error> {
        Ok(toma_de(k)?.last().map_or(0.0, |(a, b, t0)| t0 + b - a))
    };
    // Where word `i` of take `k` landed; a word that was cut takes the
    // nearest kept edge.
    let tiempo = |k: usize, i: usize, inicio: bool| -> Result<f64, Error> {
        let toma = plan.tomas.get(k).ok_or(Error::Toma(k))?;
        let p = palabras_de(&toma.clip)?
            .get(i)
            .ok_or_else(|| Error::Palabra(toma.clip.clone(), i))?;
        let s = if inicio { p.ini } else { p.fin };
        let piezas = toma_de(k)?;
        if let Some((a, _, t0)) = piezas.iter().find(|(a, b, _)| *a <= s && s <= *b) {
            return Ok(t0 + s - a);
        }
        let mejor = piezas
            .iter()
            .map(|(a, b, t0)| {
                if inicio {
                    ((s - a).abs(), *t0)
                } else {
                    ((s - b).abs(), t0 + b - a)
                }
            })
            .min_by(|x, y| x.0.total_cmp(&y.0).then(x.1.total_cmp(&y.1)));
        Ok(mejor.map_or(0.0, |(_, t)| t))
    };

    // The kept words a caption covers, with their times.
    let dichas = |s: &Subtitulo| -> Result<Vec<(String, f64, f64)>, Error> {
        let (Some(desde), Some(hasta)) = (s.desde, s.hasta) else {
            return Ok(Vec::new());
        };
        let toma = plan.tomas.get(s.toma).ok_or(Error::Toma(s.toma))?;
        let mut dichas = Vec::new();
        for (n, p) in palabras_de(&toma.clip)?.iter().enumerate() {
            let quitada = toma.quitar.iter().any(|[a, b]| (*a..=*b).contains(&p.i));
            if (desde..=hasta).contains(&n) && !quitada {
                let (ini, fin) = (tiempo(s.toma, n, true)?, tiempo(s.toma, n, false)?);
                dichas.push((p.txt.clone(), ini, fin));
            }
        }
        Ok(dichas)
    };

    let toma_entera = |k: usize| plan.tomas.get(k).is_some_and(|toma| toma.entera);
    let mut subs = Vec::new();
    for (indice, s) in plan.subtitulos.iter().enumerate() {
        let (ini, fin) = match (s.desde, s.hasta) {
            (Some(desde), Some(hasta)) if toma_entera(s.toma) => {
                let palabras = palabras_de(&plan.tomas[s.toma].clip)?;
                let (desde, hasta) = subtitulado::sin_apartadas(palabras, desde, hasta);
                let fin = subtitulado::fin_de_palabra(
                    tiempo(s.toma, hasta, true)?,
                    tiempo(s.toma, hasta, false)?,
                );
                (tiempo(s.toma, desde, true)?, fin)
            }
            (Some(desde), Some(hasta)) => {
                (tiempo(s.toma, desde, true)?, tiempo(s.toma, hasta, false)?)
            }
            _ => {
                // Over a shot without words: the whole take, or `dur` from `seg`.
                let ini = inicio_toma(s.toma)? + s.seg.unwrap_or(0.0);
                let fin = match s.dur {
                    Some(dur) if dur != 0.0 => (ini + dur).min(duracion_voz),
                    _ => fin_toma(s.toma)?,
                };
                (ini, fin)
            }
        };
        let apilar = grupo(s.apilar.as_ref());
        // Titles and piles are read whole.
        let entero = s.estilo.as_deref() == Some("clave") || apilar.is_some();
        let palabras = if s.palabra_a_palabra && !entero {
            repartir(&s.texto, &dichas(s)?)
        } else {
            Vec::new()
        };
        subs.push(Sub {
            indice,
            texto: s.texto.clone(),
            estilo: s.estilo.clone().unwrap_or_else(|| "normal".to_owned()),
            posicion: s.posicion.clone().unwrap_or_else(|| "auto".to_owned()),
            ini,
            fin: fin.max(ini + 0.8),
            apilar,
            apilar_arriba: s.apilar_hacia.as_deref() == Some("arriba"),
            destello: s.destello.clone(),
            palabras,
        });
    }
    // In the order they are seen: the voice's come after the plan's.
    subs.sort_by(|a, b| a.ini.total_cmp(&b.ini));
    // No short gaps and no overlaps between captions.
    for n in 1..subs.len() {
        let (a_ini, a_fin, b_ini) = (subs[n - 1].ini, subs[n - 1].fin, subs[n].ini);
        let hueco = b_ini - a_fin;
        if (0.0..0.4).contains(&hueco) || b_ini < a_fin {
            subs[n - 1].fin = b_ini.max(a_ini + 0.3);
        }
    }
    if let Some(ultimo) = subs.last_mut() {
        ultimo.fin = (ultimo.fin + 0.3).min(duracion_voz);
    }

    let mut recursos = Vec::new();
    for r in &plan.recursos {
        let (t_ini, mut dur) = if let Some(n) = r.subtitulo {
            let s = subs.iter().find(|s| s.indice == n).ok_or(Error::Subtitulo(n))?;
            (s.ini, (s.fin - s.ini).clamp(1.2, 3.0))
        } else {
            let k = r.toma.ok_or(Error::Anclaje(r.clip.clone()))?;
            let t_ini = match r.palabra {
                Some(i) => tiempo(k, i, true)?,
                None => inicio_toma(k)? + r.seg.unwrap_or(0.0),
            };
            let mut dur = r.dur.unwrap_or(2.0);
            // Does not run into the next take (e.g. the sign-off to camera).
            if plan.tomas.get(k).is_some_and(|toma| toma.solo_audio) && !toma_de(k)?.is_empty() {
                dur = dur.min(fin_toma(k)? - t_ini);
            }
            (t_ini, dur)
        };
        dur = dur.min(duracion_voz - t_ini);
        let es_imagen = imagenes.contains(r.clip.as_str());
        let mut desde = r.desde_seg.unwrap_or(0.0);
        if !es_imagen {
            let total = clip(&r.clip)?.duracion;
            dur = dur.min(total);
            desde = desde.min(total - dur - 0.05).max(0.0);
        }
        recursos.push(RecursoLinea {
            clip: r.clip.clone(),
            ruta: ruta(&r.clip)?,
            imagen: es_imagen,
            t: t_ini,
            dur,
            desde,
            efecto: r.efecto.clone(),
            garabato: r.garabato.clone(),
            garabato_pos: r.garabato_pos.unwrap_or([0.5, 0.45]),
        });
    }
    // No overlaps: each piece ends where the next begins; what is left too
    // short goes.
    recursos.sort_by(|a, b| a.t.total_cmp(&b.t));
    let siguientes: Vec<Option<f64>> = (0..recursos.len())
        .map(|n| recursos.get(n + 1).map(|r| r.t))
        .collect();
    let recursos = recursos
        .into_iter()
        .zip(siguientes)
        .filter_map(|(mut r, siguiente)| {
            if let Some(t) = siguiente {
                r.dur = r.dur.min(t - r.t);
            }
            (r.dur >= DUR_MIN_PLANO).then_some(r)
        })
        .collect();

    // B-roll anchored to a caption has its place: now the captions too
    // short to read can borrow time or join a neighbour.
    if plan.entero() {
        subtitulado::acompasar(&mut subs, duracion_voz);
    }
    legibles(&mut subs);

    let musica = musica.map(|(m, audio)| MusicaLinea {
        clip: audio.id.clone(),
        ruta: rutas
            .get(audio.id.as_str())
            .map(|r| (*r).to_owned())
            .or_else(|| audio.ruta.clone()),
        volumen: m.volumen.unwrap_or(0.16),
        desde_seg: m.desde_seg.unwrap_or(0.0),
    });

    Ok(Linea {
        trozos,
        subtitulos: subs,
        recursos,
        musica,
        duracion_voz,
    })
}

/// Every caption long enough to read ([`LECTURA_MIN`]). One too short
/// takes the gap after it and some time of the next caption, then of the
/// one before (each keeps enough to be read; the words drift from the
/// voice by a few tenths at most); when that is not enough, it joins its
/// neighbour. Piled captions stay as they are: they last as long as their
/// pile.
fn legibles(subs: &mut Vec<Sub>) {
    let corto = |s: &Sub| s.apilar.is_none() && s.fin - s.ini < LECTURA_MIN - 1e-6;
    let mut n = 0;
    while n < subs.len() {
        if !corto(&subs[n]) {
            n += 1;
            continue;
        }
        let falta = LECTURA_MIN - (subs[n].fin - subs[n].ini);
        if let Some(siguiente) = subs.get(n + 1) {
            let fin = (subs[n].fin + falta).min(siguiente.ini + siguiente.de_sobra());
            if fin > subs[n].fin {
                subs[n].fin = fin;
                subs[n + 1].ini = subs[n + 1].ini.max(fin);
            }
        }
        let falta = LECTURA_MIN - (subs[n].fin - subs[n].ini);
        if falta > 0.0 && n > 0 {
            let anterior = &subs[n - 1];
            let ini = (subs[n].ini - falta)
                .max(anterior.fin - anterior.de_sobra())
                .max(0.0);
            if ini < subs[n].ini {
                subs[n].ini = ini;
                subs[n - 1].fin = subs[n - 1].fin.min(ini);
            }
        }
        if !corto(&subs[n]) {
            n += 1;
            continue;
        }
        // Still too short: one caption with its neighbour, the next one
        // when it is not piled, the one before otherwise.
        let con = if subs.get(n + 1).is_some_and(|s| s.apilar.is_none()) {
            n + 1
        } else if n > 0 && subs[n - 1].apilar.is_none() {
            n - 1
        } else {
            n += 1;
            continue;
        };
        let (a, b) = (n.min(con), n.max(con));
        let segundo = subs.remove(b);
        let primero = &mut subs[a];
        primero.texto = format!("{} {}", primero.texto.trim(), segundo.texto.trim());
        primero.fin = primero.fin.max(segundo.fin);
        // Word by word only if both are.
        if primero.palabras.is_empty() || segundo.palabras.is_empty() {
            primero.palabras.clear();
        } else {
            primero.palabras.extend(segundo.palabras);
        }
        if primero.estilo != segundo.estilo {
            primero.estilo = "normal".to_owned();
        }
        n = a;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn palabras(tiempos: &[(f64, f64)]) -> Vec<Palabra> {
        tiempos
            .iter()
            .enumerate()
            .map(|(i, (ini, fin))| Palabra {
                i,
                ini: *ini,
                fin: *fin,
                ..Palabra::default()
            })
            .collect()
    }

    #[test]
    fn a_take_is_padded_at_both_ends() {
        let p = palabras(&[(1.0, 1.4), (1.5, 1.9)]);
        let trozos = trozos_de_toma(&p, 0, 1, &[], Corte::default());
        assert_eq!(trozos.len(), 1);
        assert!((trozos[0].0 - 0.92).abs() < 1e-9);
        assert!((trozos[0].1 - 2.08).abs() < 1e-9);
    }

    #[test]
    fn a_long_pause_is_squeezed() {
        let p = palabras(&[(1.0, 1.4), (3.0, 3.4)]);
        let trozos = trozos_de_toma(&p, 0, 1, &[], Corte::default());
        assert_eq!(trozos.len(), 2);
        assert!((trozos[0].1 - 1.525).abs() < 1e-9);
        assert!((trozos[1].0 - 2.875).abs() < 1e-9);
    }

    #[test]
    fn removed_words_split_the_take() {
        let p = palabras(&[(1.0, 1.2), (1.3, 1.5), (1.6, 1.8)]);
        let trozos = trozos_de_toma(&p, 0, 2, &[[1, 1]], Corte::default());
        assert_eq!(trozos.len(), 2);
        assert!((trozos[0].1 - 1.23).abs() < 1e-9);
        assert!((trozos[1].0 - 1.57).abs() < 1e-9);
    }

    #[test]
    fn a_removed_sentence_leaves_nothing_of_itself() {
        // Two seconds taken out, said right against what is kept.
        let p = palabras(&[(1.0, 1.4), (1.45, 2.4), (2.4, 3.35), (3.4, 3.8)]);
        let trozos = trozos_de_toma(&p, 0, 3, &[[1, 2]], Corte::default());
        assert_eq!(trozos.len(), 2);
        assert!((trozos[0].1 - 1.45).abs() < 1e-9, "{trozos:?}");
        assert!((trozos[1].0 - 3.35).abs() < 1e-9, "{trozos:?}");
    }

    #[test]
    fn the_first_pad_never_goes_before_zero() {
        let p = palabras(&[(0.02, 0.4)]);
        assert_eq!(trozos_de_toma(&p, 0, 0, &[], Corte::default())[0].0, 0.0);
    }

    #[test]
    fn a_last_word_stretched_over_silence_ends_where_the_voice_does() {
        // "percibe." runs to 8.9 s in the transcript; the voice stops at 8.3.
        let p = palabras(&[(7.0, 7.24), (7.24, 8.9)]);
        let voz = [[5.3, 8.3]];
        let corte = Corte { voz: &voz, ..Corte::default() };
        let trozos = trozos_de_toma(&p, 0, 1, &[], corte);
        assert!((trozos[0].1 - (8.3 + ACOLCHADO_FIN)).abs() < 1e-9, "{trozos:?}");
    }

    #[test]
    fn a_word_before_a_long_silence_ends_with_the_voice() {
        // "Porque" 0.34-1.42, the voice gone at 0.91, the rest from 3.47.
        let p = palabras(&[(0.34, 1.42), (3.47, 3.79)]);
        let voz = [[0.0, 0.91], [2.96, 7.73]];
        let corte = Corte { voz: &voz, ..Corte::default() };
        let trozos = trozos_de_toma(&p, 0, 1, &[], corte);
        assert!(
            (trozos[0].1 - (0.91 + SILENCIO_QUEDA / 2.0)).abs() < 1e-9,
            "{trozos:?}"
        );
    }

    #[test]
    fn inside_a_sentence_the_words_keep_their_times() {
        // The detector's pieces touch: one sentence; and a word followed
        // at once by the next is not cut short.
        let p = palabras(&[(3.0, 3.72), (3.72, 3.94), (3.94, 4.2)]);
        let voz = [[1.0, 3.76], [3.76, 5.3]];
        let corte = Corte { voz: &voz, ..Corte::default() };
        assert_eq!(trozos_de_toma(&p, 0, 2, &[], corte).len(), 1);
        let suelta = [[1.0, 3.76], [4.5, 5.3]];
        let corte = Corte { voz: &suelta, ..Corte::default() };
        let trozos = trozos_de_toma(&p, 0, 2, &[], corte);
        assert!((trozos.last().unwrap().1 - (4.2 + ACOLCHADO_FIN)).abs() < 1e-9);
    }

    #[test]
    fn a_brisk_pace_squeezes_shorter_pauses() {
        let p = palabras(&[(1.0, 1.4), (1.85, 2.2)]);
        assert_eq!(trozos_de_toma(&p, 0, 1, &[], Corte::default()).len(), 1);
        let agil = Corte { ritmo: Ritmo::Agil, ..Corte::default() };
        let trozos = trozos_de_toma(&p, 0, 1, &[], agil);
        assert_eq!(trozos.len(), 2);
        assert!(trozos[1].0 - trozos[0].1 > 0.1, "{trozos:?}");
    }

    fn sub(indice: usize, ini: f64, fin: f64, estilo: &str) -> Sub {
        Sub {
            indice,
            texto: format!("s{indice}"),
            estilo: estilo.to_owned(),
            posicion: "auto".to_owned(),
            ini,
            fin,
            apilar: None,
            apilar_arriba: false,
            destello: None,
            palabras: Vec::new(),
        }
    }

    fn dichas(palabras: &[(&str, f64, f64)]) -> Vec<(String, f64, f64)> {
        palabras
            .iter()
            .map(|(txt, ini, fin)| ((*txt).to_owned(), *ini, *fin))
            .collect()
    }

    #[test]
    fn a_captions_words_take_the_times_they_are_said_at() {
        let oidas = dichas(&[("Hola", 1.0, 1.3), ("eh,", 1.3, 1.5), ("a", 1.6, 1.7), ("todos", 1.7, 2.2)]);
        let palabras = repartir("¿Hola a TODOS?", &oidas);
        let vistas: Vec<(&str, f64)> = palabras.iter().map(|p| (p.texto.as_str(), p.ini)).collect();
        assert_eq!(vistas, [("¿Hola", 1.0), ("a", 1.6), ("TODOS?", 1.7)]);
    }

    #[test]
    fn a_word_heard_otherwise_falls_between_its_neighbours() {
        let oidas = dichas(&[("en", 0.0, 0.2), ("dos", 0.2, 0.5), ("mil", 0.5, 0.8), ("vamos", 1.0, 1.4)]);
        let palabras = repartir("En 2000 vamos", &oidas);
        assert_eq!(palabras.len(), 3);
        assert_eq!((palabras[0].ini, palabras[2].ini), (0.0, 1.0));
        assert!(0.0 < palabras[1].ini && palabras[1].ini < 1.0, "{palabras:?}");
        // At the end, before the voice stops.
        let palabras = repartir("en dos 1000", &oidas);
        assert!(0.2 < palabras[2].ini && palabras[2].ini < 1.4, "{palabras:?}");
    }

    #[test]
    fn a_translation_is_not_split_into_words() {
        let oidas = dichas(&[("Buenas", 0.0, 0.4), ("tardes", 0.4, 0.8), ("a", 0.8, 0.9)]);
        assert!(repartir("Arratsalde on guztioi", &oidas).is_empty());
        assert!(repartir("Buenas", &[]).is_empty());
        assert!(repartir("", &oidas).is_empty());
    }

    #[test]
    fn a_lone_sign_stays_with_its_word() {
        assert_eq!(fichas("- Hola , mundo !"), ["- Hola ,", "mundo !"]);
        assert!(fichas(" ... ").is_empty());
    }

    fn por_palabras(ini: f64, fin: f64, palabras: &[(&str, f64)]) -> Sub {
        Sub {
            palabras: palabras
                .iter()
                .map(|(texto, ini)| PalabraSub { texto: (*texto).to_owned(), ini: *ini })
                .collect(),
            ..sub(0, ini, fin, "normal")
        }
    }

    #[test]
    fn words_come_up_one_after_another_without_gaps_or_overlaps() {
        let s = por_palabras(1.0, 3.0, &[("Hoy", 1.0), ("a", 1.4), ("la", 1.5), ("plaza", 1.7), ("ya", 2.9)]);
        let vistas = s.apariciones();
        let textos: Vec<&str> = vistas.iter().map(|(_, _, t)| t.as_str()).collect();
        // "a la" is said too fast to read apart, "ya" too near the end.
        assert_eq!(textos, ["Hoy", "a la", "plaza ya"]);
        assert_eq!((vistas[0].0, vistas[2].1), (1.0, 3.0));
        assert!(vistas.windows(2).all(|v| v[0].1 == v[1].0), "{vistas:?}");
        assert!(vistas.iter().all(|(a, b, _)| b - a >= PALABRA_MIN));
        assert!(sub(0, 0.0, 2.0, "normal").apariciones().is_empty());
    }

    #[test]
    fn words_stay_inside_a_caption_whose_times_moved() {
        // It gave its first half second to the one before.
        let s = por_palabras(1.5, 2.5, &[("uno", 1.0), ("dos", 1.3), ("tres", 2.0)]);
        let textos: Vec<String> = s.apariciones().into_iter().map(|(_, _, t)| t).collect();
        assert_eq!(textos, ["uno dos", "tres"]);
        assert_eq!(s.apariciones()[0].0, 1.5);
    }

    #[test]
    fn joined_captions_keep_every_word_or_are_shown_whole() {
        let corto = || vec![
            por_palabras(0.0, 0.5, &[("uno", 0.0)]),
            por_palabras(0.5, 1.0, &[("dos", 0.5)]),
        ];
        let mut subs = corto();
        legibles(&mut subs);
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].apariciones().len(), 2);
        let mut subs = corto();
        subs[1].palabras.clear();
        legibles(&mut subs);
        assert_eq!(subs[0].texto, "s0 s0");
        assert!(subs[0].palabras.is_empty());
    }

    #[test]
    fn only_the_voices_captions_come_up_word_by_word() {
        let palabras = [("Hola", 1.0, 1.4), ("a", 1.4, 1.5), ("todos", 1.6, 2.4)];
        let mut trabajo = Trabajo::default();
        trabajo.analisis.clips.push(ClipAnalisis {
            id: "a".to_owned(),
            duracion: 5.0,
            transcripcion: Some(crate::entrada::Transcripcion {
                palabras: palabras
                    .iter()
                    .enumerate()
                    .map(|(i, (txt, ini, fin))| Palabra {
                        i,
                        ini: *ini,
                        fin: *fin,
                        txt: (*txt).to_owned(),
                        ..Palabra::default()
                    })
                    .collect(),
            }),
            ..ClipAnalisis::default()
        });
        trabajo.inventario.videos.push(crate::entrada::VideoInventario {
            id: "a".to_owned(),
            ruta: "a.mp4".to_owned(),
            duracion: 5.0,
            ..Default::default()
        });
        trabajo.plan.tomas.push(crate::entrada::Toma {
            clip: "a".to_owned(),
            desde: Some(0),
            hasta: Some(2),
            ..Default::default()
        });
        trabajo.plan.subtitulos.push(Subtitulo {
            texto: "Hola a todos".to_owned(),
            desde: Some(0),
            hasta: Some(2),
            ..Subtitulo::default()
        });
        let subs = |trabajo: &Trabajo| construir_linea(trabajo).unwrap().subtitulos;
        let enteros = subs(&trabajo);
        assert!(enteros[0].palabras.is_empty());

        trabajo.plan.subtitulos[0].palabra_a_palabra = true;
        let sueltos = subs(&trabajo);
        // The line is the same; its words start where they are said.
        assert_eq!((sueltos[0].ini, sueltos[0].fin), (enteros[0].ini, enteros[0].fin));
        let tiempos: Vec<f64> = sueltos[0].palabras.iter().map(|p| p.ini).collect();
        assert_eq!(tiempos.len(), 3);
        assert!((tiempos[2] - tiempos[0] - 0.6).abs() < 1e-9, "{tiempos:?}");

        trabajo.plan.subtitulos[0].estilo = Some("clave".to_owned());
        assert!(subs(&trabajo)[0].palabras.is_empty());
    }

    #[test]
    fn a_short_caption_borrows_time_from_the_next() {
        let mut subs = vec![sub(0, 0.0, 0.5, "normal"), sub(1, 0.5, 3.0, "normal")];
        legibles(&mut subs);
        assert!((subs[0].fin - LECTURA_MIN).abs() < 1e-9, "{subs:?}");
        assert!((subs[1].ini - LECTURA_MIN).abs() < 1e-9);
        assert!(subs.iter().all(|s| s.visible() >= LECTURA_MIN - 1e-9));
    }

    #[test]
    fn a_caption_with_no_time_to_borrow_joins_its_neighbour() {
        let mut subs = vec![
            sub(0, 0.0, 0.9, "normal"),
            sub(1, 0.9, 1.2, "enfasis"),
            sub(2, 1.2, 2.1, "normal"),
        ];
        legibles(&mut subs);
        assert_eq!(subs.len(), 2, "{subs:?}");
        assert_eq!(subs[0].texto, "s0");
        assert_eq!((subs[1].indice, subs[1].texto.as_str()), (1, "s1 s2"));
        assert_eq!(subs[1].estilo, "normal");
        assert!(subs.iter().all(|s| s.visible() >= LECTURA_MIN - 1e-9));
    }

    #[test]
    fn a_short_emphasis_shows_its_words_sooner() {
        let corta = sub(0, 0.0, 1.0, "enfasis");
        assert!((corta.retraso() - 0.1).abs() < 1e-9);
        assert!((corta.visible() - LECTURA_MIN).abs() < 1e-9);
        let larga = sub(0, 0.0, 2.0, "enfasis");
        assert_eq!(larga.retraso(), RETRASO_ENFASIS);
        assert_eq!(sub(0, 0.0, 2.0, "normal").retraso(), 0.0);
    }

    #[test]
    fn a_cut_snaps_to_a_close_beat() {
        assert!((al_pulso(0.0, 2.0, 10.0, &[2.3]) - 2.3).abs() < 1e-9);
        assert_eq!(al_pulso(0.0, 2.0, 10.0, &[3.0]), 2.0);
        assert_eq!(al_pulso(0.0, 2.0, 10.0, &[]), 2.0);
    }
}
