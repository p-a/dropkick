"""Verify the recorded compatibility corpus against a local KickAssembler 5.25 jar."""
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import argparse
import re
import subprocess
import tempfile

CORPUS = Path(__file__).resolve().parents[1] / "crates/dropkick-core/tests/compat_cases.txt"


def check_case(jar, case):
    name, *lines = case.splitlines()
    source = "\n".join(line for line in lines if not line.startswith("--> "))
    expected = sorted(line[4:] for line in lines if line.startswith("--> "))
    if len(expected) == 1 and expected[0].startswith("error "):
        _, separator, message = expected[0].partition(" | ")
        if not separator or not message:
            return f"{name}: missing KickAssembler error expectation"
        expected = [f"error: {message}"]
    elif len(expected) == 1 and " | rejected: " in expected[0]:
        # A documented extension has both Dropkick bytes and a 5.25 rejection.
        _, message = expected[0].split(" | rejected: ", 1)
        expected = [f"error: {message}"]
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        (root / "main.asm").write_text(source, encoding="utf-8")
        (root / "bin.dat").write_bytes(bytes(range(1, 7)))
        run = subprocess.run(
            ["java", "-jar", jar, "main.asm"], cwd=root, stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT, text=True, timeout=30,
        )
        if "Kick Assembler v5.25" not in run.stdout:
            raise RuntimeError(f"Expected KickAssembler 5.25: {run.stdout[:300]}")
        if re.search(r"Made \d+ asserts?\s*, [1-9]\d* failed", run.stdout, re.I):
            return f"{name}: KickAssembler assertion failed"
        if run.returncode:
            if "Error:" not in run.stdout:
                return f"{name}: {run.stdout[-300:]}"
            message = run.stdout.split("Error:", 1)[1].strip().splitlines()[0]
            message = message.replace(str(root.resolve() / "main.asm"), "main.asm")
            actual = [f"error: {message}"]
        else:
            actual = sorted(
                f"{'prg' if p.name == 'main.prg' else p.name}: {p.read_bytes().hex()}"
                for p in root.iterdir() if p.name not in {"main.asm", "main.sym", "bin.dat"}
            )
        if actual != expected:
            return f"{name}: expected {str(expected)[:120]}, got {str(actual)[:120]}"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    jar = parser.parse_args().jar.resolve(strict=True)
    cases = CORPUS.read_text(encoding="utf-8").split("\n=== ")[2:]
    if not cases:
        raise SystemExit("Empty compatibility corpus")
    with ThreadPoolExecutor(max_workers=4) as pool:
        failures = list(filter(None, pool.map(lambda case: check_case(jar, case), cases)))
    extensions = sum(" | rejected: " in case for case in cases)
    errors = sum("--> error " in case for case in cases)
    print(f"outputs {len(cases)-extensions-errors}, diagnostics {errors}, extensions {extensions}")
    print(f"{len(cases)} cases, {len(failures)} differences")
    if failures:
        raise SystemExit("\n".join(failures))


if __name__ == "__main__":
    main()
