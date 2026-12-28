//! Device policy shared by transcription, montage analysis and their UI.
//! Hardware is supplied by the caller so the choices can be tested without a GPU.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
/// The user's processing preference, independent of the available hardware.
pub enum Preference {
    /// Choose the recommended available device.
    #[default]
    Auto,
    /// Keep processing on the CPU even when a GPU is available.
    Cpu,
    /// Require a GPU; report an error rather than silently using CPU.
    Gpu,
}

impl Preference {
    /// Read a saved setting; old or unknown settings retain automatic mode.
    pub fn from_id(id: &str) -> Self {
        match id {
            "cpu" => Self::Cpu,
            "gpu" => Self::Gpu,
            _ => Self::Auto,
        }
    }

    /// The stable id written to preferences and API requests.
    pub fn id(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Cpu => "cpu",
            Self::Gpu => "gpu",
        }
    }
}

#[derive(Clone, Debug)]
/// Hardware reported by the processing backend.
pub struct Hardware {
    /// The CPU's user-visible name.
    pub cpu: String,
    /// A compatible GPU's name, when available.
    pub gpu: Option<String>,
    /// Memory free on the GPU right now; None means unknown. Free, not
    /// total: another program's share of the card is not ours to use.
    pub gpu_memory: Option<u64>,
    /// Memory free in the machine right now; None means unknown.
    pub cpu_memory: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
/// The device a particular job will actually use.
pub struct Selection {
    /// Its user-visible hardware name.
    pub name: String,
    /// Whether the model must be initialised for GPU processing.
    pub use_gpu: bool,
    /// The CPU to finish on if the GPU runs out of memory. None on the CPU,
    /// and for a GPU the user asked for by name: that one fails instead.
    pub cpu_fallback: Option<String>,
}

impl Selection {
    /// The CPU's selection a failed GPU run goes on with, if it may.
    pub fn fallback(&self) -> Option<Self> {
        self.cpu_fallback.clone().map(|name| Self {
            name,
            use_gpu: false,
            cpu_fallback: None,
        })
    }
}

/// What to do before loading one more model (see [`Hardware::room`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Room {
    /// Load it.
    Load,
    /// Let the models already loaded go first, then ask again.
    Unload,
    /// Go on without the GPU, then ask again.
    Fallback,
    /// Not even the model's bare needs are free: loading it would fail, or
    /// take the rest of the machine down with it.
    Short {
        /// Bytes it needs at the least.
        needed: u64,
        /// Bytes free.
        free: u64,
    },
}

impl Hardware {
    /// Whether the available GPU can hold the estimated model footprint.
    pub fn gpu_fits(&self, required: u64) -> bool {
        self.gpu.is_some() && self.gpu_memory.is_none_or(|bytes| bytes >= required)
    }

    /// The memory free on the device in use.
    pub fn free(&self, use_gpu: bool) -> Option<u64> {
        if use_gpu {
            self.gpu_memory
        } else {
            self.cpu_memory
        }
    }

    /// Whether a model of `weights` bytes can be loaded on `device` beside
    /// the ones already there (`loaded`), or what has to give first.
    pub fn room(&self, device: &Selection, weights: u64, loaded: bool) -> Room {
        let Some(free) = self.free(device.use_gpu) else {
            return Room::Load;
        };
        if free >= estimated_memory(weights) {
            return Room::Load;
        }
        if loaded {
            return Room::Unload;
        }
        if device.cpu_fallback.is_some() {
            return Room::Fallback;
        }
        let needed = least_memory(weights);
        if free < needed {
            return Room::Short { needed, free };
        }
        Room::Load
    }

    /// Honour explicit choices; automatic mode uses the memory recommendation.
    pub fn select(&self, preference: Preference, required: u64) -> Result<Selection, String> {
        let use_gpu = match preference {
            Preference::Cpu => false,
            Preference::Auto => self.gpu_fits(required),
            Preference::Gpu if self.gpu.is_some() => true,
            Preference::Gpu => {
                return Err(
                    "GPU selected, but no compatible GPU is available; select Automatic or CPU"
                        .into(),
                );
            }
        };
        Ok(Selection {
            name: if use_gpu {
                self.gpu.as_ref().unwrap().clone()
            } else {
                self.cpu.clone()
            },
            use_gpu,
            cpu_fallback: (use_gpu && preference == Preference::Auto).then(|| self.cpu.clone()),
        })
    }
}

/// A conservative estimate for one model, not a guarantee: weights plus
/// working buffers.
pub fn estimated_memory(weights: u64) -> u64 {
    (weights.saturating_mul(3) / 2).saturating_add(1 << 30)
}

