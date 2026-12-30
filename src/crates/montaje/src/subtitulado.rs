// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! A written text laid over a voice as captions, often its translation:
//! what is said parted into numbered stretches, the text into numbered
//! sentences, and, once somebody says which sentence goes over which
//! stretches ([`Colocada`]), the captions. The text is never rewritten.

use std::ops::Range;

use crate::entrada::{ClipAnalisis, Palabra, Subtitulo};

/// A silence this long, in seconds, ends a stretch.
const PAUSA: f64 = 0.6;
/// The most words in a stretch.
const PALABRAS_POR_TRAMO: usize = 12;

/// A few words said in a row.
#[derive(Clone, Debug, PartialEq)]
pub struct Tramo {
    /// The take it is in.
    pub toma: usize,
    /// Its first word in the clip.
    pub desde: usize,
    /// Its last word in the clip.
    pub hasta: usize,
    /// When it starts, in seconds of the clip.
    pub ini: f64,
    /// What it says.
    pub texto: String,
}

/// Where a sentence of the text goes: over the stretches `desde..=hasta`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colocada {
    /// The sentence.
    pub frase: usize,
    /// The first stretch it translates.
    pub desde: usize,
    /// The last one.
    pub hasta: usize,
}

/// What is said in each of `clips`, one take each, in stretches: up to the
/// end of a sentence, a pause or [`PALABRAS_POR_TRAMO`] words.
pub fn tramos(clips: &[&ClipAnalisis]) -> Vec<Tramo> {
    let mut tramos = Vec::new();
    for (toma, clip) in clips.iter().enumerate() {
        let palabras = clip.transcripcion.as_ref().map_or(&[][..], |t| t.palabras.as_slice());
        let mut desde = 0;
        for n in 0..palabras.len() {
            if acaba_tramo(palabras, desde, n) {
                tramos.push(tramo(toma, palabras, desde, n));
                desde = n + 1;
            }
        }
    }
    tramos
}

fn acaba_tramo(palabras: &[Palabra], desde: usize, n: usize) -> bool {
    let Some(siguiente) = palabras.get(n + 1) else {
        return true;
    };
    cierra_frase(&palabras[n].txt)
        || siguiente.ini - palabras[n].fin >= PAUSA
        || n + 1 - desde >= PALABRAS_POR_TRAMO
}

fn tramo(toma: usize, palabras: &[Palabra], desde: usize, hasta: usize) -> Tramo {
    let dichas: Vec<&str> = palabras[desde..=hasta].iter().map(|p| p.txt.trim()).collect();
    Tramo { toma, desde, hasta, ini: palabras[desde].ini, texto: dichas.join(" ") }
}

/// Whether a sentence ends with this word.
fn cierra_frase(palabra: &str) -> bool {
    palabra
        .trim_end_matches(|c: char| c.is_whitespace() || "\"'»”’)".contains(c))
        .ends_with(['.', '?', '!', '…'])
}

/// The sentences of a document's lines, in order, without Markdown's marks.
/// A line never goes on in the next one.
pub fn frases(lineas: &[String]) -> Vec<String> {
    let mut frases = Vec::new();
    for linea in lineas {
        let limpia = linea.trim_start_matches(['#', ' ']).replace("**", "");
        let mut frase: Vec<&str> = Vec::new();
        for palabra in limpia.split_whitespace() {
            // The number of a numbered line ("1.") ends nothing.
            let numero = frase.is_empty() && palabra.trim_end_matches('.').chars().all(|c| c.is_ascii_digit());
            frase.push(palabra);
            if cierra_frase(palabra) && !numero {
                frases.push(std::mem::take(&mut frase).join(" "));
            }
        }
        frases.push(frase.join(" "));
    }
    // A line of signs alone ("---") says nothing.
    frases.retain(|f| f.chars().any(char::is_alphanumeric));
    frases
}

/// The sentences placed over the same stretches, and the words of the clip
/// that are theirs.
struct Bloque {
    tramos: (usize, usize),
    frases: Vec<usize>,
    letras: usize,
    palabras: Option<(usize, usize)>,
}

