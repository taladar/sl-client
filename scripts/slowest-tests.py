#!/usr/bin/env python3
"""List the slowest tests of a nextest run from its JUnit report.

nextest writes the report on every run of the default profile (see
`.config/nextest.toml`). The pre-commit hook builds into
`target/nextest_check`, so its report is the default here; pass another path
to read a different run.

Besides the top N tests it sums the `viewer` test group, which nextest runs
one test at a time: that sum is the suite's wall-clock floor, however many
threads the rest of the run has. The group's membership is mirrored from the
filters in `.config/nextest.toml`; keep the two in step.
"""

import argparse
import re
import sys
import xml.etree.ElementTree as ET
from collections import defaultdict
from pathlib import Path

DEFAULT_REPORT = Path("target/nextest_check/nextest/default/junit.xml")

# Mirrors the `viewer` group's filters in .config/nextest.toml.
VIEWER_BINARY = re.compile(r"(^|::)(e2e_[^:]*|viewer_processes)$")
VIEWER_TEST = re.compile(
    r"^(render_readback::|render_matrix::|full_stack_test::|world_test::gpu_)"
)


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
            viewer = bool(VIEWER_BINARY.search(binary) or VIEWER_TEST.match(name))
            tests.append((seconds, binary, name, viewer, failed))

    total = sum(t[0] for t in tests)
    viewer_sum = sum(t[0] for t in tests if t[3])
    per_binary = defaultdict(float)
    for seconds, binary, *_ in tests:
        per_binary[binary] += seconds

    wall = root.get("time")
    print(f"report: {args.report}  ({root.get('timestamp', '?')})")
    print(f"tests: {len(tests)}  failed: {sum(1 for t in tests if t[4])}")
    if wall is not None:
        print(f"wall clock:        {minutes(float(wall))}")
    print(f"sum of test time:  {minutes(total)}")
    print(f"viewer group sum:  {minutes(viewer_sum)}  (serial: the critical path)")
    print(f"everything else:   {minutes(total - viewer_sum)}")

    print(f"\nslowest {args.top} tests:")
    for seconds, binary, name, viewer, failed in sorted(tests, reverse=True)[
        : args.top
    ]:
        mark = "V" if viewer else " "
        mark += "F" if failed else " "
        print(f"{minutes(seconds)} {mark} {binary} {name}")

    print("\nslowest binaries (summed test time):")
    for binary, seconds in sorted(per_binary.items(), key=lambda kv: -kv[1])[:15]:
        print(f"{minutes(seconds)}   {binary}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
