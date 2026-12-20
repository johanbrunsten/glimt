#!/usr/bin/env python3
"""Benchmark Glimt: opening, scrolling, zooming, jumping, searching and memory.

    scripts/bench.py [BINARY] [FILE ...]

Without files: every file in bench/corpus/ (scripts/make_corpus.py) and
bench/local/ (your own files, gitignored). `NAME:open` only measures opening.
A window opens for each run; leave it visible, since the system slows down
hidden windows. Stdlib only.

    --baseline FILE   compare, warn (never fail) about clear regressions
    --save-baseline FILE
    --json FILE, --markdown FILE
    --no-local        skip bench/local/
"""

import argparse
import json
import os
import re
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CORPUS = ROOT / "bench/corpus"
LOCAL = ROOT / "bench/local"
RUNS = 10
QUERY = "avloppsvatten"
TIMEOUT = 420

# metric: (heading, larger is better, smallest difference that matters)
METRICS = {
    "first_page_ms": ("Första sida (ms)", False, 15),
    "jump_ms": ("Hopp till skarp sida (ms)", False, 15),
    "scroll_fps": ("Scroll (fps)", True, 8),
    "scroll_late": ("Sena bildrutor (%)", False, 5),
    "scroll_blank": ("Tom sida vid snabb scroll (%)", False, 5),
    "frame_cpu_p99_ms": ("CPU per bildruta, p99 (ms)", False, 5),
    "zoom_fps": ("Zoom (fps)", True, 8),
    "memory_mb": ("Minne, topp (MB)", False, 60),
    "index_ms": ("Textindex klart (ms)", False, 100),
    "first_hit_ms": ("Första träff (ms)", False, 20),
    "search_ms": ("Sökning, hela filen (ms)", False, 5),
}
REGRESSION = 1.5


def run(command):
    """Output and peak memory in MB (footprint on macOS, else commit)."""
    mac = sys.platform == "darwin"
    process = subprocess.Popen(
        ["/usr/bin/time", "-l", *command] if mac else command,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
    )
    try:
        output = process.communicate(timeout=TIMEOUT)[0].decode("utf-8", "replace")
    except subprocess.TimeoutExpired:
        process.kill()
        process.communicate()
        return "", None, "timeout"
    memory = None
    if mac:
        found = re.search(r"(\d+)\s+peak memory footprint", output)
        memory = int(found[1]) / 2**20 if found else None
    elif os.name == "nt":
        memory = windows_peak(int(process._handle))
    return output, memory, None if process.returncode == 0 else f"exit {process.returncode}"


def windows_peak(handle):
    import ctypes
    from ctypes import wintypes

    class Counters(ctypes.Structure):
        _fields_ = [("cb", wintypes.DWORD), ("PageFaultCount", wintypes.DWORD)] + [
            (name, ctypes.c_size_t)
            for name in (
                "PeakWorkingSetSize", "WorkingSetSize", "QuotaPeakPagedPoolUsage",
                "QuotaPagedPoolUsage", "QuotaPeakNonPagedPoolUsage",
                "QuotaNonPagedPoolUsage", "PagefileUsage", "PeakPagefileUsage",
            )
        ]

    counters = Counters()
    counters.cb = ctypes.sizeof(counters)
    query = ctypes.WinDLL("kernel32").K32GetProcessMemoryInfo
    query.argtypes = [wintypes.HANDLE, ctypes.POINTER(Counters), wintypes.DWORD]
    if not query(handle, ctypes.byref(counters), counters.cb):
        return None
    return counters.PeakPagefileUsage / 2**20


def value(output, line, name):
    found = re.search(rf"^{line} .*?\b{name}=([\d.]+)", output, re.M)
    return float(found[1]) if found else None


