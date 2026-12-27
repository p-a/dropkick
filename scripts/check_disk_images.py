"""Round-trip standard Dropkick disk extensions through VICE c1541."""
import argparse
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def verify(tool, assembler, fmt, tracks, size, count):
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        name = f"test.{fmt}"
        option = f",tracks={tracks}" if tracks else ""
        rows = [f'[name="PART{i}",segments="A"]' for i in range(count)]
        text = f'.disk [filename="{name}",format="{fmt}",name="TEST",id="42"{option}] {{\n'
        text += ",\n".join(rows) + f'\n}}\n.segment A [start=$1000]\n.fill {size},i\n'
        (work / "main.asm").write_text(text, encoding="utf-8")
        subprocess.run([assembler, "main.asm"], cwd=work, timeout=30, check=True)
        cmd = [tool, name, "-list"]
        for i in range(count):
            cmd.extend(["-read", f"part{i}", f"{i}.prg"])
        result = subprocess.run(cmd, cwd=work, stdout=subprocess.PIPE,
                                stderr=subprocess.STDOUT, timeout=60, text=True, errors="replace")
        expected = b"\x00\x10" + bytes(i % 256 for i in range(size))
        for i in range(count):
            path = work / f"{i}.prg"
            if result.returncode or not path.is_file() or path.read_bytes() != expected:
                raise SystemExit(f"{fmt} tracks={tracks} file {i} failed: {result.stdout[:500]}")
        print(f"{fmt} {tracks or 80} tracks: {count} files matched")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("c1541", type=Path)
    parser.add_argument("--dropkick", type=Path, default=ROOT / "target/debug/dropkick")
    args = parser.parse_args()
    for fmt in ("d64", "g64"):
        for tracks in range(35, 41):
            verify(args.c1541.resolve(), args.dropkick.resolve(), fmt, tracks,
                   42000 + (tracks - 35) * 1000, 4)
    verify(args.c1541.resolve(), args.dropkick.resolve(), "d81", None, 60000, 13)


if __name__ == "__main__":
    main()
