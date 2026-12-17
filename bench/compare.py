#!/usr/bin/env python3
"""Compare two CSVs the way harness/difftest.py does (NA-aware, 1e-9 tolerance).
Usage: python3 bench/compare.py a.csv b.csv   -> prints identical / DIFFERENT"""
import csv, math, sys

def same(a, b):
    if a in ("NA", "") or b in ("NA", ""):
        return a in ("NA", "") and b in ("NA", "")
    if a == b:
        return True
    try:
        return math.isclose(float(a), float(b), rel_tol=1e-9, abs_tol=1e-9)
    except ValueError:
        return False

x = list(csv.reader(open(sys.argv[1])))
y = list(csv.reader(open(sys.argv[2])))
ok = len(x) == len(y) and x[:1] == y[:1] and all(
    len(r) == len(s) and all(same(a, b) for a, b in zip(r, s)) for r, s in zip(x[1:], y[1:])
)
print("identical" if ok else "DIFFERENT (check)")
sys.exit(0 if ok else 1)
