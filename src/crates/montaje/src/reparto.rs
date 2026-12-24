// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! Which picture is seen while each thing is said.
//!
//! The voice is parted into stretches a shot long ([`tramos`]). The AI only
//! says how well each clip or still would go with each of them; which ones
//! are used, and where the person speaking is seen, is worked out here
//! ([`repartir`]), looking at the whole montage at once. The team's editor
//! covers in runs: a few short shots, one after another, over one idea,
//! then back to the person for what matters. A planner deciding shot by
//! shot scatters them instead, or repeats them, or forgets them.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::entrada::{Palabra, Plan};
use crate::linea::Linea;
use crate::receta::Receta;

/// A stretch of the voice a shot can cover, whole.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tramo {
    /// The take it belongs to, and its first word there.
    pub toma: usize,
    /// Index of that word in the clip.
    pub palabra: usize,
    /// Start on the timeline, in seconds.
    pub t: f64,
    /// Until the next stretch starts, or the take ends.
    pub dur: f64,
    /// What is said meanwhile.
    pub texto: String,
    /// A sentence starts with it.
    pub empieza_frase: bool,
    /// The person is not to be seen here: a voice over whose picture is
    /// not worth showing.
    pub tapar: bool,
}

/// A clip or still that could be seen over a stretch.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Opcion {
    /// Its inventory id.
    pub clip: String,
    /// How well it goes with what is said: 3 shows just that, 2 is about
    /// the same, 1 only keeps company.
    pub encaje: u8,
    /// Where in the source to start.
    pub desde_seg: f64,
    /// How long it can be on screen; endless for a still. Not kept with the
    /// rest: JSON has no word for endless, and the analysis says it again.
    #[serde(skip)]
    pub disponible: f64,
    /// What is said and what is seen, in the AI's words.
    pub motivo: String,
}

/// What the AI thinks of a stretch.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Valoracion {
    /// It is worth seeing the person say it.
    pub cara: bool,
    /// What could cover it.
    pub opciones: Vec<Opcion>,
}

/// How the shots are to be spread.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Medidas {
    /// The share of the voice that may be covered, 0 to 1.
    pub tope: f64,
    /// The person is not seen for longer than this without a shot, when
    /// there is one that fits.
    pub max_cara: f64,
}

impl Medidas {
    /// As the recipe asks.
    pub fn de(receta: &Receta) -> Self {
        Self { tope: receta.recursos.clamp(0.0, 1.0), max_cara: receta.max_cara.max(1.0) }
    }
}

/// Shorter than this, the person coming back is a flicker, not a look.
const CARA_MIN: f64 = 1.2;
/// What an opening and a farewell need for the viewer to know who speaks.
const SALUDO: f64 = 2.0;
/// More shots than these in a run lose the person who speaks.
const TANDA_MAX: usize = 5;
/// How many half-made montages are kept of those that stand alike
/// ([`Paso::situacion`]): the best, and some that used other clips.
const IGUALES: usize = 4;

