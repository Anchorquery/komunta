//! What the montage engine leaves in a job folder: the inventory of the
//! files, the analysis of each one and the AI's plan. Only the fields the
//! timeline needs are read; everything else in those files is ignored.

use std::path::Path;

use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::Error;

/// `ia/plan.json`: which takes, in what order, and what goes over them.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Plan {
    /// The recipe it was made with; for an automatic request, the one the
    /// AI chose.
    pub plantilla: String,
    /// The voice line, in order.
    pub tomas: Vec<Toma>,
    /// On-screen captions.
    pub subtitulos: Vec<Subtitulo>,
    /// B-roll laid over the voice line.
    pub recursos: Vec<Recurso>,
    /// Background music, when the plan has one.
    pub musica: Option<Musica>,
    /// What the AI left for a person to look at: a part of the script
    /// with no recording, a caption it wrote itself, a doubt.
    pub notas: Vec<String>,
}

/// A take: either words `desde..=hasta` of a transcribed clip, or a shot of
/// `dur` seconds from `desde_seg` (a clip without speech, or a still).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Toma {
    /// Inventory id of the video or image.
    pub clip: String,
    /// First word kept.
    pub desde: Option<usize>,
    /// Last word kept.
    pub hasta: Option<usize>,
    /// The clip is shown whole, from its first frame to its last, pauses
    /// and all: only what `quitar` names is cut out of it.
    pub entera: bool,
    /// Inclusive word ranges cut out of the take.
    pub quitar: Vec<[usize; 2]>,
    /// Shot start in the source, in seconds.
    pub desde_seg: Option<f64>,
    /// Shot length in seconds.
    pub dur: Option<f64>,
    /// Whether the shot's cut may snap to the music's beat.
    pub al_ritmo: Option<bool>,
    /// What a shot sounds like: "silencio" or "ambiente".
    pub audio: Option<String>,
    /// The take is only heard; its picture is covered.
    pub solo_audio: bool,
    /// Look over the picture: "bn" is black and white.
    pub efecto: Option<String>,
}

impl Toma {
    /// A take without words, cut by seconds.
    pub fn es_plano(&self) -> bool {
        self.desde_seg.is_some() && self.desde.is_none()
    }
}

impl Plan {
    /// A plan that only captions: its videos go whole.
    pub fn entero(&self) -> bool {
        self.tomas.iter().any(|toma| toma.entera)
    }
}

/// A caption over words of a take, or over a span of a shot.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Subtitulo {
    /// The words shown.
    pub texto: String,
    /// The take it belongs to.
    pub toma: usize,
    /// First word it covers.
    pub desde: Option<usize>,
    /// Last word it covers.
    pub hasta: Option<usize>,
    /// Start inside a shot, in seconds.
    pub seg: Option<f64>,
    /// Length inside a shot, in seconds.
    pub dur: Option<f64>,
    /// "normal", "enfasis" or "clave".
    pub estilo: Option<String>,
    /// "auto", "arriba", "centro" or "abajo".
    pub posicion: Option<String>,
    /// Consecutive captions with the same group pile up on screen until
    /// the last one ends (lists).
    pub apilar: Option<serde_json::Value>,
    /// "arriba" when each new line of a pile goes above the last.
    pub apilar_hacia: Option<String>,
    /// For an emphasised caption, the one word shown huge behind it.
    pub destello: Option<String>,
    /// "ia" when the AI wrote the line itself rather than take it from
    /// the captions document.
    pub origen: Option<String>,
    /// Its words come up one by one as they are said, rather than the line
    /// whole; the recipe sets it, not the plan.
    #[serde(skip)]
    pub palabra_a_palabra: bool,
}

impl Subtitulo {
    /// Whether the AI wrote it: it said so in "origen".
    pub fn de_la_ia(&self) -> bool {
        self.origen
            .as_deref()
            .is_some_and(|o| o.trim().eq_ignore_ascii_case("ia"))
    }
}

