// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer and Concat contributors

//! Whisper transcription: audio in, timed caption segments out.
//!
//! whisper.cpp runs in-process through `whisper-rs`, the way Kokoro runs
//! through sherpa-onnx: no binary to ship or find, and cancellation is a
//! callback returning `true`. On macOS the Metal build is used, so the
//! encoder runs on the GPU.
//!
//! Two pieces:
//!
//! 1. **Models.** Downloaded on demand from Hugging Face into the app data
//!    folder as plain `.bin` files, streamed with progress, written to a
//!    `.part` and renamed - a torn download must never look usable. A loaded
//!    model is cached until another is asked for, because loading one takes
//!    seconds.
//! 2. **Transcription.** The engine's audio decoder hands over the clip's
//!    window as 16 kHz mono floats - the input whisper wants - and the
//!    segments come back relative to the window.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use concat_host::{AppDirs, SingleFlight};
use concat_media::{AudioDecoder, AudioOptions, SampleFormat};
use serde::{Deserialize, Serialize};
use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState,
};

use crate::processing::{Hardware, Preference, Room, Selection, estimated_memory};
use crate::{DownloadProgress, JobStage};

/// One downloadable Whisper model. Sizes are approximate, for progress bars
/// when the server declines to send a Content-Length.
struct KnownModel {
    id: &'static str,
    label: &'static str,
    /// One line for the settings row: what this size trades away.
    blurb: &'static str,
    approx_bytes: u64,
    /// What the finished file must hash to; a download with nothing to
    /// check against is refused. See [`concat_host::models`].
    sha256: &'static str,
    english_only: bool,
    /// Where the file is published, when that is not the official
    /// `ggerganov/whisper.cpp` conversions: a fine-tune for one language,
    /// pinned to a commit so the digest above keeps meaning it.
    upstream: Option<&'static str>,
}

/// The models the settings panel offers, fastest first.
///
/// From the official `ggerganov/whisper.cpp` conversions, but for the
/// Basque fine-tune. Up to `small` for captions, which want speed; the
/// large ones are for Komunta's montage, which reads every word of a shoot
/// and where a misheard name or a Basque sentence taken for Spanish costs
/// a cut. `medium` is skipped: no better than `large-v3-turbo`, and slower.
const KNOWN_MODELS: &[KnownModel] = &[
    KnownModel {
        id: "tiny.en",
        label: "Tiny (English)",
        blurb: "Fastest draft. Rough on names and punctuation.",
        approx_bytes: 77_704_715,
        sha256: "921e4cf8686fdd993dcd081a5da5b6c365bfde1162e72b08d75ac75289920b1f",
        english_only: true,
        upstream: None,
    },
    KnownModel {
        id: "tiny",
        label: "Tiny (Multilingual)",
        blurb: "Fastest draft, any language.",
        approx_bytes: 77_691_713,
        sha256: "be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21",
        english_only: false,
        upstream: None,
    },
    KnownModel {
        id: "base.en",
        label: "Base (English)",
        blurb: "The sweet spot: solid captions at ~10x realtime.",
        approx_bytes: 147_964_211,
        sha256: "a03779c86df3323075f5e796cb2ce5029f00ec8869eee3fdfb897afe36c6d002",
        english_only: true,
        upstream: None,
    },
    KnownModel {
        id: "base",
        label: "Base (Multilingual)",
        blurb: "Solid captions, any language.",
        approx_bytes: 147_951_465,
        sha256: "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe",
        english_only: false,
        upstream: None,
    },
    KnownModel {
        id: "small.en",
        label: "Small (English)",
        blurb: "Noticeably better wording; a few times slower.",
        approx_bytes: 487_614_201,
        sha256: "c6138d6d58ecc8322097e0f987c32f1be8bb0a18532a3f88f734d1bbf9c41e5d",
        english_only: true,
        upstream: None,
    },
    KnownModel {
        id: "small",
        label: "Small (Multilingual)",
        blurb: "Better wording, any language; a few times slower.",
        approx_bytes: 487_601_967,
        sha256: "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b",
        english_only: false,
        upstream: None,
    },
    KnownModel {
        id: "large-v3-turbo-q5_0",
        label: "Large v3 Turbo (Multilingual)",
        blurb: "Near Large's wording at several times its speed.",
        approx_bytes: 574_041_195,
        sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
        english_only: false,
        upstream: None,
    },
    KnownModel {
        id: "large-v3-q5_0",
        label: "Large v3 (Multilingual)",
        blurb: "The most accurate, any language. Wants a GPU.",
        approx_bytes: 1_081_140_203,
        sha256: "d75795ecff3f83b5faa89d1900604ad8c780abd5739fae406de19f23ecd98ad1",
        english_only: false,
        upstream: None,
    },
    KnownModel {
        id: "large-v3-eu",
        label: "Large v3 (Basque)",
        blurb: "Large v3 trained further on Basque speech.",
        approx_bytes: 3_095_033_483,
        sha256: "dae98a83f5450d1a26632430649633842f0b6e535c246baa5b46b962bedf8cab",
        english_only: false,
        // xezpeleta's fine-tune (Apache-2.0), as he publishes it for
        // whisper.cpp.
        upstream: Some(
            "https://huggingface.co/xezpeleta/whisper-large-v3-eu/resolve/\
             777215db96c21e4f840784558f2714f12c83397a/ggml-large-v3.eu.bin",
        ),
    },
];

