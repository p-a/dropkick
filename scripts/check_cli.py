"""Check CLI output names, bytes, memory ranges and diagnostics against 5.25."""
import argparse
from pathlib import Path
import re
import subprocess
import tempfile

from check_projects import ROOT, debug_xml, snapshot


def run(command, flags, source):
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        (work / "sub").mkdir()
        (work / "sub/game.demo.asm").write_text(source, encoding="utf-8")
        (work / "sub/build.cfg").write_text("-odir config\n:v=11\n", encoding="utf-8")
        inputs = snapshot(work)
        proc = subprocess.run([*command, "sub/game.demo.asm", "-showmem", "-symbolfile",
                               *flags.split()], cwd=work, stdout=subprocess.PIPE,
                              stderr=subprocess.STDOUT, text=True, timeout=30)
        if command[0] == "java" and "Kick Assembler v5.25" not in proc.stdout:
            raise RuntimeError("Expected KickAssembler 5.25")
        if proc.returncode:
            if "missing" not in proc.stdout or "game.demo.asm" not in proc.stdout:
                raise RuntimeError(proc.stdout[-300:])
            return None
        files = {path: debug_xml(data, work) if path.suffix == ".dbg" else data
                 for path, data in snapshot(work).items() if inputs.get(path) != data}
        ranges = re.findall(r"^\s*(\$[\da-f]+-\$[\da-f]+)", proc.stdout, re.M)
        return files, ranges


