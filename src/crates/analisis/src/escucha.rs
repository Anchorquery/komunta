//! The listening half: whisper.cpp hears the clip, finds where the voice
//! is (its own Silero detector) and what is said, token by token, each
//! token aligned to the sound. What it hears goes to the plain modules,
//! which decide.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use whisper_rs::{
    DtwMode, DtwModelPreset, DtwParameters, FullParams, SamplingStrategy, WhisperContext,
    WhisperContextParameters, WhisperSegment, WhisperState, WhisperTokenId, WhisperVadContext,
    WhisperVadContextParams, WhisperVadParams,
};

use concat_speech::processing::Room;

use crate::idioma::{self, Reparto};
use crate::recorte::{self, Mapa};
use crate::tokens::{self, TokenOido};
use crate::{Idioma, Tramo, Transcripcion};

/// A pause this long splits the voice into stretches, for the analysis.
const PAUSA_VOZ_MS: i32 = 300;

/// Only pauses this long are cut out of what whisper hears: shorter ones
/// are part of how somebody talks.
const PAUSA_RECORTE_MS: i32 = 2000;

/// One thread for the voice detector. Silero is small, and ggml's threads
/// spin at every step of it, so more only get in each other's way: on five
/// clips one took 0.3 s against eight's 2 s, and with the processor busy
/// eight had not got through five seconds of sound in two minutes.
const HILOS_VOZ: i32 = 1;

/// Why listening failed.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// whisper's CPU kernels are missing from the install.
    #[error("{0}")]
    Cpu(String),
    /// A model file would not load.
    #[error("could not load {}: {motivo}", ruta.display())]
    Modelo {
        /// The file.
        ruta: PathBuf,
        /// What whisper said.
        motivo: String,
    },
    /// whisper failed mid-run.
    #[error("whisper failed: {0}")]
    Whisper(#[from] whisper_rs::WhisperError),
    /// The memory a model needs is not free, here or on the graphics card.
    #[error("not enough free memory: {necesaria} bytes needed, {libre} free")]
    Memoria {
        /// Whether it is the graphics card's that is short.
        grafica: bool,
        /// What the model needs.
        necesaria: u64,
        /// What there is.
        libre: u64,
    },
    /// The flag given to [`Oido::parar_con`] was raised.
    #[error("stopped")]
    Parado,
}

/// The engine's opening line for Spanish (`transcripcion.prompt_es`).
pub const PROMPT_CASTELLANO: &str =
    "Eh, pues, vale, bueno, o sea, este... Hoy quiero explicarte algo.";

/// The engine's opening line for Basque (`transcripcion.prompt_eu`).
pub const PROMPT_EUSKERA: &str = "Ba, beno, eh, ba... Gaur zerbait azaldu nahi dizut.";

/// The model files and the prompts a run uses.
#[derive(Clone, Debug)]
pub struct Modelos {
    /// The whisper model for Spanish, and for guessing the language.
    pub castellano: PathBuf,
    /// The whisper model for Basque; the same file as `castellano` for
    /// one model serving both.
    pub euskera: PathBuf,
    /// The Silero voice detector, as whisper.cpp ships it.
    pub voz: PathBuf,
    /// An opening line in Spanish with its fillers: without one whisper
    /// tidies away the "eh" and "pues" a cut needs to see.
    pub prompt_castellano: Option<String>,
    /// The same, in Basque.
    pub prompt_euskera: Option<String>,
}

/// whisper, with its models loaded as they are first needed, and kept while
/// there is room for them.
pub struct Oido {
    modelos: Modelos,
    dispositivo: concat_speech::processing::Selection,
    cargados: HashMap<PathBuf, WhisperContext>,
    detector: Option<WhisperVadContext>,
    hilos: usize,
    parada: Arc<AtomicBool>,
}

/// A model ready to hear a pass: its own working state, its opening line
/// and the token from which on tokens are special.
struct Oyente {
    estado: WhisperState,
    prompt: Option<String>,
    fin: WhisperTokenId,
}

/// One run of whisper over a clip's speech, in one language.
struct Pasada {
    idioma: Idioma,
    probabilidad: f64,
    segmentos: Vec<Vec<TokenOido>>,
}

