//! Recipes: what kind of video a montage is. The engine's four fixed
//! templates become recipes the team can copy, edit and add to - plain
//! instructions for the AI plus the few choices that are better as buttons
//! than as prose (frame, length, pace, captions, music).
//!
//! A recipe is a JSON file; the four built in are always there.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::Error;
use crate::entrada::{Ritmo, Subtitulo, Trabajo};
use crate::proyecto::Formato;

/// What a montage does with captions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModoSubtitulos {
    /// The captions document, word for word, when there is one; from the
    /// voice otherwise.
    #[default]
    Documento,
    /// Written from what is said: transcription cut into lines.
    Voz,
    /// Only a title and key words.
    Claves,
    /// No captions.
    Ninguno,
}

impl ModoSubtitulos {
    /// What the mode means for a video captioned whole ([`Receta::integro`]):
    /// nobody picks key phrases of it, so all it says is captioned.
    pub fn para_entero(self) -> ModoSubtitulos {
        match self {
            ModoSubtitulos::Claves => ModoSubtitulos::Documento,
            otro => otro,
        }
    }
}

/// The letters that fit in two lines of a wide frame, and of an upright or
/// square one. Words do not fill a line to its end: with twice a line's
/// letters many captions took three.
const DOS_LINEAS: (usize, usize) = (70, 30);

/// Where a montage's music comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModoMusica {
    /// None.
    Ninguna,
    /// Only music brought with the material.
    #[default]
    Material,
    /// The brand kit's music when the material has none.
    Kit,
}

/// How a shot of another shape fills a frame far wider than itself, such
/// as a vertical phone video in a square or 16:9 frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Encuadre {
    /// Whole, over a blurred copy of itself filling the sides.
    #[default]
    FondoBorroso,
    /// Cut above and below to cover the frame, keeping the face in it.
    Llenar,
}

/// How captions come up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Aparicion {
    /// Each line whole, for as long as it is said.
    #[default]
    Linea,
    /// Each word on its own, when it is said. Titles and piled lines stay
    /// whole, and so does a line that is not what the voice says (a
    /// translation): it has no word times to follow.
    Palabra,
}

/// A kind of video.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Receta {
    /// File name and handle, `[a-z0-9_]`.
    pub id: String,
    /// What the team calls it.
    pub nombre: String,
    /// One line for the recipe's card.
    pub descripcion: String,
    /// Rules for the AI in plain words: what goes first, what to cut, what
    /// to show. Wins over the general rules where they disagree.
    pub instrucciones: String,
    /// Main frame: "vertical", "16x9" or "1x1".
    pub formato: String,
    /// Other frames made from the same plan.
    pub formatos_extra: Vec<String>,
    /// Target length in seconds, shortest and longest.
    pub duracion: Option<[f64; 2]>,
    /// What to do with captions.
    pub subtitulos: ModoSubtitulos,
    /// Whether captions come up line by line or word by word.
    pub aparicion: Aparicion,
    /// Where the music comes from.
    pub musica: ModoMusica,
    /// Music level under the voice.
    pub volumen_musica: f64,
    /// Share of the time B-roll covers the speaker, `0..=1`.
    pub recursos: f64,
    /// Length of each piece of B-roll or shot, shortest and longest.
    pub plano: [f64; 2],
    /// Longest stretch of a face talking without B-roll, in seconds.
    pub max_cara: f64,
    /// Share of caption lines in emphasis.
    pub enfasis: f64,
    /// How tight the cuts are.
    pub ritmo: Ritmo,
    /// Emphasised captions flash one word huge before they show. Off
    /// unless asked for: the word is on screen twice.
    pub gigante: bool,
    /// How shots of another shape fill the frame.
    pub encuadre: Encuadre,
    /// The videos go whole, one after another, and only captions are added:
    /// nothing is chosen, cut or covered ([`crate::plan::subtitular`]).
    pub integro: bool,
}

