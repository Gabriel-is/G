# g

R and tidyverse syntax on a fast columnar engine. Write the same
`read_csv() |> filter() |> group_by() |> summarise()` code you already
know; g compiles it to a lazy Polars query plan instead of interpreting it
with GNU R.

Anything g hasn't ported yet runs under GNU R automatically, so every
script gets an answer, natively or through the fallback.

```bash
cargo build --release
./target/release/g script.R              # falls back to Rscript when needed
./target/release/g --no-fallback script.R  # exit code 3 = not ported yet
```

## Status (M0 + early M1)

Native: `read_csv`, `filter`, `mutate`, `transmute`, `select` (with
`starts_with`/`ends_with`/`contains`/`everything`, `-col`, `a:b`), `rename`,
`group_by`, `ungroup`, `summarise`, `arrange`/`desc`, `count`, `distinct`,
`head`/`slice_head`, `pull`, `write_csv`; `.by =`; `across()` with
`where()`, lambdas and formulas; Dates with `as.Date`, `ymd`, `year`,
`month`, `day`, `wday`, `yday`, `quarter`, `format` and date arithmetic;
factors with `factor()`, `fct_rev`, `fct_relevel`; stringr's common verbs; `mean sum min max median sd var
n n_distinct first last cumsum lag lead is.na abs sqrt exp log round
as.numeric as.integer as.character toupper tolower nchar paste paste0
ifelse if_else case_when row_number min_rank dense_rank %in%`; `|>` and `%>%`.

Differential tests vs GNU R + dplyr 1.1.4: 57 cases, 56 native PASS, 1
FALLBACK (user-defined function), 0 FAIL.

Benchmark (`bench/groupby.R`: filter, group by 2 keys, 3 aggregates, sort,
3M rows, 2 CPU cores, end to end including CSV read and write):
GNU R + dplyr 4.1 s, g 0.67 s, identical output. Against data.table, DuckDB and Polars see bench/README.md.

## Testing

CI (GitHub Actions, ubuntu-latest) runs unit tests, the differential suite
against pinned R 4.3.3 / dplyr 1.1.4 / readr 2.1.5, and the benchmark on
every PR into main.

```bash
cargo test --release                   # unit tests: parser, R semantics, proptest
python3 harness/difftest.py            # differential vs GNU R; needs Rscript + dplyr + readr
python3 bench/make_data.py && ./target/release/g bench/groupby.R
```

See [PLAN.md](PLAN.md) for the roadmap and
[skills/port-package/SKILL.md](skills/port-package/SKILL.md) for on-demand
package porting.

## License

AGPL-3.0-only. See [LICENSE](LICENSE).
