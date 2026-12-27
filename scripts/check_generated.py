"""Generate small reproducible programs and compare Dropkick with KickAssembler 5.25."""
import argparse
import random
from collections import Counter
import difflib
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "crates/dropkick-core/tests/generated_cases.txt"

# Independent of the decoder. One program per form isolates failures.
MATRIX = FIXTURE.with_name("instruction_matrix.txt")

# Dropkick accepts an explicit accumulator and the two CPU halt names.
EXTENSIONS = {
    "asl a": ("0a", "Unknown symbol 'a'"),
    "lsr a": ("4a", "Unknown symbol 'a'"),
    "rol a": ("2a", "Unknown symbol 'a'"),
    "ror a": ("6a", "Unknown symbol 'a'"),
    "kil": ("02", "Pseudo command 'kil' not defined"),
    "jam": ("02", "Pseudo command 'jam' not defined"),
}


def instructions():
    for line in MATRIX.read_text(encoding="utf-8").splitlines():
        if not line or line.startswith("#"):
            continue
        mode, operand, *names = line.split()
        for name in names:
            body = name if operand == "-" else f"{name} {operand}"
            yield f"{name} {mode}", body, None


def programs():
    forms = list(instructions())
    unused = EXTENSIONS.keys() - {body for _, body, _ in forms}
    if unused:
        raise ValueError(f"Extensions missing from the instruction matrix: {sorted(unused)}")
    yield from forms
    for op in ["+", "-", "*", "&", "|"]:
        for rhs in ["3+2", "3*2", "3<<2"]:
            yield f"precedence {op} {rhs}", f".word 10{op}{rhs},10{op}({rhs}),(10{op}3){rhs[1:]}", None
    for delta in [-129, -128, -1, 0, 127, 128]:
        error = None if -128 <= delta <= 127 else "BranchOutOfRange"
        yield f"branch {delta}", f"bne target\n.label target = $1002{delta:+}", error
    for addr in [0, 1, 254, 255, 256, 257, 65535]:
        yield f"address {addr}", f"lda target\nsta target,x\n.label target = {addr}", None
    for size in [2, 8, 16, 32]:
        yield f"align {size}", f".byte 1\n.align {size}\nend: .word end", None
        yield f"relocate {size}", f".pseudopc {12288+size} {{\nhere: .word here\n}}\n.word *", None
        yield f"segment {size}", (f".segmentdef Data [start=$2001,align={size}]\n"
                                  ".segment Data\ndata: .byte 1\n.segment Default\n.word data"), None
        yield f"overlap {size}", f".fill {size},1\n*={4096+size-1}\n.byte 2", "SegmentOverlap"
    for radix in [2, 8, 10, 16]:
        yield f"collections {radix}", (f'.var l=List().add("11".asNumber({radix}),7)\n'
                                       '.var h=Hashtable().put("k",l.get(0))\n'
                                       '.byte h.get("k"),l.get(1),l.size()'), None

    for size in [1, 2, 7, 31]:
        for scope in ["left", "right"]:
            for form in ["lda", "sta", "ldx"]:
                yield f"macro {size} {scope} {form}", (
                    f".macro fetch(p) {{ {form} p }}\n"
                    f".namespace {scope} {{\nfetch(target)\n.fill {size},[i,i+1]\n"
                    "target: .word target\n}\n"
                    f".word {scope}.target"), None
    for cpu in ["_6502", "_6502NoIllegals", "_65c02", "dtv"]:
        for tag in range(-5, 15):
            op = {10: "jmp", 11: "bne", 14: "jmp"}.get(tag, "lda")
            operand = "*+2" if tag == 11 else "42"
            invalid = tag in (0, 4, 13) or (tag in (-4, 12, 14) and cpu != "_65c02")
            yield (f"tags {cpu} {tag}", f".cpu {cpu}\n{op} CmdArgument({tag},{operand})",
                   "InvalidAddressingMode" if invalid else None)
    for size in (1, 3, 8, 15):
        for directive in ("byte", "word", "dword", "fill", "fillword"):
            operands = f"{size},*+i" if directive.startswith("fill") else "*,*+1,*,*"
            yield f"pc {directive} {size}", (
                f".pseudopc {8192 + size} {{\n.{directive} {operands}\n.align 16,{size}\n.word *\n}}"), None
    for seed in range(24):
        yield f"scripting seed {seed}", scripting(seed), None
        yield f"arithmetic seed {seed}", arithmetic(seed), None


