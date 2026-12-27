"""Compare pinned, independent assembly inputs without vendoring third-party sources."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
from pathlib import Path
import re
import tempfile
from urllib.parse import quote
from urllib.request import urlopen

from check_projects import ROOT, build, differences, reduce_lines

MANIFEST = Path(__file__).with_name("corpus.json")


def source_bytes(cache, repo, revision, path, digest, fetch):
    if (not re.fullmatch(r"[\w.-]+/[\w.-]+", repo) or not re.fullmatch(r"[a-f0-9]{40}", revision)
            or not re.fullmatch(r"[\w. /-]+\.(?:asm|txt)", path) or Path(path).is_absolute()
            or ".." in Path(repo, path).parts):
        raise ValueError(f"Invalid source path {repo}/{path}")
    local = cache / repo / revision / path
    if local.is_file():
        data = local.read_bytes()
    elif fetch:
        url = f"https://raw.githubusercontent.com/{repo}/{revision}/{quote(path)}"
        with urlopen(url, timeout=30) as response:
            data = response.read(2 * 1024 * 1024)
    else:
        raise FileNotFoundError(f"Missing {local}. Use --fetch to populate the cache.")
    if hashlib.sha256(data).hexdigest() != digest:
        raise ValueError(f"Unexpected source content for {repo}/{path}")
    if not local.exists():
        local.parent.mkdir(exist_ok=True, parents=True)
        local.write_bytes(data)
    return data


def expected_failure(commands, entry, root, expected):
    for cmd, name in zip(commands, ("reference", "dropkick")):
        result = build(cmd, entry, root=root)
        error = result.get("error", "")
        line, col = expected["line"], expected["column"]
        loc = (f"at line {line}, column {col} in {entry.name}" if name == "reference"
               else f"{entry.name}:{line}:{col}")
        if expected["message"] not in error or loc not in error or result.get("outputs"):
            return {name + " rejection changed": error or "accepted"}
    return {}


def check_project(commands, repo, spec, inputs, path, save):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        # Copy only verified files, excluding any other content in the cache.
        for source, data in inputs.items():
            dest = root / source
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(data)
        entry = root / path
        expected = spec.get("expected_errors", {}).get(path)

        def compare():
            if expected:
                return expected_failure(commands, entry, root, expected)
            return differences(commands, entry, root=root)

        diff = compare()
        if diff and save:
            output = save / repo / entry.stem
            output.mkdir(exist_ok=False, parents=True)
            if not expected and "reference failure" not in diff:
                def fails(text):
                    entry.write_text(text, encoding="utf-8")
                    return compare().keys() == diff.keys()

                reduced = reduce_lines(entry.read_text(encoding="utf-8").splitlines(), fails)
                if fails(reduced):
                    for source, data in inputs.items():
                        dest = output / source
                        dest.parent.mkdir(parents=True, exist_ok=True)
                        dest.write_bytes(reduced.encode("utf-8") if source == path else data)
            (output / "result.json").write_text(json.dumps(row(repo, spec, path, diff), indent=2))
        return row(repo, spec, path, diff)


def row(repo, spec, path, diff):
    return {"project": f"{repo}/{path}", "revision": spec["revision"],
            "expected": "reject" if path in spec.get("expected_errors", {}) else "assemble",
            "differences": {"/".join(key) if isinstance(key, tuple) else key: value
                            for key, value in diff.items()}}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--dropkick", type=Path, default=ROOT / "target/debug/dropkick")
    parser.add_argument("--cache", type=Path, default=ROOT / "target/compat-sources")
    parser.add_argument("--fetch", action="store_true", help="download missing pinned assembly and text inputs")
    parser.add_argument("--report", type=Path)
    parser.add_argument("--baseline", type=Path)
    parser.add_argument("--save-failures", type=Path)
    args = parser.parse_args()
    commands = [["java", "-Djava.awt.headless=true", "-jar", args.jar.resolve(strict=True)],
                [args.dropkick.resolve(strict=True), "--strict-kickass"]]
    report = []
    with ThreadPoolExecutor(4) as pool:
        for repo, spec in json.loads(MANIFEST.read_text()).items():
            def load(path):
                return source_bytes(args.cache, repo, spec["revision"], path, spec["sources"][path], args.fetch)

            inputs = dict(zip(spec["sources"], pool.map(load, spec["sources"])))

            def check(path):
                return check_project(commands, repo, spec, inputs, path, args.save_failures)

            report.extend(pool.map(check, spec["entries"]))
    failures = [r for r in report if r["differences"]]
    for failure in failures:
        print(failure["project"], failure["differences"])
    regressions = []
    if args.baseline:
        passed = {r["project"] for r in json.loads(args.baseline.read_text()) if not r["differences"]}
        regressions = sorted(passed - {r["project"] for r in report if not r["differences"]})
        if regressions:
            print("Regressed or removed:", *regressions)
    if args.report:
        args.report.write_text(json.dumps(report, indent=2) + "\n")
    print(f"External corpus {len(report)-len(failures)}/{len(report)} matched, "
          f"{sum(r['expected']=='reject' for r in report)} expected rejection(s)")
    if failures or regressions or not report:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
