"""Time the Python binding against the lamlet batch CLI on the generator fixture."""

import argparse
import json
import platform
import shutil
import statistics
import subprocess
import sys
import time
from pathlib import Path

import lamlet

FIXTURE = Path(__file__).resolve().parents[1] / "tests" / "fixtures" / "generator.lam"
ROWS = [{"name": "A", "value": 1}, {"name": "B", "value": 2}]
EXPECTED = "const A = 1;\nconst B = 2;\n"


def seconds_per_call(function, samples: int, calls: int) -> float:
    times = []
    for _ in range(samples):
        start = time.perf_counter()
        for _ in range(calls):
            function()
        times.append((time.perf_counter() - start) / calls)
    return statistics.median(times)


def cold_compile(samples: int) -> float:
    times = []
    for _ in range(samples):
        worker = subprocess.run(
            [sys.executable, __file__, "--cold-worker"],
            capture_output=True,
            text=True,
            check=True,
        )
        times.append(json.loads(worker.stdout)["seconds"])
    return statistics.median(times)


def warm_compile(samples: int) -> float:
    source = FIXTURE.read_text(encoding="utf-8")
    engine = lamlet.Engine()
    engine.compile("$[Import* std]\n")
    times = []
    for _ in range(samples):
        start = time.perf_counter()
        engine.compile(source)
        times.append(time.perf_counter() - start)
    return statistics.median(times)


def repeated_calls(samples: int, calls: int) -> float:
    document = lamlet.compile(FIXTURE.read_text(encoding="utf-8"))
    instance = document.instance()
    assert instance.call("file", ROWS) == EXPECTED
    return seconds_per_call(lambda: instance.call("file", ROWS), samples, calls)


def batch(lamlet: str | None, samples: int, calls: int) -> float | None:
    if lamlet is None:
        return None
    source = FIXTURE.read_text(encoding="utf-8")
    request = {
        "version": 1,
        "command": "call",
        "documents": [
            {
                "name": "generator.lam",
                "source": source,
                "calls": [{"function": "file", "args": [ROWS]} for _ in range(calls)],
            }
        ],
    }
    times = []
    for _ in range(samples):
        start = time.perf_counter()
        result = subprocess.run(
            [lamlet, "batch"],
            input=json.dumps(request),
            capture_output=True,
            text=True,
            check=False,
        )
        if result.returncode != 0:
            raise RuntimeError(result.stderr.strip() or "lamlet batch failed")
        times.append((time.perf_counter() - start) / calls)
    return statistics.median(times)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--samples", type=int, default=5)
    parser.add_argument("--calls", type=int, default=1000)
    parser.add_argument("--lamlet", help="the lamlet CLI binary; otherwise found on PATH")
    parser.add_argument("--cold-worker", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.cold_worker:
        source = FIXTURE.read_text(encoding="utf-8")
        start = time.perf_counter()
        lamlet.compile(source)
        print(json.dumps({"seconds": time.perf_counter() - start}))
        return
    print(f"Python {platform.python_version()} on {platform.platform()}; Lamlet {lamlet.__version__}")
    print(f"fixture: {FIXTURE}")
    print(f"cold compile (fresh process, compile only): {cold_compile(args.samples):.6g} s")
    print(f"warm compile (existing engine): {warm_compile(args.samples):.6g} s")
    print(f"repeated calls: {repeated_calls(args.samples, args.calls):.6g} s/call")
    cli = args.lamlet or shutil.which("lamlet")
    batch_time = batch(cli, args.samples, args.calls)
    if batch_time is None:
        print("lamlet batch: skipped (no lamlet CLI found)")
    else:
        print(f"lamlet batch end-to-end: {batch_time:.6g} s/call (includes process and JSON overhead)")


if __name__ == "__main__":
    main()