fn known(id: &str) -> Option<&'static KnownModel> {
    KNOWN_MODELS.iter().find(|model| model.id == id)
}

/// The file a model arrives as, and what it is called on the mirror.
fn model_archive(id: &str) -> String {
    format!("ggml-{id}.bin")
}

/// The whisper.cpp commit the table's digests were taken at: what the
/// fallback fetches is pinned to it, so `main` moving on changes nothing.
const UPSTREAM_COMMIT: &str = "5359861c739e955e79d9a303bcbc70fb988958b1";

/// Where the mirror was filled from, and the second place a download tries:
/// the model's own publisher, or the official conversions.
fn model_upstream(id: &str) -> String {
    match known(id).and_then(|model| model.upstream) {
        Some(url) => url.to_owned(),
        None => format!(
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/{UPSTREAM_COMMIT}/ggml-{id}.bin"
        ),
    }
}

/// Where downloaded models live: `<app data>/whisper-models/ggml-<id>.bin`.
fn models_dir(dirs: &AppDirs) -> Result<PathBuf, String> {
    let dir = dirs.data.join("whisper-models");
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("could not create {}: {error}", dir.display()))?;
    Ok(dir)
}

/// whisper's abort callback: `user_data` is the run's cancel flag, and a
/// true here stops the computation where it stands. See `transcribe`.
/// whisper-rs's own `set_abort_callback_safe` reads its boxed closure back
/// as the wrong type, so the flag is handed over raw instead.
///
/// # Safety
///
/// `user_data` must point to an `AtomicBool` that lives for as long as
/// whisper may call this: until `full` has returned.
pub unsafe extern "C" fn abort_when_set(user_data: *mut std::ffi::c_void) -> bool {
    // SAFETY: the caller passed `Arc::as_ptr` of an `AtomicBool` it keeps
    // alive for as long as whisper may call this.
    unsafe { (*(user_data as *const AtomicBool)).load(Ordering::Relaxed) }
}

