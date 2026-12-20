//! dplyr's slice family: `slice()`, `slice_head()`, `slice_tail()`,
//! `slice_min()`, `slice_max()`. (`slice_sample()` needs R's RNG and stays
//! on the fallback; see docs/M1-everyday-dplyr.md, open question 1.)
//!
//! dplyr semantics kept here:
//! - grouped data is sliced per group and the rows come out in group-key
//!   order (NA keys last), keeping row order inside each group;
//! - `n` larger than a group takes the whole group; negative `n` means
//!   "all but |n|"; `prop` rounds down;
//! - `slice_min`/`slice_max` sort by `order_by`, keep ties by default, and
//!   put NA last, so NA rows only appear when a group has fewer than `n`
//!   non-NA values;
//! - `slice_*()` take per-call grouping as `by =` (not `.by`); those groups
//!   come out in order of first appearance, not sorted.

use super::select::select_names;
use super::*;

/// Helper column: first row of each `by =` group.
const FIRST: &str = "__g_first_row";
/// Helper column: row number in the input (0-based).
const IDX: &str = "__g_row";

const SLICES: &[&str] = &["slice", "slice_head", "slice_tail", "slice_min", "slice_max"];

enum Size {
    N(f64),
    Prop(f64),
}

impl Interp {
    /// Returns None if `f` isn't a slice verb.
    pub(super) fn slice(&mut self, f: &str, args: &[Arg]) -> Result<Option<Value>> {
        if !SLICES.contains(&f) {
            return Ok(None);
        }
        let fr = self.frame_arg(args)?;
        let schema = fr.lf.clone().collect_schema()?;
        let rest = &args[1..];

        let mut keys = fr.groups.clone();
        let mut per_call = false;
        let mut size = None;
        let mut with_ties = true;
        let mut order_by = None;
        let mut positions = Vec::new();
        for a in rest {
            match a.name.as_deref() {
                Some("by") => {
                    if !fr.groups.is_empty() {
                        bail!("can't supply `by` when `.data` is a grouped data frame");
                    }
                    let sel: Vec<Arg> = match &a.value {
                        A::Call { f, args } if f == "c" => args.clone(),
                        v => vec![Arg { name: None, value: v.clone() }],
                    };
                    keys = select_names(&schema, &sel)?;
                    per_call = true;
                }
                Some("n") if f != "slice" => size = Some(Size::N(self.number(&a.value, "n")?)),
                Some("prop") if f != "slice" => size = Some(Size::Prop(self.number(&a.value, "prop")?)),
                Some("with_ties") if matches!(f, "slice_min" | "slice_max") => {
                    with_ties = match a.value {
                        A::Bool(b) => b,
                        _ => not_ported!("computed with_ties"),
                    }
                }
                Some("order_by") if matches!(f, "slice_min" | "slice_max") => order_by = Some(a.value.clone()),
                Some(o) => not_ported!("{f}({o} =)"),
                None if f == "slice" => positions.push(a.value.clone()),
                None if matches!(f, "slice_min" | "slice_max") && order_by.is_none() => order_by = Some(a.value.clone()),
                None => not_ported!("positional arguments to {f}()"),
            }
        }
        let size = size.unwrap_or(Size::N(1.0));
        // factor keys as labels: Polars can't window on Enum alongside other keys
        let over: Vec<Expr> = keys
            .iter()
            .map(|k| match schema.get(k) {
                Some(DataType::Enum(_, _)) => col(k.as_str()).cast(DataType::String),
                _ => col(k.as_str()),
            })
            .collect();
        let win = |e: Expr| -> Result<Expr> { if over.is_empty() { Ok(e) } else { Ok(e.over(over.clone())?) } };
        let n_rows = win(len().cast(DataType::Int64))?;
        // 1-based position of each row within its group
        let pos = win(col(IDX).cum_count(false).cast(DataType::Int64))?;
        let take = match size {
            Size::N(n) if n >= 0.0 => lit(n.floor() as i64),
            // negative n: all but |n| rows
            Size::N(n) => (n_rows.clone() - lit((-n).floor() as i64)).clip_min(lit(0i64)),
            Size::Prop(p) if (0.0..=1.0).contains(&p) => (n_rows.clone().cast(DataType::Float64) * lit(p)).floor().cast(DataType::Int64),
            Size::Prop(_) => not_ported!("{f}(prop =) outside [0, 1]"),
        };

        let mut lf = fr.lf.with_row_index(IDX, None);
        if per_call {
            // `by =` groups come out in order of first appearance
            lf = lf.with_columns([col(IDX).min().over(over.clone())?.alias(FIRST)]);
        }
        lf = match f {
            "slice_head" => lf.filter(pos.lt_eq(take)),
            "slice_tail" => lf.filter(pos.gt(n_rows - take)),
            "slice" => {
                let (keep, drop) = self.slice_positions(&positions)?;
                match (keep.is_empty(), drop.is_empty()) {
                    (false, true) => lf.filter(pos.is_in(lit(Series::new("p".into(), keep)).implode(true), false)),
                    (true, false) => lf.filter(pos.is_in(lit(Series::new("p".into(), drop)).implode(true), false).not()),
                    (true, true) => lf.filter(lit(false)),
                    (false, false) => bail!("Can't combine positive and negative positions in slice()"),
                }
            }
            _ => {
                let ob = order_by.ok_or_else(|| anyhow!("argument \"order_by\" is missing, with no default"))?;
                let x = Mask { schema: &schema, env: &self.env, over: None }.expr(&ob)?;
                let descending = f == "slice_max";
                let method = if with_ties { RankMethod::Min } else { RankMethod::Ordinal };
                // NA sorts last in both directions: rank it after every value
                let non_na = win(x.clone().is_not_null().sum().cast(DataType::Int64))?;
                let r = win(x.clone().rank(RankOptions { method, descending }, None).cast(DataType::Int64))?;
                let na_rank = if with_ties {
                    non_na + lit(1i64)
                } else {
                    // ties broken by position among the NA rows
                    non_na + win(x.clone().is_null().cast(DataType::Int64).cum_sum(false))?
                };
                let rank = when(x.clone().is_null()).then(na_rank).otherwise(r);
                let sort_opts = SortMultipleOptions::default()
                    .with_order_descending_multi([descending])
                    .with_nulls_last(true)
                    .with_maintain_order(true);
                lf.filter(rank.lt_eq(take)).sort_by_exprs([x], sort_opts)
            }
        };
        if per_call {
            let opts = SortMultipleOptions::default().with_maintain_order(true);
            lf = lf.sort_by_exprs([col(FIRST)], opts);
        } else if !keys.is_empty() {
            // group_by groups come out in key order, NA last
            let opts = SortMultipleOptions::default().with_nulls_last(true).with_maintain_order(true);
            lf = lf.sort_by_exprs(over.clone(), opts);
        }
        let lf = lf.drop(by_name([IDX, FIRST], false, false));
        Ok(Some(Value::Frame(Frame { lf, groups: fr.groups })))
    }

