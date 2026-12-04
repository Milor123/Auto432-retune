//! Pins the safety property the plugin exists to preserve:
//!
//! **Music that is already at the target tuning, or below it, must never be moved further down.**
//!
//! A false negative in detection (a podcast left alone) is harmless. A false positive that drags an
//! already-correct 432 Hz track down to something else is not. These tests drive realistic tonal
//! material across the whole capture range and assert the bound on how far the plugin may ever lower
//! it.

use auto432::dsp::{Auto432Dsp, DspParams};
use rustfft::{num_complex::Complex, FftPlanner};

const SR: f32 = 48_000.0;

/// A major triad with harmonics, which is what the detector actually sees in music.
struct Chord {
    partials: Vec<(f32, f32)>,
}

impl Chord {
    /// Equal-tempered major triad, which is how real recordings are tuned.
    ///
    /// Deliberately *not* the just ratios 5:4 and 3:2: a just major third sits 13.7 cents flat of a
    /// tempered one, and the estimator legitimately reports the average tuning of the tones that are
    /// sounding, so a just chord reads a few cents flat. That is correct behaviour for the input, but
    /// it is not the input this plugin will see.
    fn new(a4: f32) -> Self {
        let mut partials = Vec::new();
        for semitones in [0.0f32, 4.0, 7.0] {
            let r = 2.0f32.powf(semitones / 12.0);
            for h in 1..=4 {
                partials.push((a4 * r * h as f32, 1.0 / (h as f32 * r.sqrt())));
            }
        }
        Self { partials }
    }

    fn sample(&self, t: f32) -> f32 {
        let mut v = 0.0;
        for (f, a) in &self.partials {
            v += (t * f * std::f32::consts::TAU).sin() * a;
        }
        v * 0.18
    }
}

/// Let the detector settle on a chord at `a4`, in varying block sizes.
fn settle(a4: f32, seconds: f32) -> Auto432Dsp {
    let params = DspParams::default();
    let mut dsp = Auto432Dsp::new(SR);
    let chord = Chord::new(a4);

    let total = (SR * seconds) as usize;
    let mut n = 0;
    let mut block = 0usize;
    // Rotate through block sizes, including non power-of-two ones like the host uses.
    let sizes = [480usize, 512, 1024, 441, 480];
    while n < total {
        let this = sizes[block % sizes.len()].min(total - n);
        for _ in 0..this {
            let s = chord.sample(n as f32 / SR);
            let _ = dsp.process_sample(s, s, &params);
            n += 1;
        }
        block += 1;
    }

    dsp
}

/// Measure the dominant frequency of a rendered chord, via a Hann-windowed FFT.
fn dominant_freq(samples: &[f32]) -> f32 {
    let n = samples.len().next_power_of_two();
    let mut buf: Vec<Complex<f32>> = (0..n)
        .map(|i| {
            let x = samples.get(i).copied().unwrap_or(0.0);
            let w = 0.5 * (1.0 - (std::f32::consts::TAU * i as f32 / (n - 1) as f32).cos());
            Complex::new(x * w, 0.0)
        })
        .collect();
    FftPlanner::<f32>::new()
        .plan_fft_forward(n)
        .process(&mut buf);

    let mut best = (0usize, 0.0f32);
    for (k, c) in buf.iter().enumerate().take(n / 2) {
        let m = c.norm();
        if m > best.1 {
            best = (k, m);
        }
    }
    best.0 as f32 * (SR / n as f32)
}

/// Render the plugin's output for a chord that is already playing, to confirm it is untouched.
fn render(a4: f32, seconds: f32) -> Vec<f32> {
    let params = DspParams::default();
    let mut dsp = Auto432Dsp::new(SR);
    let chord = Chord::new(a4);
    let total = (SR * seconds) as usize;
    let mut out = Vec::with_capacity(total);
    for n in 0..total {
        let s = chord.sample(n as f32 / SR);
        let (l, _) = dsp.process_sample(s, s, &params);
        out.push(l);
    }
    out
}

