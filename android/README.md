# Auto432 for Android (JamesDSP)

The same tuning estimator and the same pitch shifter as the Windows plugin, ported to **EEL2** and
running inside **JamesDSP** on Android.

**English** · this document is the Android half of the project. The Windows plugin is in the
[README](../README.md).

```
android/auto432_adaptativo.eel   the whole thing: one plain-text file
```

Releases attach it as `auto432-android.eel`, alongside the Windows `auto432-vst3.zip`.

---

## What this is, honestly

There are two very different levels of confidence in this repository, and it matters which one you
are relying on:

| | Windows VST3 | Android EEL2 |
| --- | --- | --- |
| Estimation maths | Ported 1:1 from the Rust engine | Same |
| Verified by automated tests | **Yes — 15 tests** | **No. There is no test harness for EEL2** |
| Verified by measurement on the platform | Yes (FFT of the rendered output) | **No** |
| Verified by listening on a real device | — | **Yes, on a crDroid device** |
| Double-voice / echo defect | Measured: 0 of 45 transients | **No echo heard in listening tests** |
| Numeric precision | `f32` | `f64` internally |

Read that as: the mathematics is a direct translation of an engine that is tested and measured, and
the port was confirmed to run and to sound correct on a real phone. What has **not** been done is
measuring the `.eel` itself — there is no Hz readout on Android comparable to
[`tools/a4_monitor.py`](../tools/README.md), so nothing here claims a measured A4 accuracy figure.

If you want numbers rather than ears, the Windows build is the one that has them.

## Requirements

- **JamesDSP** for Android, a build that includes the WDL EEL2 engine with the native
  `fft_real` / `fft_permute` functions. This is true of current JamesDSP and RootlessJamesDSP.
- A `liveprog`-capable version: the script uses `param:default<min,max,step>Label` headers, not
  Reaper's `slider1:`. **It will not load in Reaper as-is.**
- Root or a Shizuku-style setup, depending on which JamesDSP variant you use.

## Install

**Download it from the [latest release](../../releases/latest)** as `auto432-android.eel` — it is
attached there next to the Windows zip, so you do not have to hunt through the repository on a phone.

The file in this folder, `auto432_adaptativo.eel`, is the same file byte for byte; the release asset
is only renamed.

1. Copy `auto432-android.eel` to the phone.
2. Open JamesDSP → **LiveProg** (or *Convolver/LiveProg* section, depending on the build).
3. Load the file.
4. Enable the effect.

On first run it does nothing until it has heard about a second of stable tonal material — that is the
lock acquiring, not a fault.

## Parameters

Identical in name and meaning to the Windows plugin:

| Parameter | Default | What it does |
| --- | --- | --- |
| `targetHz` | 432 | Tuning it lowers towards |
| `minDetectHz` | 435 | Floor of the capture range. **This is the safety net** |
| `maxDetectHz` | 447 | Ceiling of the capture range |
| `deadzoneHz` | 2 | Margin around the target considered fine |
| `confThresh` | 0.25 | How certain it must be before acting |
| `windowMs` | 38 | How far the read head drifts before it is spliced back |
| `forceBypass` | 0 | 1 = pass through untouched |

## Why it does not have the double-voice problem

This port follows the **v0.3.0** engine, which replaced the original two-head pitch shifter with a
single-head splice shifter. In the old design two read heads ran 25 ms apart and crossfaded forever;
because the correction is only about 1.8 %, both were audible together for over a second at a time,
which is heard as a second voice. See [TECHNICAL.md](../docs/TECHNICAL.md#the-pitch-shifter) for the
measurements.

The `.eel` carries the same structure: one head, spliced forward roughly every 1.5 s to a
phase-aligned position found by correlation, crossfaded over 10 ms.

## Android-specific implementation notes

- **Fixed linear memory map.** `fftBuf` sits at `0..8191` so it never crosses EEL2's internal 65 536
  slot boundary. The rest follows from there: window, mono ring, magnitudes, background bins,
  partials, then the three audio ring buffers. About 640 KB of `double`s in total.
- **The correlation search is amortised.** In Rust the whole WSOLA search runs in one sample
  (~30 µs). Interpreted, that is a CPU spike and a click every 1.5 s, so the `.eel` evaluates 8
  candidates per sample instead — about 0.6 ms of wall time at 48 kHz. The read anchor is frozen for
  that duration so the buffer cannot be overwritten mid-search.
- **Only the useful bins get a magnitude.** ~419 `sqrt(re² + im²)` instead of 4096.
- **The absolute gate is loosened** to `max(maxMag * 0.01, 1e-5)` (Rust uses `1e-3`), so the script
  tolerates both normalised and unnormalised `fft_real` builds. Everything downstream
  (`salience`, `tonalRatio`, `weight`) is scale-invariant.
- **No `return` inside functions**, no `@slider` / `@block` blocks: that is the `liveprog` dialect.

## Known limitations

1. **Nothing is measured on the platform.** No console, no meters, no debug snapshot. Accuracy and
   noise rejection are confirmed by ear on a real device, and by the fact that the maths is a direct
   translation — not by a number.
2. **The coarse WSOLA pass is looser than the Rust one** to save CPU: `d += 4, n += 6` instead of
   `d += 2, n += 4`, with a ±4 fine pass. On very pure high harmonics the coarse pass could
   occasionally land near a local minimum; the fine pass corrects almost all of it.
3. **One unamortised CPU spike remains.** The correlation search is spread out, but
   `fft_real(8192)` plus peak picking plus the 40th percentile all run inside a single `@sample` call
   every 2048 samples (~43 ms). Fine on modern SoCs; on an old phone with very small audio buffers it
   could produce an occasional xrun. The documented mitigation is to drop `FFT_SIZE` to 4096 and
   `HOP_SIZE` to 1024.
4. **No latency is reported to Android.** `liveprog` does not negotiate latency with AudioFlinger.
   At the 38 ms default the average delay is ~19 ms, which is imperceptible for video. Raising
   `windowMs` towards 80 could make lip-sync noticeable at ~40 ms.
5. **Dialect lock-in.** Requires the `libjamesdsp` EEL2 build. It is not a portable JSFX.
6. **`f64` internally** versus `f32` in Rust, although `spl0`/`spl1` arrive as `f32`.

## Files

```
auto432_adaptativo.eel   the effect. ~630 lines, no build step, no dependencies.
```