//! Auto432 DSP engine: A4 reference estimation plus a single-head splice pitch shifter.
//!
//! # Estimating A4
//!
//! The estimator works directly on the *spectral partials* of each analysis hop, using circular
//! statistics on the 100-cent circle (Dressler & Streich style). There is no deviation histogram,
//! no binning and no Gaussian scoring: each partial contributes a unit phasor whose angle is its
//! deviation from [`REF_CENTER_HZ`], and the concentration of those phasors is the confidence.
//!
//! Two design points matter and are easy to get wrong:
//!
//! * **The reference must sit in the middle of the operating range.** A ±50-cent domain only spans
//!   one semitone, so centring it on 440 Hz would leave it covering `[427.5, 452.9]` and place 432 Hz
//!   right at the edge. Centring on 438 Hz covers `[425.5, 450.8]`, which holds the whole capture
//!   range with margin at both ends.
//! * **The search must never span more than one semitone.** 12-TET repeats every 100 cents, so a
//!   wider domain contains exact ties: 442 Hz and 417.19 Hz land on identical grid positions. A
//!   search that spans 204 cents therefore picks whichever tie comes first, which is how a 442 Hz
//!   track was read as 417 Hz.
//!
//! Relative to a fixed centre, 418 Hz and 442.85 Hz are genuinely the same measurement — that is an
//! identity of 12-TET temperament, not a numerical defect, so it is not something the estimator can
//! or should try to resolve. The domain is the musical range `425.5..450.8` and material outside it
//! is treated as off-grid and left alone.
//!
//! # Real-time constraints
//!
//! This runs inside Windows' `audiodg.exe` via Equalizer APO, so `process_sample()` and the analysis
//! hop allocate nothing: every buffer is a fixed array or a pre-sized field, and the percentile
//! filter sorts a 26-element stack array.

use rustfft::{num_complex::Complex, Fft, FftPlanner};
use std::sync::Arc;

const FFT_SIZE: usize = 8192;
const HOP_SIZE: usize = 2048;
const RING_SIZE: usize = 16384;
const RING_MASK: usize = RING_SIZE - 1;
const HALF_FFT: usize = FFT_SIZE / 2;

/// Centre of the ±50-cent circular domain.
///
/// Covers `[425.53, 450.83]` Hz, so the whole capture range plus a safety margin on both ends sits
/// inside the domain without wrapping.
const REF_CENTER_HZ: f32 = 438.0;

/// Maximum number of partials kept per hop.
///
/// They are collected in ascending frequency order, which keeps the low partials — the ones with
/// the least inharmonicity — when a hop has more peaks than slots.
const MAX_PARTIALS: usize = 32;

/// Number of background bins sampled on each side of a candidate peak.
const BG_TAPS_SIDE: usize = 13;

/// Bins skipped next to the peak before sampling the background, so the mainlobe of the
/// Blackman-Harris window is not mistaken for noise.
const BG_GUARD_BINS: usize = 3;

/// Lower edge of the analysed band, in Hz. Below this the signal is mostly rumble.
const BAND_LO_HZ: f32 = 130.0;

/// Upper edge of the analysed band, in Hz. Above this, cymbals and noise dominate.
const BAND_HI_HZ: f32 = 2400.0;

/// Smallest read delay the splice head may sit at. Four samples is 0.08 ms at 48 kHz: the dry/wet
/// fade during engagement is therefore inaudible, because both signals are the same audio.
const SPLICE_MIN_DELAY: usize = 4;

/// Far edge of the splice search window, as a fraction of the head's current delay.
///
/// One half makes the jump range `[delay - search, delay]` span an octave, which is the condition
/// for *every* period up to `1 / delay` to have a multiple inside the range. A fixed window instead
/// leaves a blind spot: at a 35 ms delay with a 14 ms search the jump runs [20.9, 34.9] ms, and a
/// bass note between 48 and 57 Hz has its first cycle below that window and its second above it.
const SPLICE_SEARCH_FRACTION: f32 = 0.5;

/// Absolute ceiling on the search window, in seconds, purely to bound the CPU cost.
///
/// Half of the largest permitted window (80 ms) is 40 ms.
const SPLICE_SEARCH_MAX_S: f32 = 0.040;

/// Length of the correlation window used to compare two candidate splice points, in seconds.
const SPLICE_CORR_S: f32 = 0.012;

/// Duration of the splice crossfade, in seconds.
///
/// This is the whole point of the redesign: two heads overlap for 10 ms once every ~1.5 s, instead
/// of overlapping continuously.
const SPLICE_XFADE_S: f32 = 0.010;

/// Duration of the fade from dry to wet when the shifter engages, in seconds.
const ENGAGE_FADE_S: f32 = 0.005;

/// Duration of the fade from wet back to dry when the shifter disengages, in seconds.
const DISENGAGE_FADE_S: f32 = 0.015;

/// Whether the pitch shifter is off, running, or on its way back to dry.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ShifterState {
    Bypass,
    Active,
    Disengaging,
}