impl Pasada {
    /// A clip with no speech: nothing heard, and nothing sure of.
    fn muda(idioma: Idioma) -> Self {
        Self {
            idioma,
            probabilidad: 0.0,
            segmentos: Vec::new(),
        }
    }

    fn tramos(&self) -> Vec<Tramo> {
        self.segmentos
            .iter()
            .map(|segmento| tokens::tramo(segmento))
            .collect()
    }

    /// What was heard, with `mapa` taking the speech back to the clip.
    fn transcripcion(&self, mapa: &Mapa) -> Transcripcion {
        let oidas = self
            .segmentos
            .iter()
            .flat_map(|segmento| tokens::palabras_de(segmento))
            .map(|palabra| mapa.devolver(palabra));
        Transcripcion::nueva(oidas, &self.idioma, self.probabilidad)
    }
}

impl Oido {
    /// Ready to listen; nothing is loaded until it is first needed.
    pub fn new(modelos: Modelos) -> Result<Self, Error> {
        let paths: std::collections::BTreeSet<_> = [&modelos.castellano, &modelos.euskera]
            .into_iter()
            .collect();
        let bytes = paths
            .iter()
            .filter_map(|path| std::fs::metadata(path).ok())
            .map(|meta| meta.len())
            .max()
            .unwrap_or(0);
        let required = concat_speech::processing::estimated_memory(bytes);
        let dispositivo = concat_speech::transcribe::hardware()
            .and_then(|hardware| {
                hardware.select(concat_speech::processing::Preference::Auto, required)
            })
            .map_err(Error::Cpu)?;
        Ok(Self::with_device(modelos, dispositivo))
    }

    /// An explicit, resolved device choice for this entire analysis run.
    pub fn with_device(
        modelos: Modelos,
        dispositivo: concat_speech::processing::Selection,
    ) -> Self {
        Self {
            modelos,
            dispositivo,
            cargados: HashMap::new(),
            detector: None,
            hilos: hilos(),
            parada: Arc::default(),
        }
    }

    /// Stops whisper where it stands once `parada` is raised: the clip
    /// being heard then fails with [`Error::Parado`].
    pub fn parar_con(&mut self, parada: Arc<AtomicBool>) {
        self.parada = parada;
    }

    /// Where in `audio` (16 kHz mono) somebody speaks, in seconds.
    pub fn voz(&mut self, audio: &[f32]) -> Result<Vec<(f64, f64)>, Error> {
        self.tramos_de_voz(audio, PAUSA_VOZ_MS)
    }

    /// The voice's stretches, split where it pauses for `pausa_ms`.
    fn tramos_de_voz(&mut self, audio: &[f32], pausa_ms: i32) -> Result<Vec<(f64, f64)>, Error> {
        let detector = match &mut self.detector {
            Some(detector) => detector,
            None => self.detector.insert(cargar_detector(&self.modelos.voz)?),
        };
        let segmentos = detector.segments_from_samples(deteccion(pausa_ms), audio)?;
        Ok(segmentos
            .map(|segmento| {
                (
                    f64::from(segmento.start) / 100.0,
                    f64::from(segmento.end) / 100.0,
                )
            })
            .collect())
    }

    /// What is said in `audio` (16 kHz mono). With no `idioma`, whisper
    /// guesses it, and the guess says which models hear it
    /// ([`crate::idioma`]).
    pub fn transcribir(
        &mut self,
        audio: &[f32],
        idioma: Option<&Idioma>,
    ) -> Result<Transcripcion, Error> {
        let voz = self.tramos_de_voz(audio, PAUSA_RECORTE_MS)?;
        let (habla, mapa) = recorte::recortar(audio, &voz);
        let pasada = match idioma {
            _ if habla.is_empty() => {
                Pasada::muda(idioma.cloned().unwrap_or_else(Idioma::castellano))
            }
            _ => match self.oir(&habla, idioma) {
                // The card filled up under it, most likely: another program
                // may take its memory at any moment. The clip is heard again
                // on the processor, and so is the rest of the run.
                Err(error) if error.de_la_grafica() && self.bajar_a_cpu(&error) => {
                    self.oir(&habla, idioma)?
                }
                oida => oida?,
            },
        };
        Ok(pasada.transcripcion(&mapa))
    }

