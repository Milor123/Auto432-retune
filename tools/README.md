# Live A4 monitor

Shows, in a console, which tuning (A4) the music currently playing on this PC is at.

It captures the **system output** through WASAPI loopback, so it hears exactly what you hear — no
microphone, and it does not interfere with playback. It uses the same algorithm as the plugin
(`src/dsp.rs`): spectral partials plus circular statistics on the 100-cent circle. The numbers it
prints agree with what the plugin decides.

**This tool is optional.** The plugin does not need it. It exists to check what the plugin would do
with a given track before loading it, or to confirm the plugin is working.

## Usage

**Double-click `Monitor-432.cmd`** in the repository root. On first run it asks which audio output to
listen to:

```
  Which audio output should I listen to?

    [1] Speakers (Realtek High Definition Audio)
    [2] PA248QV (HD Audio Driver for Display Audio)

    [Enter] use the default output
```

From PowerShell, without the menu:

```powershell
# uv resolves the interpreter and the dependencies from the script's inline metadata
uv run tools/a4_monitor.py

# list available outputs
uv run tools/a4_monitor.py --list

# listen to a specific one
uv run tools/a4_monitor.py --device "PA248QV"

# stop after 30 seconds
uv run tools/a4_monitor.py --seconds 30
```

`uv` is only needed for this monitor. Install it once:

```powershell
irm https://astral.sh/uv/install.ps1 | iex
```

If you already have Python 3.14, `python tools/a4_monitor.py` works after
`pip install numpy soundcard`. Python 3.15 does not work yet: `soundcard` depends on `cffi`, which
has no build for it.

## Reading the output

```
  A4  432.35 Hz   conf 0.53 [##################..]  already at 432 (untouched)
```

| Field | Meaning |
| --- | --- |
| `A4` | Estimated reference tuning. This is the value the plugin would move to 432. |
| `conf` | Circular concentration, 0 to 1. Below 0.25 the plugin does not trust the measurement. |
| bar | The same confidence, visually. Full = solid measurement. |
| state | What the plugin would do with what is playing. |

### States and colours

| Colour | State | Meaning |
| --- | --- | --- |
| Green | `already at 432` | Below 435 Hz. **The plugin leaves it alone.** |
| Cyan | `retuning to 432 Hz` | Between 436 and 447 Hz. The plugin would lower it. |
| Yellow | `in the grey zone` | Between 433 and 435 Hz. It prefers not to risk it. |
| Dark yellow | `out of range` | Above 447 Hz. |
| Grey | `no tonal content` | Silence, speech, or noise with no defined pitch. |

## Notes

`soundcard` may warn `data discontinuity in recording`. It is harmless: an audio block was dropped.
Each analysis window is independent, so the measurement is unaffected.