def disk_rejections(commands):
    # Compare the portable boundary separately from the VICE round trips.
    options = ['tracks=40', 'format="g64"', 'format="d81"', 'format="d64"',
               'name="A",name="B"']
    cases = [(option,'name="X"') for option in options]
    cases += [('interleave=-1','name="X"'),('name="T"','type="prg"'),
              ('name="T"','name="X",interleave=-1')]
    for option, row in cases:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = f'.disk [filename="test.img",{option}] {{ [{row}] }}\n'
            (root / "main.asm").write_text(source, encoding="utf-8")
            for command in commands:
                proc = subprocess.run([*command, "main.asm"], cwd=root, text=True, timeout=30,
                                      stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
                if not proc.returncode or "main.asm" not in proc.stdout or (root / "test.img").exists():
                    raise SystemExit(f"Unexpected disk result for {option}: {proc.stdout[-250:]}")
    print(f"{len(cases)} strict disk rejections matched")


def reports(commands):
    """Match the reference's exit status, output file and ordered script messages."""
    cases = [
        ('.assert "check",1,2', ['check=1 (2) -- ERROR IN ASSERTION!!!', 'Made 1 asserts , 1 FAILED!']),
        ('.assert "good",1,1', ['good=1 (1)', 'Made 1 asserts , 0 failed']),
        ('.assert "pc",{ .word * },{ .word $2000 }', ['pc -- OK. | 2000:00,20']),
        ('.assert "b",{ nop },{ rts }', ['b -- FAILED! | 2000:ea  -- 2000:60']),
        ('.asserterror "bad",3', ['bad -- ERROR IN ASSERTION!']),
        ('.asserterror "ok",{ .error "expected" }', ['ok -- OK. | expected']),
        ('.print "late"\n.printnow "early"', ['early', 'late']),
        ('.printnow "pass"\nlda end\nend: nop', ['pass', 'pass']),
        ('.printnow "N"+end\nend: nop', ['<<Invalid String>>', 'N4097']),
        ('.error "abort"', None),
        ('.errorif true,"abort"', None),
        ('.errorif false,"skip"\n.print "done"', ['done']),
    ]
    for body, expected in cases:
        results = []
        for command in commands:
            with tempfile.TemporaryDirectory() as tmp:
                path = Path(tmp)
                (path / "main.asm").write_text("*=$1000\n.byte 5\n" + body + "\n.byte 6", encoding="utf-8")
                proc = subprocess.run([*command, "main.asm"], cwd=path, text=True, timeout=30,
                                      stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
                prg = path / "main.prg"
                if expected is None:
                    if not proc.returncode or prg.exists() or "abort" not in proc.stdout:
                        raise SystemExit(f"Unexpected fatal diagnostic: {proc.stdout}")
                else:
                    lines = [line.strip() for line in proc.stdout.splitlines() if line.strip() in expected]
                    if proc.returncode or not prg.exists() or lines != expected:
                        raise SystemExit(f"Unexpected script report for {body}: {proc.stdout}")
                    results.append(prg.read_bytes())
        if results and results[0] != results[1]:
            raise SystemExit(f"Output mismatch for {body}")
    print(f"{len(cases)} assertion and diagnostic comparisons matched")


def configuration_modes(commands):
    configs = ("-mbfiles\n-debugdump\n-o xyz.dat", "-nooutput\n-symbolfile", "-noeval",
               '-o "output with spaces.prg"', '-o output.prg -binfile',
               '// comment\n-o output.prg // comment', '-replacefile a.asm b.asm',
               '-odir "build dir" -symbolfiledir symbols', '-o first.prg\n-o last.prg')
    for config in configs:
        results = []
        for cmd in commands:
            with tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                (root / "main.asm").write_text('*=$1000 "Code"\n#import "a.asm"')
                (root / "a.asm").write_text("rts")
                (root / "b.asm").write_text("nop")
                (root / "settings.cfg").write_text(config + "\n")
                proc = subprocess.run([*cmd, "main.asm", "-symbolfile", "-cfgfile", "settings.cfg"],
                                      cwd=root, text=True, stdout=subprocess.PIPE,
                                      stderr=subprocess.STDOUT, timeout=30, check=True)
                results.append(snapshot(root))
        if results[0] != results[1]:
            raise SystemExit(f"Configuration mismatch for {config}: {results}")
    print(f"{len(configs)} build configuration comparisons matched")


def parse_only(commands):
    valid = ['.error "not evaluated"', 'sta #2', 'lda here\nhere:rts',
             '.import binary "missing.dat"', '.asserterror "x",{lda bad}',
             '.function f(x) { .return x+1 }\n.fill 3,f(i)',
             '.macro show(value){ lda #value }\nshow(3)',
             '.for (var j=0;j<2;j++){ .byte j }', '.namespace n{.label x=$10}\nlda n.x']
    invalid = ["lda missing", "lda #bad+1", ".print missing", ".if(false){lda missing}",
               ".macro m(){lda missing}", ".function f(x){.return x+b}", ".byte missing()",
               "missing()", "unknown $10", ".word !next+", ".byte x\n.const x=1",
               ".namespace n{.label x=$10}\nlda x"]
    valid += ['.namespace n{.const x=1}\n.namespace n{.byte x}',
              '.namespace n{.byte x}\n.namespace n{.label x=3}',
              '.namespace n{.function @f(){.return 1}}\n.byte f()',
              '.namespace n{.macro @m(){nop}}\nm()',
              '.namespace n{.namespace m{.label @x=3}}\n.byte @x',
              'lda !t+\n!t: nop', '#import "lib.asm"\n.byte a.x']
    invalid += ['.byte sin()', '.function f(x){.return x}\n.byte f(1,2)',
                '.macro m(x){.byte x}\nm(1,2)', 'lda !t-\n!t: nop',
                '#import "lib.asm"\n.byte x']
    invalid += [".function unused() { .fill 2,0 }",
                ".function unused() { .if(false) { .align 4 } }"]
    for source in valid + invalid:
        for cmd in commands:
            with tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                (root / "main.asm").write_text(source)
                (root / "lib.asm").write_text(".filenamespace a\n.label x=4")
                proc = subprocess.run([*cmd, "main.asm", "-noeval"], cwd=root, text=True,
                                      stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=30)
                if bool(proc.returncode) != (source in invalid) or len(list(root.iterdir())) != 2:
                    raise SystemExit(f"Unexpected -noeval for {source}: {proc.stdout[-250:]}")
    print(f"{len(valid)+len(invalid)} parse-only comparisons matched")


def build_options(commands):
    blocks = '*=$1000 "First"\n.byte 1\n*=$1003 "Second"\n.byte 2'
    cases = [
        ("-mbfiles -debugdump", blocks), ("-mbfiles -o xyz.dat", blocks),
        ("-mbfiles -o xyz.bin", blocks), ("-mbfiles -o xyz.prg -binfile", blocks),
        ("-mbfiles -o demo.PRG", blocks), ("-mbfiles -o foo", blocks),
        ("-mbfiles", blocks), ("-mbfiles -o xyz.prg", blocks), ("-mbfiles -binfile", blocks),
        ("-mbfiles", blocks.replace("Second", "First")),
        ("-noeval", '.error "never run"'), ("-noeval", "lda #"),
        ("-nooutput -debugdump", blocks), ("-nooutput", '.error "stop"'),
        ("-warningsoff", "*=$1000\nlda ($1234),y"),
        ("-fillbyte 255 -maxaddr 4096", blocks),
        ("-replacefile a.asm b.asm", '*=$1000\n#import "a.asm"'),
        ("-pseudoc3x", '*=$1000\n.pseudocommand move src : dest { lda src\n sta dest }\nmove #3;$20'),
        ("-log out.txt", blocks + '\n.print "marker"'),
        ("-log out.txt -nooutput", '.error "marker"'),
    ]
    for flags, source in cases:
        results = []
        for cmd in commands:
            with tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                for name, body in (("main", source), ("a", ".byte 8"), ("b", ".byte 9")):
                    (root / f"{name}.asm").write_text(body)
                proc = subprocess.run([*cmd, "main.asm", "-symbolfile", *flags.split()], cwd=root,
                                      text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=30)
                files = {f.name: f.read_bytes() for f in root.iterdir() if f.suffix != ".asm"}
                if "-log" in flags and b"marker" not in files.pop("out.txt", b""):
                    raise SystemExit(f"Missing message in log for {flags}: {proc.stdout}")
                if "-warningsoff" in flags and "Warning (" in proc.stdout:
                    raise SystemExit(proc.stdout)
                results.append((bool(proc.returncode), files))
        if results[0] != results[1] or results[0][0] != (source == "lda #" or source.startswith(".error") and "-noeval" not in flags):
            raise SystemExit(f"CLI mismatch {flags}: {str(results)[:300]}")
    print(f"{len(cases)} build option comparisons matched")


def error_positions(commands):
    bodies = ["bne *+130", "bne $2000", "bne *+1+200", ".cpu _65c02\nbbr0 1,*+140",
              ".byte List().get(1)", "sta #1\nlda #bad", "bne *+130\nsta #1",
              "lda #missing+1", ' #import "inner.asm"\n outer()',
              '#import "inner.asm"\nabc: outer()', '#import "inner.asm"\nabc:\n outer()']
    bodies += [".byte missing + 3", ".word 1, missing", ".if(true){lda #missing}",
               "  .print missing", ".fill 4, missing"]
    bodies += [f".function f(x) {{\n    {directive}\n    .return x\n}}\n.byte f(2)"
               for directive in (".fill 3,x", ".fillword 2,x", ".lohifill 2,x", ".align 4")]
    for body in bodies:
        positions = []
        for cmd in commands:
            with tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                (root / "main.asm").write_text("*=$1000\n" + body)
                (root / "inner.asm").write_text(
                    ".macro bad() {\n  bne *+130\n}\n.macro outer() {\n  bad()\n}\n")
                proc = subprocess.run([*cmd, "main.asm"], cwd=root, text=True, timeout=30,
                                      stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
                if not proc.returncode or (root / "main.prg").exists():
                    raise SystemExit(f"Unexpected success or output for {body}")
                if cmd[0] == "java":
                    frames = [(name, line, col) for line, col, name in re.findall(
                        r"^(?:called )?at line (\d+), column (\d+) in (\w+\.asm)", proc.stdout, re.M)]
                else:
                    frames = re.findall(r"^(?:Error \(|called at )(\w+\.asm):(\d+):(\d+)", proc.stdout, re.M)
                positions.append(frames if "#import" in body else frames[:1])
        if not positions[0] or positions[0] != positions[1]:
            raise SystemExit(f"Diagnostic mismatch for {body}: {positions}")
    print(f"{len(bodies)} diagnostic positions and traces matched")


def seeded_builds(commands):
    # Only the reference source uses the undocumented Java setter.
    body = """*=$1000
.word later
.var l=List()
.for(var i=0;i<33;i++) .eval l.add(i)
.fill 64,floor(random()*256)
.eval l.shuffle()
.fill 33,l.get(i)
later: .fill 16,floor(random()*256)
"""
    seeds = [0, 1, -1, 42, 4294967297]
    for seed in seeds:
        ref = run(commands[0], "", f".eval setSeed({seed})\n" + body)
        actual = run(commands[1], f"--seed {seed}", body)
        if not ref or ref != actual:
            raise SystemExit(f"Seeded build differs for {seed}")
    print(f"{len(seeds)} seeded builds matched")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--dropkick", type=Path, default=ROOT / "target/debug/dropkick")
    args = parser.parse_args()
    commands = [["java", "-jar", args.jar.resolve(strict=True)],
                [args.dropkick.resolve(strict=True), "--strict-kickass"]]
    cases = ["-debugdump -vicesymbols", "-o other.prg -debugdump -vicesymbols",
             "-odir out -symbolfiledir labels", "-odir out -binfile -debugdump -vicesymbols",
             "-cfgfile build.cfg -odir out :v=22", "-odir out :v=22 -cfgfile build.cfg",
             "-dtv", "-excludeillegal", "invalid"]
    for flags in cases:
        op = {"-dtv": "sac #1", "invalid": "lda missing"}.get(flags, "nop")
        if "-cfgfile" in flags:
            op = '.byte cmdLineVars.get("v").asNumber()'
        source = f"*=$1000\nstart: {op}\n"
        ref, actual = [run(cmd, "" if flags == "invalid" else flags, source) for cmd in commands]
        if ref != actual or (ref is None) != (flags == "invalid"):
            raise SystemExit(f"CLI mismatch for {flags}: {str(ref)[:200]} vs {str(actual)[:200]}")
    print(f"{len(cases)} CLI comparisons matched")
    seeded_builds(commands)
    disk_rejections(commands)
    reports(commands)
    configuration_modes(commands)
    parse_only(commands)
    build_options(commands)
    error_positions(commands)


if __name__ == "__main__":
    main()
