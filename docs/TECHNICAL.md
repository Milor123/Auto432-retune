# Technical design

**English** · [Español](TECHNICAL.es.md)

This document explains how the tuning estimator works and why it is built the way it is. It is the
dense part of the project; the [README](../README.md) covers what someone who just wants to use it
needs.

## The problem

There is one thing to estimate: **which frequency the music that is playing is tuned to**.

That sounds simple and is not, for three reasons that surfaced during development:

1. **Music is not a sine.** It is a set of partials: each note's fundamental plus its harmonics,
   several notes at once, plus percussion and noise.
2. **The temperament contains an ambiguity.** In 12-TET an octave is twelve equal semitones, and a
   deviation of +50 cents from one note is indistinguishable from −50 cents of the next. An A4 of
   418 Hz and one of 442.85 Hz produce **exactly the same frequencies**, at the same positions. This
   is not a numerical defect: they are the same physical signal.
3. **Vibrato and speech move the tuning** while it is being measured, so a linear average is biased.

## The estimate

### Reference centred on 438 Hz

Each partial is expressed as a deviation in cents from `REF_CENTER_HZ = 438.0`.

A circular measure of ±50 cents spans exactly one semitone. Centring it on 440 Hz would leave the
useful range at `[427.5, 452.9]`, with 432 Hz almost at the edge. Centring on 438 Hz gives
**`[425.53, 450.83]`**, which comfortably contains the whole operating range.

```
428 Hz → −40.0 c      440 Hz → +7.9 c       447 Hz → +35.5 c
432 Hz → −23.9 c      442 Hz → +15.7 c      450 Hz → +46.8 c
```

### Circular statistics over the partials

There is no deviation histogram and no hypothesis search. For each hop with tonal content:

```
for each partial (freq, weight):
    cents = wrap(1200 * log2(freq / 438.0))            // into [−50, +50]
    θ     = cents * 2π/100
    c += weight * cos(θ);  s += weight * sin(θ);  w += weight

hop phasor = (c/w, s/w)                                // magnitude ≤ 1
```

That phasor accumulates over time with a 0.85 s EMA. The resulting **concentration** is Rayleigh's R
statistic: 0 for a uniform distribution, approaching 1 for a single peak.

```
r_time     = |EMA(phasor)| / EMA(weight)     → confidence
centre     = atan2(EMA_s, EMA_c)             → mean deviation
A4         = 438.0 * 2^(centre/1200)
```

The circular mean is correct under vibrato because the two lobes of the distribution sit
symmetrically about the centre being sung, so their average returns that centre.

### Locking

With ~1.1 s of tonal material `locked_a4` is fixed, accumulating the phasors **flatly** (no decay) so
every cycle of the vibrato weighs the same. If `r_lock` does not exceed `confidence_thresh`, it is
discarded and the plugin stays in bypass.

Once locked, a drift under 6 cents is tracked smoothly; a stable change beyond that triggers a
re-lock after 1.4 s, also by averaging.

## Partial selection

This stage held most of the problem, and is where the corrections concentrated.

### Four-term Blackman-Harris window

Hann leaves sidelobes at −31.5 dB. With magnitudes that small near the floor, numerical microlobes
passed the salience test and entered as partials: a **pure sine reported 93 partials**, 92 of them
floating-point noise.

Blackman-Harris brings them to **−92 dB**, which removes the problem at the source. It also shortens
the effective time width from 85 ms to ~61 ms, which additionally helps with vibrato.

### Absolute gate

Before evaluating salience, any peak below `max_mag * 0.01` (−40 dB from the strongest partial) or
below `1e-3` is discarded. The salience test is a **ratio**, and a ratio over near-zero magnitudes
can be high. The absolute gate is not.

### 40th-percentile noise floor

The local floor is computed over the 26 bins surrounding the peak, skipping 3 guard bins on each side
so the mainlobe is not captured. The **40th percentile** of those 26 values is taken.

Choosing a percentile rather than a mean is deliberate: in a major triad on 440 Hz the third sits
~110 Hz from the root and the fifth ~220 Hz — with a 5.86 Hz bin, the neighbour falls **inside** any
±13 bin window and drags a mean upward. A percentile keeps measuring the real floor even with several
partials inside.

Measured: with a mean, a 440 Hz chord gave **62 peaks and only 5 passed** (losing the third and the
fifth — exactly the information that distinguishes a chord from a single note). With the 40th
percentile **10** pass, which is the three chord tones plus their harmonics.

### No harmonic filter

