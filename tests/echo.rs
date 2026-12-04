//! Pins the property that makes the retune usable on dry material:
//!
//! **The shifter must not leave a delayed copy of the signal behind a transient.**
//!
//! Two heads reading the ring at delays 25 ms apart and mixed together produce comb filtering and,
//! on dry speech or a close-mic vocal, a clearly audible "second voice" / slapback. This suite sends
//! an impulse train through an engaged shifter and looks for a ghost peak in the 15-50 ms window
//! after each click.

use auto432::dsp::{Auto432Dsp, DspParams};
use rustfft::{num_complex::Complex, FftPlanner};

const SR: f32 = 48_000.0;

/// A major triad at `a4`, used only to keep the detector locked while the clicks are measured.
struct Chord {
    partials: Vec<(f32, f32)>,
}

impl Chord {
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
        // Deliberately quiet: the click has to dominate the envelope, otherwise the measurement
        // finds the music's own waveform ripple instead of a ghost.
        v * 0.05
    }
}

/// Render the plugin over a 440 Hz chord carrying a click every `click_period` seconds.
///
/// Returns the mono output and the sample index of each click in that output.
fn render_with_clicks(seconds: f32, click_period: f32) -> (Vec<f32>, Vec<usize>) {
    let params = DspParams::default();
    let mut dsp = Auto432Dsp::new(SR);
    let chord = Chord::new(440.0);

    let total = (SR * seconds) as usize;
    // Let the detector lock before the first click, so every measured click is under a settled
    // shifter rather than in the middle of the engage fade.
    let warmup = (SR * 3.0) as usize;
    let period = (SR * click_period) as usize;

    let mut out = Vec::with_capacity(total - warmup);
    let mut clicks = Vec::new();

    for n in 0..total {
        let t = n as f32 / SR;
        let mut s = chord.sample(t);

        let since_warmup = n.saturating_sub(warmup);
        let is_click = n >= warmup && since_warmup % period == 0;
        if is_click {
            // ~30 dB above the chord, so a ghost copy is unambiguous when it appears.
            s += 3.0;
        }

        let (l, _) = dsp.process_sample(s, s, &params);

        if n >= warmup {
            let idx = n - warmup;
            if is_click {
                clicks.push(idx);
            }
            out.push(l);
        }
    }

    assert!(
        dsp.telemetry.is_shifting,
        "the shifter never engaged, so the click measurement is meaningless \
         (detected {} Hz)",
        dsp.telemetry.detected_a4
    );

    (out, clicks)
}

/// Envelope of the output around a click, sampled in 1 ms buckets.
///
/// Returns the peak level of the main click and the strongest local maximum that follows it by
/// 15-50 ms, both normalised to the main click.
///
/// The search window has to start before the click's *input* index, because the read head delivers
/// it up to one window later — this is a delayed copy by construction, not an artefact.
fn ghost_after_click(out: &[f32], click: usize) -> Option<(f32, f32)> {
    let ms = (SR * 0.001) as usize;

    // Wide enough to contain the click wherever the head happens to be, plus the ghost window.
    let span_ms = 140usize;
    let lead_ms = 20usize;
    let start = click.saturating_sub(lead_ms * ms);
    if start + span_ms * ms >= out.len() {
        return None;
    }

    let mut env = vec![0.0f32; span_ms];
    for (b, slot) in env.iter_mut().enumerate() {
        let s = start + b * ms;
        let mut peak = 0.0f32;
        for i in s..s + ms {
            peak = peak.max(out[i].abs());
        }
        *slot = peak;
    }

    // Locate the main click: the global maximum of the envelope.
    let mut main_bin = 0;
    let mut main = 0.0f32;
    for (b, &v) in env.iter().enumerate() {
        if v > main {
            main = v;
            main_bin = b;
        }
    }
    if main <= 1e-6 {
        return None;
    }

    // A ghost is a local maximum strictly after the main click, in the slapback region.
    let mut worst = 0.0f32;
    for b in (main_bin + 15)..(main_bin + 50).min(env.len() - 1) {
        let v = env[b] / main;
        let is_local_max = env[b] >= env[b - 1] && env[b] >= env[b + 1];
        if is_local_max {
            worst = worst.max(v);
        }
    }
    Some((main, worst))
}

