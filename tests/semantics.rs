//! One test per row of the "Semantics to match" table in PLAN.md.
//! Each expected value is what GNU R + dplyr 1.1.4 returns.

use g::eval::{Interp, Value};
use g::parser::parse;
use polars::prelude::*;
use std::io::Write;

/// Run a script and return the data frame bound to `result`.
fn run(src: &str) -> DataFrame {
    let mut it = Interp::new();
    it.autoprint = false;
    it.run(&parse(src).expect("parse")).expect("run");
    match it.env.get("result").expect("no `result`") {
        Value::Frame(f) => f.lf.clone().collect().expect("collect"),
        _ => panic!("`result` is not a data frame"),
    }
}

/// Run a script and return the vector bound to `result`.
fn run_num(src: &str) -> Vec<Option<f64>> {
    let mut it = Interp::new();
    it.autoprint = false;
    it.run(&parse(src).expect("parse")).expect("run");
    match it.env.get("result").expect("no `result`") {
        Value::Num(v) => v.clone(),
        _ => panic!("`result` is not numeric"),
    }
}

fn nums(df: &DataFrame, col: &str) -> Vec<Option<f64>> {
    df.column(col).unwrap().cast(&DataType::Float64).unwrap().f64().unwrap().iter().collect()
}

fn strs(df: &DataFrame, col: &str) -> Vec<Option<String>> {
    df.column(col).unwrap().str().unwrap().iter().map(|o| o.map(String::from)).collect()
}

fn bools(df: &DataFrame, col: &str) -> Vec<Option<bool>> {
    df.column(col).unwrap().bool().unwrap().iter().collect()
}

/// Write a CSV to a temp file and return a `read_csv(...)` call for it.
fn csv(name: &str, body: &str) -> String {
    let path = std::env::temp_dir().join(format!("g-sem-{}-{name}.csv", std::process::id()));
    std::fs::File::create(&path).unwrap().write_all(body.as_bytes()).unwrap();
    format!("read_csv(\"{}\")", path.display())
}

const DATA: &str = "g,x,y\na,1,10\na,2,NA\nb,3,30\nb,NA,40\nc,5,50\n";

#[test]
fn read_csv_numbers_are_doubles() {
    let df = run(&format!("result <- {}", csv("dbl", DATA)));
    assert_eq!(df.column("x").unwrap().dtype(), &DataType::Float64);
}

#[test]
fn read_csv_na_and_empty_are_missing() {
    let df = run(&format!("result <- {}", csv("na", "a,b\n1,\nNA,x\n")));
    assert_eq!(nums(&df, "a"), vec![Some(1.0), None]);
    assert_eq!(strs(&df, "b"), vec![None, Some("x".into())]);
}

#[test]
fn mean_is_na_with_any_na_unless_na_rm() {
    let df = run(&format!("result <- {} |> summarise(m = mean(y), m2 = mean(y, na.rm = TRUE))", csv("mean", DATA)));
    assert_eq!(nums(&df, "m"), vec![None]);
    assert_eq!(nums(&df, "m2"), vec![Some(32.5)]);
}

#[test]
fn sum_min_max_follow_na_rm_too() {
    let df = run(&format!(
        "result <- {} |> summarise(s = sum(x), s2 = sum(x, na.rm = TRUE), mn = min(x, na.rm = TRUE), mx = max(x))",
        csv("sum", DATA)
    ));
    assert_eq!(nums(&df, "s"), vec![None]);
    assert_eq!(nums(&df, "s2"), vec![Some(11.0)]);
    assert_eq!(nums(&df, "mn"), vec![Some(1.0)]);
    assert_eq!(nums(&df, "mx"), vec![None]);
}

#[test]
fn grouped_mutate_aggregates_per_group() {
    let df = run(&format!("result <- {} |> group_by(g) |> mutate(m = mean(x, na.rm = TRUE), k = n())", csv("gm", DATA)));
    assert_eq!(nums(&df, "m"), vec![Some(1.5), Some(1.5), Some(3.0), Some(3.0), Some(5.0)]);
    assert_eq!(nums(&df, "k"), vec![Some(2.0), Some(2.0), Some(2.0), Some(2.0), Some(1.0)]);
}

