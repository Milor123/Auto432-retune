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
   && min_detect <= a4 <= max_detect        → engage, ratio = (target/a4).clamp(min_ratio, 1.0)
otherwise                                   → bypass
```

The ceiling of `1.0` is a **direction guard**: the ratio can never exceed 1.0, so the plugin can only
lower pitch, never raise it. It is impossible for it to sharpen anything. The floor is derived from
`max_detect_hz` (see below) rather than hardcoded.

## The pitch shifter

The estimator decides *whether* and *by how much*; the shifter does the moving. It was rewritten
because the first design was audibly wrong.

### What was wrong with two heads

The original shifter ran two read heads permanently 25 ms apart and crossfaded between them with
`sin`/`cos` weights. That is a standard granular pitch shifter, and it is standard because for large
shifts the artefacts are masked by the shift itself. Here the shift is tiny: 440 → 432 Hz is 1.82 %.
A full sweep of the head therefore takes `1 / 0.0182 / sample_rate * window` ≈ **2.75 s**, which
means that for well over a second at a time the output contains **two copies of the signal 25 ms
apart**. 25 ms is past the psychoacoustic fusion threshold: the ear stops hearing it as one sound
and starts hearing a second voice.

On reverberant music it hides. On dry anime dialogue, with a 440 Hz background score keeping the
detector engaged, it is unmistakable — exactly the report that started this rewrite.

Measured with `tests/echo.rs` (impulse train through an engaged shifter, looking for a local maximum
15–50 ms after each click): **22 of 45 clicks left a ghost at the level of the click itself.**

There was a second, separate source of the same artefact: the bypass transition mixed `in` (0 ms)
with the wet signal (up to 50 ms of delay) through a ~200 ms smoother, so every engage/disengage
doubled the voice for about 600 ms.

### What it does now

One head, drifting backwards and spliced forwards.

```
ratio  = 432 / A4              e.g. 0.9818 for 440 Hz
inc    = 1 - ratio             0.0182 samples of extra delay per sample
```

The correction ratio's lower bound is derived from `max_detect_hz` (`max(target, max_detect)`) rather
than hardcoded, so raising the parameter cannot silently clip the correction; the `1.0` ceiling is
what guarantees the pitch only ever goes down.

The head reads at `delay_a`, which grows by `inc` every sample — that is what lowers the pitch. When
it reaches `window_ms` (35 ms by default) it has drifted one full window and is spliced back to an
earlier position. Between splices there is exactly one copy of the signal in the output.

The splice is not a blind cut. `start_splice()` searches the last 14 ms of already-recorded mono
audio for the position whose waveform best correlates with what the head is about to read (minimum
sum of squared differences, coarse pass in steps of 2 then a fine pass in steps of 1), and crossfades
to it over 10 ms. Because the two points are phase-aligned, the Hann crossfade sums to unity instead
of producing a dip or a bump.

The search window is sized at **half the head's current delay**, so the jump range
`[delay - search, delay]` spans at least an octave. That is the condition for every period up to
`1 / delay` to have a multiple landing inside the range. A fixed window leaves a blind spot: at a
38 ms delay with a 14 ms search the jump runs [23.9, 37.9] ms, which holds neither the 19.6 ms period
of a 51 Hz bass note nor its 39.2 ms double, so the correlation has no phase-aligned candidate and the
note partially cancels on every splice. Measured excess level wobble on a 51 Hz note: **1.22 dB with
the fixed search, 0.29 dB with the octave rule.**

The splice is also scheduled opportunistically: once the head has drifted past 75 % of the window, it
fires as soon as the signal is in a local dip. "Dip" is judged **relative to a 400 ms envelope**
(fast envelope below 30 % of the slow one), not against an absolute level: a fixed threshold either
never fires on a quietly mastered track or fires constantly on a loud one, and firing constantly
means splicing several times a second, which is audible as a periodic pulsing.

Cost: the search runs about once every 1.5 s, entirely on the stack, with no allocation.

### Transitions

- **Engaging**: the head starts at `delay_a = 4` samples (0.08 ms) and the ratio glides from 1.0.
  At that delay the wet signal and the dry signal are the same audio, so a 5 ms Hann fade is
  inaudible.
- **Disengaging**: a 15 ms fade back to the dry signal. Not the previous 600 ms crossfade, which was
  itself audible.

### Reported latency

12–35 ms depending on where the head is, about 16 ms on average. Equalizer APO ignores the reported
value, so this matters for lip-sync perception rather than for automatic compensation.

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
| Two heads 25 ms apart, crossfaded continuously | 22 of 45 transients left a ghost at the click's own level. Heard as a second voice on dry dialogue | Single head, spliced by correlation once every ~1.5 s |
| Bypass mixed 0 ms with up to 50 ms through a 600 ms smoother | Half a second of doubled voice on every engage/disengage | 5 ms fade in, 15 ms fade out, both at near-zero delay |

## Verification

15 tests in three suites:

**`tests/detection.rs`** — engine behaviour: detection at 440 and 442, bypass for material already at
432, white-noise rejection, bit-exact passthrough under `Bypass`, independence from block size
(64/480/512/441/1024) and — the one that matters — that **the rendered audio really lands on 432 Hz**,
measured by FFT on the output.

**`tests/echo.rs`** — the shifter must not leave a delayed copy behind a transient. An impulse train
runs through an engaged shifter and the test looks for a local maximum 15-50 ms after each click; it
fails if more than 5 % of clicks produce one above -18 dB. With the two-head design this measured
49 % of clicks with a ghost at the click's own level; with the single-head splice shifter it measures
none. A second test in the same suite sends a 51 Hz bass note under a 440 Hz chord and measures how
much the note's level wobbles compared with the same signal going in; it fails on a fixed search
window (1.22 dB of excess) and passes on the octave rule (0.29 dB).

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