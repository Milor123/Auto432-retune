//! Diagnostic probe: prints the detector's internal state over time for a given input.
//!
//! Usage: `cargo run --release --example probe -- <freq> [sine|harmonic|noise]`
//!    or: `cargo run --release --example probe -- noise`

use auto432::dsp::{Auto432Dsp, DspParams};

const SR: f32 = 48_000.0;

fn main() {
    let freq_arg = std::env::args().nth(1).unwrap_or_else(|| "440".to_string());
    let shape = std::env::args()
        .nth(2)
        .unwrap_or_else(|| "harmonic".to_string());

    let params = DspParams::default();
    let mut dsp = Auto432Dsp::new(SR);

    let mut phase = 0.0f32;
    let mut vib_phase = 0.0f32;
    let mut noise_state = 0x2545F491u32;
    let freq: f32 = freq_arg.parse().unwrap_or(440.0);
    let step = freq / SR;

    // Harmonic-rich signal: enough partials that the detector sees real tonal structure.
    let harmonics: Vec<(f32, f32)> = (1..=8).map(|h| (h as f32, 1.0 / h as f32)).collect();

    // A major triad built on the given A4, with harmonics. Closer to actual music than a single
    // tone, and it is the case where an estimator that keys on the wrong partial goes wrong.
    let chord: Vec<(f32, f32)> = if shape == "chord" {
        let ratios = [1.0, 1.25, 1.5]; // root, major third, fifth
        let mut out = Vec::new();
        for r in ratios {
            for h in 1..=4 {
                out.push((r * h as f32, 1.0 / (h as f32 * r.sqrt())));
            }
        }
        out
    } else {
        Vec::new()
    };

    // Optional block rotation, to mirror the safety tests which feed varying block sizes.
    let block_rotate = std::env::args().nth(3).is_some();

    let total = (SR * 4.0) as usize;
    let sizes = [480usize, 512, 1024, 441, 480];
    let mut blk = 0usize;
    let mut done = 0usize;
    for n in 0..total {
        let s = match shape.as_str() {
            "noise" => {
                noise_state ^= noise_state << 13;
                noise_state ^= noise_state >> 17;
                noise_state ^= noise_state << 5;
                ((noise_state as f32 / u32::MAX as f32) - 0.5) * 0.3
            }
            "vibrato" => {
                // ±30 cents at 5.5 Hz around the requested A4.
                //
                // Integrated with a phase accumulator: `sin(2*pi*t*a(t))` is NOT a frequency
                // modulation, its instantaneous frequency is `a(t) + t*a'(t)` and the second term
                // grows without bound, sweeping the signal wildly after a couple of seconds.
                let t = n as f32 / SR;
                let cents = 30.0 * (t * 5.5 * std::f32::consts::TAU).sin();
                let a = freq * 2.0f32.powf(cents / 1200.0);
                vib_phase += a / SR;
                if vib_phase >= 1.0 {
                    vib_phase -= 1.0;
                }
                let mut v = 0.0;
                for h in 1..=4 {
                    v += (vib_phase * h as f32 * std::f32::consts::TAU).sin() / h as f32;
                }
                v * 0.25
            }
            "sine" => {
                let v = (phase * std::f32::consts::TAU).sin() * 0.5;
                phase += step;
                if phase >= 1.0 {
                    phase -= 1.0;
                }
                v
            }
            "chord" => {
                let mut v = 0.0;
                for (mult, amp) in &chord {
                    v += (phase * mult * std::f32::consts::TAU).sin() * amp;
                }
                phase += step;
                if phase >= 1.0 {
                    phase -= 1.0;
                }
                v * 0.18
            }
            _ => {
                let mut v = 0.0;
                for (mult, amp) in &harmonics {
                    v += (phase * mult * std::f32::consts::TAU).sin() * amp;
                }
                phase += step;
                if phase >= 1.0 {
                    phase -= 1.0;
                }
                v * 0.25
            }
        };

        let _ = dsp.process_sample(s, s, &params);

        if block_rotate {
            done += 1;
            if done >= sizes[blk % sizes.len()] {
                done = 0;
                blk += 1;
                let _ = blk;
            }
        }
    }

    let snap = dsp.debug_snapshot();
    // The ratio the shifter would apply if it engaged, and its size in cents.
    let detected = dsp.telemetry.detected_a4;
    let would_ratio = if dsp.telemetry.is_shifting {
        dsp.telemetry.active_ratio
    } else {
        1.0
    };
    let cents = 1200.0 * would_ratio.log2();

    println!(
        "{:<16} detected={:>8.3} conf={:>7.3} shifting={:<5} ratio={:.5} cents={:>7.2}",
        format!("{shape} {freq_arg}"),
        detected,
        dsp.telemetry.confidence,
        dsp.telemetry.is_shifting,
        would_ratio,
        if dsp.telemetry.is_shifting { cents } else { 0.0 },
    );

    println!(
        "                 tonal_ratio={:.3} r_time={:.3} r_lock={:.3} partials={} (peaks {} -> {}) locked={:?}",
        snap.tonal_ratio, snap.r_time, snap.r_lock, snap.partials,
        snap.raw_peaks, snap.salience_pass, snap.locked_a4
    );
    for (f, w) in dsp.debug_partials().iter().take(8) {
        println!("                   partial {:>8.2} Hz  w={:.4}", f, w);
    }
}