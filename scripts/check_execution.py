"""Run selected pinned programs to a VICE breakpoint and compare memory dumps."""
import argparse
import json
from pathlib import Path
import re
import subprocess
import tempfile

from check_corpus import MANIFEST, ROOT, source_bytes
from check_projects import build


def address(value, symbols):
    if isinstance(value, str):
        labels = [s[0].removesuffix(" {") for s in symbols if len(s) == 1]
        pattern = rf"\.label {re.escape(value)}=[$]([0-9a-fA-F]+)"
        value, = [int(m[1], 16) for label in labels if (m := re.fullmatch(pattern, label))]
    if type(value) is not int or not 0 <= value <= 0xffff:
        raise ValueError(f"Invalid address {value}")
    return value


def capture(vice, program, start, stop, bitmap, hits=1):
    if type(hits) is not int or not 1 <= hits <= 256:
        raise ValueError(f"Invalid breakpoint count {hits}")
    ranges = {"zero": (2, 254), "screen": (0x400, 1000), "color": (0xd800, 1000)}
    if bitmap is not None:
        ranges["bitmap"] = (address(bitmap, []), 8000)
    # Start with the same KERNAL jiffy clock on both boots.
    commands = ['> 00a0 00 00 00', 'load "code.prg" 0', f'break exec {stop:04x}', f'g {start:04x}']
    # Continue to the same execution breakpoint on later frames or loop iterations.
    commands.extend(["g"] * (hits - 1))
    for name, (base, size) in ranges.items():
        commands.append(f'bsave "{name}.bin" 0 {base:04x} {base + size - 1:04x}')
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        (root / "code.prg").write_bytes(program)
        (root / "check.mon").write_text("\n".join(commands + ["quit", ""]))
        run = subprocess.run(vice, cwd=root, timeout=30, stdout=subprocess.PIPE,
                             stderr=subprocess.STDOUT, text=True, errors="replace")
        result = {}
        for name, (_, size) in ranges.items():
            path = root / (name + ".bin")
            if run.returncode or not path.exists() or path.stat().st_size != size:
                raise RuntimeError(f"Missing checkpoint or incomplete {name} dump\n{run.stdout[-900:]}")
            data = path.read_bytes()
            # C64 color RAM stores only four bits per cell.
            result[name] = bytes(b & 15 for b in data) if name == "color" else data
        return result


def compare(reference, actual):
    for name, data in reference.items():
        if data != actual[name]:
            offset = next(i for i, pair in enumerate(zip(data, actual[name])) if pair[0] != pair[1])
            raise ValueError(f"{name} differs at offset {offset:#x}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--vice", type=Path, required=True)
    parser.add_argument("--rom-dir", type=Path)
    parser.add_argument("--cache", type=Path, default=ROOT / "target/compat-sources")
    parser.add_argument("--dropkick", type=Path, default=ROOT / "target/debug/dropkick")
    args = parser.parse_args()
    vice = [args.vice.resolve(strict=True), "-console", "-default", "-warp", "+sound",
            "-seed", "123", "-limitcycles", "3000000", "-initbreak", "0xe5cd",
            "-moncommands", "check.mon"]
    if args.rom_dir:
        vice.extend(["-directory", args.rom_dir.resolve(strict=True)])
    commands = [["java", "-Djava.awt.headless=true", "-jar", args.jar.resolve(strict=True)],
                [args.dropkick.resolve(strict=True), "--strict-kickass"]]
    count = 0
    for repo, spec in json.loads(MANIFEST.read_text()).items():
        for path, case in spec.get("execution", {}).items():
            with tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                for source, digest in spec["sources"].items():
                    data = source_bytes(args.cache, repo, spec["revision"], source, digest, False)
                    dest = root / source
                    dest.parent.mkdir(parents=True, exist_ok=True)
                    dest.write_bytes(data)
                hits = case.get("hits", 1)
                print(f"{repo}/{path} (hit {hits})", flush=True)
                snapshots = []
                for command in commands:
                    result = build(command, root / path, root=root)
                    if "error" in result:
                        raise RuntimeError(result["error"])
                    program = result["files"][Path(path).with_suffix(".prg")]
                    start, stop = [address(case[key], result["symbols"]) for key in ("start", "stop")]
                    snapshots.append(capture(vice, program, start, stop, case.get("bitmap"), hits))
                compare(*snapshots)
                print(f"  matched at ${stop:04x}")
                count += 1
    if not count:
        raise SystemExit("No execution cases")


if __name__ == "__main__":
    main()