def scripting(seed):
    rng = random.Random(seed)
    values = ",".join(str(rng.randrange(256)) for _ in range(8))
    factor, mask = rng.randrange(1, 32), rng.randrange(256)
    return (f".var items=List().add({values})\n"
            ".for (var j=0; j<items.size(); j++) {\n"
            f"  .var v=(items.get(j)*{factor}+j) & {mask}\n"
            "  .if (v>32) { .word v+* } else { .byte v }\n}")


def arithmetic(seed):
    """Each seed produces a standalone program, independent of generator order."""
    rng = random.Random(seed)
    values = [-2147483649, -255, -1.5, 0, 0.5, 1, 255, 65536, 4294967295]
    lines = []
    for _ in range(12):
        a, b = rng.choices(values, k=2)
        op = rng.choice(["+", "-", "*", "/", "<<", ">>", "&", "|"])
        if op in ("<<", ">>"):
            b = rng.choice([-65, -1, 0, 31, 32, 63, 64, 65])
        lines.append(f".dword ({a}) {op} ({b})")
    return "\n".join(lines)


def reference(jar, case):
    name, body, error = case
    source = "*=$1000\n" + body
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        (root / "main.asm").write_text(source, encoding="utf-8")
        run = subprocess.run(["java", "-jar", jar, "main.asm"], cwd=root, text=True,
                             stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=30)
        if "Kick Assembler v5.25" not in run.stdout:
            raise RuntimeError(f"Expected KickAssembler 5.25: {run.stdout[:300]}")
        if run.returncode:
            message = run.stdout.partition("Error:")[2].strip().splitlines()
            if not message or not (error or body in EXTENSIONS):
                raise RuntimeError(f"{name}\n{source}\n{run.stdout}")
            if body in EXTENSIONS:
                opcode, expected = EXTENSIONS[body]
                if message[0] != expected:
                    raise RuntimeError(f"{name}: {message[0]}")
                result = f"prg: 0010{opcode} | rejected: {expected}"
            else:
                result = f"error {error} | {message[0]}"
        else:
            if error or body in EXTENSIONS:
                raise RuntimeError(f"Unexpected success: {name}\n{source}")
            result = "prg: " + (root / "main.prg").read_bytes().hex()
    return f"=== {name}\n{source}\n--> {result}\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--record", action="store_true", help="replace generated_cases.txt")
    args = parser.parse_args()
    jar = args.jar.resolve(strict=True)
    with ThreadPoolExecutor(max_workers=5) as pool:
        cases = list(pool.map(lambda case: reference(jar, case), programs()))
    output = "Generated by scripts/check_generated.py. See EXTENSIONS for Dropkick-only forms.\n\n"
    output += "\n".join(cases)
    if args.record:
        FIXTURE.write_text(output, encoding="utf-8")
    elif output != FIXTURE.read_text(encoding="utf-8"):
        raise SystemExit("".join(difflib.unified_diff(
            FIXTURE.read_text(encoding="utf-8").splitlines(True), output.splitlines(True),
            "recorded", "KickAssembler 5.25")))
    subprocess.run(["cargo", "test", "--locked", "-p", "dropkick-core", "--lib", "--test", "compat"],
                   cwd=ROOT, check=True)
    forms = {name for name, _, _ in instructions()}
    categories = Counter("instructions" if name in forms else name.split()[0]
                         for name, _, _ in programs())
    print(", ".join(f"{key} {count}" for key, count in sorted(categories.items())))
    print(f"{len(cases)} generated programs verified including {len(EXTENSIONS)} extensions")


if __name__ == "__main__":
    main()