#[test]
fn grouped_filter_aggregates_per_group() {
    let df = run(&format!("result <- {} |> group_by(g) |> filter(y == max(y, na.rm = TRUE))", csv("gf", DATA)));
    assert_eq!(nums(&df, "y"), vec![Some(10.0), Some(40.0), Some(50.0)]);
}

#[test]
fn summarise_sorts_by_keys_and_drops_last_group() {
    let src = csv("gs", "a,b,v\nz,2,1\nz,1,2\nm,1,3\n");
    let mut it = Interp::new();
    it.autoprint = false;
    it.run(&parse(&format!("result <- {src} |> group_by(a, b) |> summarise(t = sum(v))")).unwrap()).unwrap();
    let Value::Frame(f) = it.env.get("result").unwrap() else { panic!() };
    assert_eq!(f.groups, vec!["a".to_string()], "drops last grouping level");
    let df = f.lf.clone().collect().unwrap();
    assert_eq!(strs(&df, "a"), vec![Some("m".into()), Some("z".into()), Some("z".into())]);
    assert_eq!(nums(&df, "b"), vec![Some(1.0), Some(1.0), Some(2.0)]);
}

#[test]
fn summarise_groups_option() {
    let src = csv("gopt", "a,b,v\nz,2,1\n");
    for (opt, expect) in [("drop", vec![]), ("keep", vec!["a".to_string(), "b".to_string()])] {
        let mut it = Interp::new();
        it.autoprint = false;
        it.run(&parse(&format!("result <- {src} |> group_by(a, b) |> summarise(t = sum(v), .groups = \"{opt}\")")).unwrap()).unwrap();
        let Value::Frame(f) = it.env.get("result").unwrap() else { panic!() };
        assert_eq!(f.groups, expect, ".groups = {opt}");
    }
}

#[test]
fn arrange_puts_na_last_both_directions() {
    let src = csv("arr", "k,v\n1,2\n2,NA\n3,1\n");
    assert_eq!(nums(&run(&format!("result <- {src} |> arrange(v)")), "k"), vec![Some(3.0), Some(1.0), Some(2.0)]);
    assert_eq!(nums(&run(&format!("result <- {src} |> arrange(desc(v))")), "k"), vec![Some(1.0), Some(3.0), Some(2.0)]);
}

#[test]
fn arrange_is_stable() {
    let src = csv("stable", "k,v\n1,5\n2,5\n3,5\n4,1\n");
    assert_eq!(nums(&run(&format!("result <- {src} |> arrange(v)")), "k"), vec![Some(4.0), Some(1.0), Some(2.0), Some(3.0)]);
}

#[test]
fn arrange_uses_c_locale() {
    // dplyr >= 1.1 sorts strings in the C locale: uppercase before lowercase
    let src = csv("loc", "s\nb\nB\na\nA\n");
    assert_eq!(
        strs(&run(&format!("result <- {src} |> arrange(s)")), "s"),
        vec![Some("A".into()), Some("B".into()), Some("a".into()), Some("b".into())]
    );
}

#[test]
fn round_is_half_to_even() {
    assert_eq!(run_num("result <- round(c(0.5, 1.5, 2.5, -0.5, -1.5))"), vec![Some(0.0), Some(2.0), Some(2.0), Some(-0.0), Some(-2.0)]);
    assert_eq!(run_num("result <- round(2.675, 2)"), vec![Some(2.67)]); // 2.675 is below the midpoint in binary
}

#[test]
fn ifelse_with_na_condition_is_na() {
    let df = run(&format!("result <- {} |> mutate(z = ifelse(y > 20, \"hi\", \"lo\"))", csv("ife", DATA)));
    assert_eq!(strs(&df, "z"), vec![Some("lo".into()), None, Some("hi".into()), Some("hi".into()), Some("hi".into())]);
}

#[test]
fn case_when_treats_na_condition_as_false() {
    let df = run(&format!("result <- {} |> mutate(z = case_when(y > 20 ~ \"hi\", .default = \"other\"))", csv("cw", DATA)));
    assert_eq!(strs(&df, "z")[1], Some("other".into()));
}

