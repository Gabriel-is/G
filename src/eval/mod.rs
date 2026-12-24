//! Evaluator: plain R values are handled directly; data frames are lazy
//! Polars plans, and dplyr verbs are translated into Polars expressions.
//!
//! - `value`: R values, frames, conversions, printing
//! - `verbs`: dplyr verbs on frames
//! - `select`: tidyselect
//! - `mask`: R expression -> Polars expression (data masking, NA rules)

use crate::parser::{Arg, Expr as A};
use anyhow::{anyhow, bail, Result};
use polars::prelude::*;
use std::collections::HashMap;

pub use crate::error::NotPorted;

mod across;
mod stringr;
pub mod dates;
mod join;
mod mask;
mod select;
mod slice;
mod tidyr;
mod value;
mod verbs;

pub use mask::{r_round, Mask};
pub use value::{fmt_num, print_value, Frame, Value};
use value::*;

pub struct Interp {
    pub env: HashMap<String, Value>,
    pub autoprint: bool,
}

const NO_OPS: &[&str] = &["library", "require", "suppressPackageStartupMessages", "suppressMessages", "options", "set.seed"];

impl Interp {
    pub fn new() -> Self {
        Interp { env: HashMap::new(), autoprint: true }
    }

    pub fn run(&mut self, prog: &[A]) -> Result<()> {
        for stmt in prog {
            let visible = !matches!(stmt, A::Assign { .. })
                && !matches!(stmt, A::Call { f, .. } if NO_OPS.contains(&f.as_str()) || f == "print" || f == "cat" || f.starts_with("write"));
            let v = self.eval(stmt)?;
            if visible && self.autoprint {
                print_value(&v)?;
            }
        }
        Ok(())
    }

    pub fn eval(&mut self, e: &A) -> Result<Value> {
        Ok(match e {
            A::Num(n) => Value::Num(vec![Some(*n)]),
            A::Int(n) => Value::Num(vec![Some(*n as f64)]),
            A::Str(s) => Value::Str(vec![Some(s.clone())]),
            A::Bool(b) => Value::Bool(vec![Some(*b)]),
            A::Na => Value::Bool(vec![None]),
            A::Null => Value::Null,
            A::Ident(n) => self.env.get(n).cloned().ok_or_else(|| anyhow!("object '{n}' not found"))?,
            A::Assign { name, value } => {
                let v = self.eval(value)?;
                self.env.insert(name.clone(), v.clone());
                v
            }
            A::Block(b) => {
                let mut last = Value::Null;
                for s in b {
                    last = self.eval(s)?;
                }
                last
            }
            A::Dollar { obj, name } => match self.eval(obj)? {
                Value::Frame(f) => column_to_value(&f.lf.select([col(name.as_str())]).collect()?, name)?,
                v => bail!("$ operator is invalid for {} values", v.type_name()),
            },
            A::Unary { op, e } => {
                let v = self.eval(e)?;
                match (op.as_str(), v) {
                    ("-", Value::Num(x)) => Value::Num(x.into_iter().map(|a| a.map(|a| -a)).collect()),
                    ("+", v @ Value::Num(_)) => v,
                    ("!", Value::Bool(x)) => Value::Bool(x.into_iter().map(|a| a.map(|a| !a)).collect()),
                    (op, v) => bail!("invalid argument to unary {op}: {}", v.type_name()),
                }
            }
            A::Binary { op, l, r } => {
                let (l, r) = (self.eval(l)?, self.eval(r)?);
                scalar_binary(op, l, r)?
            }
            A::Call { f, args } => self.call(f, args)?,
            A::Index { .. } => not_ported!("[ indexing"),
            A::Lambda { .. } => not_ported!("user-defined functions"),
        })
    }

