#!/usr/bin/env python3
"""Minimal stdin->stdout Dropkick CLI modifier plugin for examples/07_cli_plugin.asm.

Reads raw block bytes from stdin, XORs each byte with the key passed as arg 0
(from `.modify XorPack($5a)` or DROPKICK_ARGS), and writes `[key, len, payload...]`
to stdout.
"""
import os
import sys


def main() -> None:
    data = sys.stdin.buffer.read()
    arg = sys.argv[1] if len(sys.argv) > 1 else os.environ.get("DROPKICK_ARGS", "0").splitlines()[0]
    key = int(arg, 0) & 0xFF
    if len(data) > 255:
        sys.stderr.write("xor_pack.py supports payloads up to 255 bytes\n")
        sys.exit(1)
    out = bytes([key, len(data)]) + bytes(b ^ key for b in data)
    sys.stdout.buffer.write(out)


if __name__ == "__main__":
    main()
