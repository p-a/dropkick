"""Reproducible mixed-language, disk and debugger comparisons with 5.25."""
import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import random

from check_projects import ROOT, build, differences, reduce_lines


def mixed(seed):
    rng = random.Random(seed)
    size = rng.choice([1, 2, 4, 7, 8, 15, 16, 31])
    base = rng.choice([0, 1, 127, 254, 255, 256, 4095, 49152])
    stride = rng.randint(1, 20)
    directive = rng.choice(["fill", "fillword"])
    mode = rng.choice(["", ",x", ",y"])
    op = rng.choice(["+", "-", "*", "&", "|"])
    value = rng.randint(1, 255)
    lines = [f".namespace Case{seed} {{", f".var a=List().add({base},{value},{stride})",
             f".align {rng.choice([2,4,8,16])}", "start:",
             f"lda {base}{mode}", "bne done",
             f".{directive} {size},(i*{stride}+a.get(mod(i,3))) {op} {value}",
             "done: .word start,*,done-start",
             f".if (a.get(0)>{value}) {{ .byte <start }} else {{ .byte >done }}", "}"]
    return "\n".join(lines)


def disk(seed):
    rng = random.Random(seed)
    fmt = ["commodore", "speeddos", "dolphindos"][seed % 3]
    rows = []
    for i in range(rng.randint(1, 18)):
        kind = rng.choice(["prg", "usr", "seq", "rel", "del"])
        flag = rng.choice(["", ",noStartAddr", ",noStartAddr=false", ",hide"])
        lock = rng.choice(["", "<"])
        rows.append(f'[name="PART{i}",segments="A",type="{kind}{lock}"{flag}]')
    size = rng.choice([1, 252, 253, 254, 255, 508, 4096])
    return (f'.disk [filename="test.d64",format="{fmt}",interleave={rng.choice([0,1,3,7,10,17,18,19,21,22,255,1000])}] {{\n'
            + ",\n".join(rows) + f"\n}}\n.segment A [start=$2000]\n.fill {size},i+{seed}")


def full_disk(seed):
    """Fill every usable track, including exact 254-byte sector boundaries."""
    fmt = ("commodore", "speeddos", "dolphindos")[seed % 3]
    store = bool(seed % 2)
    capacity = (664 if fmt == "commodore" else 749) + (17 if store else 0)
    count, tail = divmod(capacity, 200)
    rows = [f'[name="PART{i}",segments="A"]' for i in range(count)]
    rows.append('[name="LAST",segments="B"]')
    return (f'.disk [filename="full.d64",format="{fmt}",interleave={seed % 22},'
            f'storeFilesInDir={str(store).lower()}] {{\n' + ",\n".join(rows)
            + '\n}\n.segment A [start=$1000]\n.fill 50798,i\n.segment B [start=$1000]\n'
            + f'.fill {tail*254-2},i')


def debugger(seed):
    rng = random.Random(seed)
    return (f'*={rng.randrange(2048,8192)} "Code"\n.namespace Scope{seed} {{\n'
            f'.pseudopc {rng.randrange(8192,49152)} {{\nentry: lda #{seed % 256}\n'
            f'.fill {rng.randint(1,24)},i\n.break "a=={seed % 256}"\n'
            f'.watch $d020,$d02{rng.randint(1,9)},"x"\n.word entry\n}}\n}}\nrts')


TREE_HEADER = """*=$1000
.function clip(value) { .return value & 255 }
.function mix(value) { .return clip(value*3+1) }
.macro put(value) { .byte mix(value) }
.macro pair(value) {
    put(value)
    put(value+1)
}"""


def tree(seed):
    rng = random.Random(seed)

    def expression(depth):
        if not depth or rng.randrange(5) == 0:
            return str(rng.randrange(256))
        left = expression(depth-1)
        op = rng.choice(["+", "-", "*", "&", "|", "^"])
        return f"clip(({left} {op} {expression(depth-1)}))"

    return f""".namespace Tree{seed} {{
.namespace Inner {{
.var values=List().add({expression(4)})
.for (var j=0; j<{rng.randint(2, 8)}; j++) {{
    .eval values.add(mix(values.get(j)+{expression(3)}))
    .if (values.get(j) < {rng.randrange(256)}) {{
        pair(values.get(j))
    }} else {{
        .word end,j
    }}
}}
end: .byte values.get(values.size()-1)
}}
}}"""


def asset(seed):
    return f""".file [name="packed.prg", segments="Code,Data"]
.file [name="raw.bin", segments="Data", type="bin"]
.segment Code [start=$2000]
lda payload,x
rts
.segment Data [start={0x2100 + seed % 256}]
payload: .import binary "input.bin"
.word payload,*-payload"""


INVALID = [
    ("lda missing{n}", "unknown symbol", "unknown symbol"),
    ("bne *+{n}", "jump distance", "branch target out of range"),
    ("sta #{n}", "invalid adressingmode", "invalid addressing mode"),
    (".byte List().get({n})", "index out of bound", "index out of bound"),
    ('.error "stop{n}"', "stop", "stop"),
]