/// Makes sure whisper has a CPU to run on, and names that CPU.
///
/// A build linked whisper statically - every one but the x86_64 Windows and
/// Linux bundles - has its CPU backend from the start. Those two link it as
/// shared libraries, with the kernels in one module per x86_64 generation
/// (ggml-cpu-sandybridge, -haswell, -icelake, ...), and ggml registers
/// nothing until it is told where to look: it then scores every module it
/// finds against the CPU and loads the best one. That is how the same
/// bundle runs AVX2, FMA and F16C on a Haswell or a Ryzen - eight times as
/// fast as the AVX-only build on a Ryzen 5 2600 (#388) - and still runs on
/// a Sandy Bridge (#193, #318).
///
/// The modules are beside the program on Windows and in its lib/ folder on
/// Linux; a `cargo test` binary is one folder further down, in deps/.
/// Only those folders are searched - not the working directory, which ggml
/// would otherwise also look in. ggml logs which module it chose.
///
/// Called once per process; later calls answer from the first.
pub fn cpu_backend() -> Result<String, String> {
    use whisper_rs::whisper_rs_sys as sys;

    let cpu = || device(sys::ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_CPU);
    static LOADED: std::sync::OnceLock<Result<String, String>> = std::sync::OnceLock::new();
    LOADED
        .get_or_init(|| {
            if let Some(cpu) = cpu() {
                return Ok(cpu);
            }
            let program = std::env::current_exe()
                .map_err(|error| format!("could not find the program's folder: {error}"))?;
            let beside = program.parent().unwrap_or(std::path::Path::new("."));
            let mut folders = vec![beside.to_path_buf(), beside.join("lib")];
            if beside.file_name().is_some_and(|name| name == "deps")
                && let Some(profile) = beside.parent()
            {
                folders.push(profile.to_path_buf());
            }
            for folder in &folders {
                // ggml reads the path as UTF-8 on every platform.
                let Some(text) = folder.to_str() else {
                    continue;
                };
                let Ok(path) = std::ffi::CString::new(text) else {
                    continue;
                };
                // SAFETY: a NUL-terminated path that outlives the call.
                unsafe { sys::ggml_backend_load_all_from_path(path.as_ptr()) };
                if let Some(cpu) = cpu() {
                    log::info!(
                        "whisper: CPU kernels loaded from {}: {cpu}",
                        folder.display()
                    );
                    return Ok(cpu);
                }
            }
            Err(format!(
                "whisper's CPU kernels (ggml-cpu-*) are missing from {} - reinstall Concat",
                folders[0].display()
            ))
        })
        .clone()
}

/// The graphics card whisper runs on, if ggml has a backend for one
/// (Vulkan, CUDA, Metal): None in a build with only the CPU kernels. Ask
/// after [`cpu_backend`], which loads the modules there are.
pub fn gpu_backend() -> Option<String> {
    use whisper_rs::whisper_rs_sys as sys;
    device(sys::ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_GPU)
        .or_else(|| device(sys::ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_IGPU))
}

/// Available hardware, with the memory free on it at this moment.
pub fn hardware() -> Result<Hardware, String> {
    use whisper_rs::whisper_rs_sys as sys;
    let cpu = cpu_backend()?;
    let gpu = gpu_backend();
    let machine = concat_host::memory::free();
    let mut card = None;
    if gpu.is_some() {
        // SAFETY: registered devices belong to ggml for the process lifetime;
        // memory() writes to the two valid size_t pointers supplied here.
        unsafe {
            let mut dev = sys::ggml_backend_dev_by_type(
                sys::ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_GPU,
            );
            if dev.is_null() {
                dev = sys::ggml_backend_dev_by_type(
                    sys::ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_IGPU,
                );
            }
            if !dev.is_null() {
                let (mut free, mut total) = (0usize, 0usize);
                sys::ggml_backend_dev_memory(dev, &mut free, &mut total);
                // The Vulkan backend subtracts what is used from a budget
                // that can have shrunk below it: a wrapped number is none.
                let free = if free > total { 0 } else { free as u64 };
                card = (total > 0).then_some(free);
            }
        }
    }
    Ok(Hardware {
        cpu,
        gpu,
        // What the card takes, the system has to commit as well.
        gpu_memory: card.map(|free| machine.map_or(free, |machine| free.min(machine.commit))),
        cpu_memory: machine.map(|machine| machine.physical),
    })
}

/// Estimate the memory a run with these models needs, working buffers
/// included: the largest one's, since the others are let go when they do
/// not fit beside it.
pub fn estimated_model_memory(ids: &[&str]) -> u64 {
    estimated_memory(ids.iter().map(|id| weights(id)).max().unwrap_or(0))
}

/// The size of a known model's file.
fn weights(id: &str) -> u64 {
    known(id).map_or(0, |model| model.approx_bytes)
}