    fn call(&mut self, f: &str, args: &[Arg]) -> Result<Value> {
        if NO_OPS.contains(&f) {
            return Ok(Value::Null);
        }
        match f {
            "read_csv" | "read.csv" => {
                let path = self.string_arg(args, 0, "file")?;
                let lf = LazyCsvReader::new(PlRefPath::new(path.as_str()))
                    .with_has_header(true)
                    // readr's default na = c("", "NA")
                    .with_null_values(Some(NullValues::AllColumns(vec!["".into(), "NA".into()])))
                    .with_infer_schema_length(Some(10_000))
                    .finish()?;
                // readr reads every number as a double; match it.
                let schema = lf.clone().collect_schema()?;
                let casts: Vec<Expr> = schema
                    .iter()
                    .filter(|(_, dt)| dt.is_integer())
                    .map(|(n, _)| col(n.clone()).cast(DataType::Float64))
                    .collect();
                let lf = if casts.is_empty() { lf } else { lf.with_columns(casts) };
                // readr guesses types from the first 1000 rows: a text column
                // that is all NA there is logical, one whose values all look like
                // ISO dates is a Date. Only the text columns are read for this.
                let text: Vec<Expr> = schema
                    .iter()
                    .filter(|(_, dt)| *dt == &DataType::String)
                    .map(|(n, _)| col(n.clone()))
                    .collect();
                let mut guessed: Vec<Expr> = Vec::new();
                if !text.is_empty() {
                    let head = lf.clone().select(text).limit(1000).collect()?;
                    for c in head.columns() {
                        let name = c.name().clone();
                        if c.null_count() == c.len() {
                            guessed.push(col(name).cast(DataType::Boolean));
                        } else if c.str()?.iter().flatten().all(|v| readr_guess(v) != Guess::Text) {
                            let kinds: Vec<Guess> = c.str()?.iter().flatten().map(readr_guess).collect();
                            if kinds.iter().any(|k| *k != Guess::Date) {
                                not_ported!("reading date-time, time or YYYY/MM/DD columns ({name})");
                            }
                            guessed.push(col(name).str().to_date(StrptimeOptions {
                                format: Some("%Y-%m-%d".into()),
                                strict: false,
                                exact: true,
                                cache: true,
                            }));
                        }
                    }
                }
                let lf = if guessed.is_empty() { lf } else { lf.with_columns(guessed) };
                return Ok(Value::Frame(Frame { lf, groups: vec![] }));
            }
            "as.Date" | "ymd" if args.iter().filter(|a| a.name.is_none()).count() == 1 && args.iter().all(|a| a.name.is_none()) => {
                return Ok(match self.eval(&args[0].value)? {
                    Value::Str(x) => Value::Date(x.iter().map(|o| o.as_deref().and_then(dates::parse_date)).collect()),
                    v @ Value::Date(_) => v,
                    Value::Num(x) if f == "as.Date" => Value::Date(x.iter().map(|o| o.map(|d| d.floor() as i32)).collect()),
                    v => not_ported!("{f}() on {}", v.type_name()),
                });
            }
            // g-only: print the optimized Polars plan for a frame (perf work)
            "g_explain" => {
                let f = self.frame_arg(args)?;
                println!("{}", f.lf.describe_optimized_plan()?);
                return Ok(Value::Null);
            }
            "c" => return concat_values(args.iter().map(|a| self.eval(&a.value)).collect::<Result<Vec<_>>>()?),
            "print" => {
                let a = args.first().ok_or_else(|| anyhow!("argument \"x\" is missing, with no default"))?;
                let v = self.eval(&a.value)?;
                print_value(&v)?;
                return Ok(v);
            }
            "cat" => {
                let parts: Vec<String> = args
                    .iter()
                    .filter(|a| a.name.is_none())
                    .map(|a| self.eval(&a.value).map(|v| fmt_plain(&v)))
                    .collect::<Result<_>>()?;
                print!("{}", parts.join(" "));
                return Ok(Value::Null);
            }
            "write_csv" | "write.csv" => {
                let f = self.frame_arg(args)?;
                let path = self.string_arg(args, 1, "file")?;
                // readr writes Inf/-Inf as "Inf"/"-Inf" and NaN as NA
                let schema = f.lf.clone().collect_schema()?;
                let mut fmt: Vec<Expr> = schema
                    .iter()
                    .filter(|(_, dt)| *dt == &DataType::Date)
                    .map(|(n, _)| {
                        let c = col(n.clone());
                        let days = c.clone().cast(DataType::Int32);
                        when(days.clone().eq(lit(dates::DATE_INF)))
                            .then(lit("Inf"))
                            .when(days.eq(lit(dates::DATE_NEG_INF)))
                            .then(lit("-Inf"))
                            .otherwise({
                                // format only real dates (Polars can't render the sentinels)
                                let d = c.clone().cast(DataType::Int32);
                                when(d.clone().eq(lit(dates::DATE_INF)).or(d.eq(lit(dates::DATE_NEG_INF))))
                                    .then(lit(NULL).cast(DataType::Date))
                                    .otherwise(c)
                                    .dt()
                                    .strftime("%Y-%m-%d")
                            })
                            .alias(n.clone())
                    })
                    .collect();
                fmt.extend(schema
                    .iter()
                    .filter(|(_, dt)| dt.is_float())
                    .map(|(n, _)| {
                        let c = col(n.clone());
                        when(c.clone().eq(lit(f64::INFINITY)))
                            .then(lit("Inf"))
                            .when(c.clone().eq(lit(f64::NEG_INFINITY)))
                            .then(lit("-Inf"))
                            .when(c.clone().is_nan())
                            .then(lit(NULL).cast(DataType::String))
                            .otherwise(c.cast(DataType::String))
                            .alias(n.clone())
                    }));
                let lf = if fmt.is_empty() { f.lf } else { f.lf.with_columns(fmt) };
                let mut df = lf.collect()?;
                let mut file = std::fs::File::create(&path)?;
                CsvWriter::new(&mut file).include_header(true).with_null_value("NA".into()).finish(&mut df)?;
                return Ok(Value::Null);
            }
            "nrow" => {
                let f = self.frame_arg(args)?;
                let n = f.lf.select([len()]).collect()?.column("len")?.u32()?.get(0).unwrap_or(0);
                return Ok(Value::Num(vec![Some(n as f64)]));
            }
            "ncol" => {
                let f = self.frame_arg(args)?;
                return Ok(Value::Num(vec![Some(f.lf.clone().collect_schema()?.len() as f64)]));
            }
            "length" => {
                let a = args.first().ok_or_else(|| anyhow!("0 arguments passed to 'length' which requires 1"))?;
                let n = match self.eval(&a.value)? {
                    Value::Num(x) => x.len(),
                    Value::Str(x) => x.len(),
                    Value::Bool(x) => x.len(),
                    Value::Date(x) => x.len(),
                    Value::Null => 0,
                    Value::Frame(f) => f.lf.clone().collect_schema()?.len(),
                };
                return Ok(Value::Num(vec![Some(n as f64)]));
            }
            _ => {}
        }
        if let Some(v) = self.join(f, args)? {
            return Ok(v);
        }
        if let Some(v) = self.slice(f, args)? {
            return Ok(v);
        }
        if let Some(v) = self.tidyr(f, args)? {
            return Ok(v);
        }
        if let Some(v) = self.verb(f, args)? {
            return Ok(v);
        }
        // Plain-vector functions: evaluate through Polars on a one-column frame.
        self.vector_call(f, args)
    }