    fn oir(&mut self, habla: &[f32], idioma: Option<&Idioma>) -> Result<Pasada, Error> {
        match idioma {
            Some(idioma) => self.en_idioma(habla, idioma),
            None => self.adivinando(habla),
        }
    }

    /// Goes on with the processor, letting go of what the card holds;
    /// false when it already was there or the card was asked for by name.
    fn bajar_a_cpu(&mut self, motivo: &dyn std::fmt::Display) -> bool {
        let Some(cpu) = self.dispositivo.fallback() else {
            return false;
        };
        log::warn!("analisis: {motivo}; going on with {}", cpu.name);
        self.cargados.clear();
        self.dispositivo = cpu;
        true
    }

    /// Makes room for a model of `pesos` bytes: the ones already loaded go
    /// if they do not all fit, then the graphics card, and then it fails.
    fn hacer_sitio(&mut self, pesos: u64) -> Result<(), Error> {
        loop {
            let hardware = concat_speech::transcribe::hardware().map_err(Error::Cpu)?;
            match hardware.room(&self.dispositivo, pesos, !self.cargados.is_empty()) {
                Room::Load => return Ok(()),
                Room::Unload => {
                    log::info!("analisis: the models do not fit together; one at a time");
                    self.cargados.clear();
                }
                Room::Fallback => {
                    self.bajar_a_cpu(&"the graphics card is too full");
                }
                Room::Short { needed, free } => {
                    return Err(Error::Memoria {
                        grafica: self.dispositivo.use_gpu,
                        necesaria: needed,
                        libre: free,
                    });
                }
            }
        }
    }

    /// Hears `habla` in a language known to be right, by that language's
    /// model.
    fn en_idioma(&mut self, habla: &[f32], idioma: &Idioma) -> Result<Pasada, Error> {
        let oyente = self.oyente(*idioma == Idioma::euskera())?;
        self.pasada(oyente, habla, idioma.clone(), 1.0)
    }

    /// Hears `habla` in the language whisper guesses, with the model the
    /// guess calls for. The Spanish model guesses, and hears on the state
    /// it guessed with unless the clip goes to the Basque one alone.
    fn adivinando(&mut self, habla: &[f32]) -> Result<Pasada, Error> {
        let mut oyente = self.oyente(false)?;
        let (adivinado, probabilidad) = adivinar(&mut oyente.estado, habla, self.hilos)?;
        let un_solo_modelo = self.modelos.castellano == self.modelos.euskera;
        match idioma::reparto(&adivinado, probabilidad, un_solo_modelo) {
            Reparto::Adivinador => self.pasada(oyente, habla, adivinado, probabilidad),
            Reparto::Euskera => {
                drop(oyente);
                self.en_idioma(habla, &Idioma::euskera())
            }
            Reparto::Ambos => {
                let primera = self.pasada(oyente, habla, adivinado, probabilidad)?;
                let euskera = self.en_idioma(habla, &Idioma::euskera())?;
                let gana_euskera = idioma::gana_la_segunda(&primera.tramos(), &euskera.tramos());
                Ok(if gana_euskera { euskera } else { primera })
            }
        }
    }

    /// The Basque or the Spanish model, with its opening line, ready to hear.
    fn oyente(&mut self, euskera: bool) -> Result<Oyente, Error> {
        let (ruta, prompt) = if euskera {
            (
                self.modelos.euskera.clone(),
                self.modelos.prompt_euskera.clone(),
            )
        } else {
            (
                self.modelos.castellano.clone(),
                self.modelos.prompt_castellano.clone(),
            )
        };
        let grafica = self.dispositivo.use_gpu;
        let contexto = self.contexto(&ruta)?;
        Ok(Oyente {
            // A model that loaded and cannot start has run out of memory for
            // its buffers: whisper has no other reason to refuse.
            estado: contexto
                .create_state()
                .map_err(|_| sin_memoria(&ruta, grafica))?,
            prompt,
            fin: contexto.token_eot(),
        })
    }