/// The first device of `kind` ggml has registered, by its description.
fn device(kind: whisper_rs::whisper_rs_sys::ggml_backend_dev_type) -> Option<String> {
    use whisper_rs::whisper_rs_sys as sys;
    // SAFETY: a lookup in ggml's registry of devices, which ggml guards
    // itself; the description is a C string ggml owns for the life of the
    // process.
    unsafe {
        let device = sys::ggml_backend_dev_by_type(kind);
        if device.is_null() {
            return None;
        }
        let description = sys::ggml_backend_dev_description(device);
        Some(if description.is_null() {
            "unnamed".to_owned()
        } else {
            std::ffi::CStr::from_ptr(description)
                .to_string_lossy()
                .into_owned()
        })
    }
}

/// Where model `id` lives once downloaded: `<models folder>/ggml-<id>.bin`.
pub fn model_file(dirs: &AppDirs, id: &str) -> Result<PathBuf, String> {
    // Ids come from our own table; anything else is a bug, not input.
    known(id).ok_or_else(|| format!("unknown model {id:?}"))?;
    Ok(models_dir(dirs)?.join(format!("ggml-{id}.bin")))
}

/// Silero's voice detector, as whisper.cpp runs it: where speech is in a
/// clip, and what whisper skips as silence. Version 5, the one the montage
/// engine was tuned on. Under a megabyte, so it is fetched when first
/// needed rather than offered in the panel.
const VOICE_DETECTOR: &str = "silero-v5.1.2";
const VOICE_DETECTOR_BYTES: u64 = 885_098;
const VOICE_DETECTOR_SHA256: &str =
    "29940d98d42b91fbd05ce489f3ecf7c72f0a42f027e4875919a28fb4c04ea2cf";
const VOICE_DETECTOR_UPSTREAM: &str = "https://huggingface.co/ggml-org/whisper-vad/resolve/9ffd54a1e1ee413ddf265af9913beaf518d1639b/ggml-silero-v5.1.2.bin";

/// The voice detector's file, downloaded first if it is not there yet.
/// Blocks for the download: run it on its own thread.
pub fn voice_detector(dirs: &AppDirs, cancel: &AtomicBool) -> Result<PathBuf, String> {
    let destination = models_dir(dirs)?.join(model_archive(VOICE_DETECTOR));
    if destination.is_file() {
        return Ok(destination);
    }
    let partial = destination.with_extension("bin.part");
    crate::fetch_model(
        &model_archive(VOICE_DETECTOR),
        VOICE_DETECTOR_UPSTREAM,
        &partial,
        VOICE_DETECTOR,
        VOICE_DETECTOR_BYTES,
        VOICE_DETECTOR_SHA256,
        cancel,
        &mut |_| {},
    )?;
    std::fs::rename(&partial, &destination)
        .map_err(|error| format!("could not finish {}: {error}", destination.display()))?;
    Ok(destination)
}

/// One model, as the settings panel shows it.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ModelStatus {
    /// The model id, e.g. "base.en".
    pub id: String,
    /// Display name.
    pub label: String,
    /// One line on what this size trades away.
    pub blurb: String,
    /// Whether the model only understands English.
    pub english_only: bool,
    /// Approximate download size in bytes, for display.
    pub size_bytes: u64,
    /// Whether the file is on disk.
    pub downloaded: bool,
}

/// What the settings panel shows.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TranscriberStatus {
    /// Where models are stored, so the settings panel can say so.
    pub models_dir: String,
    /// Every model the panel offers.
    pub models: Vec<ModelStatus>,
}

/// One caption, in seconds relative to the transcribed window's start.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Segment {
    /// Seconds from the window's start.
    pub start: f64,
    /// Seconds from the window's start.
    pub end: f64,
    /// What was said.
    pub text: String,
}

/// What to transcribe.
#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TranscribeRequest {
    /// The media file to transcribe.
    pub path: String,
    /// Which of the file's audio streams, by index; `None` is the first -
    /// the same choice the clip's playback makes, so the words come from
    /// the track that is heard.
    pub audio_stream: Option<u32>,
    /// Seconds into the file where the clip's source window begins.
    pub source_start: f64,
    /// How much source the clip covers, in seconds (`duration * speed`).
    pub window: f64,
    /// Which model to use, e.g. "base.en".
    pub model_id: String,
    /// "auto", "cpu" or "gpu"; omitted requests retain automatic behaviour.
    #[serde(default)]
    pub device: String,
}

struct LoadedModel {
    id: String,
    use_gpu: bool,
    context: WhisperContext,
}

