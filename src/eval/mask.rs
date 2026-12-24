//! Data masking: translate R expressions into Polars expressions.

use super::*;

/// Translates an R expression into a Polars expression with dplyr's data
/// masking: column names win over variables in the environment.
pub struct Mask<'a> {
    pub schema: &'a Schema,
    pub env: &'a HashMap<String, Value>,
    /// Some(group keys) inside grouped mutate/filter: aggregates become windows.
    pub over: Option<Vec<Expr>>,
}

impl<'a> Mask<'a> {
    fn windowed(&self, e: Expr) -> Expr {
        match &self.over {
            // over() only fails for an empty key list, which Mask never holds
            Some(keys) if !keys.is_empty() => e.clone().over(keys.clone()).unwrap_or(e),
            _ => e,
        }
    }

    fn na_rm(&self, args: &[Arg]) -> bool {
        args.iter().any(|a| a.name.as_deref() == Some("na.rm") && matches!(a.value, A::Bool(true)))
    }

    /// Levels of a factor-valued expression, if it statically is one.
    pub fn enum_levels(&self, e: &A) -> Option<Vec<String>> {
        match e {
            A::Ident(n) => match self.schema.get(n) {
                Some(DataType::Enum(fc, _)) => Some(fc.categories().values_iter().map(String::from).collect()),
                _ => None,
            },
            A::Call { f, args } => match f.as_str() {
                "factor" => self.factor_levels_arg(args).ok().flatten(),
                "fct_rev" => {
                    let mut l = self.enum_levels(&args.first()?.value)?;
                    l.reverse();
                    Some(l)
                }
                "fct_relevel" => {
                    let l = self.enum_levels(&args.first()?.value)?;
                    let mut front: Vec<String> = Vec::new();
                    for a in &args[1..] {
                        match &a.value {
                            A::Str(s) => front.push(s.clone()),
                            A::Call { f, args } if f == "c" => {
                                for x in args {
                                    if let A::Str(s) = &x.value {
                                        front.push(s.clone())
                                    }
                                }
                            }
                            _ => return None,
                        }
                    }
                    let mut out: Vec<String> = front.iter().filter(|x| l.contains(x)).cloned().collect();
                    out.extend(l.into_iter().filter(|x| !front.contains(x)));
                    Some(out)
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// 1-based level codes of a factor expression (R's as.integer(f)).
    pub fn factor_codes(&self, e: &A) -> Result<Expr> {
        let levels = self.enum_levels(e).ok_or_else(|| anyhow!("not a factor"))?;
        let x = self.expr(e)?.cast(DataType::String);
        let mut ch: Option<ChainedThen> = None;
        let mut first: Option<Then> = None;
        for (i, l) in levels.iter().enumerate() {
            let cond = x.clone().eq(lit(l.as_str()));
            let code = lit(i as i32 + 1);
            if let Some(c) = ch.take() {
                ch = Some(c.when(cond).then(code));
            } else if let Some(t) = first.take() {
                ch = Some(t.when(cond).then(code));
            } else {
                first = Some(when(cond).then(code));
            }
        }
        let na = lit(NULL).cast(DataType::Int32);
        Ok(match (ch, first) {
            (Some(c), _) => c.otherwise(na),
            (None, Some(t)) => t.otherwise(na),
            _ => na,
        })
    }

    /// The `levels =` of a factor() call: Some(levels), None if absent.
    fn factor_levels_arg(&self, args: &[Arg]) -> Result<Option<Vec<String>>> {
        let lv = args
            .iter()
            .find(|a| a.name.as_deref() == Some("levels"))
            .or_else(|| args.iter().filter(|a| a.name.is_none()).nth(1));
        let Some(lv) = lv else { return Ok(None) };
        let strs = |v: &Value| -> Result<Vec<String>> {
            match v {
                Value::Str(x) => Ok(x.iter().flatten().cloned().collect()),
                _ => not_ported!("non-character factor levels"),
            }
        };
        let levels = match &lv.value {
            A::Str(s) => vec![s.clone()],
            A::Call { f, args } if f == "c" => {
                let mut out = Vec::new();
                for a in args {
                    match &a.value {
                        A::Str(s) => out.push(s.clone()),
                        _ => not_ported!("computed factor levels"),
                    }
                }
                out
            }
            A::Ident(n) if !self.schema.contains(n) => strs(self.env.get(n).ok_or_else(|| anyhow!("object '{n}' not found"))?)?,
            _ => not_ported!("computed factor levels"),
        };
        let mut seen = std::collections::HashSet::new();
        for (i, l) in levels.iter().enumerate() {
            if !seen.insert(l) {
                bail!("factor level [{}] is duplicated", i + 1);
            }
        }
        Ok(Some(levels))
    }

    /// Best-effort static type check: does this R expression produce a Date?
    pub fn is_date(&self, e: &A) -> bool {
        match e {
            A::Ident(n) => match self.schema.get(n) {
                Some(dt) => dt == &DataType::Date,
                None => matches!(self.env.get(n), Some(Value::Date(_))),
            },
            A::Binary { op, l, r } if op == "+" => self.is_date(l) != self.is_date(r),
            A::Binary { op, l, r } if op == "-" => self.is_date(l) && !self.is_date(r),
            A::Call { f, args } => match f.as_str() {
                "as.Date" | "ymd" => true,
                "min" | "max" | "first" | "last" | "lag" | "lead" => args.first().is_some_and(|a| self.is_date(&a.value)),
                "if_else" | "ifelse" => args.get(1).is_some_and(|a| self.is_date(&a.value)),
                _ => false,
            },
            _ => false,
        }
    }

    /// Best-effort static type check: does this R expression produce numbers?
    pub(super) fn is_numeric(&self, e: &A) -> bool {
        match e {
            A::Num(_) | A::Int(_) => true,
            A::Ident(n) => match self.schema.get(n) {
                Some(dt) => dt.is_primitive_numeric(),
                None => matches!(self.env.get(n), Some(Value::Num(_))),
            },
            A::Unary { op, e } if op == "-" || op == "+" => self.is_numeric(e),
            A::Binary { op, .. } => ["+", "-", "*", "/", "^", "%%", "%/%"].contains(&op.as_str()),
            A::Call { f, args } => match f.as_str() {
                "mean" | "sum" | "min" | "max" | "median" | "sd" | "var" | "n" | "n_distinct" | "abs" | "sqrt" | "exp"
                | "log" | "round" | "as.numeric" | "as.double" | "as.integer" | "cumsum" | "nchar" | "str_length" | "str_count"
                | "row_number" | "min_rank" | "dense_rank" => true,
                "lag" | "lead" | "first" | "last" => args.first().is_some_and(|a| self.is_numeric(&a.value)),
                _ => false,
            },
            _ => false,
        }
    }

    /// A sort key for arrange(): R sorts NaN with NA (last), Polars as the largest number.
    pub fn sort_key(&self, e: &A) -> Result<Expr> {
        // factors sort by level order
        if self.enum_levels(e).is_some() {
            return self.factor_codes(e);
        }
        let x = self.expr(e)?;
        Ok(if self.is_numeric(e) { nan_as_na(x) } else { x })
    }

    fn positional(&self, args: &[Arg], i: usize) -> Result<Expr> {
        let a = args.iter().filter(|a| a.name.is_none()).nth(i).ok_or_else(|| anyhow!("missing argument {}", i + 1))?;
        self.expr(&a.value)
    }

    pub fn expr(&self, e: &A) -> Result<Expr> {
        Ok(match e {
            A::Num(n) => lit(*n),
            A::Int(n) => lit(*n as i32),
            A::Str(s) => lit(s.as_str()),
            A::Bool(b) => lit(*b),
            A::Na => lit(NULL),
            A::Ident(n) => {
                if self.schema.contains(n) {
                    col(n.as_str())
                } else if let Some(v) = self.env.get(n) {
                    value_lit(v)?
                } else {
                    bail!("object '{n}' not found");
                }
            }
            A::Unary { op, e } => {
                let x = self.expr(e)?;
                match op.as_str() {
                    "-" => lit(0.0) - x,
                    "+" => x,
                    "!" => x.not(),
                    _ => not_ported!("unary {op}"),
                }
            }
            A::Binary { op, l, r } => {
                if op == "%in%" {
                    let lhs = if self.enum_levels(l).is_some() { self.expr(l)?.cast(DataType::String) } else { self.expr(l)? };
                    let rhs = match &**r {
                        A::Ident(n) if !self.schema.contains(n) => self.env.get(n).cloned().ok_or_else(|| anyhow!("object '{n}' not found"))?,
                        A::Call { f, args } if f == "c" => concat_values(args.iter().map(|a| const_value(&a.value)).collect::<Result<Vec<_>>>()?)?,
                        other => const_value(other)?,
                    };
                    let s = value_to_series("in", &rhs)?;
                    // R: NA %in% x is FALSE unless x has NA
                    return Ok(lhs.is_in(lit(s).implode(true), true).fill_null(lit(false)));
                }
                // Dates: a string compared with a Date is read as a date, like R
                let (ld, rd) = (self.is_date(l), self.is_date(r));
                let as_date_lit = |e: &A| -> Result<Option<Expr>> {
                    Ok(match e {
                        A::Str(s) => Some(match dates::parse_date(s) {
                            Some(d) => lit(d).cast(DataType::Date),
                            None => bail!("character string is not in a standard unambiguous format"),
                        }),
                        _ => None,
                    })
                };
                let cmp = ["==", "!=", "<", ">", "<=", ">="].contains(&op.as_str());
                let mut a = match if cmp && rd { as_date_lit(l)? } else { None } {
                    Some(x) => x,
                    None => self.expr(l)?,
                };
                let mut b = match if cmp && ld { as_date_lit(r)? } else { None } {
                    Some(x) => x,
                    None => self.expr(r)?,
                };
                let (lf_, rf_) = (self.enum_levels(l).is_some(), self.enum_levels(r).is_some());
                if lf_ || rf_ {
                    if !(op == "==" || op == "!=") {
                        // R: NA with the warning "'<' not meaningful for factors"
                        return Ok(lit(NULL).cast(DataType::Boolean));
                    }
                    if lf_ {
                        a = a.cast(DataType::String);
                    }
                    if rf_ {
                        b = b.cast(DataType::String);
                    }
                }
                if (op == "+" || op == "-") && (ld || rd) {
                    let days = |e: Expr| e.cast(DataType::Int32).cast(DataType::Float64);
                    return Ok(match (ld, rd, op.as_str()) {
                        // Date - Date: a difference in days (R's difftime; written as a number)
                        (true, true, "-") => days(a) - days(b),
                        (true, true, _) => bail!("binary + is not defined for \"Date\" objects"),
                        (true, false, _) => {
                            let n = b.cast(DataType::Float64);
                            let v = if op == "+" { days(a) + n } else { days(a) - n };
                            v.floor().cast(DataType::Int32).cast(DataType::Date)
                        }
                        (false, true, "+") => (a.cast(DataType::Float64) + days(b)).floor().cast(DataType::Int32).cast(DataType::Date),
                        _ => bail!("can only subtract from \"Date\" objects"),
                    });
                }
                if ["==", "!=", "<", ">", "<=", ">="].contains(&op.as_str()) && (self.is_numeric(l) || self.is_numeric(r)) {
                    // R: comparisons with NaN are NA (Polars orders NaN as a value)
                    a = nan_as_na(a);
                    b = nan_as_na(b);
                }
                match op.as_str() {
                    // R coerces logical operands to numbers; results are doubles
                    "+" => a.cast(DataType::Float64) + b.cast(DataType::Float64),
                    "-" => a.cast(DataType::Float64) - b.cast(DataType::Float64),
                    "*" => a.cast(DataType::Float64) * b.cast(DataType::Float64),
                    "/" => a.cast(DataType::Float64) / b.cast(DataType::Float64),
                    "^" => a.cast(DataType::Float64).pow(b.cast(DataType::Float64)),
                    "%%" => {
                        let (a, b) = (a.cast(DataType::Float64), b.cast(DataType::Float64));
                        a.clone() - b.clone() * (a / b).floor()
                    }
                    "%/%" => (a.cast(DataType::Float64) / b.cast(DataType::Float64)).floor(),
                    "==" => a.eq(b),
                    "!=" => a.neq(b),
                    "<" => a.lt(b),
                    ">" => a.gt(b),
                    "<=" => a.lt_eq(b),
                    ">=" => a.gt_eq(b),
                    "&" | "&&" => a.and(b),
                    "|" | "||" => a.or(b),
                    _ => not_ported!("operator {op}"),
                }
            }
            A::Call { f, args } => self.call(f, args)?,
            A::Dollar { .. } => not_ported!("$ inside verbs"),
            _ => not_ported!("this expression inside verbs"),
        })
    }

    /// Aggregate honoring R's na.rm: without na.rm=TRUE any NA makes the result NA.
    /// Aggregate with R's rules: without na.rm=TRUE any NA makes the result
    /// NA; with nothing left to aggregate, R returns a fixed value
    /// (max -Inf, min Inf, sum 0, mean NaN) or NA (median, sd, var).
    fn agg(&self, x: Expr, base: Expr, na_rm: bool, empty: Option<f64>) -> Expr {
        let base = match empty {
            Some(v) => when(x.clone().count().eq(lit(0))).then(lit(v)).otherwise(base),
            None => base,
        };
        let e = if na_rm { base } else { when(x.null_count().gt(lit(0))).then(lit(NULL)).otherwise(base) };
        self.windowed(e)
    }

    fn call(&self, f: &str, args: &[Arg]) -> Result<Expr> {
        if let Some(e) = self.stringr(f, args)? {
            return Ok(e);
        }
        let na_rm = self.na_rm(args);
        Ok(match f {
            "mean" | "sum" | "median" | "sd" | "var"
                if args.iter().find(|a| a.name.is_none()).is_some_and(|a| self.is_date(&a.value)) =>
            {
                not_ported!("{f}() of Dates")
            }
            "mean" | "sum" | "min" | "max" | "median" | "sd" | "var" => {
                let raw = self.positional(args, 0)?;
                let text_extreme = (f == "min" || f == "max")
                    && args.iter().find(|a| a.name.is_none()).is_some_and(|a| match &a.value {
                        A::Str(_) => true,
                        A::Ident(n) if self.schema.get(n) == Some(&DataType::String) => true,
                        v => self.is_date(v),
                    });
                // min/max also work on text (and keep their type); everything else is numeric.
                // R: na.rm = TRUE drops NaN as well as NA.
                let x = if text_extreme {
                    raw
                } else if na_rm {
                    nan_as_na(raw)
                } else {
                    raw.cast(DataType::Float64)
                };
                let base = match f {
                    "mean" => x.clone().mean(),
                    "sum" => x.clone().sum(),
                    "min" => x.clone().min(),
                    "max" => x.clone().max(),
                    "median" => x.clone().median(),
                    "sd" => x.clone().std(1),
                    _ => x.clone().var(1),
                };
                let empty = match f {
                    "mean" => Some(f64::NAN),
                    "sum" => Some(0.0),
                    "min" => Some(f64::INFINITY),
                    "max" => Some(f64::NEG_INFINITY),
                    _ => None, // median, sd, var: NA
                };
                let base = if text_extreme { base } else { base.cast(DataType::Float64) };
                // R: without na.rm, a NaN in the input makes min/max/median/... NaN too
                let base = if !text_extreme && !na_rm {
                    when(x.clone().is_nan().any(true)).then(lit(f64::NAN)).otherwise(base)
                } else {
                    base
                };
                let empty = if text_extreme { None } else { empty };
                let date_arg = args.iter().find(|a| a.name.is_none()).is_some_and(|a| self.is_date(&a.value));
                if date_arg {
                    // R: min/max of no dates is Inf/-Inf, still a Date
                    let inf = if f == "min" { dates::DATE_INF } else { dates::DATE_NEG_INF };
                    let base = when(x.clone().count().eq(lit(0))).then(lit(inf).cast(DataType::Date)).otherwise(base);
                    return Ok(self.agg(x, base, na_rm, None));
                }
                self.agg(x.clone(), base, na_rm, empty)
            }
            "n" => self.windowed(len().cast(DataType::Int32)),
            "row_number" if args.is_empty() => {
                // 1..n (within each group): cumulative sum of a column of ones
                let any = self.schema.iter_names().next().ok_or_else(|| anyhow!("row_number() on a frame with no columns"))?;
                let ones = col(any.clone()).is_null().cast(DataType::Int32) * lit(0) + lit(1);
                self.windowed(ones.cum_sum(false))
            }
            "row_number" | "min_rank" | "dense_rank" => {
                let a = args.iter().find(|a| a.name.is_none()).ok_or_else(|| anyhow!("{f}() needs a column"))?;
                let (inner, descending) = match &a.value {
                    A::Call { f: d, args: da } if d == "desc" => {
                        (&da.first().ok_or_else(|| anyhow!("desc() needs an argument"))?.value, true)
                    }
                    v => (v, false),
                };
                let method = match f {
                    "row_number" => RankMethod::Ordinal, // ties by position, like R's ties.method = "first"
                    "min_rank" => RankMethod::Min,
                    _ => RankMethod::Dense,
                };
                let x = self.sort_key(inner)?;
                self.windowed(x.rank(RankOptions { method, descending }, None).cast(DataType::Int32))
            }
            "n_distinct" => self.windowed(self.positional(args, 0)?.n_unique().cast(DataType::Int32)),
            "first" => self.windowed(self.positional(args, 0)?.first()),
            "last" => self.windowed(self.positional(args, 0)?.last()),
            "cumsum" => self.windowed(self.positional(args, 0)?.cum_sum(false)),
            "lag" => self.windowed(self.positional(args, 0)?.shift(lit(1))),
            "lead" => self.windowed(self.positional(args, 0)?.shift(lit(-1))),
            "factor" | "fct_rev" | "fct_relevel" => {
                let levels = match self.enum_levels(&A::Call { f: f.to_string(), args: args.to_vec() }) {
                    Some(l) => l,
                    None if f == "factor" && self.factor_levels_arg(args)?.is_none() => {
                        not_ported!("factor() without levels outside mutate()/group_by()")
                    }
                    None => not_ported!("{f}() on this kind of value"),
                };
                if f == "factor" && args.iter().any(|a| a.name.as_deref().is_some_and(|n| n != "levels")) {
                    not_ported!("factor() labels/exclude/ordered arguments");
                }
                let a = args.iter().find(|a| a.name.is_none()).ok_or_else(|| anyhow!("{f}() needs an argument"))?;
                let dtype = DataType::from_frozen_categories(FrozenCategories::new(levels.iter().map(|s| s.as_str()))?);
                // values outside the levels become NA, like R
                self.expr(&a.value)?.cast(DataType::String).cast(dtype)
            }
            "levels" | "nlevels" => not_ported!("{f}() inside verbs"),
            "as.Date" | "ymd" => {
                let a = args.iter().find(|a| a.name.is_none()).ok_or_else(|| anyhow!("{f}() needs an argument"))?;
                if args.iter().any(|a| a.name.is_some()) {
                    not_ported!("{f}() with format/origin arguments");
                }
                match &a.value {
                    A::Str(s) => match dates::parse_date(s) {
                        Some(d) => lit(d).cast(DataType::Date),
                        None if f == "ymd" => lit(NULL).cast(DataType::Date),
                        None => bail!("character string is not in a standard unambiguous format"),
                    },
                    v if self.is_date(v) => self.expr(v)?,
                    v if self.schema.get(match v { A::Ident(n) => n.as_str(), _ => "" }) == Some(&DataType::String) => {
                        let fmt = if f == "ymd" { "%Y-%m-%d" } else { "%Y-%m-%d" };
                        self.expr(v)?.str().to_date(StrptimeOptions {
                            format: Some(fmt.into()),
                            strict: false,
                            exact: true,
                            cache: true,
                        })
                    }
                    _ => not_ported!("{f}() on this kind of value"),
                }
            }
            "year" | "month" | "day" | "mday" | "wday" | "yday" | "quarter" => {
                let a = args.iter().find(|a| a.name.is_none()).ok_or_else(|| anyhow!("{f}() needs an argument"))?;
                if args.iter().any(|a| a.name.is_some()) {
                    not_ported!("{f}() options (label, week_start, ...)");
                }
                if !self.is_date(&a.value) {
                    not_ported!("{f}() on a non-Date value");
                }
                let x = self.expr(&a.value)?;
                let v = match f {
                    "year" => x.dt().year(),
                    "month" => x.dt().month(),
                    "day" | "mday" => x.dt().day(),
                    // lubridate: Sunday = 1 ... Saturday = 7; Polars: Monday = 1 ... Sunday = 7
                    "wday" => x.dt().weekday().cast(DataType::Int32) % lit(7) + lit(1),
                    "yday" => x.dt().ordinal_day(),
                    _ => x.dt().quarter(),
                };
                v.cast(DataType::Float64)
            }
            "format" => {
                let a = args.iter().find(|a| a.name.is_none()).ok_or_else(|| anyhow!("format() needs an argument"))?;
                if !self.is_date(&a.value) {
                    not_ported!("format() on non-Date values");
                }
                let fmt = match args.iter().filter(|a| a.name.is_none()).nth(1).or_else(|| args.iter().find(|a| a.name.as_deref() == Some("format"))) {
                    Some(Arg { value: A::Str(s), .. }) => s.clone(),
                    Some(_) => not_ported!("format() with a computed format"),
                    None => "%Y-%m-%d".into(),
                };
                self.expr(&a.value)?.dt().strftime(&fmt)
            }
            "is.na" => {
                // R: is.na(NaN) is TRUE
                let a = args.iter().find(|a| a.name.is_none()).ok_or_else(|| anyhow!("is.na needs an argument"))?;
                let x = self.expr(&a.value)?;
                if self.is_numeric(&a.value) { nan_as_na(x).is_null() } else { x.is_null() }
            }
            "abs" => self.positional(args, 0)?.abs(),
            "sqrt" => self.positional(args, 0)?.cast(DataType::Float64).sqrt(),
            "exp" => self.positional(args, 0)?.cast(DataType::Float64).exp(),
            "log" => {
                let x = self.positional(args, 0)?.cast(DataType::Float64);
                match args.iter().filter(|a| a.name.is_none()).nth(1).or_else(|| args.iter().find(|a| a.name.as_deref() == Some("base"))) {
                    Some(b) => x.log(self.expr(&b.value)?.cast(DataType::Float64)),
                    None => x.log(lit(std::f64::consts::E)),
                }
            }
            "round" => {
                let x = self.positional(args, 0)?;
                let digits = match args.iter().find(|a| a.name.as_deref() == Some("digits")).or_else(|| args.iter().filter(|a| a.name.is_none()).nth(1)) {
                    Some(Arg { value: A::Num(d), .. }) => *d as u32,
                    Some(_) => not_ported!("round with computed digits"),
                    None => 0,
                };
                let d = digits as i32;
                x.cast(DataType::Float64).map(
                    move |c| {
                        let out: Float64Chunked = c.f64()?.apply_values(|v| r_round(v, d));
                        Ok(out.into_column())
                    },
                    |_, f| Ok(Field::new(f.name().clone(), DataType::Float64)),
                )
            }
            "as.numeric" | "as.double" | "as.integer" if args.first().is_some_and(|a| self.enum_levels(&a.value).is_some()) => {
                let a = args.first().ok_or_else(|| anyhow!("{f}() needs an argument"))?;
                self.factor_codes(&a.value)?
            }
            "as.numeric" | "as.double" => {
                let x = self.positional(args, 0)?;
                if args.first().is_some_and(|a| self.is_date(&a.value)) {
                    x.cast(DataType::Int32).cast(DataType::Float64)
                } else {
                    x.cast(DataType::Float64)
                }
            }
            "as.integer" => self.positional(args, 0)?.cast(DataType::Int32),
            "as.character" => {
                let a = args.first().ok_or_else(|| anyhow!("as.character() needs an argument"))?;
                self.as_character(&a.value)?
            }
            "paste" | "paste0" => {
                let sep = match args.iter().find(|a| a.name.as_deref() == Some("sep")) {
                    Some(Arg { value: A::Str(s), .. }) => s.clone(),
                    Some(_) => not_ported!("paste with computed sep"),
                    None => if f == "paste" { " ".into() } else { String::new() },
                };
                let parts: Vec<Expr> = args
                    .iter()
                    .filter(|a| a.name.is_none())
                    .map(|a| self.as_character(&a.value).map(|e| e.fill_null(lit("NA"))))
                    .collect::<Result<_>>()?;
                concat_str(parts, &sep, false)
            }
            "ifelse" | "if_else" => {
                let c = self.positional(args, 0)?;
                let (y, n) = (self.positional(args, 1)?, self.positional(args, 2)?);
                when(c.clone().is_null()).then(lit(NULL)).when(c).then(y).otherwise(n)
            }
            "case_when" => {
                let mut pairs: Vec<(Expr, Expr)> = Vec::new();
                let mut default: Option<Expr> = None;
                for a in args {
                    let (cond, val) = match &a.value {
                        A::Binary { op, l, r } if op == "~" => (l, r),
                        _ if a.name.as_deref() == Some(".default") => {
                            default = Some(self.expr(&a.value)?);
                            continue;
                        }
                        _ => bail!("case_when arguments must be two-sided formulas"),
                    };
                    if matches!(**cond, A::Bool(true)) {
                        default = Some(self.expr(val)?);
                        continue;
                    }
                    // R: an NA condition counts as FALSE
                    pairs.push((self.expr(cond)?.fill_null(lit(false)), self.expr(val)?));
                }
                let d = default.unwrap_or(lit(NULL));
                let mut it = pairs.into_iter();
                match it.next() {
                    None => d,
                    Some((c0, v0)) => match it.next() {
                        None => when(c0).then(v0).otherwise(d),
                        Some((c1, v1)) => {
                            let mut ch = when(c0).then(v0).when(c1).then(v1);
                            for (c, v) in it {
                                ch = ch.when(c).then(v);
                            }
                            ch.otherwise(d)
                        }
                    },
                }
            }
            "desc" => not_ported!("desc() outside arrange"),
            "c" => not_ported!("c() inside verbs"),
            _ => not_ported!("function {f}()"),
        })
    }
}

/// R 4.x `round(x, digits)` (src/nmath/fround.c): take the two candidates
/// either side of x, as doubles, and return the one nearer to x; exact ties
/// go to the even one. So round(2.675, 2) is 2.67 and round(0.505, 2) is 0.5.
pub fn r_round(x: f64, digits: i32) -> f64 {
    if !x.is_finite() || digits > 308 {
        return x;
    }
    if x < 0.0 {
        return -r_round(-x, digits);
    }
    let (xd, xu, i10) = if digits >= 0 {
        let p10 = 10f64.powi(digits);
        let x10 = p10 * x;
        if !x10.is_finite() {
            return x;
        }
        let i10 = x10.floor();
        (i10 / p10, x10.ceil() / p10, i10)
    } else {
        let p10 = 10f64.powi(-digits);
        let x10 = x / p10;
        let i10 = x10.floor();
        (i10 * p10, x10.ceil() * p10, i10)
    };
    if xd == xu {
        return xd;
    }
    let (dd, du) = (x - xd, xu - x);
    if dd < du || (dd == du && i10 % 2.0 == 0.0) { xd } else { xu }
}

/// Turn NaN into NA (null) in a numeric expression.
fn nan_as_na(e: Expr) -> Expr {
    e.cast(DataType::Float64).fill_nan(lit(NULL))
}