Harmonics are **not** discarded. Between 400 and 2400 Hz they have 2×–5× better resolution in cents
than the fundamental, so they add precision. To stop one loud note from dominating, the weight is
compressed with `sqrt(mag / max_mag)`.

The 32 strongest partials are kept.

### Per-hop tonal gate

A further gate separates music from noise before the hop enters the accumulator:

```
tonal_ratio = Σ(mag[k−1]² + mag[k]² + mag[k+1]²) over the peaks  /  Σ mag² over 130–2400 Hz
```

If `tonal_ratio < 0.15` or there are no partials, the hop is non-tonal and contributes nothing.

## The decision to act

A single point, `apply_lock_decision()`, decides whether the shifter runs. Every path out of
`analyze_hop()` goes through it, so no branch can leave the shifter engaged by accident.

```rust
if locked_a4 is None                        → bypass
if a4 > target + deadzone
   && min_detect <= a4 <= max_detect        → engage, ratio = (target/a4).clamp(0.92, 1.0)
otherwise                                   → bypass
```

The `clamp(0.92, 1.0)` is a **direction guard**: the ratio can never exceed 1.0, so the plugin can
only lower pitch, never raise it. It is impossible for it to sharpen anything.

## Real-time constraints

The plugin runs inside `audiodg.exe` through Equalizer APO, in Windows' audio service. That imposes:

- **Zero allocation in `process_sample()` and `analyze_hop()`.** All buffers are pre-sized fields;
  the percentile sorts a 26-element `f32` array on the stack.
- **No assumption of a fixed block size.** The host hands out variable blocks, not powers of two.
- **No GUI.** The plugin is headless; parameters are exposed through the host's native interface.

Verified by building with nih-plug's `assert_process_allocs` feature, which aborts on an allocation
inside `process()`.

## Defects found and fixed

Listed because each cost a measurement round and all are easy to reintroduce.

| Defect | Measured symptom | Fix |
| --- | --- | --- |
| Confidence by mass near the heaviest bin | Depends on order statistics: noise 0.15–0.30, sines 0.14. **Noise beat tones** | Replaced by circular concentration |
| Rayleigh R over a ±50 cent window | Correct in principle, but its value scales with angular width: widening the window doubled noise's score | Fixed window with a centred reference |
| A4 search spanning 204 cents | The 12-TET grid repeats every 100: **442 Hz and 417.19 Hz tied exactly** and the first in the loop won. `detects_442` failed | ±50 cent domain centred on 438 Hz |
| Salience-based weights (a ratio) | In noise, 1-bin regularities weighed as much as a real partial | Weight by absolute excess over the floor |
| Leak in the non-tonal path | Noise with `confidence = 0.0` and `is_shifting = true` | Single decision point |
| Heap on the audio thread | `Vec::with_capacity()` inside `analyze_hop()`, 23 times per second | Fixed array in the struct |
| Linear averaging of cents | Biased when crossing the ±50 boundary | Accumulation as a circular phasor |

## Verification

13 tests in two suites:

**`tests/detection.rs`** — engine behaviour: detection at 440 and 442, bypass for material already at
432, white-noise rejection, bit-exact passthrough under `Bypass`, independence from block size
(64/480/512/441/1024) and — the one that matters — that **the rendered audio really lands on 432 Hz**,
measured by FFT on the output.

**`tests/safety.rs`** — the guarantee that motivates the project:
- Material from 426 to 434.5 Hz is never shifted.
- A 432 Hz track renders back at 432 (verified by FFT).
- The correction lands on the target and never overshoots it.
- Vibrato does not drag a 432 Hz track into the capture range.
- An estimation error cannot pull low material into range.

Reference measurements (equal-tempered chord):

```
source A4 → detected  conf   action
432       → 431.6     0.95   bypass
435       → 434.6     0.95   bypass
436       → 435.6     0.95   −14 cents
440       → 439.6     0.95   −30 cents
444       → 443.6     0.95   −46 cents
447       → 446.6     0.95   −58 cents
448       → 447.6     0.95   bypass

noise   →      —      0.00   bypass
vibrato ±30c at 432 → 432.4  0.46  bypass
vibrato ±30c at 440 → 440.4  0.43  −32 cents
```

## Regions this design does not cover

- **Below ~425.5 Hz**: the deviation wraps to the other end of the circle. An A4 of 418 Hz reads as
  442.7. That is an identity of the temperament, not a bug; the 435 Hz capture floor keeps such
  material safe in practice.
- **Above ~450.8 Hz**: the same limit on the other side.
- **Material with no stable partials** (pure percussion, noise, speech): detected as non-tonal and
  passed through. That is the intended behaviour.