/// Parts the voice of `plan`, laid out as `linea`, into stretches of about
/// the length `receta` wants its shots, at the ends of what is said where
/// there are any. `palabras` gives a clip's words.
pub fn tramos<'a>(
    plan: &Plan,
    linea: &Linea,
    receta: &Receta,
    palabras: impl Fn(&str) -> &'a [Palabra],
) -> Vec<Tramo> {
    let mut tramos = Vec::new();
    for (k, toma) in plan.tomas.iter().enumerate().filter(|(_, toma)| !toma.es_plano()) {
        let (Some(desde), Some(hasta)) = (toma.desde, toma.hasta) else {
            continue;
        };
        let piezas: Vec<_> = linea.trozos.iter().filter(|trozo| trozo.toma == k).collect();
        let Some(fin) = piezas.last().map(|p| p.t + p.fin - p.ini) else {
            continue;
        };
        let dichas: Vec<(&Palabra, f64)> = palabras(&toma.clip)
            .iter()
            .filter(|p| (desde..=hasta).contains(&p.i))
            .filter(|p| !toma.quitar.iter().any(|[a, b]| (*a..=*b).contains(&p.i)))
            .filter_map(|p| {
                let pieza = piezas.iter().find(|z| z.ini <= p.ini && p.ini <= z.fin)?;
                Some((p, pieza.t + p.ini - pieza.ini))
            })
            .collect();
        // The first shot of a take starts with it, not with its first word:
        // a sliver of the person would show in between.
        let inicio = piezas[0].t;
        let cuando = |n: usize| if n == 0 { inicio } else { dichas.get(n).map_or(fin, |(_, t)| *t) };
        for (a, b) in partir(&dichas, cuando, receta.plano) {
            let suyas = &dichas[a..b];
            tramos.push(Tramo {
                toma: k,
                palabra: suyas[0].0.i,
                t: cuando(a),
                dur: cuando(b) - cuando(a),
                texto: suyas.iter().map(|(p, _)| p.txt.trim()).collect::<Vec<_>>().join(" "),
                empieza_frase: a == 0 || acaba_frase(dichas[a - 1].0),
                tapar: toma.solo_audio,
            });
        }
    }
    tramos
}

fn acaba_frase(p: &Palabra) -> bool {
    p.txt.trim_end_matches(|c: char| c.is_whitespace() || "\"»”)".contains(c)).ends_with(['.', '?', '!', '…'])
}

/// Where to part the words of a take, as ranges of them: the cheapest way
/// of having shots of a good length that change where a sentence or a
/// clause does.
fn partir(dichas: &[(&Palabra, f64)], cuando: impl Fn(usize) -> f64, plano: [f64; 2]) -> Vec<(usize, usize)> {
    let total = dichas.len();
    // The recipe's shortest is what the AI is told; the editor goes below
    // it when a clause is short.
    let (corto, largo) = (plano[0] * 0.7, plano[1].max(plano[0]) + 0.6);
    // Nearer the shortest: the editor's middle shot lasts 1.4 to 1.8 s.
    let ideal = plano[0] + (plano[1] - plano[0]).max(0.0) * 0.3;
    let coste = |a: usize, b: usize| {
        let dur = cuando(b) - cuando(a);
        let fuera = (corto - dur).max(dur - largo).max(0.0);
        let corte = if b == total || acaba_frase(dichas[b - 1].0) {
            0.0
        } else if dichas[b - 1].0.txt.trim_end().ends_with([',', ';', ':']) || dichas[b].0.ini - dichas[b - 1].0.fin > 0.3 {
            0.15
        } else {
            0.7
        };
        ((dur - ideal) / ideal).powi(2) + fuera * 4.0 + corte
    };
    let mut mejor = vec![(f64::INFINITY, 0); total + 1];
    mejor[0] = (0.0, 0);
    for b in 1..=total {
        for a in 0..b {
            let suma = mejor[a].0 + coste(a, b);
            if suma < mejor[b].0 {
                mejor[b] = (suma, a);
            }
        }
    }
    let mut cortes = Vec::new();
    let mut b = total;
    while b > 0 {
        let a = mejor[b].1;
        cortes.push((a, b));
        b = a;
    }
    cortes.reverse();
    cortes
}

/// A montage decided up to some stretch.
#[derive(Clone, Default)]
struct Parcial {
    paso: Paso,
    /// For each stretch, which of its options covers it.
    elegidas: Vec<Option<usize>>,
    usados: HashSet<String>,
}

/// Where a half-made montage stands: all that tells how it can go on,
/// but for the clips it used.
#[derive(Clone, Copy, Default)]
struct Paso {
    valor: f64,
    tapado: f64,
    /// Seconds the person has been in sight, and shots since they were.
    cara: f64,
    tanda: usize,
}