    fn vector_call(&mut self, f: &str, args: &[Arg]) -> Result<Value> {
        let mut cols = Vec::new();
        let mut rewritten = Vec::new();
        for (i, a) in args.iter().enumerate() {
            let v = self.eval(&a.value)?;
            let name = format!("__a{i}");
            match &v {
                Value::Num(_) | Value::Str(_) | Value::Bool(_) | Value::Date(_) => {
                    let s = value_to_series(&name, &v)?;
                    let is_scalar = s.len() == 1;
                    cols.push(s);
                    rewritten.push(Arg {
                        name: a.name.clone(),
                        value: if is_scalar { self.literal_ast(&v) } else { A::Ident(name) },
                    });
                }
                _ => bail!("{f}: unsupported argument type {}", v.type_name()),
            }
        }
        let height = cols.iter().map(|s| s.len()).max().unwrap_or(1);
        let cols: Vec<Column> = cols.into_iter().filter(|s| s.len() == height).map(Column::from).collect();
        let df = if cols.is_empty() { DataFrame::new(1, vec![Column::new("__dummy".into(), [0i32])])? } else { DataFrame::new(height, cols)? };
        let schema = df.schema().clone();
        let mask = Mask { schema: &schema, env: &self.env, over: None };
        let e = mask.expr(&A::Call { f: f.to_string(), args: rewritten })?;
        let out = df.lazy().select([e.alias("__out")]).collect()?;
        column_to_value(&out, "__out")
    }