/// What one model cannot do without: its weights, and the 1.2 GB of buffers
/// a large one was seen to take, less for a small one.
pub fn least_memory(weights: u64) -> u64 {
    weights.saturating_add(weights.min(5 << 28))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hardware(memory: Option<u64>) -> Hardware {
        Hardware {
            cpu: "CPU".into(),
            gpu: Some("GPU".into()),
            gpu_memory: memory,
            cpu_memory: None,
        }
    }

    fn device(use_gpu: bool, fallback: bool) -> Selection {
        Selection {
            name: if use_gpu { "GPU" } else { "CPU" }.into(),
            use_gpu,
            cpu_fallback: fallback.then(|| "CPU".into()),
        }
    }

    /// A large whisper model's weights.
    const LARGE: u64 = 3 << 30;

    #[test]
    fn a_model_loads_beside_the_others_while_there_is_room() {
        let gpu = device(true, true);
        assert_eq!(hardware(Some(12 << 30)).room(&gpu, LARGE, true), Room::Load);
        assert_eq!(hardware(None).room(&gpu, LARGE, true), Room::Load);
    }

    #[test]
    fn a_full_card_gives_up_the_loaded_models_before_the_gpu_itself() {
        // ComfyUI holding nine of the twelve gigabytes: the crash of 0.2.18.
        let full = hardware(Some(3 << 30));
        let gpu = device(true, true);
        assert_eq!(full.room(&gpu, LARGE, true), Room::Unload);
        assert_eq!(full.room(&gpu, LARGE, false), Room::Fallback);
        assert_eq!(gpu.fallback(), Some(device(false, false)));
    }

    #[test]
    fn a_machine_without_the_bare_minimum_says_so_instead_of_loading() {
        let mut hardware = hardware(None);
        let cpu = device(false, false);
        hardware.cpu_memory = Some(2 << 30);
        assert_eq!(
            hardware.room(&cpu, LARGE, false),
            Room::Short {
                needed: (3 << 30) + (5 << 28),
                free: 2 << 30
            }
        );
        // Under the estimate and over the minimum: tight, and it loads.
        hardware.cpu_memory = Some(5 << 30);
        assert_eq!(hardware.room(&cpu, LARGE, false), Room::Load);
    }

    #[test]
    fn a_gpu_chosen_by_name_is_not_swapped_for_the_cpu() {
        let hardware = hardware(Some(1 << 30));
        let chosen = hardware.select(Preference::Gpu, LARGE).unwrap();
        assert_eq!(chosen.fallback(), None);
        assert!(matches!(
            hardware.room(&chosen, LARGE, false),
            Room::Short { .. }
        ));
    }

    #[test]
    fn automatic_uses_a_gpu_that_fits_the_models() {
        let selected = hardware(Some(12 << 30))
            .select(Preference::Auto, 8 << 30)
            .unwrap();
        assert_eq!(
            selected,
            Selection {
                name: "GPU".into(),
                use_gpu: true,
                cpu_fallback: Some("CPU".into()),
            }
        );
    }

    #[test]
    fn automatic_prefers_cpu_when_gpu_memory_is_too_small() {
        let selected = hardware(Some(2 << 30))
            .select(Preference::Auto, 8 << 30)
            .unwrap();
        assert_eq!(
            selected,
            Selection {
                name: "CPU".into(),
                use_gpu: false,
                cpu_fallback: None,
            }
        );
    }

    #[test]
    fn an_explicit_cpu_choice_overrides_an_available_gpu() {
        assert!(
            !hardware(Some(12 << 30))
                .select(Preference::Cpu, 1)
                .unwrap()
                .use_gpu
        );
    }

    #[test]
    fn an_explicit_gpu_choice_is_kept_even_when_the_estimate_warns() {
        assert!(
            hardware(Some(2 << 30))
                .select(Preference::Gpu, 8 << 30)
                .unwrap()
                .use_gpu
        );
    }

    #[test]
    fn cpu_only_hardware_works_in_auto_but_rejects_forced_gpu() {
        let hardware = Hardware {
            cpu: "CPU".into(),
            gpu: None,
            gpu_memory: None,
            cpu_memory: None,
        };
        assert!(!hardware.select(Preference::Auto, 1).unwrap().use_gpu);
        assert!(hardware.select(Preference::Gpu, 1).is_err());
    }

    #[test]
    fn unknown_memory_does_not_hide_a_compatible_gpu() {
        assert!(hardware(None).select(Preference::Auto, 1).unwrap().use_gpu);
    }

    #[test]
    fn unknown_preferences_preserve_automatic_compatibility() {
        assert_eq!(Preference::from_id("old-setting"), Preference::Auto);
        for preference in [Preference::Auto, Preference::Cpu, Preference::Gpu] {
            assert_eq!(Preference::from_id(preference.id()), preference);
        }
    }
}
