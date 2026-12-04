#!/usr/bin/env python
# /// script
# requires-python = ">=3.14, <3.15"
# dependencies = ["numpy>=2.0", "soundcard>=0.4"]
# ///
# `soundcard` depends on `cffi`, which has no build for Python 3.15 yet, hence the upper bound.
# With this metadata present, `uv run tools/a4_monitor.py` provisions Python and the dependencies
# automatically -- no venv to create, no packages to install by hand.
"""Live A4 monitor: prints the tuning of whatever is currently playing on this PC.

Captures the system's own output via WASAPI loopback, so it hears exactly what you hear, and
estimates the A4 reference from the spectral partials using the same circular-statistics approach
as the plugin in ``src/dsp.rs``. That means the numbers here should agree with what the plugin
decides.

Usage:
    uv run tools/a4_monitor.py                # auto-detect the default output
    uv run tools/a4_monitor.py --list         # list loopback devices
    uv run tools/a4_monitor.py --device 16    # pick one by name substring

Press Ctrl+C to stop.
"""

from __future__ import annotations

import argparse
import math
import sys
import time

import numpy as np
import soundcard as sc

# --- Must mirror src/dsp.rs -------------------------------------------------
REF_CENTER_HZ = 438.0   # centre of the +-50 cent circular domain
FFT_SIZE = 8192
BAND_LO_HZ = 130.0
BAND_HI_HZ = 2400.0
BG_TAPS_SIDE = 13
BG_GUARD_BINS = 3
MAX_PARTIALS = 32
TONAL_GATE = 0.15
CONFIDENCE_THRESH = 0.25

target_hz = 432.0
min_detect_hz = 435.0
max_detect_hz = 447.0
deadzone_hz = 2.0


def wrap_cents(c: float) -> float:
    return (c + 50.0) % 100.0 - 50.0


def blackman_harris(n: int) -> np.ndarray:
    i = np.arange(n, dtype=np.float64)
    x = 2.0 * math.pi * i / (n - 1)
    return 0.35875 - 0.48829 * np.cos(x) + 0.14128 * np.cos(2 * x) - 0.01168 * np.cos(3 * x)


WINDOW = blackman_harris(FFT_SIZE)


def find_partials(mag: np.ndarray, sr: float) -> tuple[list[tuple[float, float]], float]:
    """Return (partials as (freq_hz, weight), tonal_ratio) for one spectrum."""
    bin_hz = sr / FFT_SIZE
    lo = max(int(math.ceil(BAND_LO_HZ / bin_hz)), BG_TAPS_SIDE + BG_GUARD_BINS + 2)
    hi = min(int(math.floor(BAND_HI_HZ / bin_hz)), len(mag) - BG_TAPS_SIDE - BG_GUARD_BINS - 2)

    band = mag[lo : hi + 1]
    band_power = float(np.sum(band * band))
    max_mag = float(np.max(band)) if band.size else 0.0
    abs_gate = max(max_mag * 0.01, 1e-3)

    partials: list[tuple[float, float]] = []
    peak_power = 0.0

    for k in range(lo, hi + 1):
        m = mag[k]
        if not (m > mag[k - 1] and m >= mag[k + 1]):
            continue
        if m < abs_gate:
            continue

        bg = np.concatenate(
            [
                mag[k - BG_GUARD_BINS - BG_TAPS_SIDE : k - BG_GUARD_BINS],
                mag[k + BG_GUARD_BINS + 1 : k + BG_GUARD_BINS + 1 + BG_TAPS_SIDE],
            ]
        )
        floor = max(float(np.percentile(bg, 40)), 1e-9)
        if m / floor <= 4.5:
            continue

        a, b, c = (
            math.log(mag[k - 1] + 1e-12),
            math.log(m + 1e-12),
            math.log(mag[k + 1] + 1e-12),
        )
        den = a - 2 * b + c
        delta = max(-0.5, min(0.5, 0.5 * (a - c) / den)) if abs(den) > 1e-9 else 0.0
        freq = (k + delta) * bin_hz

        if len(partials) < MAX_PARTIALS:
            partials.append((freq, math.sqrt(m / max_mag) if max_mag > 0 else 0.0))
            peak_power += mag[k - 1] ** 2 + m * m + mag[k + 1] ** 2

    tonal_ratio = min(1.0, peak_power / band_power) if band_power > 1e-12 else 0.0
    return partials, tonal_ratio


