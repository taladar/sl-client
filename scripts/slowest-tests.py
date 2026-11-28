#!/usr/bin/env python3
"""List the slowest tests of a nextest run from its JUnit report.

nextest writes the report on every run of the default profile (see
`.config/nextest.toml`), the pre-commit hook's included, to
`target/nextest/default/junit.xml`; pass another path to read a different
profile's run.

Besides the top N tests it sums the two viewer test groups: `gpu`, run one
test at a time, and `e2e`, run three at a time. The larger of the gpu sum and
a third of the e2e sum is the suite's wall-clock floor, however many threads
the rest of the run has. The groups' membership is mirrored from the filters
in `.config/nextest.toml`; keep the two in step.
"""

import argparse
import re
import sys
import xml.etree.ElementTree as ET
from collections import defaultdict
from pathlib import Path

DEFAULT_REPORT = Path("target/nextest/default/junit.xml")

# Mirror the `gpu` and `e2e` groups' filters in .config/nextest.toml.
E2E_BINARY = re.compile(r"(^|::)e2e_[^:]*$")
E2E_THREADS = 3
GPU_BINARY = re.compile(r"(^|::)viewer_processes$")
GPU_TEST = re.compile(
    r"^(render_readback::|render_matrix::|full_stack_test::|world_test::gpu_)"
)


def group_of(binary: str, name: str) -> str:
    """Name the viewer test group a test runs in, or "" for none."""
    if E2E_BINARY.search(binary):
        return "e2e"
    if GPU_BINARY.search(binary) or GPU_TEST.match(name):
        return "gpu"
    return ""


def minutes(seconds: float) -> str:
    """Format a duration in seconds as minutes with one decimal."""
    return f"{seconds / 60:7.1f} min"


def main() -> int:
    """Parse the report and print the summary."""
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("report", nargs="?", type=Path, default=DEFAULT_REPORT)
    parser.add_argument("-n", "--top", type=int, default=30)
    args = parser.parse_args()

    if not args.report.is_file():
        print(f"no JUnit report at {args.report}", file=sys.stderr)
        return 1

    root = ET.parse(args.report).getroot()
    tests = []
    for suite in root.iter("testsuite"):
        binary = suite.get("name", "")
        for case in suite.iter("testcase"):
            name = case.get("name", "")
            seconds = float(case.get("time", "0"))
            failed = case.find("failure") is not None or case.find("error") is not None
            tests.append((seconds, binary, name, group_of(binary, name), failed))

    total = sum(t[0] for t in tests)
    gpu_sum = sum(t[0] for t in tests if t[3] == "gpu")
    e2e_sum = sum(t[0] for t in tests if t[3] == "e2e")
    per_binary = defaultdict(float)
    for seconds, binary, *_ in tests:
        per_binary[binary] += seconds

    wall = root.get("time")
    print(f"report: {args.report}  ({root.get('timestamp', '?')})")
    print(f"tests: {len(tests)}  failed: {sum(1 for t in tests if t[4])}")
    if wall is not None:
        print(f"wall clock:        {minutes(float(wall))}")
    print(f"sum of test time:  {minutes(total)}")
    print(f"gpu group sum:     {minutes(gpu_sum)}  (one at a time)")
    print(f"e2e group sum:     {minutes(e2e_sum)}  ({E2E_THREADS} at a time)")
    floor = max(gpu_sum, e2e_sum / E2E_THREADS)
    print(f"viewer floor:      {minutes(floor)}  (the larger of the two)")
    print(f"everything else:   {minutes(total - gpu_sum - e2e_sum)}")

    print(f"\nslowest {args.top} tests:")
    for seconds, binary, name, group, failed in sorted(tests, reverse=True)[: args.top]:
        mark = {"gpu": "G", "e2e": "E"}.get(group, " ")
        mark += "F" if failed else " "
        print(f"{minutes(seconds)} {mark} {binary} {name}")

    print("\nslowest binaries (summed test time):")
    for binary, seconds in sorted(per_binary.items(), key=lambda kv: -kv[1])[:15]:
        print(f"{minutes(seconds)}   {binary}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