#[test]
fn modulo_takes_sign_of_divisor() {
    assert_eq!(run_num("result <- c(-7, 7, -7, 7) %% c(3, 3, -3, -3)"), vec![Some(2.0), Some(1.0), Some(-1.0), Some(-2.0)]);
    assert_eq!(run_num("result <- -7 %/% 2"), vec![Some(-4.0)]);
}

#[test]
fn na_in_set_is_false() {
    let df = run(&format!("result <- {} |> mutate(z = x %in% c(1, 3))", csv("in", DATA)));
    assert_eq!(bools(&df, "z"), vec![Some(true), Some(false), Some(true), Some(false), Some(false)]);
}

#[test]
fn division_is_always_double() {
    assert_eq!(run_num("result <- 7L / 2L"), vec![Some(3.5)]);
}

#[test]
fn column_names_win_over_environment_variables() {
    let df = run(&format!("x <- 100\nresult <- {} |> filter(x > 2)", csv("mask", DATA)));
    assert_eq!(df.height(), 2, "x refers to the column, not the variable");
}

#[test]
fn environment_variables_fill_in_when_no_column_matches() {
    let df = run(&format!("cut <- 2\nresult <- {} |> filter(x > cut)", csv("env", DATA)));
    assert_eq!(df.height(), 2);
}

#[test]
fn filter_drops_rows_where_condition_is_na() {
    let df = run(&format!("result <- {} |> filter(y > 0)", csv("fna", DATA)));
    assert_eq!(df.height(), 4);
}

#[test]
fn select_keeps_grouping_columns() {
    let mut it = Interp::new();
    it.autoprint = false;
    it.run(&parse(&format!("result <- {} |> group_by(g) |> select(x)", csv("sel", DATA))).unwrap()).unwrap();
    let Value::Frame(f) = it.env.get("result").unwrap() else { panic!() };
    let names: Vec<String> = f.lf.clone().collect().unwrap().get_column_names().iter().map(|s| s.to_string()).collect();
    assert_eq!(names, vec!["g", "x"]);
}

#[test]
fn mutate_sees_columns_created_earlier_in_the_same_call() {
    let df = run(&format!("result <- {} |> mutate(a = x * 2, b = a + 1)", csv("seq", DATA)));
    assert_eq!(nums(&df, "b")[0], Some(3.0));
}

#[test]
fn unported_function_raises_not_ported() {
    let mut it = Interp::new();
    it.autoprint = false;
    let err = it.run(&parse(&format!("result <- {} |> mutate(z = weird_fn(x))", csv("np", DATA))).unwrap()).unwrap_err();
    assert!(err.downcast_ref::<g::eval::NotPorted>().is_some(), "got: {err}");
}

#[test]
fn round_matches_r_on_binary_edge_cases() {
    // values from GNU R 4.x
    assert_eq!(run_num("result <- round(c(0.125, 0.285, 1.005), 2)"), vec![Some(0.12), Some(0.28), Some(1.0)]);
    let r = |x: f64, d: i32| g::eval::r_round(x, d);
    assert_eq!(r(0.125, 2), 0.12);
    assert_eq!(r(0.285, 2), 0.28);
    assert_eq!(r(1.005, 2), 1.0);
    assert_eq!(r(0.15, 1), 0.1);
    assert_eq!(r(0.25, 1), 0.2);
    assert_eq!(r(0.35, 1), 0.3);
    assert_eq!(r(-2.5, 0), -2.0);
    assert_eq!(r(0.505, 2), 0.5);
    assert_eq!(r(2.675, 2), 2.67);
    assert_eq!(r(123.456, -1), 120.0);
}

