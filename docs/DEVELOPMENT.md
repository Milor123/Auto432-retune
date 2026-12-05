# Development

Everything needed to build, test and verify the plugin. For what it does and how it works, see the
[README](../README.md) and [TECHNICAL.md](TECHNICAL.md).

## Requirements

- **Rust** stable with the MSVC target:
  ```powershell
  rustup default stable-x86_64-pc-windows-msvc
  ```
- **Visual Studio Build Tools** with the C++ workload. The linker must be MSVC's, not MinGW's —
  `rustc` finds `link.exe` through the `vcvars` environment Rust sets up for the target.
- Nothing else. `nih_plug` is a git dependency and `rustfft` comes from crates.io.

There is no CMake, no Steinberg SDK and no C++ to compile by hand: `nih-plug` generates the VST3
wrapper from pure Rust.

## Build

```powershell
cargo xtask bundle auto432 --release
```

The alias comes from `.cargo/config.toml`. If cargo does not pick it up, the equivalent is:

```powershell
cargo run --package xtask -- bundle auto432 --release
```

Output lands in `target\bundled\auto432.vst3`. It builds in the `release` profile because a debug
build is not usable in a host.

### One step that is easy to miss

`nih_plug_xtask` writes the VST3 binary but **not** `Contents/Resources/moduleinfo.json`. Hosts use
that descriptor to enumerate classes; without it the plugin does not appear in Equalizer APO's
Configuration Editor, even though the binary is fine.

Always finish a bundle with:

```powershell
python tools/finish_bundle.py
```

The script reads `VST3_CLASS_ID` out of `src/lib.rs` and writes it into the descriptor, so the two
can never drift apart. This is not automatic because the xtask bundler owns that directory.

A complete, installable bundle looks like:

```
auto432.vst3\Contents\x86_64-win\auto432.vst3
auto432.vst3\Contents\Resources\moduleinfo.json
```

## Test

```powershell
cargo test --release
```

15 tests in three suites. `--release` matters: the safety tests render several seconds of audio each,
and debug builds are slow enough to be annoying.

- **`tests/detection.rs`** — behaviour of the engine. Detection at 440 and 442, bypass for material
  already at 432, white-noise rejection, bit-exact passthrough under `Bypass`, independence from block
  size, and an FFT measurement of the rendered output confirming it really lands on 432 Hz.
- **`tests/echo.rs`** — the shifter must not leave a delayed copy behind a transient, which is what
  an audible "second voice" on dry dialogue turns out to be. A regression here is inaudible in a
  spectrum plot and unmistakable to a listener, so it gets its own suite. It also checks that a
  51 Hz bass note does not duck on each splice, measured against the same signal going in.
- **`tests/safety.rs`** — the property that motivates the project: material at or below the target is
  never shifted, the correction never overshoots the target, vibrato cannot drag a 432 Hz track into
  the capture range, and a misestimate cannot pull low material up into range.

All three drive `process_sample()` the way a host does, in mixed, non power-of-two block sizes.

### Probing a single case

`examples/probe.rs` runs one signal through the engine and prints the decision plus the partial list:

```powershell
cargo run --release --example probe -- 440 chord
cargo run --release --example probe -- 440 sine
cargo run --release --example probe -- 146 noise
cargo run --release --example probe -- 432 vibrato
```

The second argument picks the signal shape: `chord` (equal-tempered major triad with harmonics),
`sine`, `harmonic`, `vibrato` (±30 cents at 5.5 Hz) or `noise`.

**Use `chord`, not a just-intonation triad.** A just major third sits 13.7 cents flat of a tempered
one, and the estimator legitimately reports the average tuning of what is sounding — so a just chord
reads a few cents flat. That is correct behaviour for that input, but it is not the input the plugin
sees. This cost a debugging session; the test fixtures were changed to match.

## Real-time discipline

The plugin runs inside `audiodg.exe` through Equalizer APO. That means:

- **No allocation in `process_sample()` or `analyze_hop()`.** All buffers are pre-sized fields; the
  percentile filter sorts a 26-element `f32` array on the stack.
- **No assumption of a fixed block size.** The host hands out variable blocks, not powers of two.
- **No GUI.** The plugin is headless; parameters go through the host's native interface.

To check the allocation rule, build with nih-plug's assertion enabled. It aborts on any allocation
inside `process()`:

```powershell
cargo build      # debug build asserts; release does not
```

The feature is already enabled in `Cargo.toml` as `assert_process_allocs`. Note it only asserts in
debug builds, which is why the check is `cargo build` and not `--release`.

## Installing for local testing

```powershell
$dest = "$env:LOCALAPPDATA\Programs\Common\VST3"
New-Item -ItemType Directory -Force -Path $dest | Out-Null
Copy-Item -Recurse -Force "target\bundled\auto432.vst3" $dest
```

Then add it in Equalizer APO's Configuration Editor. **Copying the folder is not enough** — the host
reference lives in `config.txt`, and it is written by the GUI.

**Do not use the browse (...) button.** It opens a file picker, and a VST3 bundle is a *folder*, so
the picker either refuses it or produces a path the host cannot use. Type or paste the bundle path
into the **VST plugin** field instead:

```
%LOCALAPPDATA%\Programs\Common\VST3\auto432.vst3
```

![Equalizer APO Configuration Editor with the VST plugin field highlighted and the folder button crossed out](../assets/eqapo-path-field.png)

This cost real debugging time: the button looks like the obvious way in, and it is the wrong one.
If you would rather not touch the editor at all, `tools\Install-Auto432.ps1` writes the line for you.