def multipass(seed):
    """Mix a chain of forward references with a changing output location."""
    rng = random.Random(seed)
    depth = rng.randint(1, 10)
    value = rng.choice([0, 1, 127, 254, 255, 256, 257, 4096])
    lines = ['*=$1000', '.printnow "trace:begin"', '.printnow "trace:value="+later0',
             'lda later0', '.word later0,end', '.printnow "trace:end"']
    lines.extend(f".label later{i}=later{i+1}" for i in range(depth-1))
    lines.append(f".label later{depth-1}={value}")
    body = [
        f"lda small\n.zp {{ .label small={value % 256} }}",
        f".pseudopc {8192 + seed % 256} {{ start: lda target\n.word start\n target:rts }}",
        f".if ({value}<256) {{ lda end }} else {{ .word end }}",
        """.macro append(items) { .eval items.add(7) }
.macro twice(items) {
    append(items)
    append(items)
}
.var items=List()
twice(items)
.byte items.get(1),items.size()""",
        """.file [name="data.bin",segments="Data",type="bin"]
.segment Data [start=$4000]
.word end
.segment Default""",
    ]
    lines.extend([body[seed % len(body)], 'end:rts', '.print "trace:done"'])
    return "\n".join(lines)


def unstable(seed):
    # Vary dependency length as well as which end of the chain closes the cycle.
    depth = 2 + seed % 7
    if seed % 3 == 0:
        return f"*=$1000\n.if (end < {4097+depth}) {{ .fill 32,1 }}\nend:rts"
    lines = [f".label node{i}=node{(i+1) % depth}+{seed % 2}" for i in range(depth)]
    return "*=$1000\n" + "\n".join(lines) + "\n.word node0"


def invalid(seed):
    return "*=$1000\n.byte 1\n" + INVALID[seed % len(INVALID)][0].format(n=130+seed % 120)


def check_invalid(commands, entry, source, seed, group):
    if group == "unstable":
        patterns = (("first parse", "first pass") if seed % 3 == 0
                    else ("can't be resolved", "unknown symbol"))
    else:
        _, *patterns = INVALID[seed % len(INVALID)]
    for command, pattern, label in zip(commands, patterns, ("reference", "dropkick")):
        result = build(command, entry, source)
        error = result.get("error", "")
        if pattern not in error.lower() or result.get("outputs"):
            return {label + " invalid case": (error or "accepted", result.get("outputs"))}
    return {}


def jobs(start, count, batch, extras):
    # Independent namespaces share one JVM invocation and exercise consecutive layout.
    for seed in range(start, start+count, batch):
        end = min(start+count, seed+batch)
        yield "mixed", seed, end-seed, "*=$1000\n" + "\n".join(map(mixed, range(seed, end)))
        yield "tree", seed, end-seed, TREE_HEADER + "\n" + "\n".join(map(tree, range(seed, end)))
    for seed in range(start, start+min(extras, 12)):
        yield "full_disk", seed, 1, full_disk(seed)
    for generator in (disk, debugger, asset, invalid, multipass, unstable):
        for seed in range(start, start+extras):
            yield generator.__name__, seed, 1, generator(seed)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--dropkick", type=Path, default=ROOT / "target/debug/dropkick")
    parser.add_argument("--start", type=int, default=0)
    parser.add_argument("--count", type=int, default=2048)
    parser.add_argument("--batch", type=int, choices=range(1, 65), default=32, metavar="1..64")
    parser.add_argument("--extras", type=int, default=100, help="seeds per standalone comparison group")
    parser.add_argument("--save-failures", type=Path, help="save reduced reproductions here")
    args = parser.parse_args()
    if min(args.start, args.count, args.extras) < 0 or args.count + args.extras == 0:
        parser.error("Use nonnegative seeds and at least one case")
    commands = [["java", "-Djava.awt.headless=true", "-jar", args.jar.resolve(strict=True)],
                [args.dropkick.resolve(strict=True), "--strict-kickass"]]

    def compare(job):
        group, seed, size, source = job
        entry = Path("main.asm")
        assets = {}
        if group == "asset":
            assets["input.bin"] = random.Random(seed).randbytes(1 + seed * 31 % 1024)

        def check(text):
            if group in ("invalid","unstable"):
                return check_invalid(commands, entry, text, seed, group)
            return differences(commands, entry, text, debug=group == "debugger", assets=assets)

        diff = check(source)
        if diff and args.save_failures:
            dest = args.save_failures / f"{group}-{seed}"
            dest.mkdir(parents=True, exist_ok=True)
            if "reference failure" not in diff and "reference invalid case" not in diff:
                source = reduce_lines(source.splitlines(), lambda src: check(src).keys() == diff.keys())
            (dest / entry).write_text(source)
            for name, data in assets.items():
                (dest / name).write_bytes(data)
        return group, seed, size, diff

    totals, failures = Counter(), Counter()
    with ThreadPoolExecutor(4) as pool:
        for group, seed, size, diff in pool.map(compare, jobs(args.start, args.count, args.batch, args.extras)):
            totals[group] += size
            if diff:
                print(f"{group} seeds {seed}..{seed+size-1}: {diff}", flush=True)
                failures.update({k[0] if isinstance(k, tuple) else k for k in diff})
    print("cases", dict(totals), "failing comparisons", dict(failures))
    if failures:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