#[derive(Clone, Copy)]
pub struct DspParams {
    pub target_hz: f32,         // Por defecto: 432.0
    pub min_detect_hz: f32,     // Por defecto: 435.0 (debajo se asume ya en destino)
    pub max_detect_hz: f32,     // Por defecto: 447.0
    pub deadzone_hz: f32,       // Por defecto: 2.0
    pub confidence_thresh: f32, // Por defecto: 0.25 (Rayleigh R mínimo)
    pub window_ms: f32,         // Por defecto: 38.0
    pub force_bypass: bool,
}

impl Default for DspParams {
    fn default() -> Self {
        Self {
            target_hz: 432.0,
            min_detect_hz: 435.0,
            max_detect_hz: 447.0,
            deadzone_hz: 2.0,
            confidence_thresh: 0.25,
            window_ms: 38.0,
            force_bypass: false,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Telemetry {
    pub detected_a4: f32,
    pub confidence: f32,
    pub active_ratio: f32,
    pub is_shifting: bool,
}

/// A read-only snapshot of the estimator's internal state, for diagnostics and tests.
#[derive(Clone, Default)]
pub struct DebugSnapshot {
    pub tonal_ratio: f32,
    pub r_time: f32,
    pub r_lock: f32,
    pub partials: usize,
    pub raw_peaks: usize,
    pub salience_pass: usize,
    pub locked_a4: Option<f32>,
    pub locked_cents: Option<f32>,
    pub music_hops: u32,
    pub non_music_hops: u32,
    pub ema_cents: f32,
}

pub struct Auto432Dsp {
    sample_rate: f32,
    fft: Arc<dyn Fft<f32>>,

    // Analysis buffers, all pre-allocated.
    window: Vec<f32>,
    mono_ring: Vec<f32>,
    mono_wpos: usize,
    hop_counter: usize,
    hop_energy: f32,
    fft_buf: Vec<Complex<f32>>,
    fft_scratch: Vec<Complex<f32>>,
    mag: Vec<f32>,

    /// Partials of the current hop: `(frequency_hz, weight)`, ascending in frequency.
    /// Fixed capacity, reused each hop.
    partials: [(f32, f32); MAX_PARTIALS],
    partials_len: usize,

    /// Whether the current hop carried tonal content, and how much of it.
    tonal_ratio: f32,

    // Circular statistics accumulated over time, as an EMA of unit phasors.
    ema_c: f32,
    ema_s: f32,
    ema_w: f32,
    ema_decay: f32,
    r_time: f32,

    /// Flat circular accumulator used while acquiring the lock. Deliberately un-decayed: every hop
    /// of a vibrato cycle then carries equal weight, so the extremes cannot bias the centre.
    lock_c: f32,
    lock_s: f32,
    lock_n: u32,

    /// Same, for re-locking after a track change.
    relock_c: f32,
    relock_s: f32,
    relock_n: u32,

    locked_cents: Option<f32>,
    locked_a4: Option<f32>,

    silence_hops: u32,
    music_hops: u32,
    non_music_hops: u32,
    relock_hops: u32,

    // Pitch shifter: a single read head that drifts backwards and is spliced forward again.
    //
    // The previous design ran two heads 25 ms apart and crossfaded them continuously. Because the
    // correction is small (440 -> 432 is 1.82 %), a full cycle took ~2.75 s, so for well over a
    // second at a time two copies of the signal were audible 25 ms apart. On dry material that is
    // the classic slapback / "second voice". Measured: 45 of 45 transients left a ghost peak 11.5 dB
    // below the click. See tests/echo.rs.
    buf_l: Vec<f32>,
    buf_r: Vec<f32>,
    /// Mono copy of the input, used by the splice search so it does not recompute the stereo mix.
    buf_m: Vec<f32>,
    wpos: usize,
    state: ShifterState,
    /// Read delay of the active head, in samples.
    delay_a: f32,
    /// Read delay the active head is heading towards during a splice, in samples.
    delay_b: f32,
    xfade_rem: u32,
    xfade_total: u32,
    engage_rem: u32,
    engage_total: u32,
    disengage_rem: u32,
    disengage_total: u32,
    current_ratio: f32,
    target_ratio: f32,
    target_wet: f32,
    /// Smoothing coefficient for the ratio, so engaging glides instead of jumping.
    ratio_smooth: f32,
    /// Fast mono envelope (~10 ms), used to hide a splice in a natural gap between syllables.
    short_env: f32,
    /// Slow mono envelope (~400 ms): the recent level the fast one is compared against. A dip is
    /// only a dip relative to this, so a quiet master does not splice constantly.
    slow_env: f32,
    env_coeff: f32,
    slow_env_coeff: f32,

    // Diagnostics.
    raw_peaks_dbg: usize,
    salience_pass_dbg: usize,

    pub telemetry: Telemetry,
}

impl Auto432Dsp {
    pub fn new(sample_rate: f32) -> Self {
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(FFT_SIZE);
        let scratch_len = fft.get_inplace_scratch_len();

        // 4-term Blackman-Harris: sidelobes at -92 dB instead of Hann's -31.5 dB, which removes the
        // numerical microlobes that were passing the salience test as if they were partials.
        let window: Vec<f32> = (0..FFT_SIZE)
            .map(|i| {
                let x = std::f32::consts::TAU * i as f32 / (FFT_SIZE - 1) as f32;
                0.35875 - 0.48829 * x.cos() + 0.14128 * (2.0 * x).cos()
                    - 0.01168 * (3.0 * x).cos()
            })
            .collect();

        // 120 ms glide for the ratio, so the correction arrives without a visible jump.
        let ratio_smooth = 1.0 - (-1.0 / (0.12 * sample_rate.max(8000.0))).exp();

        // 10 ms envelope, fast enough to notice the gap between two syllables.
        let env_coeff = 1.0 - (-1.0 / (0.010 * sample_rate.max(8000.0))).exp();
        // 400 ms envelope, the level a dip is measured against.
        let slow_env_coeff = 1.0 - (-1.0 / (0.400 * sample_rate.max(8000.0))).exp();

        // 0.85 s memory for the running confidence, expressed per hop so it is sample-rate
        // independent.
        let hops_per_sec = sample_rate / HOP_SIZE as f32;
        let ema_decay = (-1.0 / (0.85 * hops_per_sec)).exp();

        Self {
            sample_rate,
            fft,
            window,
            mono_ring: vec![0.0; FFT_SIZE],
            mono_wpos: 0,
            hop_counter: 0,
            hop_energy: 0.0,
            fft_buf: vec![Complex::new(0.0, 0.0); FFT_SIZE],
            fft_scratch: vec![Complex::new(0.0, 0.0); scratch_len],
            mag: vec![0.0; HALF_FFT + 1],
            partials: [(0.0, 0.0); MAX_PARTIALS],
            partials_len: 0,
            tonal_ratio: 0.0,
            ema_c: 0.0,
            ema_s: 0.0,
            ema_w: 0.0,
            ema_decay,
            r_time: 0.0,
            lock_c: 0.0,
            lock_s: 0.0,
            lock_n: 0,
            relock_c: 0.0,
            relock_s: 0.0,
            relock_n: 0,
            locked_cents: None,
            locked_a4: None,
            silence_hops: 0,
            music_hops: 0,
            non_music_hops: 0,
            relock_hops: 0,
            buf_l: vec![0.0; RING_SIZE],
            buf_r: vec![0.0; RING_SIZE],
            buf_m: vec![0.0; RING_SIZE],
            wpos: 0,
            state: ShifterState::Bypass,
            delay_a: SPLICE_MIN_DELAY as f32,
            delay_b: SPLICE_MIN_DELAY as f32,
            xfade_rem: 0,
            xfade_total: 0,
            engage_rem: 0,
            engage_total: 0,
            disengage_rem: 0,
            disengage_total: 0,
            current_ratio: 1.0,
            target_ratio: 1.0,
            target_wet: 0.0,
            ratio_smooth,
            short_env: 0.0,
            slow_env: 0.0,
            env_coeff,
            slow_env_coeff,
            raw_peaks_dbg: 0,
            salience_pass_dbg: 0,
            telemetry: Telemetry {
                detected_a4: 0.0,
                confidence: 0.0,
                active_ratio: 1.0,
                is_shifting: false,
            },
        }
    }

    /// Copy the estimator's current internal state. Diagnostics only; changes nothing.
    pub fn debug_snapshot(&self) -> DebugSnapshot {
        DebugSnapshot {
            tonal_ratio: self.tonal_ratio,
            r_time: self.r_time,
            r_lock: self.lock_r(),
            partials: self.partials_len,
            raw_peaks: self.raw_peaks_dbg,
            salience_pass: self.salience_pass_dbg,
            locked_a4: self.locked_a4,
            locked_cents: self.locked_cents,
            music_hops: self.music_hops,
            non_music_hops: self.non_music_hops,
            ema_cents: self.ema_center_cents(),
        }
    }

    /// The partials of the most recent hop. Diagnostics only.
    pub fn debug_partials(&self) -> &[(f32, f32)] {
        &self.partials[..self.partials_len]
    }

    pub fn reset(&mut self) {
        self.mono_ring.fill(0.0);
        self.buf_l.fill(0.0);
        self.buf_r.fill(0.0);
        self.buf_m.fill(0.0);
        self.mono_wpos = 0;
        self.hop_counter = 0;
        self.hop_energy = 0.0;
        self.partials_len = 0;
        self.tonal_ratio = 0.0;
        self.ema_c = 0.0;
        self.ema_s = 0.0;
        self.ema_w = 0.0;
        self.r_time = 0.0;
        self.reset_lock_accumulators();
        self.silence_hops = 0;
        self.music_hops = 0;
        self.non_music_hops = 0;
        self.relock_hops = 0;
        self.wpos = 0;
        self.state = ShifterState::Bypass;
        self.delay_a = SPLICE_MIN_DELAY as f32;
        self.delay_b = SPLICE_MIN_DELAY as f32;
        self.xfade_rem = 0;
        self.xfade_total = 0;
        self.engage_rem = 0;
        self.engage_total = 0;
        self.disengage_rem = 0;
        self.disengage_total = 0;
        self.current_ratio = 1.0;
        self.target_ratio = 1.0;
        self.target_wet = 0.0;
        self.short_env = 0.0;
        self.slow_env = 0.0;
        self.telemetry = Telemetry {
            detected_a4: 0.0,
            confidence: 0.0,
            active_ratio: 1.0,
            is_shifting: false,
        };
    }

    fn reset_lock_accumulators(&mut self) {
        self.lock_c = 0.0;
        self.lock_s = 0.0;
        self.lock_n = 0;
        self.relock_c = 0.0;
        self.relock_s = 0.0;
        self.relock_n = 0;
        self.locked_cents = None;
        self.locked_a4 = None;
    }

    #[inline]
    pub fn process_sample(&mut self, in_l: f32, in_r: f32, params: &DspParams) -> (f32, f32) {
        // 1. Feed the mono analyser.
        let mono = 0.5 * (in_l + in_r);
        self.mono_ring[self.mono_wpos] = mono;
        self.mono_wpos = (self.mono_wpos + 1) & (FFT_SIZE - 1);
        self.hop_energy += mono * mono;
        self.hop_counter += 1;

        if self.hop_counter >= HOP_SIZE {
            self.analyze_hop(params);
            self.hop_counter = 0;
            self.hop_energy = 0.0;
        }

        // 2. Always feed the shifter's ring buffers, so engaging never introduces a discontinuity.
        self.buf_l[self.wpos] = in_l;
        self.buf_r[self.wpos] = in_r;
        self.buf_m[self.wpos] = mono;

        // Track a fast envelope so a splice can be hidden in a gap between syllables, and a slow
        // one so "quiet" is judged relative to the material rather than against a fixed level.
        let abs_mono = mono.abs();
        self.short_env += (abs_mono - self.short_env) * self.env_coeff;
        self.slow_env += (abs_mono - self.slow_env) * self.slow_env_coeff;

        let want_active = !params.force_bypass && self.target_wet > 0.5;

        let (out_l, out_r) = match self.state {
            ShifterState::Bypass => {
                if want_active {
                    // Start the head almost at the write position and with unity ratio, so the
                    // incoming audio is the same signal and the fade is inaudible.
                    self.state = ShifterState::Active;
                    self.delay_a = SPLICE_MIN_DELAY as f32;
                    self.delay_b = SPLICE_MIN_DELAY as f32;
                    self.current_ratio = 1.0;
                    self.xfade_rem = 0;
                    self.engage_total = ((ENGAGE_FADE_S * self.sample_rate).round() as u32).max(1);
                    self.engage_rem = self.engage_total;
                    (in_l, in_r)
                } else {
                    // Bit-exact passthrough. tests/detection.rs asserts this with to_bits().
                    (in_l, in_r)
                }
            }

            ShifterState::Active => {
                if !want_active {
                    self.state = ShifterState::Disengaging;
                    self.disengage_total =
                        ((DISENGAGE_FADE_S * self.sample_rate).round() as u32).max(1);
                    self.disengage_rem = self.disengage_total;
                }

                self.current_ratio +=
                    (self.target_ratio - self.current_ratio) * self.ratio_smooth;
                // Only ever lower: the ratio is clamped to (0, 1], so inc >= 0.
                let inc = (1.0 - self.current_ratio).max(0.0);

                let max_delay =
                    (self.sample_rate * params.window_ms.clamp(25.0, 80.0) * 0.001)
                        .clamp(1000.0, 6000.0);

                // Splice when the head has drifted to its limit, or opportunistically early when
                // the signal is momentarily quiet, which hides the join completely.
                //
                // The dip is relative to the slow envelope, not an absolute level: a fixed
                // threshold would either never fire on a quietly mastered track or fire constantly
                // on a loud one, splicing several times a second and producing an audible pulsing.
                // Waiting until 75 % of the window also keeps the jump back long.
                let in_local_dip = self.short_env < self.slow_env * 0.30 || self.short_env < 0.002;
                if self.xfade_rem == 0
                    && (self.delay_a >= max_delay
                        || (self.delay_a >= max_delay * 0.75 && in_local_dip))
                {
                    self.start_splice();
                }

                let (wet_l, wet_r) = if self.xfade_rem == 0 {
                    // Single head: no second copy anywhere in the output.
                    self.delay_a += inc;
                    self.read_hermite(self.delay_a)
                } else {
                    self.delay_a += inc;
                    self.delay_b += inc;

                    let t = 1.0 - (self.xfade_rem as f32 / self.xfade_total as f32);
                    // Hann crossfade with unit gain sum. Both heads are phase-aligned by the
                    // correlation search, so their sum does not peak above unity.
                    let alpha = 0.5 * (1.0 - (std::f32::consts::PI * t).cos());

                    let (a_l, a_r) = self.read_hermite(self.delay_a);
                    let (b_l, b_r) = self.read_hermite(self.delay_b);

                    let l = (1.0 - alpha) * a_l + alpha * b_l;
                    let r = (1.0 - alpha) * a_r + alpha * b_r;

                    self.xfade_rem -= 1;
                    if self.xfade_rem == 0 {
                        // The new head continues from where the old one ended.
                        self.delay_a = self.delay_b;
                    }
                    (l, r)
                };

                if self.engage_rem > 0 {
                    let t = 1.0 - (self.engage_rem as f32 / self.engage_total as f32);
                    let alpha = 0.5 * (1.0 - (std::f32::consts::PI * t).cos());
                    self.engage_rem -= 1;
                    (
                        in_l + (wet_l - in_l) * alpha,
                        in_r + (wet_r - in_r) * alpha,
                    )
                } else {
                    (wet_l, wet_r)
                }
            }

            ShifterState::Disengaging => {
                self.current_ratio +=
                    (self.target_ratio - self.current_ratio) * self.ratio_smooth;
                let inc = (1.0 - self.current_ratio).max(0.0);
                self.delay_a += inc;

                let (wet_l, wet_r) = if self.xfade_rem > 0 {
                    self.delay_b += inc;
                    let t = 1.0 - (self.xfade_rem as f32 / self.xfade_total as f32);
                    let alpha = 0.5 * (1.0 - (std::f32::consts::PI * t).cos());
                    let (a_l, a_r) = self.read_hermite(self.delay_a);
                    let (b_l, b_r) = self.read_hermite(self.delay_b);
                    self.xfade_rem -= 1;
                    if self.xfade_rem == 0 {
                        self.delay_a = self.delay_b;
                    }
                    (
                        (1.0 - alpha) * a_l + alpha * b_l,
                        (1.0 - alpha) * a_r + alpha * b_r,
                    )
                } else {
                    self.read_hermite(self.delay_a)
                };

                // Fade back to dry over 15 ms rather than the old 600 ms crossfade, which was
                // itself audible as a half-second of doubled voice on every bypass transition.
                let t = 1.0 - (self.disengage_rem as f32 / self.disengage_total as f32);
                let alpha = 1.0 - 0.5 * (1.0 - (std::f32::consts::PI * t).cos());
                self.disengage_rem -= 1;

                if self.disengage_rem == 0 {
                    self.state = ShifterState::Bypass;
                    self.xfade_rem = 0;
                    self.delay_a = SPLICE_MIN_DELAY as f32;
                    self.delay_b = SPLICE_MIN_DELAY as f32;
                    self.current_ratio = 1.0;
                    (in_l, in_r)
                } else {
                    (
                        wet_l * alpha + in_l * (1.0 - alpha),
                        wet_r * alpha + in_r * (1.0 - alpha),
                    )
                }
            }
        };

        self.wpos = (self.wpos + 1) & RING_MASK;
        (out_l, out_r)
    }

    /// Find a past point that lines up in phase with the current head, and start a short crossfade
    /// towards it.
    ///
    /// This is the WSOLA idea reduced to what a correction of one or two percent needs: instead of
    /// two heads running forever, one head drifts and is occasionally reset to an earlier read
    /// position that is *waveform-aligned*, so the join is inaudible. Runs about once every 1.5 s.
    ///
    /// Everything here is stack-allocated: no heap on the audio thread.
    fn start_splice(&mut self) {
        let max_delay_int = self.delay_a.floor().max(SPLICE_MIN_DELAY as f32) as usize;

        // Half the current delay, so the jump range `[delay - search, delay]` spans at least an
        // octave. That matters below the analysed band: a bass note at 41 Hz has a 24 ms period, and
        // with a fixed 14 ms search the jump window [20.9, 34.9] ms could fall between its first and
        // second cycle, leaving the correlation no phase-aligned candidate at all. With the range
        // spanning an octave, every period from `1 / jump_max` up has a multiple inside it.
        //
        // Bounded below so the search always has something to look at, and above only to keep the
        // cost bounded. The upper bound must stay generous: capping this at the default window's
        // half would silently undo the octave rule.
        let search_floor = 8usize;
        let search_ceiling = ((SPLICE_SEARCH_MAX_S * self.sample_rate).round() as usize)
            .max(search_floor + 1);
        let search_len = ((max_delay_int as f32 * SPLICE_SEARCH_FRACTION) as usize)
            .clamp(search_floor, search_ceiling);
        let corr_len = ((SPLICE_CORR_S * self.sample_rate).round() as usize).max(8);

        // Leave room for the newest candidate to stay far enough behind the head that it is a real
        // jump backwards, and keep both windows inside the ring.
        let room = max_delay_int.saturating_sub(SPLICE_MIN_DELAY + 64);
        if room < 8 {
            return;
        }
        let max_d = (SPLICE_MIN_DELAY + search_len).min(room);
        if max_d <= SPLICE_MIN_DELAY {
            return;
        }

        let frac = self.delay_a - max_delay_int as f32;

        // Error between the audio the current head is about to read and a candidate position.
        #[inline]
        fn err(buf: &[f32], wpos: usize, a: usize, d: usize, n0: usize, n1: usize, step: usize) -> f32 {
            let mut e = 0.0f32;
            let mut n = n0;
            while n < n1 {
                let x = buf[(wpos + RING_SIZE - a - n) & RING_MASK];
                let y = buf[(wpos + RING_SIZE - d - n) & RING_MASK];
                let diff = x - y;
                e += diff * diff;
                n += step;
            }
            e
        }

        // Coarse pass, then a fine pass around the winner. Two passes keep this cheap enough to run
        // on the audio thread without any temporary buffer.
        let mut best_d = SPLICE_MIN_DELAY;
        let mut best_e = f32::INFINITY;
        let mut d = SPLICE_MIN_DELAY;
        while d <= max_d {
            let e = err(&self.buf_m, self.wpos, max_delay_int, d, 0, corr_len, 4);
            if e < best_e {
                best_e = e;
                best_d = d;
            }
            d += 2;
        }

        let fine_lo = best_d.saturating_sub(2).max(SPLICE_MIN_DELAY);
        let fine_hi = (best_d + 2).min(max_d);
        let mut d = fine_lo;
        while d <= fine_hi {
            let e = err(&self.buf_m, self.wpos, max_delay_int, d, 0, corr_len, 2);
            if e < best_e {
                best_e = e;
                best_d = d;
            }
            d += 1;
        }

        self.delay_b = (best_d as f32 + frac).max(SPLICE_MIN_DELAY as f32);
        self.xfade_total = ((SPLICE_XFADE_S * self.sample_rate).round() as u32).max(32);
        self.xfade_rem = self.xfade_total;
    }

    #[inline]
    fn read_hermite(&self, delay: f32) -> (f32, f32) {
        let rpos = self.wpos as f32 - delay;
        let i0_floor = rpos.floor() as isize;
        let f = rpos - i0_floor as f32;

        let i0 = i0_floor.rem_euclid(RING_SIZE as isize) as usize;
        let im1 = (i0 + RING_SIZE - 1) & RING_MASK;
        let i1 = (i0 + 1) & RING_MASK;
        let i2 = (i0 + 2) & RING_MASK;

        let l = hermite(self.buf_l[im1], self.buf_l[i0], self.buf_l[i1], self.buf_l[i2], f);
        let r = hermite(self.buf_r[im1], self.buf_r[i0], self.buf_r[i1], self.buf_r[i2], f);
        (l, r)
    }

    /// The single place that decides whether the shifter runs.
    ///
    /// Every path out of `analyze_hop()` goes through here, so no branch can leave the shifter
    /// engaged by mistake — that is what let noise through with a confidence of 0.0.
    ///
    /// The direction guard is deliberate: this plugin brings sharper music *down* to the target and
    /// must never pull already-low music further down. It therefore engages only when the locked A4
    /// is strictly above the target's deadzone, and the ratio is clamped to `(1.0, ...]` so it can
    /// only ever lower pitch.
    fn apply_lock_decision(&mut self, params: &DspParams) {
        let Some(a4) = self.locked_a4 else {
            self.target_wet = 0.0;
            self.target_ratio = 1.0;
            self.telemetry.active_ratio = 1.0;
            self.telemetry.is_shifting = false;
            return;
        };

        let above_deadzone = a4 > params.target_hz + params.deadzone_hz;
        let in_range = a4 >= params.min_detect_hz && a4 <= params.max_detect_hz;

        if above_deadzone && in_range {
            // The floor is derived from `max_detect_hz` rather than hardcoded, so the parameter can
            // never silently lie: with the floor set to `0.92` and `max_detect_hz` raised to 470 Hz,
            // the clamp would cut the correction short and leave the note sharper than asked. The
            // 0.85 guard is a sanity bound against absurd configurations. The 1.0 ceiling is what
            // guarantees the pitch can only ever go down.
            let min_ratio = (params.target_hz / params.max_detect_hz.max(params.target_hz)).max(0.85);
            let ratio = (params.target_hz / a4).clamp(min_ratio, 1.0);
            self.target_ratio = ratio;
            self.target_wet = 1.0;
            self.telemetry.active_ratio = ratio;
            self.telemetry.is_shifting = true;
        } else {
            self.target_wet = 0.0;
            self.target_ratio = 1.0;
            self.telemetry.active_ratio = 1.0;
            self.telemetry.is_shifting = false;
        }
    }

    #[inline]
    fn lock_r(&self) -> f32 {
        if self.lock_n == 0 {
            0.0
        } else {
            self.lock_c.hypot(self.lock_s) / self.lock_n as f32
        }
    }

    /// The running confidence's mean deviation from [`REF_CENTER_HZ`], in cents.
    #[inline]
    fn ema_center_cents(&self) -> f32 {
        if self.ema_w <= 1e-6 {
            0.0
        } else {
            self.ema_s.atan2(self.ema_c) * (100.0 / std::f32::consts::TAU)
        }
    }

    fn analyze_hop(&mut self, params: &DspParams) {
        let hops_per_sec = self.sample_rate / HOP_SIZE as f32;
        let rms = (self.hop_energy / HOP_SIZE as f32).sqrt();

        // Silence, or a gap between tracks: forget everything and make sure the shifter is off.
        if rms < 0.003 {
            self.silence_hops = self.silence_hops.saturating_add(1);
            if self.silence_hops as f32 > 1.5 * hops_per_sec {
                self.reset_lock_accumulators();
                self.music_hops = 0;
                self.non_music_hops = 0;
                self.relock_hops = 0;
                self.ema_c = 0.0;
                self.ema_s = 0.0;
                self.ema_w = 0.0;
                self.r_time = 0.0;
                self.partials_len = 0;
                self.telemetry.confidence = 0.0;
                self.telemetry.detected_a4 = 0.0;
            }
            self.apply_lock_decision(params);
            return;
        }
        self.silence_hops = 0;
        self.partials_len = 0;
        self.raw_peaks_dbg = 0;
        self.salience_pass_dbg = 0;

        // --- Spectrum.
        for i in 0..FFT_SIZE {
            let idx = (self.mono_wpos + i) & (FFT_SIZE - 1);
            self.fft_buf[i] = Complex::new(self.mono_ring[idx] * self.window[i], 0.0);
        }
        self.fft
            .process_with_scratch(&mut self.fft_buf, &mut self.fft_scratch);

        for k in 0..=HALF_FFT {
            self.mag[k] = self.fft_buf[k].norm();
        }

        let bin_hz = self.sample_rate / FFT_SIZE as f32;
        let lo_bin = ((BAND_LO_HZ / bin_hz).ceil() as usize).max(BG_TAPS_SIDE + BG_GUARD_BINS + 2);
        let hi_bin = ((BAND_HI_HZ / bin_hz).floor() as usize)
            .min(HALF_FFT - BG_TAPS_SIDE - BG_GUARD_BINS - 2);

        // --- Band power and the absolute gate's reference level.
        let mut band_power = 0.0f32;
        let mut max_mag = 0.0f32;
        for k in lo_bin..=hi_bin {
            let m = self.mag[k];
            band_power += m * m;
            if m > max_mag {
                max_mag = m;
            }
        }
        // -40 dB below the loudest partial, or below the denormal floor: not a partial.
        let abs_gate = (max_mag * 0.01).max(1e-3);

        // --- Peak picking with a rank-based local noise floor.
        let mut peak_power = 0.0f32;

        for k in lo_bin..=hi_bin {
            let m = self.mag[k];
            if !(m > self.mag[k - 1] && m >= self.mag[k + 1]) {
                continue;
            }
            self.raw_peaks_dbg += 1;

            // Absolute gate first: this is what removes the Blackman-Harris microlobes and the
            // near-zero numerical peaks that were previously accepted on a pure ratio test.
            if m < abs_gate {
                continue;
            }

            // Local floor from the 40th percentile of the surrounding bins, with a guard band so the
            // peak's own mainlobe is excluded. A mean would be dragged up by neighbouring partials —
            // in a major triad the third sits only ~110 Hz from the root, well inside a naive
            // averaging window — but a percentile stays on the floor even with several neighbours.
            let mut bg = [0.0f32; BG_TAPS_SIDE * 2];
            for (j, bin) in (k - BG_GUARD_BINS - BG_TAPS_SIDE..=k - BG_GUARD_BINS - 1).enumerate() {
                bg[j] = self.mag[bin];
            }
            for (j, bin) in (k + BG_GUARD_BINS + 1..=k + BG_GUARD_BINS + BG_TAPS_SIDE).enumerate() {
                bg[BG_TAPS_SIDE + j] = self.mag[bin];
            }
            let nth = bg.len() * 40 / 100;
            bg.select_nth_unstable_by(nth, |a, b| a.total_cmp(b));
            let bg = bg[nth].max(1e-9);

            if m / bg <= 4.5 {
                continue;
            }
            self.salience_pass_dbg += 1;

            // Parabolic refinement on log magnitudes.
            let (a, b, c) = (
                (self.mag[k - 1] + 1e-12).ln(),
                (m + 1e-12).ln(),
                (self.mag[k + 1] + 1e-12).ln(),
            );
            let denom = a - 2.0 * b + c;
            let delta = if denom.abs() > 1e-9 {
                (0.5 * (a - c) / denom).clamp(-0.5, 0.5)
            } else {
                0.0
            };

            let freq = (k as f32 + delta) * bin_hz;
            if self.partials_len < MAX_PARTIALS {
                // Weight compressed by sqrt so a single loud note cannot drown the ensemble.
                let weight = (m / max_mag).sqrt();
                self.partials[self.partials_len] = (freq, weight);
                self.partials_len += 1;
                peak_power += self.mag[k - 1].powi(2) + m * m + self.mag[k + 1].powi(2);
            }
        }

        // --- Tonalness gate for this hop.
        self.tonal_ratio = if band_power > 1e-12 {
            (peak_power / band_power).clamp(0.0, 1.0)
        } else {
            0.0
        };

        let hop_is_tonal = self.partials_len > 0 && self.tonal_ratio >= 0.15;

        // Decay the running statistics every hop, tonal or not, so silence and noise age out.
        self.ema_c *= self.ema_decay;
        self.ema_s *= self.ema_decay;
        self.ema_w *= self.ema_decay;
        self.r_time = if self.ema_w > 1e-6 {
            (self.ema_c.hypot(self.ema_s) / self.ema_w).clamp(0.0, 1.0)
        } else {
            0.0
        };

        if !hop_is_tonal {
            self.non_music_hops = self.non_music_hops.saturating_add(1);
            self.telemetry.confidence = self.r_time;
            self.telemetry.detected_a4 = self.ema_a4();

            // Long non-tonal stretch: drop the lock rather than hold a stale value.
            if self.non_music_hops as f32 > 2.5 * hops_per_sec {
                self.reset_lock_accumulators();
                self.music_hops = 0;
            }
            self.apply_lock_decision(params);
            return;
        }

        self.non_music_hops = 0;
        self.music_hops = self.music_hops.saturating_add(1);

        // --- This hop's phasor: unit-length in the mean, so loudness does not weight the average.
        let mut c_hop = 0.0f32;
        let mut s_hop = 0.0f32;
        let mut w_hop = 0.0f32;
        for &(freq, weight) in self.partials[..self.partials_len].iter() {
            let cents = wrap_cents(1200.0 * (freq / REF_CENTER_HZ).log2());
            let theta = cents * (std::f32::consts::TAU / 100.0);
            c_hop += weight * theta.cos();
            s_hop += weight * theta.sin();
            w_hop += weight;
        }

        if w_hop <= 1e-9 {
            self.apply_lock_decision(params);
            return;
        }

        // Magnitude <= 1 by construction: the per-hop concentration.
        let unit_c = c_hop / w_hop;
        let unit_s = s_hop / w_hop;

        self.ema_c += unit_c;
        self.ema_s += unit_s;
        self.ema_w += 1.0;
        self.r_time = (self.ema_c.hypot(self.ema_s) / self.ema_w).clamp(0.0, 1.0);

        self.telemetry.confidence = self.r_time;
        self.telemetry.detected_a4 = self.ema_a4();

        // --- Locking.
        match self.locked_cents {
            None => {
                // Flat accumulation: every hop of a vibrato cycle carries equal weight, so the
                // centre of the excursion is what gets locked instead of whichever extreme the
                // acquisition window happened to end on.
                self.lock_c += unit_c;
                self.lock_s += unit_s;
                self.lock_n = self.lock_n.saturating_add(1);

                if self.music_hops as f32 >= 1.1 * hops_per_sec {
                    let r = self.lock_r();
                    if r >= params.confidence_thresh {
                        let theta = self.lock_s.atan2(self.lock_c);
                        let cents = wrap_cents(theta * (100.0 / std::f32::consts::TAU));
                        self.locked_cents = Some(cents);
                        self.locked_a4 = Some(REF_CENTER_HZ * 2.0f32.powf(cents / 1200.0));
                    } else {
                        // Not confident enough: stay in bypass and start over.
                        self.lock_c = 0.0;
                        self.lock_s = 0.0;
                        self.lock_n = 0;
                        self.music_hops = 0;
                    }
                }
            }
            Some(locked_cents) => {
                let current = wrap_cents(self.ema_center_cents());
                let drift = circ_diff_cents(current, locked_cents);

                if drift.abs() < 6.0 {
                    // Same track, micro-tracking.
                    let smoothed = locked_cents + wrap_cents(drift) * 0.03;
                    self.locked_cents = Some(wrap_cents(smoothed));
                    self.locked_a4 = Some(REF_CENTER_HZ * 2.0f32.powf(smoothed / 1200.0));
                    self.relock_c = 0.0;
                    self.relock_s = 0.0;
                    self.relock_n = 0;
                    self.relock_hops = 0;
                } else {
                    // A stable change of tuning: re-lock, also by flat accumulation.
                    self.relock_c += unit_c;
                    self.relock_s += unit_s;
                    self.relock_n = self.relock_n.saturating_add(1);
                    self.relock_hops = self.relock_hops.saturating_add(1);

                    if self.relock_hops as f32 >= 1.4 * hops_per_sec {
                        let r = if self.relock_n == 0 {
                            0.0
                        } else {
                            self.relock_c.hypot(self.relock_s) / self.relock_n as f32
                        };
                        if r >= params.confidence_thresh {
                            let theta = self.relock_s.atan2(self.relock_c);
                            let cents = wrap_cents(theta * (100.0 / std::f32::consts::TAU));
                            self.locked_cents = Some(cents);
                            self.locked_a4 = Some(REF_CENTER_HZ * 2.0f32.powf(cents / 1200.0));
                        }
                        self.relock_c = 0.0;
                        self.relock_s = 0.0;
                        self.relock_n = 0;
                        self.relock_hops = 0;
                    }
                }
            }
        }

        self.apply_lock_decision(params);
    }

    /// The running confidence expressed as an A4 estimate.
    #[inline]
    fn ema_a4(&self) -> f32 {
        if self.ema_w <= 1e-6 {
            0.0
        } else {
            REF_CENTER_HZ * 2.0f32.powf(self.ema_center_cents() / 1200.0)
        }
    }
}

/// Fold a cents deviation into `[-50, +50]`.
#[inline]
fn wrap_cents(cents: f32) -> f32 {
    (cents + 50.0).rem_euclid(100.0) - 50.0
}

/// Shortest signed distance, in cents, between two deviations on the 100-cent circle.
#[inline]
fn circ_diff_cents(a: f32, b: f32) -> f32 {
    wrap_cents(a - b)
}

#[inline]
fn hermite(xm1: f32, x0: f32, x1: f32, x2: f32, f: f32) -> f32 {
    let c1 = 0.5 * (x1 - xm1);
    let c2 = xm1 - 2.5 * x0 + 2.0 * x1 - 0.5 * x2;
    let c3 = 0.5 * (x2 - xm1) + 1.5 * (x0 - x1);
    ((c3 * f + c2) * f + c1) * f + x0
}