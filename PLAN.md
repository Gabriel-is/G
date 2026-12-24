# g — plan

g runs R and tidyverse code on a fast columnar engine (Polars, with DuckDB
later) instead of the GNU R interpreter. The goal is that people keep the
syntax, packages and habits they already have, and scripts just run faster.

License: AGPL-3.0-only. GNU R (GPL-2 | GPL-3) is only ever called as a
separate process or linked via its GPL-3 option, both compatible with AGPL-3.0.

## Principles

1. **Always get an answer.** Anything g hasn't ported runs under GNU R
   through the fallback bridge. Users never hit a wall, only a slower path.
2. **GNU R is the oracle.** g is correct when its output matches GNU R plus
   the real packages. Every feature lands with differential tests.
3. **Port on demand.** Don't port all of CRAN. Port what people use, once,
   and share it through a registry (see `skills/port-package/SKILL.md`).
4. **The speed comes from the engine.** Verbs compile to lazy query plans,
   so filter/select pushdown, parallelism and streaming are free.

## Architecture

```
script.R ──► lexer ──► parser (R AST) ──► evaluator
                                            │
                     plain values ◄─────────┤
                                            ├──► data masking ──► Polars Expr
                     dplyr verbs  ──────────┘        (column > env var)
                                                        │
                                              LazyFrame plan ──► collect
anything not ported ──► NotPorted ──► fallback bridge ──► Rscript
```

- `src/lexer.rs`, `src/parser.rs`: Pratt parser following R's precedence
  table (`?Syntax`). Native `|>` and magrittr `%>%` both become calls.