/// The model `request` asks for, loaded where there is room for it, and a
/// state to run it with. A GPU that turns out too full hands the run to the
/// CPU, unless it was asked for by name.
fn ready(
    loaded: &mut Option<LoadedModel>,
    request: &TranscribeRequest,
    path: &std::path::Path,
    progress: &mut impl FnMut(JobStage),
) -> Result<WhisperState, String> {
    let preference = Preference::from_id(&request.device);
    let required = estimated_model_memory(&[&request.model_id]);
    let here = hardware()?;
    // The model at hand is kept where it is: the memory it holds is not
    // free, and counting it as missing would load it again elsewhere.
    let keep = loaded.as_ref().is_some_and(|model| {
        model.id == request.model_id
            && match preference {
                Preference::Auto => model.use_gpu || !here.gpu_fits(required),
                Preference::Cpu => !model.use_gpu,
                Preference::Gpu => model.use_gpu,
            }
    });
    let mut device = if keep && loaded.as_ref().is_some_and(|model| model.use_gpu) {
        Selection {
            name: here.gpu.clone().unwrap_or_default(),
            use_gpu: true,
            cpu_fallback: (preference == Preference::Auto).then(|| here.cpu.clone()),
        }
    } else {
        here.select(preference, required)?
    };
    if !keep {
        // One model at a time is all this keeps, so the old one goes before
        // the choice is made: its memory may be what the new one needs.
        *loaded = None;
        device = hardware()?.select(preference, required)?;
    }
    loop {
        let run = start(loaded, request, path, &device, progress);
        match (run, device.fallback()) {
            (Err(error), Some(cpu)) => {
                log::warn!("whisper: {error}; going on with {}", cpu.name);
                *loaded = None;
                device = cpu;
            }
            (run, _) => return run,
        }
    }
}

/// Loads the model on `device`, if it is not there already, and starts a
/// state on it.
fn start(
    loaded: &mut Option<LoadedModel>,
    request: &TranscribeRequest,
    path: &std::path::Path,
    device: &Selection,
    progress: &mut impl FnMut(JobStage),
) -> Result<WhisperState, String> {
    if loaded.is_none() {
        progress(JobStage::Loading);
        cpu_backend()?;
        if let Room::Short { needed, free } =
            hardware()?.room(device, weights(&request.model_id), false)
        {
            return Err(short_of_memory(needed, free));
        }
        // A dynamically loaded Vulkan backend does not enable whisper-rs's
        // compile-time `_gpu` feature. Its default would silently keep the
        // encoder on the CPU even though ggml has registered a GPU.
        let context_params = WhisperContextParameters {
            use_gpu: device.use_gpu,
            ..WhisperContextParameters::default()
        };
        log::info!("whisper: loading {} with {}", request.model_id, device.name);
        let context = WhisperContext::new_with_params(path, context_params)
            .map_err(|error| format!("could not load the model: {error}"))?;
        *loaded = Some(LoadedModel {
            id: request.model_id.clone(),
            use_gpu: device.use_gpu,
            context,
        });
    }
    loaded
        .as_ref()
        .expect("model loaded above")
        .context
        .create_state()
        .map_err(|error| format!("could not start whisper: {error}"))
}

/// What a run short of memory is told.
fn short_of_memory(needed: u64, free: u64) -> String {
    let gib = |bytes: u64| bytes as f64 / 1_073_741_824.0;
    format!(
        "not enough free memory: about {:.1} GB needed, {:.1} GB free - close other programs or choose a smaller model",
        gib(needed),
        gib(free)
    )
}

/// The transcriber: the one transcription and the one model download that
/// can run at a time, and the model kept loaded between runs.
pub struct Transcriber {
    gate: Arc<SingleFlight>,
    downloads: Arc<SingleFlight>,
    /// Held for the whole transcription, which is what lets
    /// [`Transcriber::delete_model`] refuse to delete a model mid-use.
    model: Mutex<Option<LoadedModel>>,
}

impl Default for Transcriber {
    fn default() -> Self {
        Self::new()
    }
}

impl Transcriber {
    /// An idle transcriber, loading nothing until asked to transcribe.
    pub fn new() -> Self {
        Self {
            gate: Arc::new(SingleFlight::new()),
            downloads: Arc::new(SingleFlight::new()),
            model: Mutex::new(None),
        }
    }