impl Default for Receta {
    fn default() -> Self {
        Receta {
            id: String::new(),
            nombre: String::new(),
            descripcion: String::new(),
            instrucciones: String::new(),
            formato: "vertical".to_owned(),
            formatos_extra: Vec::new(),
            duracion: None,
            subtitulos: ModoSubtitulos::Documento,
            aparicion: Aparicion::Linea,
            musica: ModoMusica::Material,
            volumen_musica: 0.16,
            recursos: 0.5,
            plano: [1.5, 2.5],
            max_cara: 6.0,
            enfasis: 0.33,
            ritmo: Ritmo::Natural,
            gigante: false,
            encuadre: Encuadre::FondoBorroso,
            integro: false,
        }
    }
}

impl Receta {
    /// Whether the captions are cut for a wide frame, made in `formatos`:
    /// the main one tells, but a video only captioned is read in all of
    /// them, and a square one has no room for a wide one's lines.
    pub fn para_ancho(&self, formatos: &[Formato]) -> bool {
        if self.integro {
            formatos.iter().all(|f| f.ancho > f.alto)
        } else {
            formatos.first().is_some_and(Formato::horizontal)
        }
    }
}

/// The id of the recipe that is not one: the AI looks at the material and
/// picks the kind of video itself.
pub const AUTOMATICA: &str = "automatica";

/// "Automático", first in the list: the AI chooses among the others.
pub fn automatica() -> Receta {
    Receta {
        id: AUTOMATICA.to_owned(),
        nombre: "Automático".to_owned(),
        descripcion: "La IA mira el material y elige el tipo de vídeo.".to_owned(),
        ..Receta::default()
    }
}

/// The rules for an automatic request: every recipe, by id, with its
/// rules, and the order to pick one and say which in "plantilla". Not the
/// ones that only caption: that is asked for, never guessed.
pub fn reglas_eleccion(candidatas: &[Receta]) -> String {
    let mut reglas = vec![
        "## Tipo de vídeo: elígelo tú".to_owned(),
        "Mira el material (qué se dice, cuántas personas hablan, si hay música o acto, si hay guion) y elige          UNA de estas recetas, la que mejor encaje. Escribe su id exacto en \"plantilla\" y sigue solo sus reglas."
            .to_owned(),
    ];
    for receta in candidatas.iter().filter(|r| r.id != AUTOMATICA && !r.integro) {
        reglas.push(format!(
            "
### id \"{}\": {} — {}
{}",
            receta.id,
            receta.nombre,
            receta.descripcion,
            receta.reglas()
        ));
    }
    reglas.join(
        "
",
    )
}

/// The recipe the AI chose for an automatic request, by the id it wrote
/// in the plan; None when it named none of them.
pub fn elegida<'a>(candidatas: &'a [Receta], plantilla: &str) -> Option<&'a Receta> {
    let plantilla = plantilla.trim();
    candidatas
        .iter()
        .find(|r| r.id != AUTOMATICA && !r.integro && r.id == plantilla)
}

impl Receta {
    /// Whether this is the AI-chooses one.
    pub fn es_automatica(&self) -> bool {
        self.id == AUTOMATICA
    }

