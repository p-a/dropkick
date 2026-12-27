"""Offline regression tests for the pinned compatibility corpus runner."""
import hashlib
from pathlib import Path
from subprocess import CompletedProcess
import tempfile
import unittest
from unittest.mock import patch

from check_execution import address, capture, compare
from check_corpus import check_project, source_bytes


class CorpusTests(unittest.TestCase):
    def test_execution_requires_a_unique_global_label(self):
        symbols = [("local", ".label loop=$abcd"), (".label loop=$801",)]
        self.assertEqual(address("loop", symbols), 0x801)
        self.assertEqual(address("main", [(".label main=$810 {",)]), 0x810)
        for value in ("missing", "loop + 1", -1, 65536):
            with self.assertRaises(ValueError):
                address(value, symbols)

    def test_execution_requires_complete_matching_dumps(self):
        with patch("check_execution.subprocess.run") as run:
            run.return_value.returncode = 0
            run.return_value.stdout = ""
            with self.assertRaisesRegex(RuntimeError, "Missing checkpoint"):
                capture([], b"", 4096, 4097, None)
        with self.assertRaisesRegex(ValueError, "screen differs at offset 0x1"):
            compare({"screen": b"ab"}, {"screen": b"ac"})

    def test_multiple_hits_and_color_ram(self):
        def simulate(vice, cwd, **kwargs):
            commands = (cwd / "check.mon").read_text().splitlines()
            self.assertLess(commands.index("> 00a0 00 00 00"), commands.index("g 1000"))
            self.assertEqual(commands.count("g"), 4)
            self.assertLess(commands.index("g"), commands.index('bsave "zero.bin" 0 0002 00ff'))
            for name, size in (("zero", 254), ("screen", 1000), ("color", 1000)):
                (cwd / (name + ".bin")).write_bytes(bytes([0xab]) * size)
            return CompletedProcess(vice, 0)

        with patch("check_execution.subprocess.run", simulate):
            for hits in (0, 257, "1", True):
                with self.assertRaises(ValueError):
                    capture([], b"", 4096, 4097, None, hits)
            dumps = capture([], b"", 4096, 4097, None, 5)
            self.assertEqual(dumps["color"][0], 11)
            self.assertEqual(dumps["screen"][0], 171)

    def test_digest_and_path_are_checked_before_assembly(self):
        with tempfile.TemporaryDirectory() as tmp:
            cache = Path(tmp)
            rev = "a" * 40
            data = b"*=$1000\nrts"
            source = cache / "owner/repo" / rev / "main.asm"
            source.parent.mkdir(parents=True)
            source.write_bytes(data)
            digest = hashlib.sha256(data).hexdigest()
            self.assertEqual(source_bytes(cache, "owner/repo", rev, "main.asm", digest, False), data)
            for path in ("main.asm", "../main.asm", "/main.asm", "main.bin"):
                with self.assertRaises(ValueError):
                    source_bytes(cache, "owner/repo", rev, path, "bad", False)

    def test_reduction_preserves_imports_and_failure_category(self):
        def compare(commands, entry, root):
            if "trigger" in entry.read_text():
                return {("incorrect bytes", "main.prg"): "first byte"}
            return {"reference failure": "invalid"}

        inputs = {"src/main.asm": b"*=$1000\nunused\ntrigger\nunused", "src/lib.asm": b"nop"}
        with tempfile.TemporaryDirectory() as tmp, patch("check_corpus.differences", compare):
            output = Path(tmp)
            report = check_project([], "owner/repo", {"revision": "test"}, inputs, "src/main.asm", output)
            self.assertIn("incorrect bytes/main.prg", report["differences"])
            reduced = output / "owner/repo/main/src"
            self.assertEqual((reduced / "main.asm").read_text(), "*=$1000\ntrigger")
            self.assertEqual((reduced / "lib.asm").read_bytes(), b"nop")


if __name__ == "__main__":
    unittest.main()