    fn literal_ast(&self, v: &Value) -> A {
        match v {
            Value::Num(x) => x[0].map(A::Num).unwrap_or(A::Na),
            Value::Str(x) => x[0].clone().map(A::Str).unwrap_or(A::Na),
            Value::Bool(x) => x[0].map(A::Bool).unwrap_or(A::Na),
            Value::Date(x) => x[0]
                .map(|d| A::Call { f: "as.Date".into(), args: vec![Arg { name: None, value: A::Str(dates::format_date(d)) }] })
                .unwrap_or(A::Na),
            _ => A::Null,
        }
    }

    fn string_arg(&mut self, args: &[Arg], pos: usize, name: &str) -> Result<String> {
        let a = args
            .iter()
            .find(|a| a.name.as_deref() == Some(name))
            .or_else(|| args.iter().filter(|a| a.name.is_none()).nth(pos))
            .ok_or_else(|| anyhow!("argument '{name}' is missing"))?;
        match self.eval(&a.value)? {
            Value::Str(s) if s.len() == 1 && s[0].is_some() => Ok(s[0].clone().unwrap_or_default()),
            v => bail!("'{name}' must be a string, not {}", v.type_name()),
        }
    }

    fn frame_arg(&mut self, args: &[Arg]) -> Result<Frame> {
        let a = args.first().ok_or_else(|| anyhow!("missing data frame argument"))?;
        match self.eval(&a.value)? {
            Value::Frame(f) => Ok(f),
            v => bail!("expected a data frame, got {}", v.type_name()),
        }
    }

}

#[derive(PartialEq, Clone, Copy)]
enum Guess {
    Text,
    Date,
    OtherTemporal,
}

/// What readr's type guess makes of one text value (only the temporal cases
/// matter here; numbers were already typed by the CSV reader).
fn readr_guess(s: &str) -> Guess {
    let b = s.as_bytes();
    let digits = |r: std::ops::Range<usize>| b.get(r).is_some_and(|x| x.iter().all(u8::is_ascii_digit));
    let ymd = |sep: u8| b.len() >= 10 && digits(0..4) && b[4] == sep && digits(5..7) && b[7] == sep && digits(8..10);
    let hm = |at: usize| b.len() >= at + 5 && digits(at..at + 2) && b[at + 2] == b':' && digits(at + 3..at + 5);
    if b.len() == 10 && ymd(b'-') {
        // readr guesses the column as a date even when a value isn't a real date (it reads as NA)
        return Guess::Date;
    }
    if b.len() == 10 && ymd(b'/') {
        return Guess::OtherTemporal;
    }
    if ymd(b'-') && b.len() > 10 && (b[10] == b' ' || b[10] == b'T') && hm(11) {
        return Guess::OtherTemporal;
    }
    if (b.len() == 5 || b.len() == 8) && hm(0) {
        return Guess::OtherTemporal;
    }
    Guess::Text
}