`ClassUID` in that line is the hex of `VST3_CLASS_ID`:

```
VST3_CLASS_ID = b"Clonitaditos432X"
              = 43 6C 6F 6E 69 74 61 64 69 74 6F 73 34 33 32 58
ClassUID      = 436C6F6E6974616469746F7334333258
```

This identity is permanent. Changing it makes hosts treat the plugin as a different plugin and stops
existing saved state from loading.

### What cannot be tested from the command line

`Benchmark.exe` ships with Equalizer APO and is useful for measuring CPU and checking an EQ config,
but it **does not instantiate VST3 plugins**: the host runs them out-of-process, and in file mode it
logs `Adding out-of-process VST plugin` without ever starting one. Its output is therefore identical
with and without the plugin, so it cannot confirm loading. Verification has to go through the
Configuration Editor.

Do not diagnose a load failure from `Benchmark` output — it will look like success either way.

## The A4 monitor

An optional helper that shows, live, which tuning the system audio is at. It uses the same algorithm
as the plugin, so its numbers agree with the plugin's decisions.

See [`tools/README.md`](../tools/README.md). It runs from inline script metadata:

```powershell
uv run tools/a4_monitor.py
```

Requires Python 3.14 (not 3.15 — `soundcard` depends on `cffi`, which has no build for it yet) and
`uv`. Neither is needed for the plugin.

## Releasing

1. Bump `version` in `Cargo.toml`.
2. ```powershell
   cargo test --release
   cargo xtask bundle auto432 --release
   python tools/finish_bundle.py
   ```
3. Build the release zip. It must contain the plugin **and** the installers, or the README will tell
   people to double-click a file that is not there:
   ```powershell
   $stage = "$env:TEMP\auto432-stage"
   Remove-Item $stage -Recurse -Force -ErrorAction SilentlyContinue
   New-Item -ItemType Directory $stage | Out-Null
   Copy-Item "target\bundled\auto432.vst3" $stage -Recurse
   Copy-Item "tools\Install-Auto432.cmd","tools\Install-Auto432.ps1","tools\Uninstall-Auto432.cmd" $stage
   Compress-Archive -Path "$stage\*" -DestinationPath "auto432-vst3.zip" -Force
   ```
   Unzip the result once and confirm the three `.cmd`/`.ps1` files sit at the top level next to
   `auto432.vst3`.
4. Create the release with both assets. The Android script goes separately, renamed, so phone users
   can grab it without browsing the repository:
   ```powershell
   gh release create v0.4.0 "auto432-vst3.zip#auto432-vst3.zip" "android\auto432_adaptativo.eel#auto432-android.eel" --title "Auto432 v0.4.0" --notes-file notes.md
   ```
5. **Verify the assets, not just that they exist.** The Android asset is a copy, so it can drift from
   the file in `android/`. Download it and compare hashes:
   ```powershell
   gh release download v0.4.0 -p "auto432-android.eel" -O downloaded.eel
   certutil -hashfile downloaded.eel SHA256
   certutil -hashfile "android\auto432_adaptativo.eel" SHA256
   Remove-Item downloaded.eel
   ```
   The two hashes must match. If they differ the release is stale; fix it with
   `gh release upload v0.4.0 "android\auto432_adaptativo.eel#auto432-android.eel" --clobber`.

   Two things that do **not** work here, both tried: `Get-FileHash` is missing from Windows PowerShell
   5.1, and a missing cmdlet makes `(a).Hash -eq (b).Hash` compare two empty strings, which reports a
   confident `True`. `fc /b` needs the space and prints nothing at all on success, which reads like a
   broken command.

## Layout

```
src/dsp.rs              DSP engine: estimator + pitch shifter
src/lib.rs              nih-plug wrapper: parameters, layout, lifecycle
tests/detection.rs      engine behaviour
tests/safety.rs         the never-lower-what-is-already-right property
examples/probe.rs       single-case diagnostic
xtask/                  bundling helper
tools/a4_monitor.py     live monitor (uv-run)
tools/a4_monitor.ps1    console UI for the monitor
tools/finish_bundle.py  adds moduleinfo.json to a bundle
moduleinfo.json         VST3 class descriptor source
docs/                   this file and TECHNICAL.md
```

## Gotchas found the hard way

- **`moduleinfo.json` is not generated.** See above. The plugin silently does not appear without it.
- **The VST3 search path is `%LOCALAPPDATA%\Programs\Common\VST3`**, not `C:\Program Files\Common
  Files\VST3`. Equalizer APO uses the per-user location.
- **`VST3_CLASS_ID` must be exactly 16 bytes.** A 17-byte literal is a compile error, but it is easy
  to miscount when typing a mnemonic.
- **LF vs CRLF.** `config.txt` and the generated files are CRLF; the source is LF. Mixing them in the
  Equalizer APO config directory is fine, but a stray control character in a PowerShell example in
  the docs silently corrupts the text (a `\b` or `\a` escape rendered as a real byte). Check for
  control characters after editing docs that contain Windows paths.
- **`uv run` does not forward its child's stdout when it has no console.** The monitor's PowerShell
  wrapper therefore keeps a console window when running under `uv`, and only hides it for a direct
  interpreter.

## Documentation languages

Everything under `docs/` and the README are written in English, which is the project language. Two
documents also have a Spanish translation, kept as secondary:

- [`README.es.md`](../README.es.md) — Spanish README
- [`TECHNICAL.es.md`](TECHNICAL.es.md) — Spanish technical design

When the English original changes, the translation follows `(.es.md)`; it is never the source of
truth.