    /// One run over the clip's speech, in `idioma`.
    fn pasada(
        &self,
        mut oyente: Oyente,
        habla: &[f32],
        idioma: Idioma,
        probabilidad: f64,
    ) -> Result<Pasada, Error> {
        let mut parametros = parametros(idioma.codigo(), oyente.prompt.as_deref(), self.hilos);
        // SAFETY: `abort_when_set` reads the `AtomicBool` inside `parada`,
        // which `self` holds until `full` has returned.
        unsafe {
            parametros.set_abort_callback(Some(concat_speech::transcribe::abort_when_set));
            parametros
                .set_abort_callback_user_data(Arc::as_ptr(&self.parada) as *mut std::ffi::c_void);
        }
        let oido = oyente.estado.full(parametros, habla);
        if self.parada.load(Ordering::Relaxed) {
            return Err(Error::Parado);
        }
        oido?;
        let segmentos = oyente
            .estado
            .as_iter()
            .map(|segmento| tokens_de(&segmento, oyente.fin))
            .collect();
        Ok(Pasada {
            idioma,
            probabilidad,
            segmentos,
        })
    }

    fn contexto(&mut self, ruta: &Path) -> Result<&WhisperContext, Error> {
        if !self.cargados.contains_key(ruta) {
            self.hacer_sitio(tamano(ruta))?;
            let mut parametros = WhisperContextParameters::default();
            // On the graphics card when ggml has one (a Vulkan module beside
            // the CPU ones); whisper-rs leaves it off unless built for one.
            parametros.use_gpu(self.dispositivo.use_gpu);
            if let Some(model_preset) = alineacion(ruta) {
                parametros.dtw_parameters(DtwParameters {
                    mode: DtwMode::ModelPreset { model_preset },
                    ..DtwParameters::default()
                });
            }
            let grafica = self.dispositivo.use_gpu;
            let contexto = WhisperContext::new_with_params(ruta, parametros).map_err(|error| {
                // whisper does not say why: short of memory if it is short
                // now, and a file it cannot read otherwise.
                match sin_memoria(ruta, grafica) {
                    falta @ Error::Memoria {
                        necesaria, libre, ..
                    } if libre < necesaria => falta,
                    _ => Error::Modelo {
                        ruta: ruta.to_owned(),
                        motivo: error.to_string(),
                    },
                }
            })?;
            log::info!(
                "analisis: whisper model loaded from {} on {}",
                ruta.display(),
                self.dispositivo.name
            );
            self.cargados.insert(ruta.to_owned(), contexto);
        }
        Ok(&self.cargados[ruta])
    }
}

impl Error {
    /// Whether trying again without the graphics card can mend it.
    fn de_la_grafica(&self) -> bool {
        matches!(
            self,
            Self::Memoria { grafica: true, .. } | Self::Modelo { .. } | Self::Whisper(_)
        )
    }
}

fn tamano(ruta: &Path) -> u64 {
    std::fs::metadata(ruta).map_or(0, |meta| meta.len())
}

/// The error of a model that found no memory for its buffers.
fn sin_memoria(ruta: &Path, grafica: bool) -> Error {
    Error::Memoria {
        grafica,
        necesaria: concat_speech::processing::estimated_memory(tamano(ruta)),
        libre: concat_speech::transcribe::hardware()
            .ok()
            .and_then(|hardware| hardware.free(grafica))
            .unwrap_or(0),
    }
}

/// whisper's guess at the language, from the first thirty seconds, between
/// Spanish and Basque ([`idioma::entre_los_dos`]), and how sure it is.
fn adivinar(
    estado: &mut WhisperState,
    audio: &[f32],
    hilos: usize,
) -> Result<(Idioma, f64), Error> {
    estado.pcm_to_mel(audio, hilos)?;
    let (_, probabilidades) = estado.lang_detect(0, hilos)?;
    let de = |codigo: &str| {
        whisper_rs::get_lang_id(codigo)
            .and_then(|id| probabilidades.get(usize::try_from(id).ok()?))
            .map_or(0.0, |&p| f64::from(p))
    };
    Ok(idioma::entre_los_dos(de("es"), de("eu")))
}