    /// The recipe's choices as rules for the AI, after its own
    /// instructions.
    pub fn reglas(&self) -> String {
        let mut reglas = vec![format!("## Receta: {}", self.nombre)];
        if !self.instrucciones.trim().is_empty() {
            reglas.push(self.instrucciones.trim().to_owned());
        }
        if let Some([corta, larga]) = self.duracion {
            reglas.push(format!(
                "- Duración total: entre {corta:.0} y {larga:.0} s."
            ));
        }
        reglas.push(format!(
            "- Recursos: como mucho el {:.0} % del tiempo, de {:.1} a {:.1} s cada uno. Es un tope, no una meta: solo los que enseñan lo que se dice. Si los hay, intenta que no pasen más de {:.0} s seguidos de persona hablando.",
            self.recursos * 100.0,
            self.plano[0],
            self.plano[1],
            self.max_cara
        ));
        reglas.push(
            match self.subtitulos {
                ModoSubtitulos::Documento => {
                    "- Subtítulos: si hay documento de subtítulos, úsalo tal cual y completa en su idioma lo que diga la voz y el documento no tenga; si no, subtitula lo que se dice."
                }
                ModoSubtitulos::Voz => {
                    "- Subtítulos: NO los escribas; se generan solos de la voz. Deja \"subtitulos\" vacío salvo títulos."
                }
                ModoSubtitulos::Claves => {
                    "- Subtítulos: solo un título al principio y las palabras clave cuando se mencionan (estilo \"clave\")."
                }
                ModoSubtitulos::Ninguno => "- Subtítulos: ninguno. Deja \"subtitulos\" vacío.",
            }
            .to_owned(),
        );
        if matches!(
            self.subtitulos,
            ModoSubtitulos::Documento | ModoSubtitulos::Voz
        ) {
            reglas.push(format!(
                "- Énfasis: aprox. 1 de cada {:.0} líneas.",
                (1.0 / self.enfasis.max(0.05)).round()
            ));
            if self.gigante {
                reglas.push(
                    "- Palabra gigante: en cada \"enfasis\" pon en \"destello\" UNA palabra corta y potente de esa línea, que sale enorme un instante antes que ella."
                        .to_owned(),
                );
            }
        }
        if self.aparicion == Aparicion::Palabra && self.subtitulos == ModoSubtitulos::Documento {
            reglas.push(
                "- Los subtítulos salen palabra a palabra al ritmo de la voz: ancla cada uno, con \"desde\" y \"hasta\", a las palabras exactas que dice."
                    .to_owned(),
            );
        }
        reglas.push(
            match self.musica {
                ModoMusica::Ninguna => "- Música: ninguna.".to_owned(),
                ModoMusica::Material => format!(
                    "- Música: solo si viene en el material, a volumen {:.2}.",
                    self.volumen_musica
                ),
                ModoMusica::Kit => format!(
                    "- Música: la del material o, si no hay, la del kit de marca (\"clip\": \"musica_kit\"), a volumen {:.2}.",
                    self.volumen_musica
                ),
            },
        );
        reglas.join("\n")
    }
}