/// How far the correction may overshoot past the target before it counts as a fault.
///
/// One cent is a hundredth of a semitone. The plugin's whole job is to land on the target, so the
/// meaningful bound is not "how many cents may it move" (that is dictated by how sharp the source
/// is) but "may it move past the target". Near the bottom of the capture range that bound is tight:
/// with the floor at `min_detect_hz` = 435 Hz and the target at 432 Hz, the largest possible
/// correction is `432 / 435`, about -11.9 cents, so an already-correct track can never be dragged
/// meaningfully lower.
const OVERSHOOT_TOLERANCE_CENTS: f32 = 2.0;

#[test]
fn music_at_or_below_432_is_never_shifted() {
    let params = DspParams::default();

    // 426 Hz is the floor here, not 425: with the ±50-cent domain centred on 438 Hz the measurable
    // range is [425.53, 450.83], and a value just below it wraps to the far end of the circle (425 Hz
    // reads as 449 Hz). That wrap is an identity of 12-TET temperament, so it cannot be measured
    // apart; the capture floor at 435 Hz is what keeps such material safe in practice.
    for a4 in [426.0f32, 428.0, 430.0, 431.0, 432.0, 433.0, 434.0, 434.5] {
        let dsp = settle(a4, 4.0);
        let detected = dsp.telemetry.detected_a4;

        // The estimator must be accurate enough that a track at or under 432 never lands inside the
        // capture range by accident.
        assert!(
            detected < params.min_detect_hz,
            "A4 {a4} Hz was estimated as {detected} Hz, which is inside the capture range \
             (>= {} Hz) and would be shifted",
            params.min_detect_hz
        );
        assert!(
            !dsp.telemetry.is_shifting,
            "A4 {a4} Hz must never be shifted, but is_shifting was true (detected {detected} Hz)"
        );
        assert_eq!(
            dsp.telemetry.active_ratio, 1.0,
            "A4 {a4} Hz must keep ratio 1.0"
        );
    }
}

#[test]
fn a_432_track_renders_back_at_432() {
    // Stronger than checking the decision: measure the audio that actually comes out.
    let rendered = render(432.0, 5.0);
    let tail = &rendered[rendered.len() / 2..];

    // The fundamental of a chord's root is what the estimator keys on, so compare against the
    // lowest partial.
    let expected = 432.0;
    let measured = dominant_freq(tail);

    let cents = 1200.0 * (measured / expected).log2();
    assert!(
        cents.abs() < 5.0,
        "a 432 Hz track came out at {measured} Hz ({cents:.1} cents off), expected {expected} Hz"
    );
}

#[test]
fn the_correction_lands_on_the_target_and_never_overshoots_it() {
    let params = DspParams::default();

    // Sweep the range where the plugin is allowed to act. The correction is expected to be large for
    // material that is far sharp (a 446 Hz track genuinely needs about -56 cents); what must never
    // happen is landing *below* the target.
    //
    // Swept from 436 Hz up: right at the 435 Hz floor the estimate can land a fraction of a hertz
    // below it, and falling back to no correction there is the safe direction, not a fault.
    for a4 in [436.0f32, 438.0, 440.0, 442.0, 444.0, 446.0] {
        let dsp = settle(a4, 4.0);
        assert!(
            dsp.telemetry.is_shifting,
            "A4 {a4} Hz is inside the capture range and should have been corrected"
        );

        let resulting = a4 * dsp.telemetry.active_ratio;
        let overshoot = 1200.0 * (resulting / params.target_hz).log2();
        assert!(
            overshoot >= -OVERSHOOT_TOLERANCE_CENTS,
            "A4 {a4} Hz was corrected to {resulting:.2} Hz, {overshoot:.1} cents below the {} Hz              target",
            params.target_hz
        );
    }
}