/// The engine's settings: beam of five, no temperature fallback, each
/// window heard on its own, token times on.
fn parametros<'a>(idioma: &'a str, prompt: Option<&str>, hilos: usize) -> FullParams<'a, 'a> {
    let mut parametros = FullParams::new(SamplingStrategy::BeamSearch {
        beam_size: 5,
        patience: -1.0,
    });
    parametros.set_n_threads(hilos as i32);
    parametros.set_language(Some(idioma));
    parametros.set_temperature(0.0);
    parametros.set_temperature_inc(0.0);
    parametros.set_no_context(true);
    parametros.set_token_timestamps(true);
    parametros.set_suppress_blank(true);
    if let Some(prompt) = prompt {
        parametros.set_initial_prompt(prompt);
    }
    parametros.set_print_special(false);
    parametros.set_print_progress(false);
    parametros.set_print_realtime(false);
    parametros.set_print_timestamps(false);
    parametros
}

/// The alignment heads for the model at `ruta`, by its name: what times
/// each token against the sound. A fine-tune keeps its base's heads.
fn alineacion(ruta: &Path) -> Option<DtwModelPreset> {
    let nombre = ruta.file_stem()?.to_string_lossy().into_owned();
    let es = |fragmento: &str| nombre.contains(fragmento);
    Some(if es("large-v3-turbo") {
        DtwModelPreset::LargeV3Turbo
    } else if es("large-v3") {
        DtwModelPreset::LargeV3
    } else if es("large-v2") {
        DtwModelPreset::LargeV2
    } else if es("large") {
        DtwModelPreset::LargeV1
    } else if es("medium.en") {
        DtwModelPreset::MediumEn
    } else if es("medium") {
        DtwModelPreset::Medium
    } else if es("small.en") {
        DtwModelPreset::SmallEn
    } else if es("small") {
        DtwModelPreset::Small
    } else if es("base.en") {
        DtwModelPreset::BaseEn
    } else if es("base") {
        DtwModelPreset::Base
    } else if es("tiny.en") {
        DtwModelPreset::TinyEn
    } else if es("tiny") {
        DtwModelPreset::Tiny
    } else {
        return None;
    })
}

/// The voice detector's settings, as the engine had them: any speech
/// counts, padded by 0.4 s, and a pause splits it once it lasts
/// `pausa_ms`.
fn deteccion(pausa_ms: i32) -> WhisperVadParams {
    let mut parametros = WhisperVadParams::new();
    parametros.set_threshold(0.5);
    parametros.set_min_speech_duration(0);
    parametros.set_min_silence_duration(pausa_ms);
    parametros.set_speech_pad(400);
    parametros
}

fn cargar_detector(ruta: &Path) -> Result<WhisperVadContext, Error> {
    let mut parametros = WhisperVadContextParams::new();
    parametros.set_n_threads(HILOS_VOZ);
    WhisperVadContext::new(&ruta.to_string_lossy(), parametros).map_err(|error| Error::Modelo {
        ruta: ruta.to_owned(),
        motivo: error.to_string(),
    })
}

fn tokens_de(segmento: &WhisperSegment<'_>, fin: WhisperTokenId) -> Vec<TokenOido> {
    (0..segmento.n_tokens())
        .filter_map(|indice| segmento.get_token(indice))
        .map(|token| {
            let datos = token.token_data();
            TokenOido {
                bytes: token.to_bytes().map(<[u8]>::to_vec).unwrap_or_default(),
                probabilidad: f64::from(datos.p),
                logprob: f64::from(datos.plog),
                t0: datos.t0,
                t1: datos.t1,
                alineado: (datos.t_dtw >= 0).then_some(datos.t_dtw),
                especial: datos.id >= fin,
            }
        })
        .collect()
}

/// Two hardware threads left to the rest of the app, as the transcriber
/// does: the window and playback stay smooth while whisper runs.
fn hilos() -> usize {
    std::thread::available_parallelism()
        .map(|cuenta| cuenta.get().saturating_sub(2).clamp(1, 8))
        .unwrap_or(4)
}
