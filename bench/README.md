# Benchmarks: methodology

The point of g is "same script, same answer, faster". A speed number only
counts if the answer is identical, so every benchmark here checks g's
output against GNU R's before reporting a time.

## What's timed

| script | data | what it exercises |
|---|---|---|
| `groupby.R` | `big.csv`, 3M rows (`make_data.py`) | filter, 2-key group-by, 3 aggregates, sort |
| `join.R` | `facts.csv` 2M rows + `dims.csv` 100k rows (`make_join_data.py`) | left join with ~5% misses, NA filter, group-by, weighted sum |

Data generators are seeded, so every machine times the same rows.

## How

`python3 bench/run.py` runs each script under each engine `runs + 1`
times, throws away the first (warm-up: file cache, dynamic linking), and
reports median and min wall-clock seconds of the rest.

- **End to end.** Process start, `read_csv`, compute, `write_csv`. This is
  what a user waits for; it includes R's package loading (~0.3-0.5 s for
  dplyr + readr), which is real cost to them, not noise to subtract.
- **Same script, unmodified.** g runs the `.R` file as is, with
  `--no-fallback` so a fallback can't sneak GNU R's time into g's column.
- **Output checked.** `bench/compare.py` compares the two CSVs cell by
  cell (NA-aware, 1e-9 relative tolerance). A speedup is only reported
  next to "identical".
- **Machine stated.** CPU arch, OS and core count are printed with the
  numbers; the Polars engine is parallel, R + dplyr mostly isn't, so the
  ratio grows with cores. Quote the core count with any ratio.

## What the numbers don't claim

- Not data.table, DuckDB or polars-in-Python comparisons (yet; PLAN.md's
  db-benchmark item). g vs GNU R + dplyr is the claim, because that's the
  code g runs.
- Not small-data speed: on a 500-row script, both are dominated by process
  start and R's startup; g wins there by not loading R at all, which is a
  different (also real) effect.
- Not memory. Peak RSS isn't measured yet.
- CI's benchmark step (`.github/workflows/ci.yml`) is one cold run per
  engine on a shared runner: a trend line, not a result.

## Running

```bash
cargo build --release
python3 bench/make_data.py && python3 bench/make_join_data.py
python3 bench/run.py --runs 5
```

The generated CSVs (~100 MB together) are git-ignored; delete them when
done.

## Recorded runs

| date | machine | script | GNU R + dplyr | g | output |
|---|---|---|---|---|---|
| 2026-12-17 | arm64 macOS, 12 cores | groupby.R | not installed | 0.128 s median of 3 | not compared to R |
| 2026-12-17 | arm64 macOS, 12 cores | join.R | not installed | 0.073 s median of 3 | checked against a stdlib-Python recomputation: 50/50 groups match |

GNU R wasn't installed on that machine, so these are g-only numbers and
make no speedup claim. The M0 number in the top-level README (4.1 s vs
0.67 s on 2 cores) is the last measured R comparison.

## Against the fast alternatives

`bench/others/` holds hand-written equivalents of each script for
data.table (R), Polars (Python) and DuckDB (Python). `run.py` times them
the same way (end to end, CSV in and out) and checks each output against
dplyr's.

First run (x86_64 Linux, 2 CPUs, 3 timed runs each, median seconds):

| script | dplyr | data.table | **g** | DuckDB-py | Polars-py |
|---|---|---|---|---|---|
| groupby.R (3M rows) | 3.73 | 1.00 | **0.65** | 0.58 | 0.52 |
| join.R (2M x 100k) | 1.93 | 0.69 | **0.38** | 0.37 | 0.31 |

All outputs identical to dplyr's. g runs the unmodified dplyr script;
the others are rewritten by hand in their own APIs. The gap to Polars-py
(~20%) is g's own overhead around the same engine: integer-to-double casts
on read, the readr-style type guess on the first 1000 rows, and float
formatting on write. Closing it is a tracked perf bite.

### After the read fix and with the `dist` profile (Dec 24)

`cargo build --profile dist` with `RUSTFLAGS="-C target-cpu=x86-64-v3"`
(Polars' own Python wheels are built this way), 5 timed runs, median s:

| script | dplyr | data.table | DuckDB-py | **g** | Polars-py |
|---|---|---|---|---|---|
| groupby.R (3M rows) | 3.60 | 1.00 | 0.63 | **0.63** | 0.52 |
| join.R (2M x 100k) | 1.87 | 0.63 | 0.36 | **0.30** | 0.29 |

g now matches Polars-py on the join and DuckDB on the group-by. The
remaining group-by gap is the readr-compatible read (type guess on the
first 1000 rows, integers read as doubles). Timings on this 2-CPU box vary
by about ±15% between runs.