/// The captions of the `frases` placed, in order: each over the words of
/// its stretches. Sentences sharing stretches share their words by length.
pub fn colocar(frases: &[String], colocadas: &[Colocada], tramos: &[Tramo]) -> Vec<Subtitulo> {
    let mut bloques = bloques(frases, colocadas, tramos);
    repartir_tramos(&mut bloques, tramos);
    let mut subtitulos: Vec<Subtitulo> = Vec::new();
    for bloque in &bloques {
        let textos: Vec<&str> = bloque.frases.iter().map(|n| frases[*n].as_str()).collect();
        let toma = tramos[bloque.tramos.0].toma;
        // With no word left for them, they go with the caption before.
        let (desde, cuantas) = bloque.palabras.map_or((0, 0), |(a, b)| (a, b + 1 - a));
        sobre_palabras(&mut subtitulos, &textos, toma, desde, cuantas);
    }
    subtitulos
}

/// The sentences by the stretches they go over. One that starts before the
/// last one ends starts where it ends: captions follow one another.
fn bloques(frases: &[String], colocadas: &[Colocada], tramos: &[Tramo]) -> Vec<Bloque> {
    let mut bloques: Vec<Bloque> = Vec::new();
    let mut anterior = None;
    for colocada in colocadas {
        let pedidos = (colocada.desde, colocada.hasta);
        let letras = frases[colocada.frase].chars().count();
        if let Some(ultimo) = bloques.last_mut().filter(|_| anterior == Some(pedidos)) {
            ultimo.frases.push(colocada.frase);
            ultimo.letras += letras;
            continue;
        }
        anterior = Some(pedidos);
        let desde = bloques.last().map_or(pedidos.0, |b| pedidos.0.max(b.tramos.1));
        let misma_toma = |n: &usize| tramos[*n].toma == tramos[desde].toma;
        let hasta = (desde..=pedidos.1.max(desde)).take_while(misma_toma).last().unwrap_or(desde);
        bloques.push(Bloque { tramos: (desde, hasta), frases: vec![colocada.frase], letras, palabras: None });
    }
    bloques
}

/// Gives each block the words of its stretches; those of a stretch where
/// one ends and the next begins are parted between them.
fn repartir_tramos(bloques: &mut [Bloque], tramos: &[Tramo]) {
    let mut primero = 0;
    for (n, tramo) in tramos.iter().enumerate() {
        while bloques.get(primero).is_some_and(|b| b.tramos.1 < n) {
            primero += 1;
        }
        let aqui = bloques[primero..].iter().take_while(|b| b.tramos.0 <= n).count();
        let dentro = &mut bloques[primero..primero + aqui];
        // What a block has to say in each of its stretches.
        let pesos: Vec<usize> =
            dentro.iter().map(|b| b.letras / (b.tramos.1 + 1 - b.tramos.0)).collect();
        for (bloque, parte) in dentro.iter_mut().zip(repartir(tramo.hasta + 1 - tramo.desde, &pesos)) {
            if parte.is_empty() {
                continue;
            }
            let (a, b) = (tramo.desde + parte.start, tramo.desde + parte.end - 1);
            bloque.palabras = Some((bloque.palabras.map_or(a, |(inicio, _)| inicio), b));
        }
    }
}

/// `total` things in a row parted by `pesos`: one at least for each while
/// there are enough, and none for the last ones otherwise.
fn repartir(total: usize, pesos: &[usize]) -> Vec<Range<usize>> {
    let cuantos = pesos.len();
    let suma = pesos.iter().map(|p| p.max(&1)).sum::<usize>().max(1);
    let (mut inicio, mut acumulado) = (0, 0);
    (1..=cuantos)
        .map(|n| {
            acumulado += pesos[n - 1].max(1);
            let quedan = cuantos - n;
            let justo = (total * acumulado + suma / 2) / suma;
            let fin = justo.min(total.saturating_sub(quedan)).max(n.min(total)).max(inicio);
            let parte = inicio..fin;
            inicio = fin;
            parte
        })
        .collect()
}

/// Adds a caption for each of `textos` over the `cuantas` words from
/// `desde`, parted by length. A text left with no word joins the caption
/// before it.
fn sobre_palabras(subtitulos: &mut Vec<Subtitulo>, textos: &[&str], toma: usize, desde: usize, cuantas: usize) {
    let pesos: Vec<usize> = textos.iter().map(|t| t.chars().count()).collect();
    for (texto, parte) in textos.iter().zip(repartir(cuantas, &pesos)) {
        match subtitulos.last_mut() {
            Some(anterior) if parte.is_empty() => {
                anterior.texto = format!("{} {texto}", anterior.texto);
            }
            _ => subtitulos.push(Subtitulo {
                texto: (*texto).to_owned(),
                toma,
                desde: Some(desde + parte.start),
                hasta: Some(desde + parte.end.max(parte.start + 1) - 1),
                estilo: Some("normal".to_owned()),
                posicion: Some("abajo".to_owned()),
                ..Subtitulo::default()
            }),
        }
    }
}

