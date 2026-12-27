"""Compare trusted local projects and generated programs with KickAssembler 5.25."""
import argparse
from collections import Counter
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import xml.etree.ElementTree as ET

from check_generated import ROOT, arithmetic, scripting

PROJECTS = ROOT / "crates/dropkick-core/tests/projects"
EXAMPLES = ("02", "03", "04", "05", "07", "08", "10", "11")


def snapshot(root):
    return {p.relative_to(root): p.read_bytes() for p in root.rglob("*") if p.is_file()}


def debug_xml(data, work):
    """5.25 assigns source indices in a different order between runs."""
    tree = ET.fromstring(data.replace(str(work.resolve()).encode(), b"PROJECT"))
    sources = tree.find("Sources")
    paths = dict(line.strip().split(",", 1) for line in sources.text.strip().splitlines())
    sources.text = "\n".join(sorted(paths.values()))
    for tag, column in (("Block", 2), ("Labels", 3)):
        for node in tree.iter(tag):
            rows = []
            for line in (node.text or "").strip().splitlines():
                fields = line.strip().split(",")
                fields[column] = paths[fields[column]]
                rows.append(",".join(fields))
            node.text = "\n".join(rows)
    return ET.tostring(tree)


def build(command, entry, source=None, root=None, debug=False, assets=None):
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp) / "project"
        if source is None:
            shutil.copytree(root or entry.parent, work, ignore=shutil.ignore_patterns(
                ".git", entry.stem + ".prg", entry.stem + ".sym"))
        else:
            work.mkdir()
            (work / entry.name).write_text(source, encoding="utf-8")
            for name, data in (assets or {}).items():
                (work / name).write_bytes(data)
        directory = work / entry.parent.relative_to(root) if root else work
        inputs = snapshot(work)
        if debug:
            command = [*command, "-debugdump"]
        run = subprocess.run([*command, entry.name, "-symbolfile", "-showmem", ":version=42"],
                             cwd=directory, text=True, errors="replace", timeout=90,
                             stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        if command[0] == "java" and "Kick Assembler v5.25" not in run.stdout:
            raise RuntimeError("Expected KickAssembler 5.25")
        if run.returncode or re.search(r"Made \d+ asserts?\s*, [1-9]\d* failed", run.stdout, re.I):
            outputs = [str(path) for path, data in snapshot(work).items() if inputs.get(path) != data]
            return {"error": run.stdout[-500:], "outputs": outputs}
        files = {path: data for path, data in snapshot(work).items() if inputs.get(path) != data}
        if debug:
            files = {path: debug_xml(data, work) if path.suffix == ".dbg" else data
                     for path, data in files.items()}
        symbols = files.pop(directory.relative_to(work) / (entry.stem + ".sym"), b"").decode("utf-8")
        ranges = re.findall(r"^\s*(\*?)\$([\da-fA-F]+)-\$([\da-fA-F]+)(.*)$", run.stdout, re.M)
        # 5.25 prints empty blocks with end < start and marks virtual ranges with '*'.
        layout = sorted((int(a, 16), int(b, 16), bool(star) or label.endswith(" (virtual)"))
                        for star, a, b, label in ranges if int(a, 16) <= int(b, 16))
        trace = [line.strip() for line in run.stdout.splitlines()
                 if line.strip().startswith(("trace:", "<<Invalid String>>", "<<Invalid Number>>"))]
        return {"files": files, "symbols": symbol_paths(symbols), "ranges": layout, "trace": trace}


def symbol_paths(text):
    """Preserve which scope owns a label even when siblings are reordered."""
    scopes, symbols = [], []
    for line in map(str.strip, text.splitlines()):
        if line == "}":
            scopes.pop()
        elif line:
            symbols.append((*scopes, line))
            if line.endswith("{"):
                scopes.append(line)
    if scopes:
        raise ValueError("Unclosed symbol scope")
    return sorted(symbols)


def differences(commands, entry, source=None, **options):
    ref, actual = [build(command, entry, source, **options) for command in commands]
    if "error" in ref:
        return {"reference failure": ref["error"]}
    if "error" in actual:
        return {"rejected valid source": actual["error"]}
    diff = {}
    for key in ("symbols", "ranges", "trace"):
        if ref[key] != actual[key]:
            diff[key] = f"{str(ref[key])[:200]} vs {str(actual[key])[:200]}"
    for path in sorted(ref["files"].keys() | actual["files"].keys()):
        a, b = ref["files"].get(path), actual["files"].get(path)
        if a != b:
            if a is None or b is None:
                diff[("unexpected output" if a is None else "missing output", str(path))] = True
            else:
                index = next((i for i, pair in enumerate(zip(a, b)) if pair[0] != pair[1]),
                             min(len(a), len(b)))
                diff["incorrect bytes", str(path)] = f"first difference at byte {index}, sizes {len(a)} and {len(b)}"
    return diff


def reduce_lines(lines, fails):
    """Keep the origin and remove lines only if the same failure survives."""
    # Remove whole groups of namespaces first, then try individual lines.
    width = max(1, len(lines) // 2)
    while width:
        end = len(lines)
        while end > 1:
            start = max(1, end - width)
            candidate = lines[:start] + lines[end:]
            if fails("\n".join(candidate)):
                lines = candidate
            end = start
        width //= 2
    return "\n".join(lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--examples", type=Path, help="local 5.25 Examples directory")
    parser.add_argument("--dropkick", type=Path, default=ROOT / "target/debug/dropkick")
    parser.add_argument("--seeds", type=int, default=24)
    parser.add_argument("--start", type=int, default=0)
    parser.add_argument("--project", nargs=2, action="append", default=[], metavar=("ROOT", "ENTRY"),
                        help="copy a trusted project tree and assemble its relative entry point")
    args = parser.parse_args()
    commands = [["java", "-Djava.awt.headless=true", "-jar", args.jar.resolve(strict=True)],
                [args.dropkick.resolve(strict=True), "--strict-kickass"]]
    projects = sorted(PROJECTS.glob("*/main.asm"))
    if not projects:
        raise SystemExit("Missing project corpus")
    totals, failures, categories = Counter(), Counter(), Counter()

    def report(group, name, diff):
        totals[group] += 1
        if diff:
            failures[group] += 1
            categories.update({key[0] if isinstance(key, tuple) else key for key in diff})
            print(name, diff, flush=True)

    for entry in projects:
        report("projects", entry.parent.name, differences(commands, entry, debug=entry.parent.name.startswith("debug")))
    with tempfile.TemporaryDirectory() as tmp:
        sprite = Path(tmp) / "04_sprites_picture.asm"
        for name in (sprite.name, "dropkick_sprite.png"):
            shutil.copyfile(ROOT / "examples" / name, sprite.parent / name)
        report("examples", sprite.name, differences(commands, sprite))
        for name in ("02_pseudocommands.asm", "05_segments_and_files.asm", "06_starfield_scripting.asm"):
            entry = Path(tmp) / name
            shutil.copyfile(ROOT / "examples" / name, entry)
            report("examples", name, differences(commands, entry))
    for directory, relative in args.project:
        root = Path(directory).resolve(strict=True)
        entry = (root / relative).resolve(strict=True)
        entry.relative_to(root)
        report("external", relative, differences(commands, entry, root=root))
    if args.examples:
        for prefix in EXAMPLES:
            entry, = args.examples.glob(prefix + "*/*.asm")
            report("examples", entry.name, differences(commands, entry))
    for generator in (arithmetic, scripting):
        for seed in range(args.start, args.start + args.seeds):
            source = "*=$1000\n" + generator(seed)
            entry = Path("main.asm")
            diff = differences(commands, entry, source)
            report(generator.__name__, seed, diff)
            if diff and "reference failure" not in diff:
                print(reduce_lines(source.splitlines(), lambda src: differences(
                    commands, entry, src).keys() == diff.keys()))
    for category, count in sorted(categories.items()):
        print(f"{category}: {count}")
    for group, total in totals.items():
        print(f"{group} {total - failures[group]}/{total} matched")
    if failures:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
