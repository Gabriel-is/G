//! R values and frames, conversions, printing.

use super::*;

#[derive(Clone)]
pub struct Frame {
    pub lf: LazyFrame,
    pub groups: Vec<String>,
}

#[derive(Clone)]
pub enum Value {
    Null,
    Num(Vec<Option<f64>>),
    Str(Vec<Option<String>>),
    Bool(Vec<Option<bool>>),
    /// R Date: days since 1970-01-01
    Date(Vec<Option<i32>>),
    Frame(Frame),
}

impl Value {
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Null => "NULL",
            Value::Num(_) => "numeric",
            Value::Str(_) => "character",
            Value::Bool(_) => "logical",
            Value::Date(_) => "Date",
            Value::Frame(_) => "data.frame",
        }
    }
}

pub(super) fn const_value(e: &A) -> Result<Value> {
    Ok(match e {
        A::Num(n) => Value::Num(vec![Some(*n)]),
        A::Int(n) => Value::Num(vec![Some(*n as f64)]),
        A::Str(s) => Value::Str(vec![Some(s.clone())]),
        A::Bool(b) => Value::Bool(vec![Some(*b)]),
        A::Na => Value::Bool(vec![None]),
        A::Unary { op, e } if op == "-" => match const_value(e)? {
            Value::Num(x) => Value::Num(x.into_iter().map(|a| a.map(|a| -a)).collect()),
            _ => bail!("invalid constant"),
        },
        _ => not_ported!("non-constant vectors inside verbs"),
    })
}

pub(super) fn value_lit(v: &Value) -> Result<Expr> {
    Ok(match v {
        Value::Num(x) if x.len() == 1 => x[0].map(lit).unwrap_or(lit(NULL)),
        Value::Str(x) if x.len() == 1 => x[0].as_deref().map(lit).unwrap_or(lit(NULL)),
        Value::Bool(x) if x.len() == 1 => x[0].map(lit).unwrap_or(lit(NULL)),
        Value::Date(x) if x.len() == 1 => match x[0] {
            Some(d) => lit(d).cast(DataType::Date),
            None => lit(NULL).cast(DataType::Date),
        },
        Value::Num(_) | Value::Str(_) | Value::Bool(_) | Value::Date(_) => not_ported!("vector variables inside verbs (except with %in%)"),
        Value::Null => lit(NULL),
        Value::Frame(_) => bail!("can't use a data frame inside a column expression"),
    })
}

pub(super) fn value_to_series(name: &str, v: &Value) -> Result<Series> {
    Ok(match v {
        Value::Num(x) => Series::new(name.into(), x.clone()),
        Value::Str(x) => Series::new(name.into(), x.clone()),
        Value::Bool(x) => Series::new(name.into(), x.clone()),
        Value::Date(x) => Series::new(name.into(), x.clone()).cast(&DataType::Date)?,
        _ => bail!("not a vector"),
    })
}

pub(super) fn column_to_value(df: &DataFrame, name: &str) -> Result<Value> {
    let s = df.column(name)?.as_materialized_series().clone();
    Ok(match s.dtype() {
        DataType::String => Value::Str(s.str()?.iter().map(|o| o.map(String::from)).collect()),
        DataType::Boolean => Value::Bool(s.bool()?.iter().collect()),
        dt if dt.is_primitive_numeric() => Value::Num(s.cast(&DataType::Float64)?.f64()?.iter().collect()),
        DataType::Null => Value::Bool(vec![None; s.len()]),
        DataType::Date => Value::Date(s.cast(&DataType::Int32)?.i32()?.iter().collect()),
        dt => not_ported!("columns of type {dt}"),
    })
}

