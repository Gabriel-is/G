//! Evaluator: plain R values are handled directly; data frames are lazy
//! Polars plans, and dplyr verbs are translated into Polars expressions.

use crate::parser::{Arg, Expr as A};
use anyhow::{anyhow, bail, Result};
use polars::prelude::*;
use std::collections::HashMap;

/// Error raised for anything g has not ported yet. The CLI catches it and
/// hands the whole script to GNU R (the fallback bridge).
#[derive(Debug)]
pub struct NotPorted(pub String);
impl std::fmt::Display for NotPorted {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "not ported yet: {}", self.0)
    }
}
impl std::error::Error for NotPorted {}

macro_rules! not_ported {
    ($($t:tt)*) => { return Err(anyhow::Error::new(NotPorted(format!($($t)*)))) };
}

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
    Frame(Frame),
}

impl Value {
    fn type_name(&self) -> &'static str {
        match self {
            Value::Null => "NULL",
            Value::Num(_) => "numeric",
            Value::Str(_) => "character",
            Value::Bool(_) => "logical",
            Value::Frame(_) => "data.frame",
        }
    }
}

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
                return Ok(Value::Frame(Frame { lf, groups: vec![] }));
            }
            "c" => return concat_values(args.iter().map(|a| self.eval(&a.value)).collect::<Result<Vec<_>>>()?),
            "print" => {
                let v = self.eval(&args[0].value)?;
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
                let mut df = f.lf.collect()?;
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
                let n = match self.eval(&args[0].value)? {
                    Value::Num(x) => x.len(),
                    Value::Str(x) => x.len(),
                    Value::Bool(x) => x.len(),
                    Value::Null => 0,
                    Value::Frame(f) => f.lf.clone().collect_schema()?.len(),
                };
                return Ok(Value::Num(vec![Some(n as f64)]));
            }
            _ => {}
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
                Value::Num(_) | Value::Str(_) | Value::Bool(_) => {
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
            Value::Str(s) if s.len() == 1 && s[0].is_some() => Ok(s[0].clone().unwrap()),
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

    /// dplyr verbs. Returns None if `f` isn't a verb.
    fn verb(&mut self, f: &str, args: &[Arg]) -> Result<Option<Value>> {
        let verbs = [
            "filter", "mutate", "select", "rename", "group_by", "ungroup", "summarise", "summarize", "arrange", "head",
            "slice_head", "count", "distinct", "transmute", "pull",
        ];
        if !verbs.contains(&f) {
            return Ok(None);
        }
        let fr = self.frame_arg(args)?;
        let rest = &args[1..];
        let mut schema = fr.lf.clone().collect_schema()?;
        let over: Vec<Expr> = fr.groups.iter().map(|g| col(g.as_str())).collect();
        let window = if over.is_empty() { None } else { Some(over.clone()) };
        let out = match f {
            "filter" => {
                let mask = Mask { schema: &schema, env: &self.env, over: window };
                let mut pred: Option<Expr> = None;
                for a in rest {
                    let e = mask.expr(&a.value)?;
                    pred = Some(match pred {
                        None => e,
                        Some(p) => p.and(e),
                    });
                }
                match pred {
                    Some(p) => Frame { lf: fr.lf.filter(p), groups: fr.groups },
                    None => fr,
                }
            }
            "mutate" | "transmute" => {
                let mut lf = fr.lf;
                let mut created = Vec::new();
                for a in rest {
                    let name = match &a.name {
                        Some(n) if n.starts_with('.') => not_ported!("mutate option {n}"),
                        Some(n) => n.clone(),
                        None => not_ported!("unnamed mutate expressions"),
                    };
                    if let A::Null = a.value {
                        lf = lf.drop(by_name([name.as_str()], true, false));
                    } else {
                        let e = {
                            let mask = Mask { schema: &schema, env: &self.env, over: window.clone() };
                            mask.expr(&a.value)?
                        };
                        lf = lf.with_columns([e.alias(name.as_str())]);
                        created.push(name);
                    }
                    schema = lf.collect_schema()?;
                }
                if f == "transmute" {
                    let mut keep: Vec<Expr> = fr.groups.iter().map(|g| col(g.as_str())).collect();
                    keep.extend(created.iter().filter(|c| !fr.groups.contains(c)).map(|c| col(c.as_str())));
                    lf = lf.select(keep);
                }
                Frame { lf, groups: fr.groups }
            }
            "select" => {
                let mut names = select_names(&schema, rest)?;
                for g in fr.groups.iter().rev() {
                    if !names.contains(g) {
                        names.insert(0, g.clone());
                    }
                }
                let exprs: Vec<Expr> = names.iter().map(|n| col(n.as_str())).collect();
                Frame { lf: fr.lf.select(exprs), groups: fr.groups }
            }
            "rename" => {
                let mut old = Vec::new();
                let mut new = Vec::new();
                for a in rest {
                    let to = a.name.clone().ok_or_else(|| anyhow!("rename needs new = old"))?;
                    let from = match &a.value {
                        A::Ident(n) | A::Str(n) => n.clone(),
                        _ => bail!("rename: expected a column name"),
                    };
                    old.push(from);
                    new.push(to);
                }
                let groups = fr
                    .groups
                    .iter()
                    .map(|g| old.iter().position(|o| o == g).map(|i| new[i].clone()).unwrap_or(g.clone()))
                    .collect();
                Frame { lf: fr.lf.rename(old, new, true), groups }
            }
            "group_by" => {
                let mut groups = Vec::new();
                for a in rest {
                    match (&a.name, &a.value) {
                        (Some(n), _) if n.starts_with('.') => not_ported!("group_by option {n}"),
                        (None, A::Ident(n)) | (None, A::Str(n)) => groups.push(n.clone()),
                        _ => not_ported!("group_by on computed expressions"),
                    }
                }
                Frame { lf: fr.lf, groups }
            }
            "ungroup" => Frame { lf: fr.lf, groups: vec![] },
            "summarise" | "summarize" => {
                let mut groups_opt = None;
                let mut aggs = Vec::new();
                let mut names: Vec<String> = Vec::new();
                {
                    let mask = Mask { schema: &schema, env: &self.env, over: None };
                    for a in rest {
                        match &a.name {
                            Some(n) if n == ".groups" => groups_opt = Some(lit_string(&a.value)?),
                            Some(n) if n.starts_with('.') => not_ported!("summarise option {n}"),
                            Some(n) => {
                                if names.iter().any(|x| expr_mentions(&a.value, x)) {
                                    not_ported!("summarise expressions that refer to earlier summaries");
                                }
                                aggs.push(mask.expr(&a.value)?.alias(n.as_str()));
                                names.push(n.clone());
                            }
                            None => not_ported!("unnamed summarise expressions"),
                        }
                    }
                }
                if fr.groups.is_empty() {
                    Frame { lf: fr.lf.select(aggs), groups: vec![] }
                } else {
                    let keys: Vec<Expr> = fr.groups.iter().map(|g| col(g.as_str())).collect();
                    let lf = fr
                        .lf
                        .group_by(keys.clone())
                        .agg(aggs)
                        .sort_by_exprs(keys, SortMultipleOptions::default().with_nulls_last(true).with_maintain_order(true));
                    let groups = match groups_opt.as_deref() {
                        None | Some("drop_last") => fr.groups[..fr.groups.len() - 1].to_vec(),
                        Some("drop") => vec![],
                        Some("keep") => fr.groups.clone(),
                        Some(o) => not_ported!(".groups = \"{o}\""),
                    };
                    Frame { lf, groups }
                }
            }
            "arrange" => {
                let mask = Mask { schema: &schema, env: &self.env, over: None };
                let mut by = Vec::new();
                let mut desc = Vec::new();
                for a in rest {
                    if a.name.is_some() {
                        not_ported!("arrange options");
                    }
                    match &a.value {
                        A::Call { f, args } if f == "desc" => {
                            by.push(mask.expr(&args[0].value)?);
                            desc.push(true);
                        }
                        v => {
                            by.push(mask.expr(v)?);
                            desc.push(false);
                        }
                    }
                }
                let n = by.len();
                let opts = SortMultipleOptions::default()
                    .with_order_descending_multi(desc)
                    .with_nulls_last_multi(vec![true; n])
                    .with_maintain_order(true);
                Frame { lf: fr.lf.sort_by_exprs(by, opts), groups: fr.groups }
            }
            "head" | "slice_head" => {
                if !fr.groups.is_empty() {
                    not_ported!("{f} on grouped data");
                }
                let n = rest
                    .iter()
                    .find(|a| a.name.as_deref() == Some("n") || a.name.is_none())
                    .map(|a| self.eval(&a.value))
                    .transpose()?;
                let n = match n {
                    Some(Value::Num(v)) => v[0].unwrap_or(6.0) as IdxSize,
                    None => if f == "head" { 6 } else { 1 },
                    _ => bail!("{f}: n must be a number"),
                };
                Frame { lf: fr.lf.limit(n), groups: fr.groups }
            }
            "count" => {
                let mut keys: Vec<String> = fr.groups.clone();
                let mut sort = false;
                for a in rest {
                    match (&a.name, &a.value) {
                        (Some(n), v) if n == "sort" => sort = matches!(v, A::Bool(true)),
                        (Some(n), _) => not_ported!("count option {n}"),
                        (None, A::Ident(n)) | (None, A::Str(n)) => keys.push(n.clone()),
                        _ => not_ported!("count on computed expressions"),
                    }
                }
                let n_expr = len().cast(DataType::Int32).alias("n");
                let mut lf = if keys.is_empty() {
                    fr.lf.select([n_expr])
                } else {
                    let k: Vec<Expr> = keys.iter().map(|g| col(g.as_str())).collect();
                    fr.lf
                        .group_by(k.clone())
                        .agg([n_expr])
                        .sort_by_exprs(k, SortMultipleOptions::default().with_nulls_last(true).with_maintain_order(true))
                };
                if sort {
                    lf = lf.sort_by_exprs([col("n")], SortMultipleOptions::default().with_order_descending(true).with_maintain_order(true));
                }
                Frame { lf, groups: fr.groups }
            }
            "distinct" => {
                if !fr.groups.is_empty() {
                    not_ported!("distinct on grouped data");
                }
                let names = if rest.is_empty() { schema.iter_names().map(|n| n.to_string()).collect() } else { select_names(&schema, rest)? };
                let exprs: Vec<Expr> = names.iter().map(|n| col(n.as_str())).collect();
                Frame { lf: fr.lf.select(exprs).unique_stable(None, UniqueKeepStrategy::First), groups: vec![] }
            }
            "pull" => {
                let name = match rest.first().map(|a| &a.value) {
                    Some(A::Ident(n)) | Some(A::Str(n)) => n.clone(),
                    None => schema.iter_names().last().map(|n| n.to_string()).ok_or_else(|| anyhow!("empty frame"))?,
                    _ => not_ported!("pull by position"),
                };
                let df = fr.lf.select([col(name.as_str())]).collect()?;
                return Ok(Some(column_to_value(&df, &name)?));
            }
            _ => unreachable!(),
        };
        Ok(Some(Value::Frame(out)))
    }
}