/// The captions with the ones longer than `max_letras` cut into several,
/// each over its share of the words. Titles and piles are left whole.
pub fn partir(subtitulos: Vec<Subtitulo>, max_letras: usize) -> Vec<Subtitulo> {
    let mut partidos = Vec::new();
    for sub in subtitulos {
        let suelto = sub.estilo.as_deref() != Some("clave") && sub.apilar.is_none();
        let (Some(desde), Some(hasta), true) = (sub.desde, sub.hasta, suelto) else {
            partidos.push(sub);
            continue;
        };
        let lineas = cortar(&sub.texto, max_letras);
        let pesos: Vec<usize> = lineas.iter().map(|l| l.chars().count()).collect();
        let mut trozos: Vec<Subtitulo> = Vec::new();
        for (linea, parte) in lineas.into_iter().zip(repartir((hasta + 1).saturating_sub(desde), &pesos)) {
            match trozos.last_mut() {
                Some(anterior) if parte.is_empty() => anterior.texto = format!("{} {linea}", anterior.texto),
                _ => trozos.push(Subtitulo {
                    texto: linea,
                    desde: Some(desde + parte.start),
                    hasta: Some(desde + parte.end.max(parte.start + 1) - 1),
                    ..sub.clone()
                }),
            }
        }
        partidos.extend(trozos);
    }
    partidos
}