#[test]
fn the_shifter_leaves_no_ghost_copy_behind_a_transient() {
    // 200 ms between clicks: long enough that the shifter has settled between them, short enough
    // that the whole file spans many crossfade phases, so the test does not get lucky with one.
    let (out, clicks) = render_with_clicks(12.0, 0.2);

    let mut measured = 0;
    let mut with_ghost = 0;
    let mut worst = 0.0f32;

    for &c in &clicks {
        if let Some((main, g)) = ghost_after_click(&out, c) {
            assert!(main > 0.1, "the click itself was not found in the output");
            measured += 1;
            worst = worst.max(g);
            // -18 dB is 0.126. A ghost within 18 dB of the click is clearly audible as a second copy.
            if g > 0.126 {
                with_ghost += 1;
            }
        }
    }

    assert!(measured >= 40, "only {measured} clicks were measurable");

    let ratio = with_ghost as f32 / measured as f32;
    assert!(
        ratio < 0.05,
        "{with_ghost} of {measured} clicks ({:.0}%) left an audible ghost copy 15-50 ms later \
         (worst {:.1} dB below the click). The shifter is mixing two heads and must not.",
        ratio * 100.0,
        20.0 * worst.log10()
    );
}
/// Goertzel amplitude of one frequency over a short block.
fn goertzel(seg: &[f32], freq: f32) -> f32 {
    let (mut s1, mut s2) = (0.0f32, 0.0f32);
    let w = std::f32::consts::TAU * freq / SR;
    let coeff = 2.0 * w.cos();
    for &x in seg {
        let s0 = x + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    let p = s1 * s1 + s2 * s2 - coeff * s1 * s2;
    p.sqrt() / (seg.len() as f32)
}

/// How much a bass note's level wobbles, measured against the same signal going in.
///
/// A splice that cannot find a phase-aligned candidate lands somewhere arbitrary and partially
/// cancels the note, which shows up as the note ducking in level once per splice.
fn bass_ripple_excess() -> f32 {
    let bass_hz = 51.0f32;
    let params = DspParams::default();
    let mut dsp = Auto432Dsp::new(SR);
    let chord = Chord::new(440.0);

    let total = (SR * 20.0) as usize;
    let blk = (SR * 0.010) as usize;

    let mut out = Vec::with_capacity(total);
    let mut inp = Vec::with_capacity(total);
    let mut bass_phase = 0.0f32;

    for n in 0..total {
        let t = n as f32 / SR;
        bass_phase += bass_hz / SR;
        if bass_phase >= 1.0 {
            bass_phase -= 1.0;
        }
        let bass = (bass_phase * std::f32::consts::TAU).sin() * 0.55
            + (bass_phase * 2.0 * std::f32::consts::TAU).sin() * 0.20;
        let input = chord.sample(t) + bass;

        let (l, _) = dsp.process_sample(input, input, &params);
        out.push(l);
        inp.push(input);
    }

    assert!(dsp.telemetry.is_shifting, "the shifter never engaged");

    let ripple = |v: &[f32]| {
        let amps: Vec<f32> = (0..v.len() / blk)
            .map(|b| goertzel(&v[b * blk..(b + 1) * blk], bass_hz))
            .collect();
        // Skip the first third: the lock and the engage fade are not what is being measured.
        let tail = &amps[amps.len() / 3..];
        let mean = tail.iter().sum::<f32>() / tail.len() as f32;
        let mn = tail.iter().cloned().fold(f32::INFINITY, f32::min);
        let mx = tail.iter().cloned().fold(0.0f32, f32::max);
        20.0 * (mx / mn).log10()
    };

    // The input itself has ripple: 51 Hz does not sit on a 10 ms block boundary, so the short-time
    // estimate leaks. Subtracting it leaves only what the shifter added.
    ripple(&out) - ripple(&inp)
}

/// A bass note must survive the splice without ducking.
///
/// 51 Hz has a 19.6 ms period. The splice jumps back by somewhere between `delay - search` and
/// `delay`. With the search fixed at 14 ms and a 38 ms window that range is [23.9, 37.9] ms, which
/// holds neither 1xT (19.6) nor 2xT (39.2), so the correlation has no phase-aligned candidate: the
/// note partially cancels. Sizing the search at half the delay makes the jump range span an octave,
/// which guarantees a multiple of every period up to the window sits inside it.
///
/// Measured: 1.22 dB of excess ripple with the fixed search, 0.29 dB with the octave rule.
#[test]
fn a_bass_note_survives_the_splice_without_ducking() {
    let excess = bass_ripple_excess();
    assert!(
        excess < 0.70,
        "the 51 Hz bass wobbled by {excess:.2} dB more than the input did. The splice is not          finding a phase-aligned position, which means the search window does not span an octave."
    );
}
