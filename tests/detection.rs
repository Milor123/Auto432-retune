//! Verification of the DSP engine against the behaviour the plugin promises.
//!
//! Every test drives the public `process_sample()` interface the way the host does — sample by
//! sample, in blocks of mixed sizes — and asserts the observable result: the estimated A4, whether
//! the shifter engages, and the actual frequency of the rendered audio.

use auto432::dsp::{Auto432Dsp, DspParams};
use rustfft::{num_complex::Complex, FftPlanner};

const SR: f32 = 48_000.0;

/// Drive `dsp` with a stereo sine at `freq` for `seconds`, in blocks of `block_size` samples
/// (mirroring the varying, non power-of-two blocks `audiodg.exe` hands out).
fn run_sine(dsp: &mut Auto432Dsp, params: &DspParams, freq: f32, seconds: f32, block_size: usize) {
    let total = (SR * seconds) as usize;
    let mut phase = 0.0f32;
    let step = freq / SR;

    let mut done = 0;
    while done < total {
        let this_block = block_size.min(total - done);
        for _ in 0..this_block {
            let sample = (phase * std::f32::consts::TAU).sin() * 0.5;
            phase += step;
            if phase >= 1.0 {
                phase -= 1.0;
            }
            let _ = dsp.process_sample(sample, sample, params);
        }
        done += this_block;
    }
}

/// Return the dominant frequency of `samples`, measured with a Hann-windowed FFT.
fn dominant_freq(samples: &[f32]) -> f32 {
    let n = samples.len().next_power_of_two();
    let mut buf: Vec<Complex<f32>> = (0..n)
        .map(|i| {
            let x = samples.get(i).copied().unwrap_or(0.0);
            let hann = 0.5
                * (1.0
                    - (std::f32::consts::TAU * i as f32 / (n - 1) as f32).cos());
            Complex::new(x * hann, 0.0)
        })
        .collect();

    let mut planner = FftPlanner::<f32>::new();
    planner.plan_fft_forward(n).process(&mut buf);

    let mut best_bin = 0;
    let mut best_mag = 0.0f32;
    for (k, c) in buf.iter().enumerate().take(n / 2) {
        let m = c.norm();
        if m > best_mag {
            best_mag = m;
            best_bin = k;
        }
    }

    // Parabolic interpolation on log magnitudes for sub-bin accuracy.
    let mag_at = |k: usize| buf[k].norm().max(1e-12).ln();
    let (a, b, c) = (
        mag_at(best_bin - 1),
        mag_at(best_bin),
        mag_at(best_bin + 1),
    );
    let denom = a - 2.0 * b + c;
    let delta = if denom.abs() > 1e-9 {
        (0.5 * (a - c) / denom).clamp(-0.5, 0.5)
    } else {
        0.0
    };

    (best_bin as f32 + delta) * (SR / n as f32)
}

/// Render `seconds` of audio from a sine already playing, returning the tail so the shifter's
/// crossfade has settled.
fn render_tail(dsp: &mut Auto432Dsp, params: &DspParams, freq: f32, seconds: f32) -> Vec<f32> {
    let total = (SR * seconds) as usize;
    let mut phase = 0.0f32;
    let step = freq / SR;
    let mut out = Vec::with_capacity(total);
    for _ in 0..total {
        let sample = (phase * std::f32::consts::TAU).sin() * 0.5;
        phase += step;
        if phase >= 1.0 {
            phase -= 1.0;
        }
        let (l, _) = dsp.process_sample(sample, sample, params);
        out.push(l);
    }
    out
}

#[test]
fn detects_440_and_requests_432() {
    let mut dsp = Auto432Dsp::new(SR);
    let params = DspParams::default();

    run_sine(&mut dsp, &params, 440.0, 3.0, 480);

    let detected = dsp.telemetry.detected_a4;
    assert!(
        (detected - 440.0).abs() < 1.0,
        "expected A4 near 440 Hz, got {detected}"
    );
    assert!(
        dsp.telemetry.is_shifting,
        "440 Hz music must be retuned, but is_shifting was false"
    );

    let expected_ratio = 432.0 / 440.0;
    assert!(
        (dsp.telemetry.active_ratio - expected_ratio).abs() < 5e-3,
        "expected ratio ~{expected_ratio}, got {}",
        dsp.telemetry.active_ratio
    );
}

