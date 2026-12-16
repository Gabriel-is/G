---
name: port-package
description: Port an R package (or one function) to g so it runs natively instead of through the GNU R fallback. Use when g reports "not ported yet" for a package function, or when asked to port a CRAN/Bioconductor package to g.
---

# Port a package to g

g runs unported code under GNU R. This skill moves a package onto g's
native engine, verifies it matches GNU R exactly, and publishes the port so
nobody has to do it again.

## 0. Check the registry first

Look in `registry/<pkg>/` (and the shared registry index) for an existing
port of the same upstream version. If one exists and verifies, stop.

## 1. Check the license

Read the package's DESCRIPTION `License:` field.

- MIT, BSD, Apache-2.0, GPL-3, LGPL, AGPL-3: OK. Keep the original
  copyright notice in `registry/<pkg>/NOTICE`.
- GPL-2-only (`GPL-2`, not `GPL (>= 2)`): **stop**. It can't be combined
  with AGPL-3.0. Leave it on the fallback bridge and record why in the
  registry index.
- Anything else (custom, non-commercial, unclear): stop and ask.

## 2. Scope the port

Port what users hit, not the whole package. Start from the fallback log
(the function names that triggered `NotPorted`) and include whatever they
call. List the functions in `registry/<pkg>/PORT.md` with their status.

Classify each function:

| Kind | Approach |
|---|---|
| Pure R over vectors/data frames | Translate to g builtins / Polars expressions |
| R calling base/stats functions g has | Translate; reuse g builtins |
| Rcpp / C++ | Port to Rust; keep the algorithm, not the R C API |
| `.Call` with SEXP manipulation | Rewrite in Rust against g's value types |
| Fortran numerics (LAPACK etc.) | Call the same library from Rust (faer/ndarray-linalg) |
| Heavy metaprogramming (`eval`, `sys.call`, env hacks) | Leave on the bridge unless it's essential |

## 3. Port

- Keep R's semantics, not the engine's: NA propagation, recycling, integer
  vs double, factor levels, sort order (C locale), half-to-even rounding.
- Match error and warning messages where tests check them.
- One function at a time; run its tests before moving on.

## 4. Verify (gate — nothing publishes without this)

1. The package's own tests (`tests/testthat/`) run under g and pass.
2. Generate differential cases: for each ported function, at least 20 random
   inputs covering NAs, empty vectors, length-1 recycling, ties, Unicode and
   extreme values. Add them to `registry/<pkg>/cases/` and run
   `python3 harness/difftest.py "registry/<pkg>/cases/*.R"`.
3. Every case must PASS (not FALLBACK) for the functions claimed as ported.
4. Benchmark the top 3 functions against GNU R; record results in PORT.md.
   A port that's slower than R is a bug unless PORT.md explains why.

## 5. Publish

Write `registry/<pkg>/manifest.toml`:

```toml
package = "<pkg>"
upstream_version = "<x.y.z>"
license = "<SPDX>"
ported = ["fn_a", "fn_b"]
bridged = ["fn_c"]          # still runs under GNU R
verified_with_r = "<R version>"
cases = <count>
```

Open a PR against the registry. Reviewers check the manifest, the license
and the harness output.

## 6. Keep it current

When CRAN publishes a new version of `<pkg>`, re-run steps 3–5 against the
new source. If verification fails, mark the affected functions `bridged`
until fixed so users fall back to GNU R instead of getting wrong answers.
