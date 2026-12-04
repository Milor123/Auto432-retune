//! `Auto432` — an A4 reference estimator that retunes tonal music to a target tuning.
//!
//! The DSP engine lives in [`dsp`], written so `process_sample()` performs no heap allocation and
//! does not assume a fixed block size: Equalizer APO's `audiodg.exe` host passes varying block
//! sizes and cannot tolerate allocation on the audio thread.
//!
//! The plugin is deliberately headless (`editor()` returns `None`). The hosts we target —
//! Equalizer APO and Mixomo's VST3 fork — are configuration files and audio services, not plugin
//! GUIs. Exposing the parameters through the host's native parameter interface keeps the audio
//! thread free of any UI dependency.

// The VST3 export macro expands to code containing a trailing semicolon in expression position.
// That is a warning inside `vst3_com`, not something this crate can fix.
#![allow(semicolon_in_expressions_from_non_local_macros)]

use nih_plug::prelude::*;
use std::sync::Arc;

pub mod dsp;

use dsp::{Auto432Dsp, DspParams};

/// The plugin name shown in host lists.
const PLUGIN_NAME: &str = "Auto432";

struct Auto432 {
    params: Arc<Auto432Params>,
    /// `None` until the host reports a sample rate in `initialize()`.
    dsp: Option<Auto432Dsp>,
    /// The latest telemetry snapshot, kept so `process()` does not need to hold a borrow on `dsp`
    /// across the whole block.
    sample_rate: f32,
    /// Whether the host has already been told about this plugin's reported latency.
    latency_reported: bool,
}

#[derive(Params)]
struct Auto432Params {
    /// The A4 reference frequency to retune towards.
    #[id = "target"]
    pub target_hz: FloatParam,

    /// A4 estimates below this value are assumed to already be at or under the target and are left
    /// untouched, so a 432 Hz track is never dragged down to 424 Hz.
    #[id = "minhz"]
    pub min_detect_hz: FloatParam,

    /// Upper bound of the capture range, covering 440, 442, 444 and 446 Hz tunings.
    #[id = "maxhz"]
    pub max_detect_hz: FloatParam,

    /// Half-width of the bypass window around `target_hz`.
    #[id = "deadz"]
    pub deadzone_hz: FloatParam,

    /// Minimum circular concentration (Rayleigh R over the 100-cent circle) for the estimator to
    /// trust its measurement. 0 is a uniform spread and 1 a single sharp peak; wide vibrato sits
    /// around 0.3-0.5 and speech below 0.18. Raise it to reject more, lower it to engage on sparse
    /// or percussive material.
    #[id = "conf"]
    pub confidence_thresh: FloatParam,

    /// Length of the pitch shifter's grain window.
    #[id = "winms"]
    pub window_ms: FloatParam,

    /// Hard bypass: audio passes through bit-for-bit.
    #[id = "bypass"]
    pub bypass: BoolParam,
}

impl Default for Auto432Params {
    fn default() -> Self {
        Self {
            target_hz: FloatParam::new(
                "Target A4",
                432.0,
                FloatRange::Linear {
                    min: 415.0,
                    max: 444.0,
                },
            )
            .with_step_size(0.1)
            .with_unit(" Hz")
            .with_value_to_string(formatters::v2s_f32_rounded(1)),

            min_detect_hz: FloatParam::new(
                "Min Detect",
                435.0,
                FloatRange::Linear {
                    min: 433.0,
                    max: 441.0,
                },
            )
            .with_step_size(0.1)
            .with_unit(" Hz")
            .with_value_to_string(formatters::v2s_f32_rounded(1)),

            max_detect_hz: FloatParam::new(
                "Max Detect",
                447.0,
                FloatRange::Linear {
                    min: 441.0,
                    max: 450.0,
                },
            )
            .with_step_size(0.1)
            .with_unit(" Hz")
            .with_value_to_string(formatters::v2s_f32_rounded(1)),

            deadzone_hz: FloatParam::new(
                "Deadzone",
                2.0,
                FloatRange::Linear {
                    min: 0.5,
                    max: 4.0,
                },
            )
            .with_step_size(0.1)
            .with_unit(" Hz")
            .with_value_to_string(formatters::v2s_f32_rounded(1)),

            confidence_thresh: FloatParam::new(
                "Confidence",
                0.25,
                FloatRange::Linear {
                    min: 0.15,
                    max: 0.80,
                },
            )
            .with_step_size(0.01)
            .with_value_to_string(formatters::v2s_f32_rounded(2)),

            window_ms: FloatParam::new(
                "Window",
                50.0,
                FloatRange::Linear {
                    min: 30.0,
                    max: 120.0,
                },
            )
            .with_step_size(1.0)
            .with_unit(" ms")
            .with_value_to_string(formatters::v2s_f32_rounded(0)),

            bypass: BoolParam::new("Bypass", false),
        }
    }
}