#[test]
fn detects_442_and_uses_exact_ratio() {
    let mut dsp = Auto432Dsp::new(SR);
    let params = DspParams::default();

    run_sine(&mut dsp, &params, 442.0, 3.0, 512);

    assert!(
        (dsp.telemetry.detected_a4 - 442.0).abs() < 1.0,
        "expected A4 near 442 Hz, got {}",
        dsp.telemetry.detected_a4
    );
    assert!(dsp.telemetry.is_shifting);

    let expected_ratio = 432.0 / 442.0;
    assert!(
        (dsp.telemetry.active_ratio - expected_ratio).abs() < 5e-3,
        "expected ratio ~{expected_ratio}, got {}",
        dsp.telemetry.active_ratio
    );
}

#[test]
fn music_already_at_432_is_left_alone() {
    let mut dsp = Auto432Dsp::new(SR);
    let params = DspParams::default();

    run_sine(&mut dsp, &params, 432.0, 3.0, 480);

    assert!(
        !dsp.telemetry.is_shifting,
        "432 Hz audio must not be shifted down again, but is_shifting was true"
    );
    assert_eq!(dsp.telemetry.active_ratio, 1.0);
}

#[test]
fn speech_and_noise_do_not_engage_the_shifter() {
    let mut dsp = Auto432Dsp::new(SR);
    let params = DspParams::default();

    // Deterministic white noise: no stable pitch, so the histogram stays flat.
    let mut state = 0x2545F491u32;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        (state as f32 / u32::MAX as f32) - 0.5
    };

    for _ in 0..(SR as usize * 4) {
        let s = next() * 0.3;
        let _ = dsp.process_sample(s, s, &params);
    }

    assert!(
        !dsp.telemetry.is_shifting,
        "noise must not engage the shifter, but is_shifting was true"
    );
    assert_eq!(dsp.telemetry.active_ratio, 1.0);
}

#[test]
fn force_bypass_is_bit_exact() {
    let mut dsp = Auto432Dsp::new(SR);
    let params = DspParams {
        force_bypass: true,
        ..Default::default()
    };

    let mut phase = 0.0f32;
    let step = 440.0 / SR;
    for _ in 0..(SR as usize * 3) {
        let sample = (phase * std::f32::consts::TAU).sin() * 0.5;
        phase += step;
        if phase >= 1.0 {
            phase -= 1.0;
        }
        let (l, r) = dsp.process_sample(sample, sample, &params);
        assert_eq!(l.to_bits(), sample.to_bits(), "bypass must not alter the signal");
        assert_eq!(r.to_bits(), sample.to_bits(), "bypass must not alter the signal");
    }
}

#[test]
fn rendered_output_actually_moves_to_432() {
    let mut dsp = Auto432Dsp::new(SR);
    let params = DspParams::default();

    // Let the estimator lock and the shifter settle past its crossfade.
    run_sine(&mut dsp, &params, 440.0, 6.0, 480);
    assert!(dsp.telemetry.is_shifting, "shifter should be engaged by now");

    let tail = render_tail(&mut dsp, &params, 440.0, 1.0);
    let measured = dominant_freq(&tail);

    assert!(
        (measured - 432.0).abs() < 2.0,
        "expected rendered audio near 432 Hz, measured {measured} Hz"
    );
}

#[test]
fn block_size_does_not_change_the_outcome() {
    // Equalizer APO's host passes varying, non power-of-two block sizes. The engine must reach the
    // same conclusion regardless of how the stream is chopped up.
    let params = DspParams::default();

    let mut with_480 = Auto432Dsp::new(SR);
    run_sine(&mut with_480, &params, 440.0, 3.0, 480);

    let mut with_1024 = Auto432Dsp::new(SR);
    run_sine(&mut with_1024, &params, 440.0, 3.0, 1024);

    let mut with_64 = Auto432Dsp::new(SR);
    run_sine(&mut with_64, &params, 440.0, 3.0, 64);

    for (name, dsp) in [
        ("480", &with_480),
        ("1024", &with_1024),
        ("64", &with_64),
    ] {
        assert!(
            (dsp.telemetry.detected_a4 - 440.0).abs() < 1.0,
            "block size {name} produced detected_a4 = {}",
            dsp.telemetry.detected_a4
        );
        assert!(dsp.telemetry.is_shifting, "block size {name} did not engage");
    }
}