fn expr_mentions(e: &A, name: &str) -> bool {
    match e {
        A::Ident(n) => n == name,
        A::Call { args, .. } => args.iter().any(|a| expr_mentions(&a.value, name)),
        A::Binary { l, r, .. } => expr_mentions(l, name) || expr_mentions(r, name),
        A::Unary { e, .. } => expr_mentions(e, name),
        _ => false,
    }
}

fn lit_string(e: &A) -> Result<String> {
    match e {
        A::Str(s) => Ok(s.clone()),
        _ => bail!("expected a string literal"),
    }
}

/// tidyselect, the common parts.
fn select_names(schema: &Schema, args: &[Arg]) -> Result<Vec<String>> {
    let all: Vec<String> = schema.iter_names().map(|n| n.to_string()).collect();
    let mut out: Vec<String> = Vec::new();
    let mut excluded = Vec::new();
    let mut any_positive = false;
    fn resolve(all: &[String], e: &A) -> Result<Vec<String>> {
        Ok(match e {
            A::Ident(n) | A::Str(n) => {
                if !all.contains(n) {
                    bail!("Column `{n}` doesn't exist.");
                }
                vec![n.clone()]
            }
            A::Binary { op, l, r } if op == ":" => {
                let a = resolve(all, l)?[0].clone();
                let b = resolve(all, r)?[0].clone();
                let (i, j) = (all.iter().position(|x| *x == a).unwrap(), all.iter().position(|x| *x == b).unwrap());
                let (i, j) = if i <= j { (i, j) } else { (j, i) };
                all[i..=j].to_vec()
            }
            A::Call { f, args } => {
                let pat = match args.first().map(|a| &a.value) {
                    Some(A::Str(s)) => s.clone(),
                    _ if f == "everything" => String::new(),
                    _ => not_ported!("selection helper {f}"),
                };
                match f.as_str() {
                    "starts_with" => all.iter().filter(|c| c.starts_with(&pat)).cloned().collect(),
                    "ends_with" => all.iter().filter(|c| c.ends_with(&pat)).cloned().collect(),
                    "contains" => all.iter().filter(|c| c.contains(&pat)).cloned().collect(),
                    "everything" => all.to_vec(),
                    _ => not_ported!("selection helper {f}"),
                }
            }
            A::Num(i) => vec![all.get(*i as usize - 1).cloned().ok_or_else(|| anyhow!("column {i} out of range"))?],
            _ => not_ported!("this selection expression"),
        })
    }
    for a in args {
        if let Some(new) = &a.name {
            // select(new = old) renames; keep it simple
            let _ = new;
            not_ported!("renaming inside select");
        }
        match &a.value {
            A::Unary { op, e } if op == "-" => excluded.extend(resolve(&all, e)?),
            A::Unary { op, e } if op == "!" => excluded.extend(resolve(&all, e)?),
            e => {
                any_positive = true;
                for n in resolve(&all, e)? {
                    if !out.contains(&n) {
                        out.push(n)
                    }
                }
            }
        }
    }
    if !any_positive {
        out = all.clone();
    }
    out.retain(|n| !excluded.contains(n));
    Ok(out)
}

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
            Some(keys) => e.over(keys.clone()).expect("window over group keys"),
            None => e,
        }
    }

    fn na_rm(&self, args: &[Arg]) -> bool {
        args.iter().any(|a| a.name.as_deref() == Some("na.rm") && matches!(a.value, A::Bool(true)))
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
                    let lhs = self.expr(l)?;
                    let rhs = match &**r {
                        A::Ident(n) if !self.schema.contains(n) => self.env.get(n).cloned().ok_or_else(|| anyhow!("object '{n}' not found"))?,
                        A::Call { f, args } if f == "c" => concat_values(args.iter().map(|a| const_value(&a.value)).collect::<Result<Vec<_>>>()?)?,
                        other => const_value(other)?,
                    };
                    let s = value_to_series("in", &rhs)?;
                    // R: NA %in% x is FALSE unless x has NA
                    return Ok(lhs.is_in(lit(s).implode(true), true).fill_null(lit(false)));
                }
                let (a, b) = (self.expr(l)?, self.expr(r)?);
                match op.as_str() {
                    "+" => a + b,
                    "-" => a - b,
                    "*" => a * b,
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
    fn agg(&self, x: Expr, base: Expr, na_rm: bool) -> Expr {
        let e = if na_rm { base } else { when(x.null_count().gt(lit(0))).then(lit(NULL)).otherwise(base) };
        self.windowed(e)
    }

    fn call(&self, f: &str, args: &[Arg]) -> Result<Expr> {
        let na_rm = self.na_rm(args);
        Ok(match f {
            "mean" | "sum" | "min" | "max" | "median" | "sd" | "var" => {
                let x = self.positional(args, 0)?;
                let base = match f {
                    "mean" => x.clone().mean(),
                    "sum" => x.clone().sum(),
                    "min" => x.clone().min(),
                    "max" => x.clone().max(),
                    "median" => x.clone().median(),
                    "sd" => x.clone().std(1),
                    _ => x.clone().var(1),
                };
                self.agg(x, base, na_rm)
            }
            "n" => self.windowed(len().cast(DataType::Int32)),
            "n_distinct" => self.windowed(self.positional(args, 0)?.n_unique().cast(DataType::Int32)),
            "first" => self.windowed(self.positional(args, 0)?.first()),
            "last" => self.windowed(self.positional(args, 0)?.last()),
            "cumsum" => self.windowed(self.positional(args, 0)?.cum_sum(false)),
            "lag" => self.windowed(self.positional(args, 0)?.shift(lit(1))),
            "lead" => self.windowed(self.positional(args, 0)?.shift(lit(-1))),
            "is.na" => self.positional(args, 0)?.is_null(),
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
            "as.numeric" | "as.double" => self.positional(args, 0)?.cast(DataType::Float64),
            "as.integer" => self.positional(args, 0)?.cast(DataType::Int32),
            "as.character" => self.positional(args, 0)?.cast(DataType::String),
            "toupper" => self.positional(args, 0)?.str().to_uppercase(),
            "tolower" => self.positional(args, 0)?.str().to_lowercase(),
            "nchar" => self.positional(args, 0)?.str().len_chars().cast(DataType::Int32),
            "paste" | "paste0" => {
                let sep = match args.iter().find(|a| a.name.as_deref() == Some("sep")) {
                    Some(Arg { value: A::Str(s), .. }) => s.clone(),
                    Some(_) => not_ported!("paste with computed sep"),
                    None => if f == "paste" { " ".into() } else { String::new() },
                };
                let parts: Vec<Expr> = args
                    .iter()
                    .filter(|a| a.name.is_none())
                    .map(|a| self.expr(&a.value).map(|e| e.cast(DataType::String).fill_null(lit("NA"))))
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

fn const_value(e: &A) -> Result<Value> {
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

fn value_lit(v: &Value) -> Result<Expr> {
    Ok(match v {
        Value::Num(x) if x.len() == 1 => x[0].map(lit).unwrap_or(lit(NULL)),
        Value::Str(x) if x.len() == 1 => x[0].as_deref().map(lit).unwrap_or(lit(NULL)),
        Value::Bool(x) if x.len() == 1 => x[0].map(lit).unwrap_or(lit(NULL)),
        Value::Num(_) | Value::Str(_) | Value::Bool(_) => not_ported!("vector variables inside verbs (except with %in%)"),
        Value::Null => lit(NULL),
        Value::Frame(_) => bail!("can't use a data frame inside a column expression"),
    })
}

fn value_to_series(name: &str, v: &Value) -> Result<Series> {
    Ok(match v {
        Value::Num(x) => Series::new(name.into(), x.clone()),
        Value::Str(x) => Series::new(name.into(), x.clone()),
        Value::Bool(x) => Series::new(name.into(), x.clone()),
        _ => bail!("not a vector"),
    })
}

fn column_to_value(df: &DataFrame, name: &str) -> Result<Value> {
    let s = df.column(name)?.as_materialized_series().clone();
    Ok(match s.dtype() {
        DataType::String => Value::Str(s.str()?.iter().map(|o| o.map(String::from)).collect()),
        DataType::Boolean => Value::Bool(s.bool()?.iter().collect()),
        dt if dt.is_primitive_numeric() => Value::Num(s.cast(&DataType::Float64)?.f64()?.iter().collect()),
        DataType::Null => Value::Bool(vec![None; s.len()]),
        dt => not_ported!("columns of type {dt}"),
    })
}

fn concat_values(vals: Vec<Value>) -> Result<Value> {
    let rank = |v: &Value| match v {
        Value::Null => 0,
        Value::Bool(_) => 1,
        Value::Num(_) => 2,
        Value::Str(_) => 3,
        Value::Frame(_) => 4,
    };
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

fn scalar_binary(op: &str, l: Value, r: Value) -> Result<Value> {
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

fn fmt_plain(v: &Value) -> String {
    match v {
        Value::Num(x) => x.iter().map(|o| o.map(fmt_num).unwrap_or("NA".into())).collect::<Vec<_>>().join(" "),
        Value::Str(x) => x.iter().map(|o| o.clone().unwrap_or("NA".into())).collect::<Vec<_>>().join(" "),
        Value::Bool(x) => x.iter().map(|o| o.map(|b| if b { "TRUE" } else { "FALSE" }).unwrap_or("NA").to_string()).collect::<Vec<_>>().join(" "),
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
        other => println!("[1] {}", fmt_plain(other)),
    }
    Ok(())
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