/// `texto` cut between words into pieces of at most `max` letters, of much
/// the same length, and at a comma rather than anywhere when one is near.
fn cortar(texto: &str, max: usize) -> Vec<String> {
    let total = texto.trim().chars().count();
    if total <= max {
        return vec![texto.trim().to_owned()];
    }
    // Even pieces of what is left, with a word's room to spare.
    let tope_de = |quedan: usize| (quedan.div_ceil(quedan.div_ceil(max).max(1)) + 8).min(max);
    let mut tope = tope_de(total);
    let mut piezas = Vec::new();
    let mut pieza = String::new();
    let mut quedan = total;
    for palabra in texto.split_whitespace() {
        let largo = palabra.chars().count();
        let llevo = pieza.chars().count();
        if llevo > 0 && llevo + 1 + largo > tope {
            piezas.push(std::mem::take(&mut pieza));
            tope = tope_de(quedan);
        }
        if !pieza.is_empty() {
            pieza.push(' ');
        }
        pieza.push_str(palabra);
        quedan = quedan.saturating_sub(largo + 1);
        let respira = palabra.ends_with([',', ';', ':', '.', '?', '!', '…']);
        if respira && pieza.chars().count() * 2 >= tope && quedan * 3 >= tope {
            piezas.push(std::mem::take(&mut pieza));
            tope = tope_de(quedan);
        }
    }
    if !pieza.is_empty() {
        piezas.push(pieza);
    }
    piezas
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entrada::Transcripcion;

    fn clip(texto: &str) -> ClipAnalisis {
        let palabras = texto
            .split(' ')
            .enumerate()
            .map(|(i, txt)| Palabra {
                i,
                ini: i as f64 * 0.5,
                fin: i as f64 * 0.5 + 0.4,
                txt: txt.to_owned(),
                coletilla: false,
            })
            .collect();
        ClipAnalisis { transcripcion: Some(Transcripcion { palabras }), ..ClipAnalisis::default() }
    }

    fn textos(frases: &[&str]) -> Vec<String> {
        frases.iter().map(|f| (*f).to_owned()).collect()
    }

    fn puestos(subs: &[Subtitulo]) -> Vec<(&str, usize, usize)> {
        subs.iter().map(|s| (s.texto.as_str(), s.desde.unwrap(), s.hasta.unwrap())).collect()
    }

    #[test]
    fn the_voice_is_parted_at_sentences_pauses_and_length() {
        let mut uno = clip("Arratsalde on, lagunok! Gaur hemen gaude eta");
        let palabras = &mut uno.transcripcion.as_mut().unwrap().palabras;
        for p in &mut palabras[5..] {
            p.ini += 4.0;
            p.fin += 4.0;
        }
        let dos = clip(&["bat"; 15].join(" "));
        let tramos = tramos(&[&uno, &dos]);
        let cortes: Vec<(usize, usize, usize)> = tramos.iter().map(|t| (t.toma, t.desde, t.hasta)).collect();
        assert_eq!(cortes, [(0, 0, 2), (0, 3, 4), (0, 5, 6), (1, 0, 11), (1, 12, 14)]);
        assert_eq!(tramos[0].texto, "Arratsalde on, lagunok!");
    }

    #[test]
    fn a_document_is_read_by_sentences_without_its_marks() {
        let lineas = textos(&["## 1. BARRIOS", "**Hola.** ¿Qué tal? Seguimos", "---", "¡Gora!"]);
        assert_eq!(frases(&lineas), ["1. BARRIOS", "Hola.", "¿Qué tal?", "Seguimos", "¡Gora!"]);
    }

    #[test]
    fn sentences_go_over_the_words_they_translate() {
        let clip = clip("a b c d. e f g h. i j k l.");
        let tramos = tramos(&[&clip]);
        let frases = textos(&["uno", "dos", "tres", "sin decir", "cuatro"]);
        let colocadas = [
            Colocada { frase: 0, desde: 0, hasta: 0 },
            // Two over the same stretch share it, half each.
            Colocada { frase: 1, desde: 1, hasta: 1 },
            Colocada { frase: 2, desde: 1, hasta: 1 },
            Colocada { frase: 4, desde: 2, hasta: 2 },
        ];
        let subs = colocar(&frases, &colocadas, &tramos);
        assert_eq!(puestos(&subs), [("uno", 0, 3), ("dos", 4, 5), ("tres", 6, 7), ("cuatro", 8, 11)]);
    }

    #[test]
    fn captions_never_overlap_nor_go_back_nor_leave_their_take() {
        let (uno, dos) = (clip("a b c d. e f g h."), clip("i j k l."));
        let tramos = tramos(&[&uno, &dos]);
        let frases = textos(&["primera", "segunda", "tercera"]);
        let colocadas = [
            Colocada { frase: 0, desde: 0, hasta: 1 },
            Colocada { frase: 1, desde: 0, hasta: 2 },
            Colocada { frase: 2, desde: 2, hasta: 2 },
        ];
        let subs = colocar(&frases, &colocadas, &tramos);
        assert_eq!(puestos(&subs), [("primera", 0, 4), ("segunda", 5, 7), ("tercera", 0, 3)]);
        assert_eq!(subs.iter().map(|s| s.toma).collect::<Vec<_>>(), [0, 0, 1]);
    }

    #[test]
    fn a_text_with_no_word_to_go_over_is_not_lost() {
        let clip = clip("bai.");
        let colocadas = [0, 1].map(|frase| Colocada { frase, desde: 0, hasta: 0 });
        let subs = colocar(&textos(&["Sí.", "Claro."]), &colocadas, &tramos(&[&clip]));
        assert_eq!(puestos(&subs), [("Sí. Claro.", 0, 0)]);
    }

    #[test]
    fn a_long_caption_is_cut_into_even_ones_and_keeps_every_word() {
        let texto = "Porque el mar nos enseñó a mirar el cielo, a guardar las redes, a salir con los barcos de los \
                     vecinos y a saber que nadie vuelve antes";
        let sub = Subtitulo { texto: texto.into(), desde: Some(10), hasta: Some(29), ..Subtitulo::default() };
        let subs = partir(vec![sub], 60);
        assert!(subs.len() > 1 && subs.iter().all(|s| s.texto.chars().count() <= 60), "{subs:?}");
        assert!(subs.iter().all(|s| s.texto.chars().count() >= 20), "{subs:?}");
        assert_eq!(subs.iter().map(|s| s.texto.as_str()).collect::<Vec<_>>().join(" "), texto);
        assert_eq!((subs[0].desde, subs[subs.len() - 1].hasta), (Some(10), Some(29)));
        assert!(subs.windows(2).all(|par| par[0].hasta.unwrap() + 1 == par[1].desde.unwrap()));
    }

    #[test]
    fn shares_cover_everything_once() {
        for (total, pesos) in [(10, vec![1, 1, 8]), (3, vec![5, 5, 5]), (1, vec![4, 4]), (7, vec![100, 1, 1]), (0, vec![1])] {
            let partes = repartir(total, &pesos);
            assert_eq!(partes.iter().map(Range::len).sum::<usize>(), total, "{partes:?}");
            assert!(partes.windows(2).all(|p| p[0].end == p[1].start), "{partes:?}");
            assert!(total < pesos.len() || partes.iter().all(|p| !p.is_empty()), "{partes:?}");
        }
    }
}