/// The four templates the engine started with, as recipes, and the one that
/// only captions.
pub fn de_serie() -> Vec<Receta> {
    vec![
        Receta {
            id: "mensaje_a_camara".to_owned(),
            nombre: "Mensaje a cámara".to_owned(),
            descripcion: "Una persona habla a cámara; los recursos cubren la imagen mientras se oye su voz.".to_owned(),
            instrucciones: "- Subtítulos completos.".to_owned(),
            ..Receta::default()
        },
        Receta {
            id: "voz_en_off".to_owned(),
            nombre: "Voz en off".to_owned(),
            descripcion: "Presentación a cámara y voz en off grabada aparte, cubierta de recursos.".to_owned(),
            instrucciones: "\
- Una persona presenta a cámara al principio y despide al final; en medio suena una voz en off grabada aparte (clip largo cuya imagen es negra o no sirve): márcala con \"solo_audio\": true.
- Toda la voz en off queda cubierta por recursos encadenados sin huecos (2-3 s cada uno, anclados con toma/palabra). Fotos o planos antiguos con \"efecto\": \"bn\".
- Las palabras clave, apiladas hacia arriba (\"apilar\" + \"apilar_hacia\": \"arriba\").".to_owned(),
            subtitulos: ModoSubtitulos::Claves,
            recursos: 0.9,
            plano: [2.0, 3.0],
            ..Receta::default()
        },
        Receta {
            id: "entrevista".to_owned(),
            nombre: "Entrevista".to_owned(),
            descripcion: "Preguntas y respuestas: las preguntas salen como texto, las respuestas recortadas.".to_owned(),
            instrucciones: "\
- Dos o más personas: quien pregunta y quien responde. Lo importante son las respuestas.
- Cada pregunta aparece como subtítulo \"clave\" arriba (\"posicion\": \"arriba\") al empezar su respuesta; la voz de quien pregunta solo se deja si es corta y clara.
- Respuestas recortadas a lo esencial, en el orden del guion si lo hay.".to_owned(),
            ..Receta::default()
        },
        Receta {
            id: "resumen_acto".to_owned(),
            nombre: "Resumen de un acto".to_owned(),
            descripcion: "Planos del acto al ritmo de la música, con alguna frase destacada.".to_owned(),
            instrucciones: "\
- No hay un discurso que seguir: el vídeo es una secuencia de planos (tomas SIN palabras, con desde_seg y dur) al ritmo de la música, eligiendo los mejores momentos.
- Si no hay música, monta igual con \"audio\": \"ambiente\".
- Estructura: 1-2 planos generales para situar, luego detalles y gente, y un final con el plano más potente.
- Puedes intercalar 1-3 frases cortas con voz si dicen algo potente; con subtítulo.
- Título al principio sobre el primer plano (estilo \"clave\"). No repitas planos.".to_owned(),
            duracion: Some([20.0, 45.0]),
            subtitulos: ModoSubtitulos::Claves,
            musica: ModoMusica::Kit,
            volumen_musica: 0.75,
            recursos: 1.0,
            plano: [1.5, 3.0],
            ..Receta::default()
        },
        Receta {
            id: "subtitular".to_owned(),
            nombre: "Subtitular (vídeo entero)".to_owned(),
            descripcion: "El vídeo tal cual, sin cortes ni imágenes encima; solo se le ponen los subtítulos: los del documento, aunque sea una traducción, o los de la voz.".to_owned(),
            formato: "16x9".to_owned(),
            musica: ModoMusica::Ninguna,
            recursos: 0.0,
            integro: true,
            ..Receta::default()
        },
    ]
}

/// The built-in recipes and the team's own from `carpeta` (one JSON file
/// each); a file with a built-in's id replaces it.
pub fn cargar(carpeta: &Path) -> Vec<Receta> {
    let mut recetas = de_serie();
    let Ok(entradas) = std::fs::read_dir(carpeta) else {
        return recetas;
    };
    let mut propias: Vec<Receta> = entradas
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .filter_map(|p| serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok())
        .collect();
    propias.sort_by(|a: &Receta, b| a.nombre.cmp(&b.nombre));
    for receta in propias {
        match recetas.iter_mut().find(|r| r.id == receta.id) {
            Some(hueco) => *hueco = receta,
            None => recetas.push(receta),
        }
    }
    recetas
}

/// Writes a recipe to `carpeta/<id>.json`.
pub fn guardar(carpeta: &Path, receta: &Receta) -> Result<(), Error> {
    std::fs::create_dir_all(carpeta).map_err(|e| Error::Escribir(carpeta.into(), e))?;
    let ruta = carpeta.join(format!("{}.json", receta.id));
    let texto = serde_json::to_string_pretty(receta).expect("a recipe always serialises");
    std::fs::write(&ruta, texto).map_err(|e| Error::Escribir(ruta, e))
}

/// The recipe's caption choice applied to a plan: none clears them, the
/// B-roll that hung from one staying where it was; from the voice writes
/// them for every word the plan's own captions - the titles the AI may
/// place - do not cover. They go after the plan's, so a caption's index
/// still means what it means in the plan; the timeline sorts them. Whether
/// they come up word by word is the recipe's too.
pub fn aplicar(trabajo: &mut Trabajo, receta: &Receta, max_letras: usize) {
    trabajo.ritmo = receta.ritmo;
    let entero = trabajo.plan.entero();
    match if entero { receta.subtitulos.para_entero() } else { receta.subtitulos } {
        ModoSubtitulos::Ninguno => {
            soltar_recursos(trabajo);
            trabajo.plan.subtitulos.clear();
        }
        ModoSubtitulos::Voz => {
            let voz = subtitulos_de_la_voz(trabajo, max_letras);
            trabajo.plan.subtitulos.extend(voz);
        }
        // No document to take them from.
        ModoSubtitulos::Documento if entero && trabajo.plan.subtitulos.is_empty() => {
            trabajo.plan.subtitulos = subtitulos_de_la_voz(trabajo, max_letras);
        }
        // The plan has each sentence of the document whole: two lines at
        // most, which is fewer letters in an upright or square frame.
        ModoSubtitulos::Documento if entero => {
            let enteros = std::mem::take(&mut trabajo.plan.subtitulos);
            trabajo.plan.subtitulos = crate::subtitulado::partir(enteros, if max_letras < 42 { DOS_LINEAS.1 } else { DOS_LINEAS.0 });
        }
        _ => {}
    }
    for sub in &mut trabajo.plan.subtitulos {
        sub.palabra_a_palabra = receta.aparicion == Aparicion::Palabra;
    }
}

/// Anchors to its take every piece of B-roll that covers a caption, for as
/// long as the caption's words last: the captions are about to go. One
/// over a caption the plan does not have is left for the timeline to refuse.
fn soltar_recursos(trabajo: &mut Trabajo) {
    let Trabajo { plan, analisis, .. } = trabajo;
    for recurso in &mut plan.recursos {
        let Some(sub) = recurso.subtitulo.and_then(|n| plan.subtitulos.get(n)) else {
            continue;
        };
        let palabras = plan
            .tomas
            .get(sub.toma)
            .and_then(|toma| analisis.clips.iter().find(|c| c.id == toma.clip))
            .and_then(|c| c.transcripcion.as_ref())
            .map(|t| t.palabras.as_slice())
            .unwrap_or_default();
        let dichas = sub
            .desde
            .and_then(|n| palabras.get(n))
            .zip(sub.hasta.and_then(|n| palabras.get(n)))
            .map(|(a, b)| b.fin - a.ini);
        recurso.subtitulo = None;
        recurso.toma = Some(sub.toma);
        recurso.palabra = sub.desde;
        recurso.seg = sub.seg;
        recurso.dur = Some(dichas.or(sub.dur).unwrap_or(2.0).clamp(1.2, 3.0));
    }
}

/// Whether a word is only a hesitation, a sound no caption shows. The
/// fillers the analysis marks are more than these: "este", "pues" or
/// "vale" are often what the sentence says ("este año"), so they are the
/// AI's to cut, not the captions' to lose.
fn titubeo(palabra: &crate::entrada::Palabra) -> bool {
    let sonido: String = palabra
        .txt
        .chars()
        .filter(|c| c.is_alphabetic())
        .flat_map(char::to_lowercase)
        .collect();
    palabra.coletilla && matches!(sonido.as_str(), "eh" | "ehm" | "em" | "eeh" | "mm")
}

/// Captions written from what each take says: the kept words, cut into
/// lines at sentence ends, pauses, a length in letters or three seconds.
/// Hesitations ([`titubeo`]) are left out of the text, and words a caption
/// of the plan covers are left to it.
pub fn subtitulos_de_la_voz(trabajo: &Trabajo, max_letras: usize) -> Vec<Subtitulo> {
    let mut subs = Vec::new();
    for (k, toma) in trabajo.plan.tomas.iter().enumerate() {
        if toma.es_plano() {
            continue;
        }
        let Some(palabras) = trabajo
            .analisis
            .clips
            .iter()
            .find(|c| c.id == toma.clip)
            .and_then(|c| c.transcripcion.as_ref())
            .map(|t| &t.palabras)
        else {
            continue;
        };
        let (desde, hasta) = (toma.desde.unwrap_or(0), toma.hasta.unwrap_or(0));
        let fuera = |i: usize| toma.quitar.iter().any(|[a, b]| (*a..=*b).contains(&i));
        let cubiertas: Vec<(usize, usize)> = trabajo
            .plan
            .subtitulos
            .iter()
            .filter(|s| s.toma == k)
            .filter_map(|s| Some((s.desde?, s.hasta?)))
            .collect();
        let cubierta = |n: usize| cubiertas.iter().any(|(a, b)| (*a..=*b).contains(&n));
        // (position, word) of what is kept.
        let kept: Vec<(usize, &crate::entrada::Palabra)> = palabras
            .iter()
            .enumerate()
            .skip(desde)
            .take((hasta + 1).saturating_sub(desde))
            .filter(|(n, p)| !fuera(p.i) && !cubierta(*n))
            .collect();
        let mut linea: Vec<(usize, &crate::entrada::Palabra)> = Vec::new();
        let cerrar = |linea: &mut Vec<(usize, &crate::entrada::Palabra)>,
                      subs: &mut Vec<Subtitulo>| {
            let texto = linea
                .iter()
                .filter(|(_, p)| !titubeo(p))
                .map(|(_, p)| p.txt.trim())
                .filter(|t| !t.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if let (Some((primera, _)), Some((ultima, _))) = (linea.first(), linea.last())
                && !texto.is_empty()
            {
                subs.push(Subtitulo {
                    texto,
                    toma: k,
                    desde: Some(*primera),
                    hasta: Some(*ultima),
                    estilo: Some("normal".to_owned()),
                    ..Subtitulo::default()
                });
            }
            linea.clear();
        };
        for (n, p) in kept {
            if let Some((m, ant)) = linea.last() {
                let letras: usize = linea
                    .iter()
                    .map(|(_, p)| p.txt.trim().chars().count() + 1)
                    .sum();
                let fin_frase = ant.txt.trim_end().ends_with(['.', '?', '!', ':', ';']);
                let pausa = p.ini - ant.fin > 0.6;
                let larga = letras + p.txt.trim().chars().count() > max_letras;
                let lenta = p.fin - linea[0].1.ini > 3.0;
                // Never across a title: a line's end is its last word's.
                let titulo = (*m..n).any(cubierta);
                if fin_frase || pausa || larga || lenta || titulo {
                    cerrar(&mut linea, &mut subs);
                }
            }
            linea.push((n, p));
        }
        cerrar(&mut linea, &mut subs);
    }
    subs
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entrada::{ClipAnalisis, Palabra, Toma, Transcripcion};

    fn trabajo(palabras: &[(&str, f64, f64)]) -> Trabajo {
        let mut t = Trabajo::default();
        t.analisis.clips.push(ClipAnalisis {
            id: "a".to_owned(),
            duracion: 30.0,
            transcripcion: Some(Transcripcion {
                palabras: palabras
                    .iter()
                    .enumerate()
                    .map(|(i, (txt, ini, fin))| Palabra {
                        i,
                        ini: *ini,
                        fin: *fin,
                        txt: (*txt).to_owned(),
                        coletilla: matches!(*txt, "eh," | "este" | "vale,"),
                    })
                    .collect(),
            }),
            encuadre: None,
            voz: None,
            nivel: None,
            uso: None,
        });
        t.plan.tomas.push(Toma {
            clip: "a".to_owned(),
            desde: Some(0),
            hasta: Some(palabras.len() - 1),
            ..Toma::default()
        });
        t
    }

    #[test]
    fn lines_break_at_sentence_ends_and_pauses() {
        let t = trabajo(&[
            ("Hola", 0.0, 0.3),
            ("a", 0.35, 0.4),
            ("todos.", 0.45, 0.8),
            ("eh,", 0.9, 1.0),
            ("Hoy", 1.1, 1.3),
            ("empezamos", 2.5, 3.0),
        ]);
        let subs = subtitulos_de_la_voz(&t, 32);
        let textos: Vec<&str> = subs.iter().map(|s| s.texto.as_str()).collect();
        assert_eq!(textos, ["Hola a todos.", "Hoy", "empezamos"]);
        assert_eq!((subs[1].desde, subs[1].hasta), (Some(3), Some(4)));
    }

    #[test]
    fn only_hesitations_are_left_out_of_a_caption() {
        let t = trabajo(&[
            ("Vale,", 0.0, 0.2),
            ("vale,", 0.2, 0.4),
            ("eh,", 0.4, 0.6),
            ("este", 0.6, 0.8),
            ("año", 0.8, 1.0),
        ]);
        assert_eq!(subtitulos_de_la_voz(&t, 32)[0].texto, "Vale, vale, este año");
    }

    #[test]
    fn a_title_keeps_its_index_and_the_voice_fills_the_rest() {
        let mut t = trabajo(&[
            ("Kaixo", 0.0, 0.3),
            ("denoi.", 0.3, 0.6),
            ("Gaur", 0.7, 1.0),
            ("hasiko", 1.0, 1.3),
            ("gara", 1.3, 1.6),
        ]);
        t.plan.subtitulos.push(Subtitulo {
            texto: "TÍTULO".to_owned(),
            desde: Some(2),
            hasta: Some(2),
            estilo: Some("clave".to_owned()),
            ..Subtitulo::default()
        });
        let voz = Receta { subtitulos: ModoSubtitulos::Voz, ..Receta::default() };
        aplicar(&mut t, &voz, 32);
        let textos: Vec<&str> = t.plan.subtitulos.iter().map(|s| s.texto.as_str()).collect();
        assert_eq!(textos, ["TÍTULO", "Kaixo denoi.", "hasiko gara"]);
    }

    #[test]
    fn without_captions_the_b_roll_over_one_stays_where_it_was() {
        let mut t = trabajo(&[("Hola", 0.0, 0.3), ("a", 1.0, 1.2), ("todos", 1.3, 2.6)]);
        t.plan.subtitulos.push(Subtitulo {
            texto: "a todos".to_owned(),
            desde: Some(1),
            hasta: Some(2),
            ..Subtitulo::default()
        });
        t.plan.recursos.push(crate::entrada::Recurso {
            clip: "b".to_owned(),
            subtitulo: Some(0),
            ..Default::default()
        });
        let ninguno = Receta { subtitulos: ModoSubtitulos::Ninguno, ..Receta::default() };
        aplicar(&mut t, &ninguno, 32);
        let r = &t.plan.recursos[0];
        assert_eq!((r.subtitulo, r.toma, r.palabra), (None, Some(0), Some(1)));
        assert!((r.dur.unwrap() - 1.6).abs() < 1e-9);
    }

    #[test]
    fn none_clears_and_voice_fills_an_empty_plan() {
        let mut t = trabajo(&[("Hola", 0.0, 0.3)]);
        let voz = Receta {
            subtitulos: ModoSubtitulos::Voz,
            ..Receta::default()
        };
        aplicar(&mut t, &voz, 32);
        assert_eq!(t.plan.subtitulos.len(), 1);
        let ninguno = Receta {
            subtitulos: ModoSubtitulos::Ninguno,
            ..Receta::default()
        };
        aplicar(&mut t, &ninguno, 32);
        assert!(t.plan.subtitulos.is_empty());
    }

    #[test]
    fn word_by_word_is_the_recipes_choice_and_lines_the_default() {
        let palabras = [("Kaixo", 0.0, 0.4), ("denoi.", 0.4, 0.9)];
        let voz = Receta { subtitulos: ModoSubtitulos::Voz, ..Receta::default() };
        let mut t = trabajo(&palabras);
        aplicar(&mut t, &voz, 32);
        assert!(t.plan.subtitulos.iter().all(|s| !s.palabra_a_palabra));
        assert!(!voz.reglas().contains("palabra a palabra"));

        let mut t = trabajo(&palabras);
        aplicar(&mut t, &Receta { aparicion: Aparicion::Palabra, ..voz }, 32);
        assert_eq!(t.plan.subtitulos.len(), 1);
        assert!(t.plan.subtitulos[0].palabra_a_palabra);
    }

    #[test]
    fn a_recipe_saved_before_the_choice_shows_whole_lines() {
        let vieja: Receta = serde_json::from_str(r#"{"id": "x", "nombre": "X"}"#).unwrap();
        assert_eq!(vieja.aparicion, Aparicion::Linea);
        let nueva: Receta =
            serde_json::from_str(r#"{"id": "x", "aparicion": "palabra"}"#).unwrap();
        assert_eq!(nueva.aparicion, Aparicion::Palabra);
        assert!(nueva.reglas().contains("palabra a palabra"));
    }

    #[test]
    fn built_ins_round_trip_as_json() {
        for receta in de_serie() {
            let texto = serde_json::to_string(&receta).unwrap();
            assert_eq!(serde_json::from_str::<Receta>(&texto).unwrap(), receta);
            assert!(receta.reglas().contains(&receta.nombre));
        }
    }

    #[test]
    fn automatic_lists_every_recipe_and_reads_back_the_choice() {
        let recetas: Vec<Receta> = std::iter::once(automatica()).chain(de_serie()).collect();
        let reglas = reglas_eleccion(&recetas);
        for receta in de_serie().into_iter().filter(|r| !r.integro) {
            assert!(
                reglas.contains(&format!("id \"{}\"", receta.id)),
                "{reglas}"
            );
        }
        assert!(!reglas.contains(AUTOMATICA) && !reglas.contains("subtitular"));
        assert_eq!(elegida(&recetas, "subtitular"), None);
        let primera = &de_serie()[0];
        assert_eq!(
            elegida(&recetas, &format!(" {} ", primera.id)),
            Some(primera)
        );
        assert_eq!(elegida(&recetas, AUTOMATICA), None);
        assert_eq!(elegida(&recetas, "otra"), None);
    }
}
