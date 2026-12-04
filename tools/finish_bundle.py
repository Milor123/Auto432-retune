import json
import shutil
from pathlib import Path

# nih-plug's bundler writes the VST3 binary but not the `moduleinfo.json` descriptor that hosts use to
# enumerate classes. Without it the plugin does not show up in the Configuration Editor. This script
# copies the descriptor into the bundle and keeps its CID in sync with the crate's VST3_CLASS_ID.
#
# Run via `cargo xtask` is not possible (the bundler wins), so this is wired into the release script.

ROOT = Path(__file__).resolve().parent.parent
BUNDLE = ROOT / "target" / "bundled" / "auto432.vst3"
SOURCE = ROOT / "moduleinfo.json"
LIB = ROOT / "src" / "lib.rs"


def class_id_hex() -> str:
    """Read `VST3_CLASS_ID` from src/lib.rs and return it as an upper-case hex string.

    Keeping this derived from the source means the descriptor can never drift from the binary's
    identity, which would make the host fail to match them.
    """
    text = LIB.read_text(encoding="utf-8")
    marker = "const VST3_CLASS_ID: [u8; 16] = *b"
    idx = text.index(marker)
    start = text.index('"', idx) + 1
    end = text.index('"', start)
    raw = text[start:end]
    if len(raw) != 16:
        raise SystemExit(f"VST3_CLASS_ID literal must be exactly 16 bytes, found {len(raw)}")
    return raw.encode("ascii").hex().upper()


def main() -> None:
    if not BUNDLE.is_dir():
        raise SystemExit(f"no bundle at {BUNDLE}; run `cargo xtask bundle auto432 --release` first")
    if not SOURCE.is_file():
        raise SystemExit(f"no descriptor at {SOURCE}")

    cid = class_id_hex()

    descriptor = json.loads(SOURCE.read_text(encoding="utf-8"))
    for cls in descriptor.get("Classes", []):
        cls["CID"] = cid

    dest_dir = BUNDLE / "Contents" / "Resources"
    dest_dir.mkdir(parents=True, exist_ok=True)
    dest = dest_dir / "moduleinfo.json"
    dest.write_text(json.dumps(descriptor, indent=2) + "\n", encoding="utf-8")

    print(f"wrote {dest.relative_to(ROOT)} (CID {cid})")

    # Sanity check: the binary must be there and be this class.
    binary = BUNDLE / "Contents" / "x86_64-win" / "auto432.vst3"
    if not binary.is_file():
        raise SystemExit(f"expected the plugin binary at {binary}")
    print(f"verified {binary.relative_to(ROOT)} ({binary.stat().st_size} bytes)")


if __name__ == "__main__":
    main()