# M1 — everyday dplyr: design note

Status: in progress (2026-12-16). Bites land as stacked PRs,
each on the previous one; none merged to main.

## Scope (from PLAN.md)

joins, `across()`, `slice_*`, `n()` in more places, `row_number()`, `.by =`,
summaries that reference earlier summaries, `group_by` on expressions,
factors as Categorical, Dates/POSIXct, lubridate basics.

## Oracle without GNU R

GNU R was not installed on the machine that built this part of M1. Each
bite still gets a differential case in `tests/cases/`, written so it runs
unchanged under GNU R + dplyr (CI runs them against R). Every new case
also gets a **golden file** `tests/expected/<case>.csv`, worked out by hand on small
purpose-built data (`tests/data/shop.csv`, `tests/data/regions.csv`, ...)
so each cell can be checked by eye. Expected outputs were worked out by
hand, not produced by g.

`harness/difftest.py` now has three modes:

- R present: compare g against GNU R (as before). If a golden file exists,
  also compare R against it, so the hand-worked answers get confirmed (or
  caught) the first time someone runs the suite with R.
- R absent: compare g against the golden file. Cases without one are
  reported as `NO-ORACLE` (not a failure, not a pass).
- `--golden-only`: skip R even when present.

Assumption: hand-worked goldens are the stand-in oracle until R runs them.
The first CI run (or any run with R) is the real check; any `GOLDEN-WRONG`
it reports means my expected output was wrong, not g.

## Who builds what

The g owner session is restructuring `src/eval/` (split, error taxonomy,
fuzzer, CI). To stay out of its way, this M1 work only adds **new modules**
with a one-line dispatch hook each, plus tests, harness and bench. Features
that live inside the existing verbs or `Mask` (`.by`, `row_number()`,
summaries that refer to earlier summaries, `group_by` on expressions,
`across()`, Dates, factors) get **spec cases with golden files** now and
are left for the owner to implement; the semantics below say what the
goldens assume.

## Bites (stacked PRs, in order)

1. **golden harness + M1 corpus** — harness golden mode; cases 20-26 for
   `.by`, `row_number()`, earlier-summary references, `group_by(expr)`,
   `across()`. They report FALLBACK / PARSE-GAP today: that's the to-do
   list, and CI (which has GNU R) checks every golden.
2. **joins** (`src/eval/join.rs`) — `left_join`, `inner_join`,
   `right_join`, `full_join`, `semi_join`, `anti_join`; `by = "k"`,
   `by = c("a" = "b")`, `by = c(k1, k2)` strings, `join_by(a == b, k)`;
   natural join when `by` is missing; `suffix =`. Row order matches dplyr:
   x order, then matches in y order; full join appends unmatched y rows in
   y order; right join = matched rows in x order, then unmatched y rows.
   NA keys match each other (dplyr's default `na_matches = "na"`). Grouped
   x keeps its groups.
3. **slice family** (`src/eval/slice.rs`) — `slice_head`/`slice_tail`
   (`n =`, `prop =`), grouped and ungrouped; `slice_min`/`slice_max`
   (`order_by`, `n =`, `with_ties =`, NA never selected); `slice(i)` with
   positive, negative and range positions. Grouped results come out in
   group-key order (dplyr reorders rows by group).
4. **tidyr pivots** (`src/eval/tidyr.rs`) — `pivot_longer(cols,
   names_to, values_to)` and `pivot_wider(names_from, values_from,
   values_fill)`; row and column order as tidyr.
5. **bench methodology** (`bench/README.md`, join benchmark) — what is
   timed, how, on what, and what the numbers do and don't claim.

## Semantics decided (and why)

| R behavior | g implementation |
|---|---|
| (owner) `summarise(.by = g)` keeps groups in first-appearance order, ungrouped result | `group_by(..).agg` with `maintain_order(true)`, no sort |
| (owner) `mutate(.by = g)` doesn't leave the frame grouped | window over keys, groups untouched |
| (owner) `row_number()` is 1..n per group | `int_range(0, len) + 1` over groups |
| (owner) `row_number(x)` ranks NA as NA | `rank(Ordinal)` masked where x is NA |
| joins keep x row order, then y-match order | Polars `maintain_order = LeftRight` |
| join NA keys match | `nulls_equal = true` |
| `slice_max(n = 1)` keeps ties | rank("min") filter, not head |
| (owner) `wday()` is 1 = Sunday | Polars weekday (1 = Monday) mod 7 + 1 |
| (owner) Date minus Date prints a difftime in days; write_csv writes the number | Int days as Float64 |

## Open questions (awaiting Gabe)

1. **Random numbers (`slice_sample`, `sample`, `runif`, `set.seed`).**
   - A: port R's RNG exactly (Mersenne-Twister plus R >= 3.6 "Rejection"
     sampling, and the Inversion normal generator) so seeded scripts give
     the same rows as GNU R. More work, about a day; bit-identical.
   - B: keep everything random on the fallback path forever, and say so.
   - **Recommendation: A**, later in M1 or early M3. Reproducible seeded
     scripts are common in analysis code, and falling back for one
     `slice_sample` drops the whole script to GNU R speed. Until then: B.
     (Note `set.seed` is currently a no-op in g; harmless today because
     nothing random is ported, but A is needed before anything random is.)
2. **Printing.** g prints Polars' table format, not tibble's. Scripts
   that are judged by their printed output (not by `result`) won't match.
   - A: emulate tibble's `print()` (widths, `<dbl>` headers, `# A tibble`).
   - B: keep Polars' format; only data written out is guaranteed identical.
   - **Recommendation: A** for M3 (when the language lands and printed
     output becomes the main interface); B until then.

## Not in M1 (on purpose)

POSIXct time zones beyond UTC, `fct_lump`/`fct_infreq`, rolling joins,
`join_by` inequality/overlap joins, `across()` inside `filter` (`if_any`,
`if_all`) — these fall back.