def hop_phasor(partials: list[tuple[float, float]]) -> tuple[float, float, bool]:
    """Unit phasor for this hop, plus whether the hop carries tonal content."""
    if not partials:
        return 0.0, 0.0, False
    c = s = w = 0.0
    for freq, weight in partials:
        cents = wrap_cents(1200.0 * math.log2(freq / REF_CENTER_HZ))
        theta = cents * (2.0 * math.pi / 100.0)
        c += weight * math.cos(theta)
        s += weight * math.sin(theta)
        w += weight
    if w <= 1e-9:
        return 0.0, 0.0, False
    return c / w, s / w, True


def describe(a4: float, shifting: bool) -> str:
    if a4 <= 0:
        return "no tonal content"
    if shifting:
        return f"retuning to {target_hz:.0f} Hz"
    if a4 < min_detect_hz:
        return "already at 432 (untouched)"
    if a4 > max_detect_hz:
        return "out of range (untouched)"
    return "in the grey zone (untouched)"


def main() -> int:
    ap = argparse.ArgumentParser(description="Live A4 monitor for the current PC audio output.")
    ap.add_argument("--list", action="store_true", help="list loopback devices and exit")
    ap.add_argument("--device", default=None, help="device name substring to listen to")
    ap.add_argument("--seconds", type=float, default=None, help="stop after N seconds")
    ap.add_argument(
        "--plain",
        action="store_true",
        help="emit machine-readable lines: a4|confidence|partials|state",
    )
    args = ap.parse_args()

    if args.list:
        for spk in sc.all_speakers():
            print(spk.name)
        return 0

    speakers = sc.all_speakers()
    if not speakers:
        print("No speakers found.", file=sys.stderr)
        return 1

    default = sc.default_speaker()
    if args.device:
        matches = [sp for sp in speakers if args.device.lower() in sp.name.lower()]
        if not matches:
            print(f"No speaker matches {args.device!r}.", file=sys.stderr)
            return 1
        default = matches[0]

    mic = sc.get_microphone(id=str(default.name), include_loopback=True)
    sr = 48000
    hop = FFT_SIZE // 4

    if not args.plain:
        print(f"Listening: {default.name} (loopback)")
        print(f"           {sr} Hz, window {FFT_SIZE} samples (~{FFT_SIZE / sr * 1000:.0f} ms)")
        print()
        print(f"{'A4':>8}  {'conf':>5}  {'partials':>9}  state")
        print("-" * 64)

    hops_per_sec = sr / hop
    decay = math.exp(-1.0 / (0.85 * hops_per_sec))
    ema_c = ema_s = ema_w = 0.0

    started = time.time()
    last_print = 0.0
    buf = np.zeros(FFT_SIZE, dtype=np.float64)

    with mic.recorder(samplerate=sr, channels=2, blocksize=hop) as rec:
        while True:
            if args.seconds and time.time() - started > args.seconds:
                print()
                return 0

            block = rec.record(numframes=hop)
            mono = block.mean(axis=1).astype(np.float64)
            buf = np.roll(buf, -hop)
            buf[-hop:] = mono[:hop]

            spectrum = np.fft.rfft(buf * WINDOW)
            mag = np.abs(spectrum)

            partials, tonal = find_partials(mag, sr)
            unit_c, unit_s, ok = hop_phasor(partials)

            ema_c *= decay
            ema_s *= decay
            ema_w *= decay
            if ok and tonal >= TONAL_GATE:
                ema_c += unit_c
                ema_s += unit_s
                ema_w += 1.0

            r = math.hypot(ema_c, ema_s) / ema_w if ema_w > 1e-6 else 0.0
            cents = math.atan2(ema_s, ema_c) * (100.0 / (2.0 * math.pi))
            a4 = REF_CENTER_HZ * 2.0 ** (cents / 1200.0) if ema_w > 1e-6 else 0.0

            shifting = (
                r >= CONFIDENCE_THRESH
                and a4 > target_hz + deadzone_hz
                and min_detect_hz <= a4 <= max_detect_hz
            )

            now = time.time()
            if now - last_print >= 0.5:
                last_print = now
                state = describe(a4, shifting)
                if args.plain:
                    print(f"{a4:.2f}|{r:.3f}|{len(partials)}|{state}", flush=True)
                else:
                    shown = f"{a4:8.2f}" if a4 > 0 else "      --"
                    print(f"{shown}  {r:5.2f}  {len(partials):9d}  {state}", flush=True)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except KeyboardInterrupt:
        print("\n")
        sys.exit(0)