<img src="assets/banner.svg" alt="Auto432 — retunes music to 432 Hz, only when the source is sharper" width="100%">

# Auto432

**English** · [Español](README.es.md)

A Windows VST3 plugin that listens to what is playing, works out which tuning it is in, and brings it
down to **432 Hz** — but **only if it is sharper than that**. If the music is already at 432, it does
not touch it.

That is the whole difference from plugins that shift everything blindly: it does not guess, it
measures.

```
428–435 Hz   →  untouched       (already at 432 or close)
436–447 Hz   →  lowered to 432  (440, 442, 444, 446…)
speech/noise →  untouched       (no tuning to correct)
```

**Two platforms, one engine:**

| | Windows | Android |
| --- | --- | --- |
| What you run | VST3 plugin in Equalizer APO | EEL2 script in JamesDSP |
| Folder | this README | [`android/`](android/README.md) |
| Verified how | 15 tests, FFT of the rendered output | by ear on a real phone |

The Windows build is the one with measurements behind it. The Android port is a direct translation of
the same engine; see [`android/README.md`](android/README.md) for exactly what is and is not verified.

> **Windows requirement:** you need a **VST3-capable Equalizer APO**. The official Equalizer APO does
> not load VST3 plugins. See [installation](#installation).

---

## Why this one and not another

Almost everything that retunes to 432 Hz works as a **fixed pitch shifter**: it lowers by the same
amount no matter what is playing. That sounds reasonable until it hits a track that **was already
mastered at 432**: it drags it down to ~424 Hz and makes it sound lower than it should. And speech,
podcasts or system sounds get lowered too, which makes no sense at all.

Auto432 measures first. That is the whole difference:

| | Fixed retune | Auto432 |
| --- | --- | --- |
| Track at 440 Hz | lowered to 432 | **lowered to 432** |
| Track already at 432 Hz | **dragged to ~424, ruined** | passes through, not one bit touched |
| Track at 442 Hz | lowered 32 cents too far, lands at 423 | measures and moves the exact amount |
| Speech, podcasts, noise | lowered as well | detected as non-tonal, left alone |
| Track changes | keeps applying the same shift | re-measures in ~1.4 s |

The guarantee is architectural, not a matter of good intentions: the capture range starts at 435 Hz
and the correction ratio is capped at `1.0`, so **the plugin cannot raise the pitch and cannot lower
anything that is already at the target**. Tests verify this by measuring the rendered audio with an
FFT.

For how it measures, see [`docs/TECHNICAL.md`](docs/TECHNICAL.md). To build, test or work on it, see
[`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md).

## Installation

Two steps. The second one is a double-click.

### 1. The host: a VST3-capable Equalizer APO

The original Equalizer APO **does not support VST3**. You need a fork that does:

**[Mixomo/EqAPO64_with_VST3_support](https://github.com/Mixomo/EqAPO64_with_VST3_support/releases)** —
download and install from its Releases page. It is the one this plugin was tested with.

Already have it? Check for this file:

```
C:\Program Files\EqualizerAPO\EqApoOutProcHost.exe
```

That executable is the out-of-process plugin host, which only the VST3 fork ships. The `VSTPlugins\`
folder is **not** a valid test: the official Equalizer APO creates it too.

### 2. The plugin: download and double-click

1. Download `auto432-vst3.zip` from [Releases](../../releases).
2. **Extract the whole zip** anywhere, then double-click **`Install-Auto432.cmd`**.

That is it. The installer copies the plugin where Equalizer APO looks for it, checks that the
Equalizer APO build supports VST3, wires the plugin into the configuration, and verifies the result.
It handles upgrades (including a plugin file locked by the audio service) and can undo itself.

Nothing is downloaded or installed behind your back. It is plain PowerShell you can read first, and
it only touches the plugin folder and one small file in Equalizer APO's config directory. Every file
it modifies is backed up with a timestamp first.

To remove it later, double-click `Uninstall-Auto432.cmd`.

### If you add the plugin by hand

The installer does this for you, so you only need this if it failed or you prefer to do it yourself.
There is one trap worth knowing about.

Equalizer APO's **VST plugin** field has a browse (`...`) button. **It will not find this plugin.**
A VST3 plugin is a *folder*, and that button opens a file picker. Paste the path instead:

```
%LOCALAPPDATA%\Programs\Common\VST3\auto432.vst3
```

<img src="assets/eqapo-path-field.png" alt="Equalizer APO Configuration Editor: the VST plugin field highlighted with the folder path typed in, and the browse button crossed out" width="520">

If you press it anyway, the field ends up empty or pointing at a file that does nothing. That is the
single most common reason the plugin "does not appear" in the list.

<details>
<summary><b>Manual installation</b> (if you would rather do it yourself)</summary>

**Option A — prebuilt release**

1. Download `auto432-vst3.zip` from [Releases](../../releases).
2. Extract the `auto432.vst3` folder into:
   ```
   %LOCALAPPDATA%\Programs\Common\VST3\
   ```
   The full path is usually `C:\Users\<your user>\AppData\Local\Programs\Common\VST3\`. Note the
   `%LOCALAPPDATA%` one, not `C:\Program Files\Common Files\VST3`.
3. It must end up like this:
   ```
   auto432.vst3\Contents\x86_64-win\auto432.vst3
   auto432.vst3\Contents\Resources\moduleinfo.json
   ```
4. Open **Equalizer APO → Configuration Editor**.
5. **+** → **Plugins** → **VSTPlugin**.
6. In the **VST plugin** field, **type or paste the folder path** — do not press the browse (...) button:

   ```
   C:\Users\<your user>\AppData\Local\Programs\Common\VST3\auto432.vst3
   ```

   Paste the path; **do not press the browse button** (see [above](#if-you-add-the-plugin-by-hand)).

7. Save.

**Option B — build from source**

One copy-paste block at the end: [Building from source](#building-from-source).

> If the plugin does not show up in the list, check that you copied the whole folder, including
> `Contents\Resources\moduleinfo.json`. Without that file the host does not enumerate it.
>
> Installing by hand and then running the installer later is safe: it notices the existing entry and
> moves it, rather than adding a second copy of the plugin.

</details>

## Parameters

| Parameter | Default | What it does |
| --- | --- | --- |
| **Target A4** | 432 Hz | The tuning it lowers towards. |
| **Min Detect** | 435 Hz | Floor of the range. Below this it does nothing. This is your safety net. |
| **Max Detect** | 447 Hz | Ceiling of the range (covers 440, 442, 444, 446). |
| **Deadzone** | 2 Hz | Margin around the target considered "already fine". |
| **Confidence** | 0.25 | How certain it must be before acting. Raise it if it triggers on speech over music. |
| **Window** | 38 ms | How far the read head may drift before it is spliced back. Lower means less latency, more frequent splices. |
| **Bypass** | off | Bit-exact passthrough. |

**The defaults exist to avoid touching anything already at 432.** If you tune them, `Min Detect` is
the parameter that protects you: anything detected below that value passes through unprocessed.

## Verifying it works (optional)

The project ships a monitor that shows, live, which tuning the audio on your PC is at. Useful to see
what the plugin would do before loading it, or to confirm it is working.

**It is optional.** The plugin does not need it: once built, it runs on its own.

**Double-click `Monitor-432.cmd`.** On first run it asks which audio output to listen to. If you have
neither `uv` nor Python, the script prints the one command you need.

<img src="assets/monitor-preview.png" alt="Auto432 monitor: output selection menu, then a live A4 reading of 432.80 Hz with confidence 0.65, state 'already at 432 (untouched)'" width="720">

| Colour | Meaning |
| --- | --- |
| Green | already at 432 — untouched |
| Cyan | would lower it, and by how many cents |
| Yellow | grey zone (433–435), leaves it alone |
| Grey | speech, noise or silence |

Running it without the menu, or from another machine:

```powershell
# with uv, nothing else to install
uv run tools/a4_monitor.py

# or picking the output
uv run tools/a4_monitor.py --list
uv run tools/a4_monitor.py --device "PA248QV"
```

More detail in [`tools/README.md`](tools/README.md).

## Android (JamesDSP)

There is a port of the same engine for Android, as a single EEL2 script that runs inside
[JamesDSP](https://github.com/james34602/JamesDSPManager):

```
android/auto432_adaptativo.eel
```

Same estimator, same single-head shifter, same parameters. Install it through JamesDSP's **LiveProg**
panel. Full instructions and an honest account of what is and is not verified are in
[`android/README.md`](android/README.md).

Two things to know up front: it needs a JamesDSP build with the native `fft_real` / `fft_permute`
functions (current builds have them), and **nothing on Android has been measured numerically** — there
is no Hz readout there comparable to the monitor above. It was confirmed to run correctly, and to be
free of the double-voice artefact, by listening on a real device.

## How it works

It analyses audio in 8192-sample windows (~171 ms) and looks for **spectral partials** — the tonal
peaks that make up notes. Each partial contributes a deviation in cents relative to a 438 Hz
reference, and the circular concentration of those deviations says how in-tune and how tonal what is
playing is.

If the estimate is firm and falls inside the capture range, it applies `432 / A4` with a
single-head splice shifter: one read head that drifts backwards and is periodically re-aligned
forward at a position where the waveform matches, so at any moment there is only one copy of the
signal playing. Otherwise it passes the audio through untouched.

Design details, and the defects that were found and fixed along the way, are in
[`docs/TECHNICAL.md`](docs/TECHNICAL.md).

## Known limits

- **The pitch shifter is for listening**, not mastering. It can be audible on exposed solo piano or a
  close-mic vocal. Improving it (for instance with `signalsmith-stretch`) is on the list.
- **It adds latency** of about 19 ms on average (up to 38 ms, depending on where the read head is).
  Irrelevant for listening, and small enough not to desync lips when watching something.
- **Equalizer APO ignores the reported latency**, so there is no automatic compensation.
- **It cannot tell keys apart.** Below ~425 Hz and above ~450 Hz the measurement becomes ambiguous by
  construction of the temperament (418 Hz and 442.85 Hz are the same signal). Those regions pass
  through.
- **Windows x64 only.** It uses `nih-plug`, which also builds for Linux/macOS, but this project has
  only been tested on Windows with Equalizer APO.

## Status

`v0.3.0` — the DSP engine is complete and covered by 15 tests. Loading inside Equalizer APO was
verified manually; the host instantiates the plugin out-of-process.

## Credits

- [nih-plug](https://github.com/robbert-vdh/nih-plug) — Rust audio plugin framework.
- [rustfft](https://github.com/ejmahler/RustFFT) — FFT.
- The estimate builds on circular statistics over partials (Dressler & Streich), with a tonal gate
  based on band energy.

## Building from source

Copy and paste. You need **Rust** (via `rustup`) and **Visual Studio Build Tools** with the C++
workload, because the target is MSVC. With `scoop`:

```powershell
scoop install rustup
rustup default stable-x86_64-pc-windows-msvc
scoop install visualstudio2022buildtools
```

Then, all at once:

```powershell
git clone https://github.com/Milor123/Auto432-retune.git
cd Auto432-retune

cargo test --release                                  # 15 tests
cargo xtask bundle auto432 --release                  # builds the plugin
python tools/finish_bundle.py                         # adds the VST3 class descriptor

# install where Equalizer APO looks for it
$dest = "$env:LOCALAPPDATA\Programs\Common\VST3"
New-Item -ItemType Directory -Force -Path $dest | Out-Null
Copy-Item -Recurse -Force "target\bundled\auto432.vst3" $dest
```

The plugin ends up at `%LOCALAPPDATA%\Programs\Common\VST3\auto432.vst3`. Open Equalizer APO's
Configuration Editor and add it from **+ → Plugins → VSTPlugin**.

If `cargo xtask` is not recognised, the alias did not load: run
`cargo run --package xtask -- bundle auto432 --release`, which does the same thing.

One non-obvious detail: `cargo xtask` does **not** generate `Contents/Resources/moduleinfo.json`, and
without that file the host does not list the plugin. Always follow a bundle with
`python tools/finish_bundle.py`. Full guide in [`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md).

## License

MIT — see [LICENSE](LICENSE).