    /// Per-model state, for the settings panel.
    pub fn status(dirs: &AppDirs) -> Result<TranscriberStatus, String> {
        let dir = models_dir(dirs)?;
        Ok(TranscriberStatus {
            models_dir: dir.to_string_lossy().into_owned(),
            models: KNOWN_MODELS
                .iter()
                .map(|model| ModelStatus {
                    id: model.id.to_owned(),
                    label: model.label.to_owned(),
                    blurb: model.blurb.to_owned(),
                    english_only: model.english_only,
                    size_bytes: model.approx_bytes,
                    downloaded: dir.join(format!("ggml-{}.bin", model.id)).is_file(),
                })
                .collect(),
        })
    }

    /// Streams one model from Concat's mirror into the models folder. Blocks
    /// for the whole download: run it on its own thread.
    ///
    /// Written to `<file>.part` and renamed at the end: a download killed
    /// halfway must never be mistaken for a model, because whisper would fail
    /// on it with a message that blames the model rather than the download.
    pub fn download_model(
        &self,
        dirs: &AppDirs,
        id: &str,
        mut progress: impl FnMut(DownloadProgress),
    ) -> Result<(), String> {
        let job = self.downloads.begin("model download")?;
        let destination = model_file(dirs, id)?;
        if destination.is_file() {
            return Ok(());
        }
        let estimate = known(id).map(|model| model.approx_bytes).unwrap_or(0);
        let partial = destination.with_extension("bin.part");
        let (received, total) = crate::fetch_model(
            &model_archive(id),
            &model_upstream(id),
            &partial,
            id,
            estimate,
            known(id).map(|model| model.sha256).unwrap_or(""),
            job.cancel_flag(),
            &mut progress,
        )?;
        std::fs::rename(&partial, &destination)
            .map_err(|error| format!("could not finish {}: {error}", destination.display()))?;
        progress(DownloadProgress {
            id: id.to_owned(),
            received,
            total,
            unpacking: false,
            done: true,
        });
        Ok(())
    }

    /// Asks the running download to stop. Idle is a harmless no-op.
    pub fn cancel_download(&self) {
        self.downloads.cancel();
    }

    /// Removes a downloaded model file, unless a transcription is using it.
    pub fn delete_model(&self, dirs: &AppDirs, id: &str) -> Result<(), String> {
        let file = model_file(dirs, id)?;
        let mut loaded = self.model.try_lock().map_err(|_| {
            "a transcription is running - wait for it or cancel it first".to_owned()
        })?;
        if loaded.as_ref().is_some_and(|model| model.id == id) {
            *loaded = None;
        }
        std::fs::remove_file(&file)
            .map_err(|error| format!("could not remove {}: {error}", file.display()))
    }

    /// The model still loaded from the last run, which the next run on it
    /// does not load again. None while a run holds it.
    pub fn loaded_model(&self) -> Option<String> {
        let loaded = self.model.try_lock().ok()?;
        loaded.as_ref().map(|model| model.id.clone())
    }

