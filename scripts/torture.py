#!/usr/bin/env python3
"""Feed many PDF files, whole and damaged, to Glimt's engine and look for
crashes. Each file gets a process of its own.

    cargo build --release --example torture
    scripts/torture.py DIR [--damaged 5] [--seed 1] [--keep DIR] [--jobs 6]

DIR is searched for *.pdf. With --damaged N each file is also tried in N
randomly damaged versions, the same ones for the same seed. Files that crash,
panic or time out are copied to --keep. On macOS the processes may not use the
network or write files. Exit code 1 if anything crashed. Stdlib only.
"""

import argparse
import collections
import concurrent.futures
import hashlib
import os
import random
import re
import shutil
import signal
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EXE = ROOT / "target/release/examples" / ("torture.exe" if os.name == "nt" else "torture")
SANDBOX = ["/usr/bin/sandbox-exec", "-p", "(version 1)(allow default)(deny network*)(deny file-write*)"]
NUMBERS = [b"0", b"-1", b"1", b"65536", b"2147483647", b"-2147483648", b"4294967296", b"99999999999", b"1e38", b"0.0000001"]


def damage(data, rng):
    """One to a few typical kinds of damage."""
    data = bytearray(data)
    for _ in range(rng.choice([1, 1, 2, 4, 12])):
        if len(data) < 16:
            break
        at = rng.randrange(len(data))
        size = min(rng.choice([1, 4, 64, 1024, 20000]), len(data) - at)
        kind = rng.randrange(7)
        if kind == 0:  # flipped bits
            for _ in range(rng.choice([1, 8, 64])):
                data[rng.randrange(len(data))] ^= 1 << rng.randrange(8)
        elif kind == 1:  # cut off
            del data[max(at, len(data) // 4):]
        elif kind == 2:  # lost
            del data[at:at + size]
        elif kind == 3:  # repeated
            data[at:at] = data[at:at + size]
        elif kind == 4:  # overwritten by another part
            source = rng.randrange(len(data) - size + 1)
            data[at:at + size] = data[source:source + size]
        else:  # impossible numbers, references and names
            pattern = rb"-?\d+" if kind == 5 else rb"/[A-Za-z]+"
            found = list(re.finditer(pattern, data[at:at + 20000]))
            if found:
                one = rng.choice(found)
                new = rng.choice(NUMBERS) if kind == 5 else rng.choice(found).group()
                data[at + one.start():at + one.end()] = new
    return bytes(data)


def run(task):
    path, number, seed, keep = task
    name = path.name if number == 0 else f"{path.stem}.{seed}-{number}.pdf"
    target, temporary = path, None
    if number:
        key = hashlib.sha256(f"{seed}/{number}/{path.name}".encode()).digest()
        damaged = damage(path.read_bytes(), random.Random(key))
        handle, temporary = tempfile.mkstemp(suffix=".pdf")
        with os.fdopen(handle, "wb") as f:
            f.write(damaged)
        target = Path(temporary)
    command = (SANDBOX if sys.platform == "darwin" else []) + [str(EXE), str(target)]
    try:
        try:
            done = subprocess.run(command, capture_output=True, timeout=90)
            code, out, err = done.returncode, done.stdout, done.stderr
        except subprocess.TimeoutExpired:
            code, out, err = "hang", b"", b""
        last = out.decode(errors="replace").strip()[:120]
        if code == 0:
            kind = last.split(":")[0].split("=")[0]
            return {"pages": "opened"}.get(kind, kind), name, last
        if code == 3:
            kind = "timeout"
        elif code == "hang":
            kind = "hang"
        elif code == 101:
            kind = "panic"
        else:
            kind = "CRASH"
            if isinstance(code, int) and code < 0:
                last = signal.Signals(-code).name
            else:
                last = f"code {code}"
        tail = err.decode(errors="replace").strip().splitlines()[-1:]
        if keep:
            shutil.copy(target, keep / name)
        return kind, name, " ".join([last, *tail])[:200]
    finally:
        if temporary:
            os.unlink(temporary)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("dir", type=Path)
    parser.add_argument("--damaged", type=int, default=0)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--keep", type=Path)
    parser.add_argument("--jobs", type=int, default=max(1, (os.cpu_count() or 2) // 2))
    args = parser.parse_args()
    if not EXE.exists():
        sys.exit("first: cargo build --release --example torture")
    if args.keep:
        args.keep.mkdir(parents=True, exist_ok=True)
    files = sorted(args.dir.rglob("*.pdf"))
    tasks = [(f, n, args.seed, args.keep) for f in files for n in range(args.damaged + 1)]
    counts = collections.Counter()
    with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
        for kind, name, text in pool.map(run, tasks):
            counts[kind] += 1
            if kind not in ("opened", "rejected", "password"):
                print(f"{kind}: {name}: {text}", flush=True)
    print(f"{len(tasks)} runs of {len(files)} files: " + ", ".join(f"{n} {k}" for k, n in counts.most_common()))
    sys.exit(1 if counts["CRASH"] or counts["hang"] else 0)


if __name__ == "__main__":
    main()
