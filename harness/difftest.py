#!/usr/bin/env python3
"""Differential tests: run every tests/cases/*.R under GNU R and under g,
then compare the `result` data frame each produced.

Usage: python3 harness/difftest.py [--g target/release/g] [case-glob]
Exit code is non-zero if any case FAILs. FALLBACK (exit 3: not ported) and
PARSE-GAP (exit 4: g's parser rejected valid R) are reported but are not
failures: they mark work still to port. A panic (exit 101) or any other
error is a FAIL.
"""
import csv, glob, math, os, subprocess, sys, tempfile, time


def run(cmd):
    t = time.perf_counter()
    p = subprocess.run(cmd, capture_output=True, text=True)
    return p, time.perf_counter() - t

def read(path):
    with open(path, newline="") as f:
        return list(csv.reader(f))

def is_na(x):
    return x in ("NA", "")

def same_cell(a, b):
    if is_na(a) or is_na(b):
        return is_na(a) and is_na(b)
    if a == b:
        return True
    try:
        x, y = float(a), float(b)
    except ValueError:
        return a.lower() == b.lower() and a.lower() in ("true", "false")
    if math.isnan(x) and math.isnan(y):
        return True
    return math.isclose(x, y, rel_tol=1e-9, abs_tol=1e-9)

def compare(r, g):
    if not r or not g:
        return "empty output"
    if r[0] != g[0]:
        return f"columns differ: R {r[0]} vs g {g[0]}"
    if len(r) != len(g):
        return f"row count differs: R {len(r)-1} vs g {len(g)-1}"
    for i, (rr, gr) in enumerate(zip(r[1:], g[1:]), 1):
        for j, (a, b) in enumerate(zip(rr, gr)):
            if not same_cell(a, b):
                return f"row {i}, column {r[0][j]}: R {a!r} vs g {b!r}"
    return None

def main():
    G = "target/release/g"
    args = sys.argv[1:]
    if "--g" in args:
        i = args.index("--g"); G = args[i + 1]; del args[i:i + 2]
    pattern = args[0] if args else "tests/cases/*.R"
    results = []
    with tempfile.TemporaryDirectory() as tmp:
        for case in sorted(glob.glob(pattern)):
            name = os.path.basename(case)
            src = open(case).read()
            r_out, g_out = os.path.join(tmp, "r.csv"), os.path.join(tmp, "g.csv")
            r_script, g_script = os.path.join(tmp, "r.R"), os.path.join(tmp, "g.R")
            open(r_script, "w").write(src + f'\nreadr::write_csv(result, "{r_out}", na = "NA")\n')
            open(g_script, "w").write(src + f'\nreadr::write_csv(result, "{g_out}", na = "NA")\n')
            rp, rt = run(["Rscript", r_script])
            if rp.returncode != 0:
                results.append((name, "R-ERROR", rp.stderr.strip().splitlines()[-1:], rt, 0)); continue
            gp, gt = run([G, "--no-fallback", g_script])
            if gp.returncode == 3:
                results.append((name, "FALLBACK", gp.stderr.strip().splitlines()[-1:], rt, gt)); continue
            if gp.returncode == 4:
                results.append((name, "PARSE-GAP", gp.stderr.strip().splitlines()[-1:], rt, gt)); continue
            if gp.returncode != 0:
                results.append((name, "FAIL", gp.stderr.strip().splitlines()[-1:], rt, gt)); continue
            diff = compare(read(r_out), read(g_out))
            results.append((name, "FAIL" if diff else "PASS", [diff] if diff else [], rt, gt))
            for p in (r_out, g_out):
                if os.path.exists(p): os.remove(p)

    width = max(len(r[0]) for r in results) if results else 10
    for name, status, note, rt, gt in results:
        speed = f"R {rt*1000:6.0f} ms  g {gt*1000:5.0f} ms" if status == "PASS" else ""
        print(f"{status:9} {name:{width}}  {speed}  {' '.join(n for n in note if n)}")
    counts = {s: sum(1 for r in results if r[1] == s) for s in ("PASS", "FALLBACK", "PARSE-GAP", "FAIL", "R-ERROR")}
    print("\n" + "  ".join(f"{k}: {v}" for k, v in counts.items()))
    sys.exit(1 if counts["FAIL"] or counts["R-ERROR"] else 0)


if __name__ == "__main__":
    main()