    /// Transcribes one clip's audio window into caption segments. Blocks
    /// for the whole run: run it on its own thread. `progress` is told each
    /// stage as it begins, and in whisper's work each window it starts:
    /// whisper reads thirty seconds at a time, so `next` is a window on.
    ///
    /// Timestamps come back relative to the window: 0 is `source_start`. The
    /// caller owns the clip, so the map onto the timeline (divide by speed,
    /// add the clip's start) happens there, next to the numbers it needs.
    pub fn transcribe(
        &self,
        dirs: &AppDirs,
        request: &TranscribeRequest,
        mut progress: impl FnMut(JobStage) + Send + 'static,
    ) -> Result<Vec<Segment>, String> {
        let job = self.gate.begin("transcription")?;
        let cancel = job.cancel_handle();

        let model_path = model_file(dirs, &request.model_id)?;
        if !model_path.is_file() {
            return Err(format!(
                "model {} is not downloaded - see Settings > Transcriber",
                request.model_id
            ));
        }
        // NaN is refused along with zero and negative windows.
        if request.window.is_nan() || request.window <= 0.0 {
            return Err("nothing to transcribe: the clip covers no time".to_owned());
        }

        // The window, as whisper wants it: 16 kHz mono floats.
        progress(JobStage::Reading);
        let mut decoder = AudioDecoder::open(
            &request.path,
            &AudioOptions {
                start: Some(request.source_start),
                duration: Some(request.window),
                filters: Vec::new(),
                rate: 16_000,
                channels: 1,
                format: SampleFormat::F32,
                stream: request.audio_stream.map(|index| index as usize),
            },
        )
        .map_err(|error| error.to_string())?;
        let samples = decoder.collect_f32().map_err(|error| error.to_string())?;
        if samples.is_empty() {
            return Err("nothing to transcribe: the clip has no audio".to_owned());
        }
        if cancel.load(Ordering::Relaxed) {
            return Err("transcription cancelled".to_owned());
        }

        let mut loaded = self
            .model
            .lock()
            .map_err(|_| "transcriber state poisoned".to_owned())?;
        let mut state = ready(&mut loaded, request, &model_path, &mut progress)?;
        let context = &loaded
            .as_ref()
            .expect("a ready state has its model")
            .context;

        // Two hardware threads are left to the rest of the app: playback,
        // the window and the decoders. On every one of a four-core
        // machine's eight, whisper starved them, and the preview stuttered
        // and its sound broke up for as long as a run went on (#388).
        let threads = std::thread::available_parallelism()
            .map(|count| count.get().saturating_sub(2).clamp(1, 8))
            .unwrap_or(4);
        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        params.set_n_threads(threads as i32);
        // The language is whisper's to hear, when it can hear more than
        // one: a multilingual model detects it from the first window. An
        // English-only model asked for "auto" still runs the detection,
        // over a vocabulary it was never trained on, and "hears" Thai at
        // one percent - so it is simply told English.
        params.set_language(Some(if context.is_multilingual() {
            "auto"
        } else {
            "en"
        }));
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        params.set_suppress_blank(true);
        // The raw hooks, not `set_abort_callback_safe`. whisper-rs 0.16's
        // safe one hands whisper a pointer to a boxed trait object with a
        // trampoline typed for the closure itself, so whisper reads the
        // box's two words as the closure and the answer is whatever byte
        // sits there: true, as a rule, and every encode was aborted before
        // it began - "failed to encode", error -6, on the first clip. The
        // flag itself is what whisper is given here, and it outlives the
        // call: `cancel` is held to the end of this function.
        // SAFETY: `abort_when_set` reads `user_data` as the `AtomicBool`
        // inside `cancel`, which lives until `full` has returned.
        unsafe {
            params.set_abort_callback(Some(abort_when_set));
            params.set_abort_callback_user_data(Arc::as_ptr(&cancel) as *mut std::ffi::c_void);
        }
        // Whisper calls back as it starts each window, with how far into
        // the sound it is; the window it starts reads thirty seconds more.
        let window = (30.0 / request.window).min(1.0) as f32;
        progress(JobStage::Working {
            done: 0.0,
            next: window,
        });
        params.set_progress_callback_safe(move |percent: i32| {
            let done = (percent as f32 / 100.0).clamp(0.0, 1.0);
            progress(JobStage::Working {
                done,
                next: (done + window).min(1.0),
            });
        });

        // An abort ends whisper's run as an error of its own - "failed to
        // encode", -6 - so a Cancel read as a failure, and the person was
        // told transcription failed when they had stopped it (#388).
        if let Err(error) = state.full(params, &samples) {
            if cancel.load(Ordering::Relaxed) {
                return Err("transcription cancelled".to_owned());
            }
            return Err(format!("transcription failed: {error}"));
        }
        if cancel.load(Ordering::Relaxed) {
            return Err("transcription cancelled".to_owned());
        }

        Ok(state
            .as_iter()
            .filter_map(|segment| {
                // Whisper's timestamps are centiseconds.
                let start = segment.start_timestamp() as f64 / 100.0;
                let end = segment.end_timestamp() as f64 / 100.0;
                let text = segment.to_str_lossy().ok()?.trim().to_owned();
                keep_segment(start, end, text)
            })
            .collect())
    }

