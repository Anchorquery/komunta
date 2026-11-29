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
    /// Total memory reported by the GPU backend; None means unavailable.
    pub gpu_memory: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
/// The device a particular job will actually use.
pub struct Selection {
    /// Its user-visible hardware name.
    pub name: String,
    /// Whether the model must be initialised for GPU processing.
    pub use_gpu: bool,
}

impl Hardware {
    /// Whether the available GPU can hold the estimated model footprint.
    pub fn gpu_fits(&self, required: u64) -> bool {
        self.gpu.is_some() && self.gpu_memory.is_none_or(|bytes| bytes >= required)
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
        })
    }
}

/// A conservative estimate, not a guarantee: weights plus working buffers.
pub fn estimated_memory(weights: u64, models: usize) -> u64 {
    weights.saturating_mul(3) / 2 + (models as u64).saturating_mul(1 << 30)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hardware(memory: Option<u64>) -> Hardware {
        Hardware {
            cpu: "CPU".into(),
            gpu: Some("GPU".into()),
            gpu_memory: memory,
        }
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
                use_gpu: true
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
                use_gpu: false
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
