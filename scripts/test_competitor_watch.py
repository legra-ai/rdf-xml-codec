"""Test the competitor-watch verdict on synthetic benchmark results."""
from pathlib import Path
import subprocess
import sys
import tempfile

SCRIPT = Path(__file__).resolve().parent / "competitor_watch.py"
HEADER = "operation\tsubject\tside\tnanos\tpeak_bytes\n"


def verdict(rows: str, *extra: str) -> int:
    with tempfile.TemporaryDirectory() as directory:
        results = Path(directory) / "run.tsv"
        results.write_text(HEADER + rows)
        report = Path(directory) / "report.md"
        completed = subprocess.run(
            [sys.executable, str(SCRIPT), str(results), "--report", str(report), *extra],
            capture_output=True,
            text=True,
        )
        return completed.returncode


def main() -> None:
    ours = "read\tours-crate\tours\t1000\t1000\n"
    faster_only = "read\trival\tcompetitor\t500\t2000\n"
    better_both = "read\trival\tcompetitor\t500\t500\n"
    within_margin = "read\trival\tcompetitor\t950\t950\n"
    small_variant = "read\tours-small\tvariant\t2000\t100\n"
    checks = {
        "a competitor better on one metric is no loss": (verdict(ours + faster_only), 0),
        "a competitor better on both metrics is a loss": (verdict(ours + better_both), 1),
        "differences within the margin are noise": (verdict(ours + within_margin), 0),
        "the speed rule flags a faster competitor": (
            verdict(ours + faster_only, "--metric", "speed"),
            1,
        ),
        "a variant does not excuse the default configuration": (
            verdict(ours + small_variant + better_both),
            1,
        ),
        "a variant is no competitor": (verdict(ours + small_variant + faster_only), 0),
        "results without competitors are an error": (verdict(ours), 2),
        "a variant alone is no competitor result": (verdict(ours + small_variant), 2),
    }
    for name, (actual, expected) in checks.items():
        if actual != expected:
            raise SystemExit(f"{name}: exit {actual}, expected {expected}")


if __name__ == "__main__":
    main()