    /// Asks the running transcription to stop at its next check.
    pub fn cancel(&self) {
        self.gate.cancel();
    }

    /// Whether a transcription is running.
    pub fn is_busy(&self) -> bool {
        self.gate.is_busy()
    }
}

/// Whisper marks silence and music with bracketed stage directions
/// ("[BLANK_AUDIO]", "(upbeat music)"). Those are not captions, and neither
/// is an empty or degenerate span.
fn keep_segment(start: f64, end: f64, text: String) -> Option<Segment> {
    if text.is_empty() || (text.starts_with('[') && text.ends_with(']')) {
        return None;
    }
    (end > start).then_some(Segment { start, end, text })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_directions_and_degenerate_spans_are_not_captions() {
        assert_eq!(
            keep_segment(0.0, 2.5, " Hello there.".trim().to_owned()).map(|s| s.text),
            Some("Hello there.".to_owned())
        );
        assert!(keep_segment(2.5, 2.5, "degenerate".to_owned()).is_none());
        assert!(keep_segment(3.0, 4.0, "[BLANK_AUDIO]".to_owned()).is_none());
        assert!(keep_segment(3.0, 4.0, String::new()).is_none());
    }

    #[test]
    fn every_known_model_is_asked_of_the_mirror_before_upstream() {
        for model in KNOWN_MODELS {
            let file = model_archive(model.id);
            assert_eq!(file, format!("ggml-{}.bin", model.id));
            match model.upstream {
                // A fine-tune's publisher names the file as he likes; the
                // pin to a commit is what keeps the digest meaning it.
                Some(url) => {
                    assert_eq!(model_upstream(model.id), url);
                    assert!(url.contains("/resolve/") && !url.contains("/resolve/main/"));
                }
                None => assert!(model_upstream(model.id).ends_with(&file)),
            }
            let sources = concat_host::models::sources(&file, &model_upstream(model.id));
            let (mirror, upstream) = (&sources[0], &sources[1]);
            assert!(mirror.contains(concat_host::models::RELEASE));
            assert!(mirror.ends_with(&file));
            assert_eq!(*upstream, model_upstream(model.id));
            assert!(model.approx_bytes > 0);
        }
    }

    #[test]
    fn status_lists_every_model_undownloaded_in_an_empty_data_dir() {
        let scratch =
            std::env::temp_dir().join(format!("concat-whisper-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        let status = Transcriber::status(&AppDirs::under(&scratch)).expect("status");
        assert_eq!(status.models.len(), KNOWN_MODELS.len());
        assert!(status.models.iter().all(|model| !model.downloaded));
        let _ = std::fs::remove_dir_all(&scratch);
    }
}

#[cfg(test)]
mod real_audio {
    use super::*;

    /// The whole path through whisper on a real file with a downloaded
    /// model - the thing the unit tests cannot cover, and what the abort
    /// hook broke. Ignored: it wants the app's model directory and a file
    /// named in CONCAT_TRANSCRIBE_AUDIO.
    ///
    ///   CONCAT_TRANSCRIBE_AUDIO=speech.wav cargo test -p concat-speech -- --ignored real_audio
    #[test]
    #[ignore = "needs a downloaded tiny.en and CONCAT_TRANSCRIBE_AUDIO"]
    fn transcribes_a_file_with_the_installed_model() {
        let Ok(audio) = std::env::var("CONCAT_TRANSCRIBE_AUDIO") else {
            eprintln!("CONCAT_TRANSCRIBE_AUDIO not set; nothing to transcribe");
            return;
        };
        let dirs = AppDirs::locate().expect("the app's directories");
        let transcriber = Transcriber::new();
        let request = TranscribeRequest {
            path: audio,
            audio_stream: None,
            source_start: 0.0,
            window: 30.0,
            model_id: "tiny.en".to_owned(),
            device: "auto".to_owned(),
        };
        let segments = transcriber
            .transcribe(&dirs, &request, |stage| eprintln!("{stage:?}"))
            .expect("transcription");
        for segment in &segments {
            eprintln!("{:.2}-{:.2} {}", segment.start, segment.end, segment.text);
        }
        assert!(!segments.is_empty(), "no words heard");
    }
}