/// A piece of B-roll, anchored to a caption, to a word of a take or to a
/// second of a take.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Recurso {
    /// Inventory id of the video or image.
    pub clip: String,
    /// Caption it covers.
    pub subtitulo: Option<usize>,
    /// Take it is anchored to.
    pub toma: Option<usize>,
    /// Word of that take it starts on.
    pub palabra: Option<usize>,
    /// Second of that take it starts on.
    pub seg: Option<f64>,
    /// Length in seconds.
    pub dur: Option<f64>,
    /// Where in the source it starts.
    pub desde_seg: Option<f64>,
    /// What is said there and what the picture shows of it, in the AI's
    /// words: why it covers the speaker.
    pub motivo: Option<String>,
    /// Look over the picture: "bn" is black and white.
    pub efecto: Option<String>,
    /// Hand-drawn mark over it ("circulo", "corazon", "subrayado").
    pub garabato: Option<String>,
    /// Where the mark goes, as fractions of the frame.
    pub garabato_pos: Option<[f64; 2]>,
}

/// Background music chosen by the plan.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Musica {
    /// Audio id from the analysis (or "musica_kit").
    pub clip: Option<String>,
    /// Gain under the voice.
    pub volumen: Option<f64>,
    /// Where in the track it starts.
    pub desde_seg: Option<f64>,
}

/// `analisis.json`.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Analisis {
    /// One per video.
    pub clips: Vec<ClipAnalisis>,
    /// One per still.
    pub imagenes: Vec<ImagenAnalisis>,
    /// One per audio file.
    pub audios: Vec<AudioAnalisis>,
}

/// What the analysis learned about a video.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ClipAnalisis {
    /// Inventory id.
    pub id: String,
    /// Seconds.
    pub duracion: f64,
    /// Speech, word by word, when there is any.
    pub transcripcion: Option<Transcripcion>,
    /// Centre of the main face, as fractions of the picture.
    pub encuadre: Option<Encuadre>,
    /// Where the voice detector hears speech, `[start, end]` in seconds:
    /// it knows better than the transcription where a last word ends.
    pub voz: Option<Vec<[f64; 2]>>,
    /// How loud its voice is, when it was measured.
    pub nivel: Option<Nivel>,
    /// What the AI that watched it says it is good for.
    #[serde(rename = "descripcion", deserialize_with = "uso_descrito")]
    pub uso: Option<String>,
}

/// The "uso" of a description - toma_a_camara, recurso or no_usar - none
/// when nobody described it.
fn uso_descrito<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Option<String>, D::Error> {
    let descripcion = serde_json::Value::deserialize(de)?;
    Ok(descripcion["uso"].as_str().map(str::to_owned))
}

/// How loud a take's voice is.
#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Nivel {
    /// Integrated loudness, in LUFS.
    pub lufs: f64,
    /// The highest peak, in dBFS.
    pub pico_db: f64,
}

/// A clip's speech.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Transcripcion {
    /// Every word, in order; `i` is its index.
    pub palabras: Vec<Palabra>,
}

/// One transcribed word.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Palabra {
    /// Index in the clip.
    pub i: usize,
    /// Start in the source, in seconds.
    pub ini: f64,
    /// End in the source, in seconds.
    pub fin: f64,
    /// The word as heard.
    pub txt: String,
    /// A filler ("eh", "pues") the analysis spotted.
    pub coletilla: bool,
}

/// Face centre, fractions of the picture.
#[derive(Clone, Copy, Debug, Default, Deserialize)]
pub struct Encuadre {
    /// Across.
    pub cx: f64,
    /// Down.
    pub cy: f64,
}

/// What the analysis learned about a still.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ImagenAnalisis {
    /// Inventory id.
    pub id: String,
    /// Faces as `[x, y, w, h]` fractions of the picture.
    pub caras: Vec<[f64; 4]>,
    /// What the AI that saw it says it is good for.
    #[serde(rename = "descripcion", deserialize_with = "uso_descrito")]
    pub uso: Option<String>,
}

/// What the analysis learned about an audio file.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct AudioAnalisis {
    /// Inventory id.
    pub id: String,
    /// Path, for audio that is not in the inventory (the kit's music).
    pub ruta: Option<String>,
    /// Seconds.
    pub duracion: Option<f64>,
    /// Beat times in seconds.
    pub pulsos: Vec<f64>,
}

/// `inventario.json`.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Inventario {
    /// Every usable video.
    pub videos: Vec<VideoInventario>,
    /// Every usable still.
    pub imagenes: Vec<ImagenInventario>,
    /// Every usable audio file.
    pub audios: Vec<AudioInventario>,
    /// The script and the captions documents, line by line.
    pub documentos: Vec<Documento>,
    /// Files of the material that could not be used.
    pub descartados: Vec<Descartado>,
}

