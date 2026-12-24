// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! What is said in the material, sentence by sentence: the pieces the
//! voice of a montage is put together from. The AI picks sentences, never
//! word numbers, so a take cannot start or end halfway through one.

use std::collections::HashSet;

use crate::entrada::{ClipAnalisis, Palabra};

/// A silence this long, in seconds, parts two sentences when the
/// transcription writes no full stops at all.
const PAUSA_SIN_PUNTOS: f64 = 0.6;
/// Fewer words than these in common say nothing: "bai", "eskerrik asko".
const PALABRAS_PARECIDO: usize = 4;
/// The share of the shorter sentence's words that the other one has, in
/// the same order, for the two to be the same said twice.
const PARECIDO: f64 = 0.8;

/// One sentence of a clip.
#[derive(Clone, Debug, PartialEq)]
pub struct Frase {
    /// The clip's inventory id.
    pub clip: String,
    /// Its place in the clip, from 1.
    pub n: usize,
    /// Its first word in the clip.
    pub desde: usize,
    /// Its last word in the clip.
    pub hasta: usize,
    /// Where it starts and ends in the source, in seconds.
    pub tramo: (f64, f64),
    /// Its words, as heard.
    pub palabras: Vec<Palabra>,
    /// It may be cut short: the recording begins or ends in the middle.
    pub a_medias: bool,
}

impl Frase {
    /// How the AI names it: `IMG_0045#2`.
    pub fn id(&self) -> String {
        format!("{}#{}", self.clip, self.n)
    }

    /// What it says.
    pub fn texto(&self) -> String {
        self.palabras.iter().map(|p| p.txt.trim()).collect::<Vec<_>>().join(" ")
    }

    /// How long it takes to say, in seconds.
    pub fn duracion(&self) -> f64 {
        (self.tramo.1 - self.tramo.0).max(0.0)
    }

    /// The same words as `otra`, said another time: a second take of it, or
    /// a take that says it and goes on.
    pub fn repite(&self, otra: &Frase) -> bool {
        let (una, otra) = (peladas(&self.palabras), peladas(&otra.palabras));
        let corta = una.len().min(otra.len());
        corta >= PALABRAS_PARECIDO && comunes(&una, &otra) as f64 >= PARECIDO * corta as f64
    }

    /// The words of the clip that `texto` names, to be left out: what
    /// comes first in the sentence when it is there twice, as a false
    /// start is. An error, for the AI to read, when it is not there or the
    /// sentence would be left lame without it.
    pub fn quitar(&self, texto: &str) -> Result<[usize; 2], String> {
        let buscadas: Vec<String> = texto.split_whitespace().map(pelada).filter(|p| !p.is_empty()).collect();
        let dichas: Vec<String> = self.palabras.iter().map(|p| pelada(&p.txt)).collect();
        let largo = buscadas.len();
        let inicios = (0..dichas.len()).filter(|a| largo > 0 && dichas[*a..].starts_with(&buscadas));
        let mut hallada = false;
        for a in inicios {
            hallada = true;
            let b = a + largo - 1;
            if self.sobra(a, b, &dichas) {
                return Ok([self.palabras[a].i, self.palabras[b].i]);
            }
        }
        Err(if hallada {
            format!("quitar «{texto}» deja coja la frase {}; déjala entera o elige otra", self.id())
        } else {
            format!("la frase {} no dice «{texto}»", self.id())
        })
    }

    /// How many words at its end are the ones `siguiente` starts with: a
    /// speaker who goes on in another take picks up the last clause again
    /// ("...una cosa muy útil, a esperar." - "A esperar a que salga el
    /// sol"), and it is to be heard once. None when it is not a clause.
    pub fn solape(&self, siguiente: &Frase) -> usize {
        let pelar = |frase: &Frase| -> Vec<String> { frase.palabras.iter().map(|p| pelada(&p.txt)).collect() };
        let (mias, suyas) = (pelar(self), pelar(siguiente));
        (2..mias.len().saturating_sub(1).min(suyas.len()))
            .rev()
            .find(|k| {
                let a = mias.len() - k;
                mias[a..] == suyas[..*k] && self.corta_tras(a - 1)
            })
            .unwrap_or(0)
    }