- `src/eval/`: `mod.rs` (interpreter core), `value.rs` (R values, frames,
  printing), `verbs.rs` (dplyr verbs), `select.rs` (tidyselect), `mask.rs`
  (the translator that implements data masking and R's NA rules).
- `src/error.rs`: error kinds and exit codes. NotPorted (3) and ParseError
  (4) fall back to GNU R; a panic (101) falls back with a bug notice; any
  other error is a real runtime error (1) and does not fall back.
- `src/main.rs`: CLI, panic guard and fallback bridge.

## Semantics to match (and how)

| R behavior | g implementation |
|---|---|
| readr reads every number as a double | integer columns cast to Float64 on read |
| `mean(x)` is NA if any NA, unless `na.rm = TRUE` | `when(null_count > 0).then(NA)` |
| grouped `mutate`/`filter` aggregates per group | aggregates become `.over(groups)` windows |
| `summarise` sorts by group keys, drops last group | group_by + stable sort, groups trimmed |
| `arrange` puts NA last both ways, stable, C locale | `nulls_last`, `maintain_order` |
| `round()` picks the nearer double candidate, exact ties to even (R 4 `fround.c`) | `r_round` port |
| `ifelse(NA, a, b)` is NA | explicit null branch |
| `%%` takes the sign of the divisor | `a - b * floor(a / b)` |
| `NA %in% x` is FALSE | `is_in(...).fill_null(false)` |
| `summarise(.by =)` keeps first-appearance order and ungroups | `group_by_stable`, no sort |
| `row_number(x)` breaks ties by position; ranks keep NA | `rank(Ordinal / Min / Dense)` |
| `across()` skips grouping columns; names `{.col}` or `{.col}_{.fn}` | expanded before translation |
| aggregate of nothing: max -Inf, min Inf, sum 0, mean NaN, median/sd/var NA | `when(count == 0)` fixed values |
| NaN counts as missing for `is.na`, comparisons, `na.rm` and sort order | `fill_nan(NA)` on numeric operands |
| readr reads an all-NA column (first 1000 rows) as logical | cast to Boolean on read |
| logical in arithmetic is 0/1 | arithmetic casts to Float64 |
| without `na.rm`, NaN in the input makes min/max/... NaN | `when(is_nan.any)` |
| Date − Date is days; Date ± n is a Date; `"2024-01-01"` compared with a Date is a date | static Date typing in the translator |
| `wday()` counts Sunday as 1 | `weekday % 7 + 1` |
| factors sort and group in level order; values outside the levels are NA; default levels are sorted unique values | Polars Enum; level codes for sorting; labels for multi-key group-by |
| `<` on an unordered factor is NA (with a warning) | `lit(NA)` |
| `as.character(1e6)` is `"1e+06"`: 15 significant digits, scientific when not wider | `r_num_to_string` port |
| stringr replacements use `\\1`; `grepl(NA)` is FALSE but `str_detect(NA)` is NA | replacement translation; per-function NA rules |
| `min()`/`max()` of no dates is Inf/−Inf (a Date) | sentinel days, written as `Inf` |
| readr writes Inf as `Inf`, NaN as `NA` | write_csv formats floats |

## Milestones

- **M0 — first slice (done, 8/9 native PASS, ~6x faster on a 3M-row group-by):** read_csv, filter, mutate, transmute, select
  (with tidyselect helpers), rename, group_by, ungroup, summarise, arrange,
  count, distinct, head/slice_head, pull, write_csv; common scalar and
  aggregate functions; case_when, if_else, paste, %in%; fallback bridge;
  differential harness.
- **M1 — everyday dplyr (in progress):** done: `.by =` (filter, mutate,
  summarise), `across()` (tidyselect incl. `where()`, functions, `\(x)`
  lambdas, `~ .x` formulas, `list()` of functions, `.names`),
  `row_number()`, `min_rank()`, `dense_rank()`, summaries that use earlier
  summaries, `group_by(name = expr)`, Dates (ISO dates on read, `as.Date`,
  `ymd`, date arithmetic and comparisons, `year/month/day/wday/yday/
  quarter`, `format`), factors (`factor()` with or without levels, codes,
  level-order sorting and grouping, `fct_rev`, `fct_relevel`). To do: joins (`left_join`,
  `inner_join`, `anti_join`…), `slice_*`, `n()` in more places,
  POSIXct date-times, `floor_date`, `make_date`, more forcats
  (`fct_infreq`, `fct_lump`), ordered factors.
- **M2 — tidyr + readr + stringr (in progress):** done: stringr's common
  verbs (`str_detect/starts/ends/extract/replace(_all)/count/length/sub/
  pad/trim/squish/c/to_upper/to_lower`, base `grepl/sub/gsub/substr/
  trimws`, `coalesce`), R's `as.character()` number formatting, readr-style
  date guessing. To do: `separate`, `unnest`, `read_csv(col_types =)`,
  date-times, ICU-only regex (lookaround, backrefs in patterns).
- **M3 — the language:** user functions and closures, `if/else`, `for`,
  `lapply/sapply/map`, lists, environments, lazy arguments (promises),
  `{{ }}` and `!!` from rlang.
- **M4 — package bridge:** run unported package functions in an embedded
  GNU R worker, passing data as Arrow (zero-copy where possible). Replaces
  whole-script fallback with per-call fallback.
- **M5 — porting skill + registry:** on-demand package ports, verified and
  shared (see below).
- **M6 — ggplot2:** grammar of graphics on a Rust renderer, verified with
  vdiffr-style image snapshots.

## Testing

1. **Differential tests** (`harness/difftest.py`): every `tests/cases/*.R`
   runs under GNU R and under g. The `result` frames are compared cell by
   cell (numeric tolerance 1e-9, NA-aware). Output: PASS / FALLBACK / FAIL.
   FALLBACK is not a failure, but it is the list of what's left to port.
2. **Compatibility dashboard:** the same harness over the test suites of the
   top 500 CRAN packages by reverse dependencies. The pass rate is the
   headline number, tracked on every build.
3. **R's own regression tests** (`tests/` in R's source) once M3 lands.
4. **Fuzzing** (`harness/fuzz.py`): random dplyr pipelines over random
   frames (NAs, all-NA columns, ties, halves, Unicode), run under both and
   diffed. Disagreements are saved as standalone cases and promoted into
   `tests/cases/fz_*.R` once fixed. CI runs fixed seeds as a gate plus a
   fresh seed per run. First 1,060 cases found 5 bugs (NaN handling,
   aggregates of nothing, all-NA columns), all fixed.
5. **Benchmarks:** the DuckDB/H2O db-benchmark groupby and join queries,
   plus a collection of real analysis scripts; report g vs R vs data.table.

## Porting packages on demand

See `skills/port-package/SKILL.md`. In short: when the bridge falls back
because of package `pkg`, an agent ports `pkg`, verifies it against GNU R
with the package's own tests plus generated differential tests, checks the
license, and publishes to the shared registry. Upstream releases trigger an
automatic re-port and re-verify.