/// A document of the material, read into lines.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Documento {
    /// Its name, without the extension.
    pub id: String,
    /// "guion" or "subtitulos".
    pub rol: String,
    /// Its paragraphs, in order.
    pub lineas: Vec<String>,
}

/// A file set aside, and why.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Descartado {
    /// Its name, without the folder.
    pub archivo: String,
    /// Why it was set aside.
    pub motivo: String,
}

/// A video as probed (width and height already turned for rotation).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct VideoInventario {
    /// Id the plan uses.
    pub id: String,
    /// Absolute path.
    pub ruta: String,
    /// Seconds.
    pub duracion: f64,
    /// Displayed width.
    pub ancho: u32,
    /// Displayed height.
    pub alto: u32,
    /// Frames per second.
    pub fps: f64,
    /// Whether it carries sound.
    pub audio: Option<bool>,
}

/// A still.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ImagenInventario {
    /// Id the plan uses.
    pub id: String,
    /// Absolute path.
    pub ruta: String,
    /// Width with EXIF orientation applied.
    pub ancho: u32,
    /// Height with EXIF orientation applied.
    pub alto: u32,
}

/// An audio file.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct AudioInventario {
    /// Id the plan uses.
    pub id: String,
    /// Absolute path.
    pub ruta: String,
    /// Seconds.
    pub duracion: Option<f64>,
}

/// The three files of a job folder.
#[derive(Clone, Debug, Default)]
pub struct Trabajo {
    /// `ia/plan.json`.
    pub plan: Plan,
    /// `analisis.json`.
    pub analisis: Analisis,
    /// `inventario.json`.
    pub inventario: Inventario,
    /// How tight the cuts are; the recipe sets it.
    pub ritmo: Ritmo,
}

/// How tight a montage cuts the pauses of what is said.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ritmo {
    /// The speaker's own breathing room: only long pauses are squeezed.
    #[default]
    Natural,
    /// Social-media pace: every pause is squeezed short.
    Agil,
}

impl Trabajo {
    /// The frame rate of the video a captioning plan shows whole, which its
    /// montage keeps; None for any other plan.
    pub fn cadencia(&self) -> Option<u32> {
        let toma = self.plan.tomas.first().filter(|_| self.plan.entero())?;
        let video = self.inventario.videos.iter().find(|v| v.id == toma.clip)?;
        let fps = video.fps.round();
        (1.0..=120.0).contains(&fps).then_some(fps as u32)
    }

    /// Whether the AI wrote caption `s` in place of the captions document:
    /// the material has one, and the AI said so or the line is in none of
    /// its lines (case, punctuation and spacing aside). With no document
    /// every caption is the AI's, and none is singled out.
    pub fn subtitulo_de_la_ia(&self, s: &Subtitulo) -> bool {
        let lineas: Vec<String> = self
            .inventario
            .documentos
            .iter()
            .filter(|d| d.rol == "subtitulos")
            .flat_map(|d| d.lineas.iter().map(|l| palabras(l)))
            .filter(|l| !l.is_empty())
            .collect();
        if lineas.is_empty() {
            return false;
        }
        if s.de_la_ia() {
            return true;
        }
        let texto = palabras(&s.texto);
        !texto.is_empty()
            && !lineas
                .iter()
                .any(|l| l.contains(texto.as_str()) || texto.contains(l.as_str()))
    }

    /// Reads a job folder as the engine leaves it.
    pub fn leer(carpeta: &Path) -> Result<Trabajo, Error> {
        Ok(Trabajo {
            plan: leer_json(&carpeta.join("ia").join("plan.json"))?,
            analisis: leer_json(&carpeta.join("analisis.json"))?,
            inventario: leer_json(&carpeta.join("inventario.json"))?,
            ritmo: Ritmo::default(),
        })
    }
}

/// A line's words in lower case, one space apart: what two writings of
/// the same caption share.
fn palabras(texto: &str) -> String {
    texto
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn leer_json<T: DeserializeOwned>(ruta: &Path) -> Result<T, Error> {
    let texto = std::fs::read_to_string(ruta).map_err(|error| Error::Leer(ruta.into(), error))?;
    serde_json::from_str(&texto).map_err(|error| Error::Json(ruta.into(), error))
}