    /// The sentence without its last `n` words.
    pub fn sin_final(&self, n: usize) -> Frase {
        let mut frase = self.clone();
        frase.palabras.truncate(self.palabras.len().saturating_sub(n).max(1));
        if let Some(ultima) = frase.palabras.last() {
            frase.hasta = ultima.i;
            frase.tramo.1 = ultima.fin;
        }
        frase
    }

    /// A clause ends at the word at `k`: a comma, or a silence.
    fn corta_tras(&self, k: usize) -> bool {
        self.palabras[k].txt.trim_end().ends_with([',', ';', ':'])
            || self.palabras.get(k + 1).is_some_and(|p| p.ini - self.palabras[k].fin >= PAUSA_SIN_PUNTOS)
    }

    /// Whether the sentence stands without its words `a..=b`: fillers, a
    /// false start said again straight after, or whole clauses before the
    /// last one.
    fn sobra(&self, a: usize, b: usize, dichas: &[String]) -> bool {
        if b + 1 >= self.palabras.len() {
            return false;
        }
        let coletillas = self.palabras[a..=b].iter().all(|p| p.coletilla);
        let repetida = dichas[b + 1..].starts_with(&dichas[a..=b]);
        coletillas || repetida || (self.corta_tras(b) && (a == 0 || self.corta_tras(a - 1)))
    }
}

/// The sentences of a clip, in order; none when nobody speaks in it.
///
/// A sentence ends where the transcription says so, not at a pause: people
/// stop to breathe, or for effect, in the middle of one. Pauses only count
/// when there is not one full stop to go by.
pub fn frases(clip: &ClipAnalisis) -> Vec<Frase> {
    let palabras = clip.transcripcion.as_ref().map_or(&[][..], |t| t.palabras.as_slice());
    let puntuada = palabras.windows(2).any(|par| acaba(&par[0], &par[1])) || palabras.last().is_some_and(cierra);
    let mut frases = Vec::new();
    let mut inicio = 0;
    for k in 0..palabras.len() {
        let siguiente = palabras.get(k + 1);
        let fin = siguiente.is_none_or(|s| {
            if puntuada { acaba(&palabras[k], s) } else { s.ini - palabras[k].fin >= PAUSA_SIN_PUNTOS }
        });
        if !fin {
            continue;
        }
        let suyas = &palabras[inicio..=k];
        let (primera, ultima) = (&suyas[0], &suyas[suyas.len() - 1]);
        let entrecortada = primera.txt.trim_start().starts_with(['…', '.']) && inicio == 0;
        let abierta = puntuada && siguiente.is_none() && !cierra(ultima);
        let colgada = siguiente.is_none() && suspensivos(ultima);
        frases.push(Frase {
            clip: clip.id.clone(),
            n: frases.len() + 1,
            desde: primera.i,
            hasta: ultima.i,
            tramo: (primera.ini, ultima.fin),
            palabras: suyas.to_vec(),
            a_medias: entrecortada || abierta || colgada,
        });
        inicio = k + 1;
    }
    frases
}

/// The word without the quotes and brackets that close after the stop.
fn sin_cierre(palabra: &Palabra) -> &str {
    palabra.txt.trim_end_matches(|c: char| c.is_whitespace() || "\"»”')]".contains(c))
}

/// The word carries a sentence's end.
fn cierra(palabra: &Palabra) -> bool {
    sin_cierre(palabra).ends_with(['.', '?', '!', '…'])
}

fn suspensivos(palabra: &Palabra) -> bool {
    let texto = sin_cierre(palabra);
    texto.ends_with('…') || texto.ends_with("...")
}