impl Default for Auto432 {
    fn default() -> Self {
        Self {
            params: Arc::new(Auto432Params::default()),
            dsp: None,
            sample_rate: 48_000.0,
            latency_reported: false,
        }
    }
}

impl Auto432 {
    /// Snapshot the host's parameter values into the plain struct the DSP engine consumes.
    ///
    /// This runs once per block, not per sample, and only copies `f32`/`bool` values.
    fn snapshot_params(&self) -> DspParams {
        DspParams {
            target_hz: self.params.target_hz.value(),
            min_detect_hz: self.params.min_detect_hz.value(),
            max_detect_hz: self.params.max_detect_hz.value(),
            deadzone_hz: self.params.deadzone_hz.value(),
            confidence_thresh: self.params.confidence_thresh.value(),
            window_ms: self.params.window_ms.value(),
            force_bypass: self.params.bypass.value(),
        }
    }
}

impl Plugin for Auto432 {
    const NAME: &'static str = PLUGIN_NAME;
    const VENDOR: &'static str = "Clonitaditos";
    const URL: &'static str = "https://github.com/Clonitaditos";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    /// A single stereo layout. Mono sources are handled by Equalizer APO's own channel
    /// negotiation; we do not advertise a mono layout because the pitch shifter is written for
    /// stereo buffers and a mono variant would need a separate code path for no benefit here.
    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout {
        main_input_channels: NonZeroU32::new(2),
        main_output_channels: NonZeroU32::new(2),
        aux_input_ports: &[],
        aux_output_ports: &[],
        names: PortNames::const_default(),
    }];

    const MIDI_INPUT: MidiConfig = MidiConfig::None;
    const MIDI_OUTPUT: MidiConfig = MidiConfig::None;

    /// Parameters are only read once per block, so sample-accurate automation would buy nothing
    /// while making the host split buffers more aggressively.
    const SAMPLE_ACCURATE_AUTOMATION: bool = false;

    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn initialize(
        &mut self,
        _audio_io_layout: &AudioIOLayout,
        buffer_config: &BufferConfig,
        context: &mut impl InitContext<Self>,
    ) -> bool {
        self.sample_rate = buffer_config.sample_rate;
        self.dsp = Some(Auto432Dsp::new(buffer_config.sample_rate));

        // The pitch shifter reads from a ring buffer up to one window ahead of the write head. The
        // reported latency lets the host compensate for it when it matters; Equalizer APO ignores
        // it, which is fine for a listening chain.
        if !self.latency_reported {
            let latency = (buffer_config.sample_rate * 0.120).round() as u32;
            context.set_latency_samples(latency);
            self.latency_reported = true;
        }

        true
    }

    fn reset(&mut self) {
        if let Some(dsp) = &mut self.dsp {
            dsp.reset();
        }
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        _aux: &mut AuxiliaryBuffers,
        _context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        // Snapshot the parameters before borrowing the engine: both live on `self`, and the
        // engine needs a mutable borrow for the whole block.
        let params = self.snapshot_params();

        let Some(dsp) = &mut self.dsp else {
            // `process()` before `initialize()` means the host misbehaved. Pass audio through
            // rather than dropping it.
            return ProcessStatus::Normal;
        };

        let channels = buffer.as_slice();
        if channels.len() < 2 {
            // Defensive: the declared layout is stereo, so a mono buffer means the host ignored
            // the layout. Process what we can without panicking.
            for sample in channels.iter_mut().flat_map(|channel| channel.iter_mut()) {
                let (out, _) = dsp.process_sample(*sample, *sample, &params);
                *sample = out;
            }
            return ProcessStatus::Normal;
        }

        let (left, right) = channels.split_at_mut(1);
        let left = &mut left[0];
        let right = &mut right[0];

        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let (out_l, out_r) = dsp.process_sample(*l, *r, &params);
            *l = out_l;
            *r = out_r;
        }

        ProcessStatus::Normal
    }
}

impl Vst3Plugin for Auto432 {
    /// The identity of this plugin as far as every VST3 host is concerned. Changing these bytes
    /// makes hosts treat the plugin as a different plugin and break existing saved state, so it is
    /// permanent. Note Equalizer APO's `VSTPlugin:` line spells this out in hex, see README.
    const VST3_CLASS_ID: [u8; 16] = *b"Clonitaditos432X";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Tools];
}

nih_export_vst3!(Auto432);