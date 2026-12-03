"""Tables and gap lists from lcov reports, for scripts/coverage.sh (standard library only).

    coverage_report.py summary DIR                  DIR/coverage.lcov -> DIR/files.tsv, table on stdout
    coverage_report.py gaps TESTS_DIR MAPS_DIR OUT  OUT/maps-miss.txt, OUT/nothing.txt, table on stdout

Test code is left out everywhere. llvm-cov can't do that on stable Rust, so it is found in the
source text, relying on rustfmt's layout: a `#[cfg(test)]` item runs to its closing line, which has
the attribute's own indentation, and `#[cfg(test)] mod name;` leaves out that module's whole file.
"""

import re
import sys
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FN = re.compile(r"^\s*(?:pub(?:\([a-z: ]+\))? )?(?:const )?(?:unsafe )?fn (\w+)")


def test_code():
    """(whole test files, {file: set of its test lines}), files relative to the repo."""
    files, lines = set(), defaultdict(set)
    for path in sorted((ROOT / "src").rglob("*.rs")):
        rel = str(path.relative_to(ROOT))
        src = path.read_text().split("\n")
        for i, line in enumerate(src):
            if line.strip() != "#[cfg(test)]":
                continue
            indent = line[: len(line) - len(line.lstrip())]
            j = i + 1
            while src[j].strip().startswith("#["):
                j += 1
            mod = re.match(r"\s*(?:pub(?:\(\w+\))? )?mod (\w+);", src[j])
            if mod:
                own = path.name in ("mod.rs", "lib.rs", "main.rs")
                base = path.parent if own else path.with_suffix("")
                for f in (base / f"{mod[1]}.rs", base / mod[1] / "mod.rs"):
                    if f.exists():
                        files.add(str(f.relative_to(ROOT)))
            # A one-line item ends with `;`; the rest end at a `}` as deep as the attribute.
            end = re.compile(re.escape(indent) + r"(\}|\S.*;$)")
            raw = False  # inside a raw string over several lines (RML sources have `}` lines too)
            while raw or not end.match(src[j]):
                raw = '"#' not in src[j] if raw else src[j].count('r#"') > src[j].count('"#')
                j += 1
            lines[rel].update(range(i + 1, j + 2))
    return files, lines


def read(directory, tests):
    """{file: (lines {number: count}, functions {start line: count})}, without test code.

    One function can be listed several times (generics, and once per binary): it counts as hit
    when any copy is. Closures count as functions, as in llvm-cov."""
    test_files, test_lines = tests
    out = {}
    cur, skip, names = None, set(), {}
    for raw in (Path(directory) / "coverage.lcov").read_text().splitlines():
        key, _, rest = raw.partition(":")
        if key == "SF":
            rel = str(Path(rest).relative_to(ROOT)) if rest.startswith(str(ROOT)) else rest
            cur, skip, names = None, test_lines.get(rel, set()), {}
            if rel.startswith("src/") and rel not in test_files:
                cur = out[rel] = ({}, {})
        elif cur is None:
            continue
        elif key == "FN":
            at, name = rest.split(",", 1)
            names[name] = int(at)
        elif key == "FNDA":
            count, name = rest.split(",", 1)
            at = names[name]
            if at not in skip:
                cur[1][at] = max(cur[1].get(at, 0), int(count))
        elif key == "DA":
            number, count = rest.split(",")[:2]
            if int(number) not in skip:
                cur[0][int(number)] = int(count)
    return out


def module(rel):
    parts = rel.split("/")
    return "/".join(parts[:2]) + ("/" if len(parts) > 2 else "")


def pct(hit, total):
    return f"{100 * hit / total:.1f}%" if total else "-"


def table(rows, head):
    print(f"{head:<34}{'lines':>7}{'hit':>7}{'':>8}{'fns':>7}{'hit':>6}")
    for name, ln, lh, fn, fh in rows:
        print(f"{name:<34}{ln:>7}{lh:>7}{pct(lh, ln):>8}{fn:>7}{fh:>6}{pct(fh, fn):>8}")


def grouped(rows, key):
    """Rows (name, numbers...) added up by key(name)."""
    sums = {}
    for name, *numbers in rows:
        k = key(name)
        sums[k] = [a + b for a, b in zip(sums.get(k, [0] * len(numbers)), numbers)]
    return [(k, *v) for k, v in sorted(sums.items())]


def summary(directory):
    rows = [
        (f, len(ln), sum(c > 0 for c in ln.values()), len(fn), sum(c > 0 for c in fn.values()))
        for f, (ln, fn) in sorted(read(directory, test_code()).items())
    ]
    with open(Path(directory) / "files.tsv", "w") as f:
        f.write("file\tlines\tlines_hit\tfunctions\tfunctions_hit\n")
        for r in rows:
            f.write("\t".join(map(str, r)) + "\n")
    table(rows, "file")
    print()
    table(grouped(rows, module) + grouped(rows, lambda _: "total"), "module")


def gaps(tests_dir, maps_dir, out):
    excluded = test_code()
    tests, maps = read(tests_dir, excluded), read(maps_dir, excluded)
    rows = []
    with open(Path(out) / "maps-miss.txt", "w") as miss, open(Path(out) / "nothing.txt", "w") as nothing:
        for rel in sorted(set(tests) | set(maps)):
            t, m = tests.get(rel, ({},))[0], maps.get(rel, ({},))[0]
            counted = set(t) | set(m)
            only_tests = {n for n in counted if t.get(n) and not m.get(n)}
            neither = {n for n in counted if not t.get(n) and not m.get(n)}
            write_gap(miss, rel, only_tests, counted)
            write_gap(nothing, rel, neither, counted)
            rows.append((rel, len(counted), len(only_tests), len(neither)))
    print(f"{'module':<24}{'lines':>7}{'only tests':>12}{'nothing':>9}")
    for name, total, only, none in grouped(rows, module) + grouped(rows, lambda _: "total"):
        print(f"{name:<24}{total:>7}{only:>12}{none:>9}")


def write_gap(f, rel, lines, counted):
    """One file's gap as runs of source lines; lines without code of their own don't break a run."""
    if not lines:
        return
    src = (ROOT / rel).read_text().split("\n")
    runs = []
    for n in sorted(lines):
        if runs and counted.isdisjoint(range(runs[-1][1] + 1, n)):
            runs[-1][1] = n
        else:
            runs.append([n, n])
    f.write(f"\n=== {rel}: {len(lines)} lines\n")
    where = None
    for lo, hi in runs:
        fn = next((m[1] for k in range(lo, 0, -1) if (m := FN.match(src[k - 1]))), "-")
        if fn != where:
            f.write(f"--- fn {fn}\n")
            where = fn
        for n in range(lo, hi + 1):
            f.write(f"{n:>6}  {src[n - 1]}\n")
        f.write("\n")


if __name__ == "__main__":
    if sys.argv[1:2] == ["summary"] and len(sys.argv) == 3:
        summary(sys.argv[2])
    elif sys.argv[1:2] == ["gaps"] and len(sys.argv) == 5:
        gaps(*sys.argv[2:])
    else:
        sys.exit(__doc__)