/// Whether a sentence ends between `a` and `b`. "Sr. Etxeberria" is one
/// stop too many and a dotted "epe..." often goes on: a stop followed by a
/// small letter is not an end, unless the speaker stops there too.
/// Whisper at times writes the stop at the head of the next word.
fn acaba(a: &Palabra, b: &Palabra) -> bool {
    let b_txt = b.txt.trim_start();
    if b_txt.starts_with('.') && !b_txt.starts_with("..") && b_txt.chars().any(char::is_alphabetic) {
        return true;
    }
    if !cierra(a) || abreviatura(a) {
        return false;
    }
    let minuscula = b_txt.chars().find(|c| c.is_alphabetic()).is_some_and(char::is_lowercase);
    !minuscula || (!suspensivos(a) && b.ini - a.fin >= PAUSA_SIN_PUNTOS)
}

fn abreviatura(palabra: &Palabra) -> bool {
    const ABREVIATURAS: [&str; 9] = ["sr", "sra", "srta", "dr", "dra", "d", "dña", "jn", "and"];
    let texto = palabra.txt.trim();
    texto.ends_with('.') && ABREVIATURAS.contains(&pelada(texto).as_str())
}

/// A word without its case and punctuation.
fn pelada(palabra: &str) -> String {
    palabra.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

fn peladas(palabras: &[Palabra]) -> Vec<String> {
    palabras.iter().map(|p| pelada(&p.txt)).filter(|p| !p.is_empty()).collect()
}

/// How many words two sentences share in the same order.
fn comunes(una: &[String], otra: &[String]) -> usize {
    let mut fila = vec![0; otra.len() + 1];
    for a in una {
        let mut diagonal = 0;
        for (k, b) in otra.iter().enumerate() {
            let arriba = fila[k + 1];
            fila[k + 1] = if a == b { diagonal + 1 } else { arriba.max(fila[k]) };
            diagonal = arriba;
        }
    }
    fila[otra.len()]
}

/// The pairs of `elegidas` that say the same, by their places.
pub fn repetidas(elegidas: &[&Frase]) -> Vec<(usize, usize)> {
    let mut pares = Vec::new();
    let mut vistas = HashSet::new();
    for b in 0..elegidas.len() {
        for a in 0..b {
            if elegidas[a].repite(elegidas[b]) && vistas.insert(b) {
                pares.push((a, b));
            }
        }
    }
    pares
}

#[cfg(test)]
pub(crate) mod pruebas {
    use super::*;
    use crate::entrada::Transcripcion;

    /// A clip that says `texto`, a word every 0.4 s; `|` is a second's
    /// silence and `*` marks the filler before it.
    pub fn clip(id: &str, texto: &str) -> ClipAnalisis {
        let mut ahora = 0.0;
        let mut palabras = Vec::new();
        for trozo in texto.split_whitespace() {
            if trozo == "|" {
                ahora += 1.0;
                continue;
            }
            palabras.push(Palabra {
                i: palabras.len(),
                ini: ahora,
                fin: ahora + 0.35,
                txt: trozo.trim_end_matches('*').to_owned(),
                coletilla: trozo.ends_with('*'),
            });
            ahora += 0.4;
        }
        ClipAnalisis {
            id: id.to_owned(),
            duracion: ahora,
            transcripcion: Some(Transcripcion { palabras }),
            ..ClipAnalisis::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::pruebas::clip;
    use super::*;

    fn textos(texto: &str) -> Vec<String> {
        frases(&clip("A", texto)).iter().map(Frase::texto).collect()
    }

    fn una(texto: &str) -> Frase {
        frases(&clip("A", texto)).remove(0)
    }

    #[test]
    fn a_sentence_ends_at_its_full_stop_and_not_at_a_pause() {
        assert_eq!(
            textos("Aprendí una cosa muy útil, | a esperar. ¿Dónde está? ¡Aquí!"),
            ["Aprendí una cosa muy útil, a esperar.", "¿Dónde está?", "¡Aquí!"]
        );
        assert_eq!(textos("Porque | el futuro se construye."), ["Porque el futuro se construye."]);
        assert_eq!(textos("Hau da «gure herria.» Eta hori."), ["Hau da «gure herria.»", "Eta hori."]);
    }

    #[test]
    fn a_stop_that_ends_nothing_does_not_part_the_sentence() {
        assert_eq!(textos("El Sr. Etxeberria vino. Bien."), ["El Sr. Etxeberria vino.", "Bien."]);
        assert_eq!(textos("Ur hornidura... ikusten duzue. Bai."), ["Ur hornidura... ikusten duzue.", "Bai."]);
        // Whisper's stop at the head of the next word.
        assert_eq!(textos("Arazoak konponduko ditugu .Pabiloi berria."), ["Arazoak konponduko ditugu", ".Pabiloi berria."]);
        // A small letter after a real stop and silence is a new sentence.
        assert_eq!(textos("Uno dos. | tres cuatro."), ["Uno dos.", "tres cuatro."]);
    }

    #[test]
    fn with_no_full_stops_the_pauses_part_it() {
        let dichas = frases(&clip("A", "hoy quiero explicar algo | cómo entiendo el pueblo"));
        assert_eq!(dichas.len(), 2);
        assert_eq!((dichas[1].id().as_str(), dichas[1].desde, dichas[1].hasta), ("A#2", 4, 7));
        assert!(dichas.iter().all(|f| !f.a_medias), "nothing says these are cut");
    }

    #[test]
    fn what_the_recording_cut_is_told() {
        assert!(una("...constante y la de causas.").a_medias);
        assert!(una("Si me permitís, antes de abrir...").a_medias);
        let dichas = frases(&clip("A", "Hola a todos. Y ahora vamos a"));
        assert_eq!(dichas.iter().map(|f| f.a_medias).collect::<Vec<_>>(), [false, true]);
        assert!(frases(&ClipAnalisis::default()).is_empty());
    }

    #[test]
    fn two_takes_of_a_sentence_are_the_same_and_two_sentences_are_not() {
        let larga = una("Y por eso abrimos hoy la puerta de la huerta, vecinas y vecinos.");
        let corta = una("Y por eso abrimos hoy la puerta de la huerta.");
        assert!(larga.repite(&corta) && corta.repite(&larga));
        assert!(!una("¿Dónde está el horno del pan?").repite(&una("¿Y dónde está la fuente grande?")));
        assert!(!una("Eskerrik asko.").repite(&una("Eskerrik asko.")), "too short to tell");
        let otra = una("Los barrios son lo primero.");
        assert_eq!(repetidas(&[&larga, &otra, &corta]), [(0, 2)]);
    }

    #[test]
    fn a_clause_picked_up_again_in_the_next_take_is_heard_once() {
        let una_vez = una("La huerta me enseñó una cosa, a esperar.");
        let sigue = una("A esperar a que salga el sol.");
        assert_eq!(una_vez.solape(&sigue), 2);
        let corta = una_vez.sin_final(2);
        assert_eq!((corta.texto().as_str(), corta.hasta), ("La huerta me enseñó una cosa,", 5));
        assert_eq!(una("Hay que aprender a esperar.").solape(&sigue), 0, "not a clause of its own");
        assert_eq!(una("A esperar.").solape(&sigue), 0, "nothing would be left");
        assert_eq!(sigue.solape(&una_vez), 0);
        assert_eq!(una("Porque | la tarde es larga.").quitar("porque"), Ok([0, 0]));
    }

    #[test]
    fn only_what_is_in_the_way_can_be_left_out() {
        let frase = una("Bueno, pues* el el pan se hace, eh* amasando con calma.");
        assert_eq!(frase.quitar("Bueno,"), Ok([0, 0]));
        assert_eq!(frase.quitar("bueno pues"), Err("quitar «bueno pues» deja coja la frase A#1; déjala entera o elige otra".into()));
        assert_eq!(frase.quitar("pues"), Ok([1, 1]));
        assert_eq!(frase.quitar("el"), Ok([2, 2]), "the false start, not the good one");
        assert_eq!(frase.quitar("eh"), Ok([7, 7]));
        assert!(frase.quitar("amasando con calma").is_err(), "the end of the sentence stays");
        assert!(frase.quitar("se hace").is_err());
        assert_eq!(frase.quitar("mañana"), Err("la frase A#1 no dice «mañana»".into()));
        assert!(frase.quitar(" , ").is_err());
    }
}
