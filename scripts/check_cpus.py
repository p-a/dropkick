"""Record or check the CPU matrix using only KickAssembler 5.25 as the oracle."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import re
import subprocess
import tempfile

TESTS = Path(__file__).resolve().parents[1] / "crates/dropkick-core/tests"
CPUS = ("_6502", "_6502NoIllegals", "_65c02", "dtv")
PRELUDE = ".pseudocommand fetch arg { lda arg }"


def programs():
    names = set("bra sac sir phx phy plx ply stp wai stz trb tsb".split())
    for line in (TESTS / "instruction_matrix.txt").read_text().splitlines():
        if line and not line.startswith("#"):
            names.update(line.split()[2:])
    names.update(f"{op}{bit}" for op in ("rmb", "smb") for bit in range(8))
    forms = ("", "#$42", "$42", "$42,x", "$42,y", "$1234", "$1234,x", "$1234,y",
             "($42,x)", "($42),y", "($42)", "($1234)", "($1234,x)", "*+2")
    for name in sorted(names | {"fetch"}):
        for form in forms:
            yield f"{name} {form}".strip()
    for bit in range(8):
        for op in ("bbr", "bbs"):
            yield f"{op}{bit} $42,*+3"
    for op in ("lda", "ldx", "sta", "jmp"):
        for addr in ("$ff", "$100"):
            for force in (".zp", ".abs"):
                yield f"{op}{force} {addr}"
            yield f"{op} target\n.label target={addr}"
    for suffix in ("z", "a", "zpx", "zpy", "absx", "absy", "imm", "im"):
        for operand in ("$ff", "$100,x", "$42,y", "#$42"):
            yield f"lda.{suffix} {operand}"
    for delta in (-127, -126, 129, 130):
        yield f"bne *{delta:+}"


def reference(jar, cpu, cases):
    def run(lines):
        with tempfile.TemporaryDirectory() as folder:
            source = f".cpu {cpu}\n*=$2000\n{PRELUDE}\n" + "\n".join(lines)
            Path(folder, "main.asm").write_text(source)
            result = subprocess.run(["java", "-Djava.awt.headless=true", "-jar", jar, "main.asm"],
                                    cwd=folder, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                    text=True, timeout=30)
            if result.returncode or "Kick Assembler v5.25" not in result.stdout:
                raise RuntimeError(result.stdout[-800:])
            return result.stdout

    # An expected error that fails means the instruction assembled. Capture its
    # bytes in a second pass. Both assertion block types start at $2000.
    output = run(f'.asserterror "c{i}",{{ {src} }}' for i, src in enumerate(cases))
    statuses = re.findall(r"^\s*c(\d+) -- (FAILED!|OK\.)", output, re.M)
    if [int(i) for i, _ in statuses] != list(range(len(cases))):
        raise ValueError(output[-500:])
    valid = [int(i) for i, status in statuses if status == "FAILED!"]
    output = run(f'.assert "c{i}",{{ {cases[i]} }},{{ .byte 0 }}' for i in valid)
    records = re.findall(r"^\s*c(\d+) -- .*?\| 2000:([\da-f,]+)", output, re.M)
    if [int(i) for i, _ in records] != valid:
        raise ValueError(output[-500:])
    row = ["-"] * len(cases)
    for i, data in records:
        row[int(i)] = data.replace(",", "")
    return row


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--record", action="store_true")
    args = parser.parse_args()
    cases = list(programs())
    with ThreadPoolExecutor(4) as pool:
        columns = list(pool.map(lambda cpu: reference(args.jar.resolve(), cpu, cases), CPUS))
    lines = ["# " + " ".join(CPUS) + " source", PRELUDE]
    for row in zip(*columns, cases):
        lines.append(" ".join(row).replace("\n", r"\n"))
    matrix = TESTS / "cpu_cases.txt"
    data = "\n".join(lines) + "\n"
    if args.record:
        matrix.write_text(data)
    if matrix.read_text() != data:
        raise SystemExit("CPU matrix differs from 5.25. Review changes with --record")
    print(len(cases) * len(CPUS), "CPU cases verified")


if __name__ == "__main__":
    main()