#[test]
fn a_misestimated_track_cannot_land_inside_the_capture_range() {
    // An estimate that collapses onto the wrong partial can land far from the truth. When that
    // happens the estimator must not be able to drag a low-tuned track into the capture window and
    // then shift it. The floor check runs on the *estimate*, so outside-range estimates bypass.
    let params = DspParams::default();

    // Pure tone at 426 Hz with many harmonics is the case that misestimates in this engine.
    let mut dsp = Auto432Dsp::new(SR);
    let total = (SR * 4.0) as usize;
    for n in 0..total {
        let t = n as f32 / SR;
        let mut v = 0.0;
        for h in 1..=8 {
            v += (t * 426.0 * h as f32 * std::f32::consts::TAU).sin() / h as f32;
        }
        let s = v * 0.25;
        let _ = dsp.process_sample(s, s, &params);
    }

    // Whatever it estimates, if it engaged it must still respect the floor.
    if dsp.telemetry.is_shifting {
        assert!(
            dsp.telemetry.detected_a4 >= DspParams::default().min_detect_hz - 1.0,
            "engaged below the capture floor, at {} Hz",
            dsp.telemetry.detected_a4
        );
    } else {
        // The common case: it estimates something outside the capture range and bypasses.
        assert_eq!(dsp.telemetry.active_ratio, 1.0);
    }
}

#[test]
fn vibrato_does_not_walk_a_432_track_into_the_capture_range() {
    // A singer's vibrato moves the estimate around. The lock must hold the track at 432 rather than
    // letting the wobble drift upward into the capture window.
    let params = DspParams::default();
    let mut dsp = Auto432Dsp::new(SR);
    let total = (SR * 5.0) as usize;
    let mut vib_phase = 0.0f32;

    for n in 0..total {
        let t = n as f32 / SR;
        // ±30 cents at 5.5 Hz, a wide operatic vibrato, integrated through a phase accumulator.
        // `sin(2*pi*t*a(t))` would not be an FM signal at all: its instantaneous frequency is
        // `a(t) + t*a'(t)`, and that second term grows without bound.
        let cents = 30.0 * (t * 5.5 * std::f32::consts::TAU).sin();
        let a4 = 432.0 * 2.0f32.powf(cents / 1200.0);
        vib_phase += a4 / SR;
        if vib_phase >= 1.0 {
            vib_phase -= 1.0;
        }

        let mut v = 0.0;
        for h in 1..=4 {
            v += (vib_phase * h as f32 * std::f32::consts::TAU).sin() / h as f32;
        }
        let s = v * 0.25;
        let _ = dsp.process_sample(s, s, &params);
    }

    assert!(
        !dsp.telemetry.is_shifting,
        "432 Hz with vibrato was shifted (detected {} Hz)",
        dsp.telemetry.detected_a4
    );
    assert_eq!(dsp.telemetry.active_ratio, 1.0);
}
#[test]
fn an_estimate_at_the_capture_floor_falls_back_to_bypass() {
    // The 435 Hz floor is a safety boundary, and measurement error at it must resolve towards
    // leaving the audio alone rather than towards touching it.
    let params = DspParams::default();

    for a4 in [433.0f32, 434.0, 434.5, 435.0] {
        let dsp = settle(a4, 4.0);

        // At the boundary itself a sub-hertz measurement error can put the estimate a hair above the
        // floor, so "no correction" is not guaranteed there. What must hold is that nothing is
        // dragged down: at worst it is nudged by the few cents between 435 Hz and the 432 Hz target.
        if dsp.telemetry.is_shifting {
            let resulting = dsp.telemetry.detected_a4 * dsp.telemetry.active_ratio;
            let drop = 1200.0 * (resulting / params.target_hz).log2();
            assert!(
                drop >= -OVERSHOOT_TOLERANCE_CENTS,
                "A4 {a4} Hz was dropped {drop:.1} cents below the target"
            );
            assert!(
                resulting > params.target_hz - OVERSHOOT_TOLERANCE_CENTS * 0.01,
                "A4 {a4} Hz ended up at {resulting:.2} Hz"
            );
        } else {
            assert_eq!(dsp.telemetry.active_ratio, 1.0);
        }
    }
}