/// Chooses what is seen over each stretch: one of its options, or none for
/// the person who speaks. No clip is seen twice, no more is covered than
/// `medidas` allows, and the person opens and closes the montage.
pub fn repartir(tramos: &[Tramo], valoraciones: &[Valoracion], medidas: Medidas) -> Vec<Option<usize>> {
    let total: f64 = tramos.iter().map(|t| t.dur).sum();
    let tope = medidas.tope * total;
    let vacia = Valoracion::default();
    let mut parciales = vec![Parcial::default()];
    let mut antes = 0.0;
    for (n, tramo) in tramos.iter().enumerate() {
        let valoracion = valoraciones.get(n).unwrap_or(&vacia);
        let quedan = total - antes;
        let presenta = !tramo.tapar && (antes < SALUDO.min(total / 4.0) || quedan <= SALUDO.max(tramo.dur + 0.01));
        // Which half-made montage goes on, how, and where that leaves it.
        let mut pasos: Vec<(usize, Option<usize>, Paso)> = Vec::new();
        for (cual, parcial) in parciales.iter().enumerate() {
            pasos.push((cual, None, parcial.paso.con_cara(tramo, valoracion, medidas)));
            if presenta {
                continue;
            }
            for (k, opcion) in valoracion.opciones.iter().enumerate() {
                let cabe = tramo.tapar || parcial.paso.tapado + tramo.dur <= tope + 0.05;
                // A shot that runs out a blink early is stretched by no one.
                let llega = opcion.disponible + 0.05 >= tramo.dur;
                if opcion.encaje > 0 && cabe && llega && !parcial.usados.contains(&opcion.clip) {
                    pasos.push((cual, Some(k), parcial.paso.con_plano(opcion, tramo, valoracion)));
                }
            }
        }
        pasos.sort_by(|a, b| b.2.valor.total_cmp(&a.2.valor));
        // The best are weighed against the ones that stand alike, not
        // against all: the ones that cover early are ahead of the ones that
        // keep shots for the end, and would push them out.
        let mut iguales: HashMap<[u64; 3], usize> = HashMap::new();
        pasos.retain(|(_, _, paso)| {
            let cuantos = iguales.entry(paso.situacion()).or_default();
            *cuantos += 1;
            *cuantos <= IGUALES
        });
        parciales = pasos
            .into_iter()
            .map(|(cual, elegida, paso)| {
                let mut sigue = Parcial { paso, ..parciales[cual].clone() };
                sigue.elegidas.push(elegida);
                sigue.usados.extend(elegida.map(|k| valoracion.opciones[k].clip.clone()));
                sigue
            })
            .collect();
        antes += tramo.dur;
    }
    let mejor = parciales.into_iter().max_by(|a, b| a.paso.valor.total_cmp(&b.paso.valor));
    mejor.map(|parcial| parcial.elegidas).unwrap_or_default()
}

impl Paso {
    /// Alike in this, two montages can go on the same way.
    fn situacion(&self) -> [u64; 3] {
        [(self.tapado * 2.0) as u64, self.cara.min(15.0) as u64, self.tanda.min(TANDA_MAX) as u64]
    }

    fn con_cara(mut self, tramo: &Tramo, valoracion: &Valoracion, medidas: Medidas) -> Self {
        if tramo.tapar {
            // Black, or whatever the camera caught: anything is better.
            self.valor -= 6.0;
            return self;
        }
        if valoracion.cara {
            self.valor += 1.5;
        }
        // Coming back in the middle of a sentence is a jolt.
        if self.tanda > 0 && !tramo.empieza_frase {
            self.valor -= 0.4;
        }
        self.cara += tramo.dur;
        self.valor -= (self.cara - medidas.max_cara).max(0.0).min(tramo.dur) * 1.2;
        self.tanda = 0;
        self
    }