def measure(binary, path, only_open):
    output, memory, error = run([binary, "--measure-open", str(RUNS), str(path)])
    result = {"first_page_ms": value(output, "first_page", "median"), "memory_mb": memory}
    if error:
        result["error"] = f"open: {error}"
    if only_open or error:
        return result
    # Without a window, straight after opening the file.
    output, _, error = run([binary, "--measure-search", QUERY, str(path)])
    result.update(
        index_ms=value(output, "index", "took"),
        first_hit_ms=value(output, "first_hit", "median"),
        search_ms=value(output, "search", "median"),
    )
    if error:
        result["error"] = f"search: {error}"
        return result
    output, memory, error = run([binary, "--measure-scroll", str(path)])
    cpu = re.search(r"^scroll_fast .*?cpu_p50=[\d.]+ p99=([\d.]+)", output, re.M)
    result.update(
        jump_ms=value(output, "jump_sharp", "median"),
        scroll_fps=value(output, "scroll_fast", "fps"),
        scroll_late=value(output, "scroll_fast", "late"),
        scroll_blank=value(output, "scroll_fast", "blank"),
        frame_cpu_p99_ms=float(cpu[1]) if cpu else None,
        zoom_fps=value(output, "zoom", "fps"),
        memory_mb=max(filter(None, (memory, result["memory_mb"])), default=None),
    )
    if error:
        result["error"] = f"scroll: {error}"
    return result


def regressions(results, baseline):
    for name, result in results.items():
        for metric, (heading, larger_is_better, least) in METRICS.items():
            now, before = result.get(metric), baseline.get(name, {}).get(metric)
            if now is None or before is None:
                continue
            worse = before - now if larger_is_better else now - before
            low, high = sorted((now, before))
            if worse > least and high > low * REGRESSION:
                yield f"{name}: {heading} {before:.1f} -> {now:.1f}"


def markdown(results):
    show = lambda v: "–" if v is None else f"{v:.1f}"
    lines = [
        "| Fil | " + " | ".join(h for h, _, _ in METRICS.values()) + " |",
        "|---" * (len(METRICS) + 1) + "|",
    ]
    for name, result in results.items():
        cells = [show(result.get(metric)) for metric in METRICS]
        note = f" ({result['error']})" if "error" in result else ""
        lines.append(f"| {name}{note} | " + " | ".join(cells) + " |")
    return "\n".join(lines) + "\n"


def main():
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8")
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    parser.add_argument("binary", nargs="?", default=str(ROOT / "target/release/glimt"))
    parser.add_argument("files", nargs="*")
    parser.add_argument("--baseline", type=Path)
    parser.add_argument("--save-baseline", type=Path)
    parser.add_argument("--json", type=Path)
    parser.add_argument("--markdown", type=Path)
    parser.add_argument("--no-local", action="store_true")
    args = parser.parse_args()

    jobs = []
    for name in args.files:
        name, _, mode = name.partition(":open") if name.endswith(":open") else (name, "", None)
        path = Path(name) if Path(name).is_file() else CORPUS / f"{name}.pdf"
        jobs.append((path, mode is not None))
    if not jobs:
        # These two are for error handling, not for speed.
        skip = {"encrypted.pdf", "text-1000-no-tree.pdf"}
        jobs = [(p, False) for p in sorted(CORPUS.glob("*.pdf")) if p.name not in skip]
    if not args.no_local:
        jobs += [(p, False) for p in sorted(LOCAL.glob("*.pdf"))]
    if not jobs:
        sys.exit("no files: run scripts/make_corpus.py first")

    results = {}
    for path, only_open in jobs:
        started = time.monotonic()
        results[path.stem] = measure(args.binary, path, only_open)
        print(f"{path.stem}: {time.monotonic() - started:.0f} s", file=sys.stderr, flush=True)
    table = markdown(results)
    print(table)
    data = json.dumps(results, indent=1, ensure_ascii=False) + "\n"
    if args.json:
        args.json.write_text(data, encoding="utf-8")
    if args.save_baseline:
        args.save_baseline.parent.mkdir(parents=True, exist_ok=True)
        args.save_baseline.write_text(data, encoding="utf-8")
    if args.baseline and args.baseline.is_file():
        found = list(regressions(results, json.loads(args.baseline.read_text(encoding="utf-8"))))
        for line in found:
            print(f"::warning::possible regression, {line}")
        table += "\n" + ("\n".join(f"- ⚠️ {line}" for line in found) or "Ingen tydlig regression mot baslinjen.") + "\n"
    elif args.baseline:
        print(f"no baseline at {args.baseline}", file=sys.stderr)
    if args.markdown:
        args.markdown.write_text(table, encoding="utf-8")
    # Slow is a warning, but a crash is a bug.
    if any("exit" in result.get("error", "") for result in results.values()):
        sys.exit("a run ended with an error")


if __name__ == "__main__":
    main()
