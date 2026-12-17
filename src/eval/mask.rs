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
