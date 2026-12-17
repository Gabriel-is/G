#!/usr/bin/env python3
"""Time bench scripts under g and (when installed) GNU R.

Usage: python3 bench/run.py [--runs 5] [--g target/release/g] [script.R ...]

Each script must write its answer to bench/out.csv. Every run is end to end
(process start, CSV read, compute, CSV write), timed with a wall clock.
The first run of each engine is a warm-up and is not counted. Reports the
median and min of the rest, and checks g's output matches R's (or, with
no R, just reports g). See bench/README.md for what the numbers mean.
"""
import os, platform, shutil, statistics, subprocess, sys, time

args = sys.argv[1:]
runs, G = 5, "target/release/g"
if "--runs" in args:
    i = args.index("--runs"); runs = int(args[i + 1]); del args[i:i + 2]
if "--g" in args:
    i = args.index("--g"); G = args[i + 1]; del args[i:i + 2]
scripts = args or ["bench/groupby.R", "bench/join.R"]
have_r = shutil.which("Rscript") is not None

def time_runs(cmd):
    out = []
    for i in range(runs + 1):
        t = time.perf_counter()
        p = subprocess.run(cmd, capture_output=True, text=True)
        dt = time.perf_counter() - t
        if p.returncode != 0:
            sys.exit(f"{' '.join(cmd)} failed:\n{p.stderr}")
        if i > 0:
            out.append(dt)
    return out

print(f"machine: {platform.machine()} {platform.system()} {platform.release()}, {os.cpu_count()} cpus")
print(f"runs per engine: {runs} (+1 warm-up), end to end incl. CSV read/write\n")
print(f"{'script':18} {'engine':6} {'median s':>9} {'min s':>7}  output")
for s in scripts:
    rows = []
    if have_r:
        rt = time_runs(["Rscript", s])
        os.replace("bench/out.csv", "bench/r_out.csv")
        rows.append(("R", rt))
    gt = time_runs([G, "--no-fallback", s])
    rows.append(("g", gt))
    same = "n/a (no GNU R)"
    if have_r:
        p = subprocess.run([sys.executable, "bench/compare.py", "bench/r_out.csv", "bench/out.csv"], capture_output=True, text=True)
        same = p.stdout.strip()
    for eng, t in rows:
        print(f"{os.path.basename(s):18} {eng:6} {statistics.median(t):9.3f} {min(t):7.3f}  {same if eng == 'g' else ''}")
    if have_r:
        print(f"{'':18} speedup (median R / median g): {statistics.median(rows[0][1]) / statistics.median(gt):.1f}x")