#[test]
fn aggregates_of_nothing_match_r() {
    // R: max -Inf, min Inf, sum 0, mean NaN, median/sd/var NA (after na.rm drops everything)
    let df = run(&format!(
        "result <- {} |> summarise(mx = max(y, na.rm = TRUE), mn = min(y, na.rm = TRUE), s = sum(y, na.rm = TRUE), m = mean(y, na.rm = TRUE), md = median(y, na.rm = TRUE), sd = sd(y, na.rm = TRUE))",
        csv("empty", "y\nNA\nNA\n")
    ));
    assert_eq!(nums(&df, "mx"), vec![Some(f64::NEG_INFINITY)]);
    assert_eq!(nums(&df, "mn"), vec![Some(f64::INFINITY)]);
    assert_eq!(nums(&df, "s"), vec![Some(0.0)]);
    assert!(nums(&df, "m")[0].unwrap().is_nan());
    assert_eq!(nums(&df, "md"), vec![None]);
    assert_eq!(nums(&df, "sd"), vec![None]);
}

#[test]
fn sd_of_one_value_is_na() {
    let df = run(&format!("result <- {} |> summarise(s = sd(x))", csv("sd1", "x\n5\n")));
    assert_eq!(nums(&df, "s"), vec![None]);
}

#[test]
fn all_na_column_is_logical_and_arithmetic_gives_na() {
    let df = run(&format!("result <- {} |> mutate(z = b + 1)", csv("allna", "a,b\n1,NA\n2,NA\n")));
    assert_eq!(df.column("b").unwrap().dtype(), &DataType::Boolean);
    assert_eq!(nums(&df, "z"), vec![None, None]);
}

#[test]
fn logical_arithmetic_coerces_to_numbers() {
    let df = run(&format!("result <- {} |> mutate(t = (a > 1) + 1)", csv("lgl", "a\n1\n2\n")));
    assert_eq!(nums(&df, "t"), vec![Some(1.0), Some(2.0)]);
}

#[test]
fn nan_counts_as_missing() {
    // mean of nothing is NaN; R treats NaN as NA for is.na, comparisons and na.rm
    let src = csv("nan", "g,x,y\na,NA,1\na,NA,2\nb,1,3\n");
    let df = run(&format!(
        "result <- {src} |> group_by(g) |> mutate(m = mean(x, na.rm = TRUE), d = y - m) |> ungroup() |> mutate(isna = is.na(d), neg = d < 0)"
    ));
    assert_eq!(bools(&df, "isna"), vec![Some(true), Some(true), Some(false)]);
    assert_eq!(bools(&df, "neg"), vec![None, None, Some(false)]);
    let df = run(&format!("result <- {src} |> group_by(g) |> mutate(m = mean(x, na.rm = TRUE)) |> ungroup() |> summarise(s = sum(m, na.rm = TRUE))"));
    assert_eq!(nums(&df, "s"), vec![Some(1.0)]);
}

#[test]
fn min_max_work_on_text() {
    let df = run(&format!("result <- {} |> summarise(lo = min(s), hi = max(s))", csv("txt", "s\nb\nA\nc\n")));
    assert_eq!(strs(&df, "lo"), vec![Some("A".into())]);
    assert_eq!(strs(&df, "hi"), vec![Some("c".into())]);
}

#[test]
fn arrange_puts_nan_last_like_na() {
    let src = csv("nansort", "k,x\n1,NA\n2,5\n3,7\n");
    let df = run(&format!("result <- {src} |> group_by(k) |> mutate(m = mean(x, na.rm = TRUE)) |> ungroup() |> arrange(desc(m))"));
    assert_eq!(nums(&df, "k"), vec![Some(3.0), Some(2.0), Some(1.0)]);
}

#[test]
fn summarise_by_keeps_first_appearance_order_and_ungroups() {
    let src = csv("byord", "g,v\nz,1\na,2\nz,3\n");
    let mut it = Interp::new();
    it.autoprint = false;
    it.run(&parse(&format!("result <- {src} |> summarise(t = sum(v), .by = g)")).unwrap()).unwrap();
    let Value::Frame(f) = it.env.get("result").unwrap() else { panic!() };
    assert!(f.groups.is_empty());
    let df = f.lf.clone().collect().unwrap();
    assert_eq!(strs(&df, "g"), vec![Some("z".into()), Some("a".into())]);
    assert_eq!(nums(&df, "t"), vec![Some(4.0), Some(2.0)]);
}