pub(super) fn concat_values(vals: Vec<Value>) -> Result<Value> {
    let rank = |v: &Value| match v {
        Value::Null => 0,
        Value::Bool(_) => 1,
        Value::Num(_) => 2,
        Value::Str(_) => 3,
        Value::Date(_) => 5,
        Value::Frame(_) => 4,
    };
    if vals.iter().any(|v| matches!(v, Value::Date(_))) {
        if vals.iter().all(|v| matches!(v, Value::Date(_) | Value::Null)) {
            return Ok(Value::Date(vals.into_iter().flat_map(|v| if let Value::Date(x) = v { x } else { vec![] }).collect()));
        }
        not_ported!("c() mixing Dates with other types");
    }
    let top = vals.iter().map(rank).max().unwrap_or(0);
    Ok(match top {
        0 => Value::Null,
        1 => Value::Bool(vals.into_iter().flat_map(|v| if let Value::Bool(x) = v { x } else { vec![] }).collect()),
        2 => Value::Num(
            vals.into_iter()
                .flat_map(|v| match v {
                    Value::Num(x) => x,
                    Value::Bool(x) => x.into_iter().map(|b| b.map(|b| b as u8 as f64)).collect(),
                    _ => vec![],
                })
                .collect(),
        ),
        3 => Value::Str(
            vals.into_iter()
                .flat_map(|v| match v {
                    Value::Str(x) => x,
                    Value::Num(x) => x.into_iter().map(|n| n.map(fmt_num)).collect(),
                    Value::Bool(x) => x.into_iter().map(|b| b.map(|b| if b { "TRUE".into() } else { "FALSE".into() })).collect(),
                    _ => vec![],
                })
                .collect(),
        ),
        _ => not_ported!("c() of data frames"),
    })
}

pub(super) fn scalar_binary(op: &str, l: Value, r: Value) -> Result<Value> {
    // Recycle via Polars: build a frame with both operands, evaluate, read back.
    let (ls, rs) = (value_to_series("l", &l)?, value_to_series("r", &r)?);
    let n = ls.len().max(rs.len());
    if n == 0 {
        return Ok(Value::Num(vec![]));
    }
    let recycle = |s: Series| -> Result<Series> {
        if s.len() == n {
            return Ok(s);
        }
        let idx: Vec<IdxSize> = (0..n).map(|i| (i % s.len()) as IdxSize).collect();
        Ok(s.take_slice(&idx)?)
    };
    let df = DataFrame::new(n, vec![Column::from(recycle(ls)?), Column::from(recycle(rs)?)])?;
    let schema = df.schema().clone();
    let env = HashMap::new();
    let mask = Mask { schema: &schema, env: &env, over: None };
    let e = mask.expr(&A::Binary { op: op.into(), l: Box::new(A::Ident("l".into())), r: Box::new(A::Ident("r".into())) })?;
    let out = df.lazy().select([e.alias("o")]).collect()?;
    column_to_value(&out, "o")
}

pub fn fmt_num(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        let s = format!("{:.7}", n);
        let s = s.trim_end_matches('0').trim_end_matches('.').to_string();
        s
    }
}

pub(super) fn fmt_plain(v: &Value) -> String {
    match v {
        Value::Num(x) => x.iter().map(|o| o.map(fmt_num).unwrap_or("NA".into())).collect::<Vec<_>>().join(" "),
        Value::Str(x) => x.iter().map(|o| o.clone().unwrap_or("NA".into())).collect::<Vec<_>>().join(" "),
        Value::Bool(x) => x.iter().map(|o| o.map(|b| if b { "TRUE" } else { "FALSE" }).unwrap_or("NA").to_string()).collect::<Vec<_>>().join(" "),
        Value::Date(x) => x.iter().map(|o| o.map(super::dates::format_date).unwrap_or("NA".into())).collect::<Vec<_>>().join(" "),
        Value::Null => "NULL".into(),
        Value::Frame(_) => "<data.frame>".into(),
    }
}

pub fn print_value(v: &Value) -> Result<()> {
    match v {
        Value::Frame(f) => {
            let df = f.lf.clone().collect()?;
            if !f.groups.is_empty() {
                println!("# Groups: {}", f.groups.join(", "));
            }
            println!("{df}");
        }
        Value::Null => println!("NULL"),
        Value::Str(x) => println!(
            "[1] {}",
            x.iter().map(|o| o.as_ref().map(|s| format!("\"{s}\"")).unwrap_or("NA".into())).collect::<Vec<_>>().join(" ")
        ),
        Value::Date(x) => println!(
            "[1] {}",
            x.iter().map(|o| o.map(|d| format!("\"{}\"", super::dates::format_date(d))).unwrap_or("NA".into())).collect::<Vec<_>>().join(" ")
        ),
        other => println!("[1] {}", fmt_plain(other)),
    }
    Ok(())
}