    fn con_plano(mut self, opcion: &Opcion, tramo: &Tramo, valoracion: &Valoracion) -> Self {
        self.tapado += tramo.dur;
        self.valor += match opcion.encaje {
            1 => 0.3,
            2 => 1.6,
            _ => 2.8,
        };
        if tramo.tapar {
            return self;
        }
        if valoracion.cara {
            self.valor -= 1.5;
        }
        if self.tanda == 0 {
            // Leaving the person costs, so that shots come in runs, and more
            // when they were hardly back.
            self.valor -= if self.cara < CARA_MIN { 3.0 } else { 1.2 };
            if !tramo.empieza_frase {
                self.valor -= 0.2;
            }
        }
        if self.tanda >= TANDA_MAX {
            self.valor -= 1.5;
        }
        self.tanda += 1;
        self.cara = 0.0;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entrada::Toma;
    use crate::linea::Trozo;

    const MEDIDAS: Medidas = Medidas { tope: 0.5, max_cara: 6.0 };

    fn palabras(texto: &str) -> Vec<Palabra> {
        let dichas = texto.split(' ').enumerate();
        dichas
            .map(|(i, txt)| Palabra {
                i,
                ini: 1.0 + i as f64 * 0.4,
                fin: 1.35 + i as f64 * 0.4,
                txt: txt.to_owned(),
                coletilla: false,
            })
            .collect()
    }

    fn partida(texto: &str, solo_audio: bool) -> Vec<Tramo> {
        let dichas = palabras(texto);
        let toma = Toma { clip: "A".into(), desde: Some(0), hasta: Some(dichas.len() - 1), solo_audio, ..Toma::default() };
        let plan = Plan { tomas: vec![Toma { desde_seg: Some(0.0), ..Toma::default() }, toma], ..Plan::default() };
        let trozo = Trozo {
            clip: "A".into(),
            ruta: String::new(),
            ini: 0.9,
            fin: 1.4 + (dichas.len() - 1) as f64 * 0.4,
            t: 5.0,
            toma: 1,
            plano: false,
            imagen: false,
            audio: None,
            solo_audio,
            efecto: None,
        };
        let linea = Linea { trozos: vec![trozo], ..Linea::default() };
        tramos(&plan, &linea, &Receta { plano: [1.5, 2.5], ..Receta::default() }, |_| &dichas)
    }

    /// `n` stretches of two seconds, each its own sentence.
    fn seguidos(n: usize) -> Vec<Tramo> {
        (0..n)
            .map(|k| Tramo {
                toma: 0,
                palabra: k,
                t: k as f64 * 2.0,
                dur: 2.0,
                texto: String::new(),
                empieza_frase: true,
                tapar: false,
            })
            .collect()
    }

    fn opcion(clip: &str, encaje: u8) -> Opcion {
        Opcion { clip: clip.into(), encaje, disponible: 9.0, ..Opcion::default() }
    }

    fn con(opciones: Vec<Opcion>) -> Valoracion {
        Valoracion { cara: false, opciones }
    }

    /// What is seen, a letter per stretch: `.` for the person.
    fn visto(elegidas: &[Option<usize>]) -> String {
        elegidas.iter().map(|e| if e.is_some() { 'X' } else { '.' }).collect()
    }

    #[test]
    fn the_voice_is_parted_where_what_is_said_is() {
        let tramos = partida("Abrimos la huerta el lunes, traed agua y sombrero. Habrá pan y queso para todos.", false);
        let textos: Vec<&str> = tramos.iter().map(|t| t.texto.as_str()).collect();
        assert_eq!(textos, ["Abrimos la huerta el lunes,", "traed agua y sombrero.", "Habrá pan y queso para todos."]);
        assert_eq!(tramos.iter().map(|t| t.empieza_frase).collect::<Vec<_>>(), [true, false, true]);
        assert_eq!((tramos[0].toma, tramos[0].t), (1, 5.0), "from the take's start, not its first word");
        assert_eq!(tramos[1].palabra, 5);
        for par in tramos.windows(2) {
            assert!((par[0].t + par[0].dur - par[1].t).abs() < 1e-9, "one ends where the next starts");
        }
    }

    #[test]
    fn a_long_sentence_without_commas_is_parted_too() {
        let tramos = partida(&vec!["bla"; 30].join(" "), false);
        assert!(tramos.iter().all(|t| (1.0..=3.2).contains(&t.dur)), "{tramos:?}");
    }

    #[test]
    fn shots_come_in_runs_between_the_opening_and_the_farewell() {
        let tramos = seguidos(12);
        let valoraciones: Vec<Valoracion> = (0..12).map(|k| con(vec![opcion(&format!("c{k}"), 2)])).collect();
        let elegidas = repartir(&tramos, &valoraciones, MEDIDAS);
        let visto = visto(&elegidas);
        assert_eq!(visto.matches('X').count(), 6, "half of it, as the recipe allows: {visto}");
        assert!(visto.starts_with('.') && visto.ends_with('.'), "{visto}");
        assert!(!visto.contains("...."), "no more than six seconds of face: {visto}");
        assert!(visto.split('.').filter(|t| !t.is_empty()).count() <= 3, "runs, not one here and one there: {visto}");
    }

    #[test]
    fn a_long_montage_keeps_shots_for_its_end() {
        let tramos = seguidos(40);
        let valoraciones: Vec<Valoracion> = (0..40)
            .map(|k| con((0..3).map(|m| opcion(&format!("c{k}_{m}"), if m == 0 && k % 5 == 0 { 3 } else { 2 })).collect()))
            .collect();
        let visto = visto(&repartir(&tramos, &valoraciones, MEDIDAS));
        assert_eq!(visto.matches('X').count(), 20, "{visto}");
        assert!(!visto.contains("...."), "{visto}");
    }

    #[test]
    fn a_clip_is_seen_once_and_where_it_fits_best() {
        let tramos = seguidos(6);
        let mut valoraciones = vec![Valoracion::default(); 6];
        valoraciones[1] = con(vec![opcion("pan", 1), opcion("horno", 2)]);
        valoraciones[2] = con(vec![opcion("pan", 3)]);
        valoraciones[3] = con(vec![opcion("pan", 2)]);
        let elegidas = repartir(&tramos, &valoraciones, MEDIDAS);
        assert_eq!(elegidas, [None, Some(1), Some(0), None, None, None]);
    }

    #[test]
    fn what_only_keeps_company_does_not_cover_the_person_alone() {
        let tramos = seguidos(3);
        let visto_con = |valoracion: Valoracion| {
            visto(&repartir(&tramos, &[Valoracion::default(), valoracion, Valoracion::default()], MEDIDAS))
        };
        assert_eq!(visto_con(con(vec![opcion("pan", 3)])), ".X.");
        assert_eq!(visto_con(con(vec![opcion("cielo", 1)])), "...");
        // Nor does one cover what the person has to be seen saying.
        assert_eq!(visto_con(Valoracion { cara: true, opciones: vec![opcion("pan", 2)] }), "...");
        // Nor a clip that ends before the stretch does.
        assert_eq!(visto_con(con(vec![Opcion { disponible: 1.0, ..opcion("pan", 3) }])), "...");
    }

    #[test]
    fn ten_seconds_of_face_are_broken_with_whatever_there_is() {
        let mut valoraciones = vec![Valoracion::default(); 5];
        valoraciones[2] = con(vec![opcion("cielo", 1)]);
        assert_eq!(visto(&repartir(&seguidos(5), &valoraciones, MEDIDAS)), "..X..");
    }

    #[test]
    fn a_voice_over_is_covered_whole_whatever_the_limit() {
        let mut tramos = seguidos(6);
        for tramo in &mut tramos[1..5] {
            tramo.tapar = true;
        }
        let valoraciones: Vec<Valoracion> = (0..6).map(|k| con(vec![opcion(&format!("c{k}"), 1)])).collect();
        assert_eq!(visto(&repartir(&tramos, &valoraciones, MEDIDAS)), ".XXXX.");
        assert!(partida("Una dos tres cuatro cinco.", true).iter().all(|t| t.tapar));
        assert!(repartir(&[], &[], MEDIDAS).is_empty());
    }
}