#[test]
fn by_on_grouped_data_is_an_error() {
    let mut it = Interp::new();
    it.autoprint = false;
    let err = it
        .run(&parse(&format!("result <- {} |> group_by(g) |> mutate(z = 1, .by = g)", csv("bygr", DATA))).unwrap())
        .unwrap_err();
    assert!(err.to_string().contains("grouped"), "{err}");
}

#[test]
fn filter_rejects_named_inputs() {
    let mut it = Interp::new();
    it.autoprint = false;
    let err = it.run(&parse(&format!("result <- {} |> filter(x = 1)", csv("fnamed", DATA))).unwrap()).unwrap_err();
    assert!(err.to_string().contains("named input"), "{err}");
}

#[test]
fn across_names_columns_like_dplyr() {
    let df = run(&format!(
        "result <- {} |> summarise(across(c(x, y), list(lo = \\(v) min(v, na.rm = TRUE), ~ max(.x, na.rm = TRUE))), across(x, mean, .names = \"avg_{{.col}}\"))",
        csv("acr", DATA)
    ));
    let names: Vec<String> = df.get_column_names().iter().map(|s| s.to_string()).collect();
    assert_eq!(names, vec!["x_lo", "x_2", "y_lo", "y_2", "avg_x"]);
}

#[test]
fn across_skips_grouping_columns() {
    let df = run(&format!("result <- {} |> group_by(g) |> summarise(across(everything(), \\(v) sum(v, na.rm = TRUE)))", csv("acrg", DATA)));
    let names: Vec<String> = df.get_column_names().iter().map(|s| s.to_string()).collect();
    assert_eq!(names, vec!["g", "x", "y"]);
}

#[test]
fn ranks_keep_na_and_break_ties_by_position() {
    let df = run(&format!("result <- {} |> mutate(rn = row_number(k), mr = min_rank(k), dr = dense_rank(desc(k)))", csv("rk", "k\n2\nNA\n1\n2\n")));
    assert_eq!(nums(&df, "rn"), vec![Some(2.0), None, Some(1.0), Some(3.0)]);
    assert_eq!(nums(&df, "mr"), vec![Some(2.0), None, Some(1.0), Some(2.0)]);
    assert_eq!(nums(&df, "dr"), vec![Some(1.0), None, Some(2.0), Some(1.0)]);
}

#[test]
fn summaries_can_use_earlier_summaries() {
    let df = run(&format!(
        "result <- {} |> group_by(g) |> summarise(t = sum(x, na.rm = TRUE), k = n(), avg = t / k, top = max(avg), tag = paste(k, \"rows\"))",
        csv("chain", DATA)
    ));
    let names: Vec<String> = df.get_column_names().iter().map(|s| s.to_string()).collect();
    assert_eq!(names, vec!["g", "t", "k", "avg", "top", "tag"]);
    assert_eq!(nums(&df, "avg"), vec![Some(1.5), Some(1.5), Some(5.0)]);
    assert_eq!(nums(&df, "top"), nums(&df, "avg"), "max() of a per-group summary is that summary");
    assert_eq!(strs(&df, "tag")[0], Some("2 rows".into()));
}

#[test]
fn summarise_expression_without_aggregate_falls_back() {
    // R returns one row per input row here (deprecated); g leaves it to R
    let mut it = Interp::new();
    it.autoprint = false;
    let err = it.run(&parse(&format!("result <- {} |> group_by(g) |> summarise(z = x + 1)", csv("multi", DATA))).unwrap()).unwrap_err();
    assert!(err.downcast_ref::<g::eval::NotPorted>().is_some(), "{err}");
}

#[test]
fn group_by_computed_column() {
    let df = run(&format!("result <- {} |> group_by(big = x > 2) |> summarise(n = n())", csv("gbc", DATA)));
    assert_eq!(bools(&df, "big"), vec![Some(false), Some(true), None]);
    assert_eq!(nums(&df, "n"), vec![Some(2.0), Some(2.0), Some(1.0)]);
}

const DATES: &str = "k,d\n1,2024-02-28\n2,NA\n3,2023-12-31\n4,2024-03-01\n";

#[test]
fn iso_dates_read_as_dates_and_compare_with_literals() {
    let df = run(&format!("cut <- as.Date(\"2024-01-01\")\nresult <- {} |> filter(d > cut, d < \"2024-03-01\")", csv("dt1", DATES)));
    assert_eq!(nums(&df, "k"), vec![Some(1.0)]);
}