    fn number(&mut self, e: &A, what: &str) -> Result<f64> {
        match self.eval(e)? {
            Value::Num(v) if v.len() == 1 && v[0].is_some() => Ok(v[0].unwrap_or_default()),
            _ => bail!("`{what}` must be a single number"),
        }
    }

    /// Numbers in a slice() position expression: constants, `a:b`, `-x`, `c(...)`.
    fn position_values(&mut self, e: &A) -> Result<Vec<f64>> {
        Ok(match e {
            A::Unary { op, e } if op == "-" => self.position_values(e)?.into_iter().map(|x| -x).collect(),
            A::Call { f, args } if f == "c" => {
                let mut out = Vec::new();
                for a in args {
                    out.extend(self.position_values(&a.value)?);
                }
                out
            }
            A::Binary { op, l, r } if op == ":" => {
                let (a, b) = (self.position_values(l)?, self.position_values(r)?);
                let (a, b) = match (a.as_slice(), b.as_slice()) {
                    ([a], [b]) => (*a, *b),
                    _ => bail!("argument of length 0 or more than 1 in `:`"),
                };
                let n = (b - a).abs().floor() as usize;
                let step = if b >= a { 1.0 } else { -1.0 };
                (0..=n).map(|i| a + step * i as f64).collect()
            }
            other => match self.eval(other)? {
                Value::Num(v) if v.iter().all(|x| x.is_some()) => v.into_iter().flatten().collect(),
                _ => not_ported!("slice() with NA or non-numeric positions"),
            },
        })
    }

    /// Positions for slice(): (keep, drop), 1-based. Only increasing
    /// positive positions are ported (dplyr returns rows in the order the
    /// positions are given, which would need a reorder).
    fn slice_positions(&mut self, exprs: &[A]) -> Result<(Vec<i64>, Vec<i64>)> {
        let mut all = Vec::new();
        for e in exprs {
            for x in self.position_values(e)? {
                if x.fract() != 0.0 {
                    not_ported!("slice() with fractional positions");
                }
                all.push(x as i64);
            }
        }
        let keep: Vec<i64> = all.iter().copied().filter(|&x| x > 0).collect();
        let drop: Vec<i64> = all.iter().copied().filter(|&x| x < 0).map(|x| -x).collect();
        if keep.windows(2).any(|w| w[0] >= w[1]) {
            not_ported!("slice() with positions out of order or repeated");
        }
        Ok((keep, drop))
    }
}