#[test]
fn date_arithmetic_matches_r() {
    let df = run(&format!(
        "result <- {} |> mutate(nxt = d + 1, back = d - 30, gap = as.numeric(as.Date(\"2024-03-01\") - d), days = as.numeric(d))",
        csv("dt2", DATES)
    ));
    assert_eq!(df.column("nxt").unwrap().dtype(), &DataType::Date);
    assert_eq!(nums(&df, "gap"), vec![Some(2.0), None, Some(61.0), Some(0.0)]); // 2024 is a leap year
    assert_eq!(nums(&df, "days")[0], Some(19_781.0));
}

#[test]
fn lubridate_parts() {
    // 2024-02-28 is a Wednesday: lubridate wday() = 4 (Sunday = 1)
    let df = run(&format!(
        "result <- {} |> mutate(y = year(d), m = month(d), dd = day(d), w = wday(d), q = quarter(d), j = yday(d), f = format(d, \"%Y/%m\"))",
        csv("dt3", DATES)
    ));
    assert_eq!(nums(&df, "w"), vec![Some(4.0), None, Some(1.0), Some(6.0)]);
    assert_eq!(nums(&df, "q"), vec![Some(1.0), None, Some(4.0), Some(1.0)]);
    assert_eq!(nums(&df, "j"), vec![Some(59.0), None, Some(365.0), Some(61.0)]);
    assert_eq!(strs(&df, "f")[0], Some("2024/02".into()));
}

#[test]
fn min_max_keep_the_date_type() {
    let df = run(&format!("result <- {} |> summarise(a = min(d, na.rm = TRUE), b = max(d))", csv("dt4", DATES)));
    assert_eq!(df.column("a").unwrap().dtype(), &DataType::Date);
    assert_eq!(df.column("b").unwrap().null_count(), 1, "max() without na.rm is NA");
}

#[test]
fn invalid_date_literal_is_an_error_but_ymd_gives_na() {
    let mut it = Interp::new();
    it.autoprint = false;
    assert!(it.run(&parse(&format!("result <- {} |> filter(d > as.Date(\"nope\"))", csv("dt5", DATES))).unwrap()).is_err());
    let df = run(&format!("result <- {} |> mutate(z = ymd(\"2023-02-30\"))", csv("dt6", DATES)));
    assert_eq!(df.column("z").unwrap().null_count(), 4);
}

#[test]
fn plain_string_comparisons_are_not_parsed_as_dates() {
    let df = run(&format!("result <- {} |> filter(g == \"a\")", csv("strcmp", DATA)));
    assert_eq!(df.height(), 2);
}

#[test]
fn nan_propagates_through_aggregates_without_na_rm() {
    let src = csv("nanagg", "g,x,y\na,NA,1\nb,1,2\nb,2,NA\n");
    let df = run(&format!(
        "result <- {src} |> group_by(g) |> mutate(m = mean(x, na.rm = TRUE)) |> ungroup() |> summarise(lo = min(m), hi = max(m, na.rm = TRUE))"
    ));
    assert!(nums(&df, "lo")[0].unwrap().is_nan());
    assert_eq!(nums(&df, "hi"), vec![Some(1.5)]);
}

#[test]
fn factor_levels_drive_order_and_values_outside_become_na() {
    let src = csv("fct", "k,s\n1,b\n2,a\n3,z\n4,c\n5,NA\n");
    let df = run(&format!("result <- {src} |> mutate(f = factor(s, levels = c(\"c\", \"a\", \"b\")), code = as.integer(f)) |> arrange(f)"));
    assert_eq!(nums(&df, "k"), vec![Some(4.0), Some(2.0), Some(1.0), Some(3.0), Some(5.0)]);
    assert_eq!(nums(&df, "code"), vec![Some(1.0), Some(2.0), Some(3.0), None, None]);
}

#[test]
fn factor_without_levels_uses_sorted_unique_values() {
    let df = run(&format!("result <- {} |> mutate(f = factor(s), code = as.integer(f))", csv("fct2", "s\nb\nA\na\nb\n")));
    // C locale: "A" < "a" < "b"
    assert_eq!(nums(&df, "code"), vec![Some(3.0), Some(1.0), Some(2.0), Some(3.0)]);
}

#[test]
fn ordering_comparisons_on_factors_are_na() {
    let df = run(&format!("result <- {} |> mutate(f = factor(s, levels = c(\"a\", \"b\")), z = f < \"b\")", csv("fct3", "s\na\nb\n")));
    assert_eq!(bools(&df, "z"), vec![None, None]);
}

#[test]
fn duplicated_levels_are_an_error() {
    let mut it = Interp::new();
    it.autoprint = false;
    let src = format!("result <- {} |> mutate(f = factor(s, levels = c(\"a\", \"a\")))", csv("fct4", "s\na\n"));
    assert!(it.run(&parse(&src).unwrap()).unwrap_err().to_string().contains("duplicated"));
}

#[test]
fn readr_date_guess_rules() {
    // readr: YYYY-MM-DD makes a date column even if a value is impossible (that value is NA)
    let df = run(&format!("result <- {}", csv("baddate", "a,b\n1,2024-13-45\n2,2024-01-02\n")));
    assert_eq!(df.column("b").unwrap().dtype(), &DataType::Date);
    assert_eq!(df.column("b").unwrap().null_count(), 1);
    // ...but 2024-1-2 is just text
    let df = run(&format!("result <- {}", csv("notdate", "a,b\n1,2024-1-2\n")));
    assert_eq!(df.column("b").unwrap().dtype(), &DataType::String);
}

const TXT: &str = "s\nabcdef\nNA\nab\n";

#[test]
fn str_sub_positions_match_stringr() {
    let df = run(&format!("result <- {} |> mutate(a = str_sub(s, -3, -2), b = str_sub(s, 5, 10))", csv("ss", TXT)));
    assert_eq!(strs(&df, "a"), vec![Some("de".into()), None, Some("a".into())]);
    assert_eq!(strs(&df, "b"), vec![Some("ef".into()), None, Some("".into())]);
}

#[test]
fn replacement_backrefs_and_dollars() {
    let df = run(&format!(
        "result <- {} |> mutate(d = str_replace(s, \"(\\\\d+)-(\\\\d+)-(\\\\d+)\", \"\\\\3/\\\\2/\\\\1\"), m = str_replace(\"a.b\", \"\\\\.\", \"$\"))",
        csv("rep", "s\n2024-01-05\n")
    ));
    assert_eq!(strs(&df, "d"), vec![Some("05/01/2024".into())]);
    assert_eq!(strs(&df, "m"), vec![Some("a$b".into())]);
}

#[test]
fn str_c_propagates_na_but_grepl_does_not() {
    let df = run(&format!("result <- {} |> mutate(c = str_c(\"x\", s), g = grepl(\"a\", s), d = str_detect(s, \"a\"))", csv("na_s", TXT)));
    assert_eq!(strs(&df, "c")[1], None);
    assert_eq!(bools(&df, "g")[1], Some(false));
    assert_eq!(bools(&df, "d")[1], None);
}

#[test]
fn numbers_become_strings_like_as_character() {
    let df = run(&format!("result <- {} |> mutate(p = paste(x, 2.5), q = str_c(\"#\", x), r = as.character(x))", csv("num_s", "x\n2\n1000000\n")));
    assert_eq!(strs(&df, "p"), vec![Some("2 2.5".into()), Some("1e+06 2.5".into())]); // R: as.character(1e6) is "1e+06"
    assert_eq!(strs(&df, "q")[0], Some("#2".into()));
    assert_eq!(strs(&df, "r")[1], Some("1e+06".into()));
}

#[test]
fn icu_only_regex_falls_back() {
    let mut it = Interp::new();
    it.autoprint = false;
    let err = it.run(&parse(&format!("result <- {} |> mutate(z = str_detect(s, \"a(?=b)\"))", csv("look", TXT))).unwrap()).unwrap_err();
    assert!(err.downcast_ref::<g::eval::NotPorted>().is_some(), "{err}");
}
