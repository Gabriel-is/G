//! tidyr pivots: `pivot_longer()` and `pivot_wider()`, the common forms.
//!
//! tidyr semantics kept here:
//! - `pivot_longer`: the kept columns, then `names_to`, then `values_to`;
//!   each input row becomes one row per pivoted column, in column order
//!   (row-major);
//! - `pivot_wider`: one row per distinct combination of the id columns, in
//!   order of first appearance; new columns in order of first appearance of
//!   `names_from`; `values_fill` fills only combinations that don't exist,
//!   never an NA that is in the data.

use super::select::select_names;
use super::*;

const ROW: &str = "__g_row";
const ORD: &str = "__g_col";

impl Interp {
    /// Returns None if `f` isn't a tidyr pivot.
    pub(super) fn tidyr(&mut self, f: &str, args: &[Arg]) -> Result<Option<Value>> {
        match f {
            "pivot_longer" => self.pivot_longer(args).map(Some),
            "pivot_wider" => self.pivot_wider(args).map(Some),
            _ => Ok(None),
        }
    }

    fn pivot_longer(&mut self, args: &[Arg]) -> Result<Value> {
        let fr = self.frame_arg(args)?;
        if !fr.groups.is_empty() {
            not_ported!("pivot_longer on grouped data");
        }
        let schema = fr.lf.clone().collect_schema()?;
        let mut cols_arg = None;
        let mut names_to = "name".to_string();
        let mut values_to = "value".to_string();
        let mut drop_na = false;
        let mut prefix = None;
        for a in &args[1..] {
            match a.name.as_deref() {
                None | Some("cols") if cols_arg.is_none() => cols_arg = Some(a.value.clone()),
                Some("names_to") => names_to = self.string_arg(std::slice::from_ref(a), 0, "names_to")?,
                Some("values_to") => values_to = self.string_arg(std::slice::from_ref(a), 0, "values_to")?,
                Some("names_prefix") => prefix = Some(self.string_arg(std::slice::from_ref(a), 0, "names_prefix")?),
                Some("values_drop_na") => {
                    drop_na = match a.value {
                        A::Bool(b) => b,
                        _ => not_ported!("computed values_drop_na"),
                    }
                }
                Some(o) => not_ported!("pivot_longer({o} =)"),
                None => not_ported!("extra positional arguments to pivot_longer()"),
            }
        }
        let cols_arg = cols_arg.ok_or_else(|| anyhow!("`cols` must select at least one column."))?;
        let sel: Vec<Arg> = match &cols_arg {
            A::Call { f, args } if f == "c" => args.clone(),
            // -c(a, b) is -a, -b
            A::Unary { op, e } if op == "-" || op == "!" => match &**e {
                A::Call { f, args } if f == "c" => args
                    .iter()
                    .map(|a| Arg { name: None, value: A::Unary { op: op.clone(), e: Box::new(a.value.clone()) } })
                    .collect(),
                _ => vec![Arg { name: None, value: cols_arg.clone() }],
            },
            v => vec![Arg { name: None, value: v.clone() }],
        };
        let pivot = select_names(&schema, &sel)?;
        if pivot.is_empty() {
            bail!("`cols` must select at least one column.");
        }
        let dtypes: Vec<&DataType> = pivot.iter().filter_map(|c| schema.get(c.as_str())).collect();
        let all_num = dtypes.iter().all(|d| d.is_primitive_numeric());
        let all_str = dtypes.iter().all(|d| matches!(d, DataType::String));
        let all_bool = dtypes.iter().all(|d| matches!(d, DataType::Boolean));
        if !(all_num || all_str || all_bool) {
            not_ported!("pivot_longer over columns of different types");
        }
        let keep: Vec<String> = schema.iter_names().map(|n| n.to_string()).filter(|n| !pivot.contains(n)).collect();
        if keep.contains(&names_to) || keep.contains(&values_to) {
            not_ported!("pivot_longer where names_to/values_to clash with kept columns");
        }
        let mut lf = fr.lf.with_row_index(ROW, None);
        if all_num {
            lf = lf.with_columns(pivot.iter().map(|c| col(c.as_str()).cast(DataType::Float64)).collect::<Vec<_>>());
        }
        // one slice per pivoted column, stacked, then sorted row-major
        let parts: Vec<LazyFrame> = pivot
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let mut sel: Vec<Expr> = vec![col(ROW)];
                sel.extend(keep.iter().map(|k| col(k.as_str())));
                sel.push(lit(c.as_str()).alias(names_to.as_str()));
                sel.push(col(c.as_str()).alias(values_to.as_str()));
                sel.push(lit(i as i64).alias(ORD));
                lf.clone().select(sel)
            })
            .collect();
        let mut lf = concat(parts, UnionArgs::default())?
            .sort_by_exprs([col(ROW), col(ORD)], SortMultipleOptions::default().with_maintain_order(true));
        if drop_na {
            lf = lf.filter(col(values_to.as_str()).is_not_null());
        }
        if let Some(p) = prefix {
            lf = lf.with_columns([col(names_to.as_str()).str().strip_prefix(lit(p.as_str()))]);
        }
        let mut out: Vec<Expr> = keep.iter().map(|k| col(k.as_str())).collect();
        out.push(col(names_to.as_str()));
        out.push(col(values_to.as_str()));
        Ok(Value::Frame(Frame { lf: lf.select(out), groups: vec![] }))
    }

    fn pivot_wider(&mut self, args: &[Arg]) -> Result<Value> {
        let fr = self.frame_arg(args)?;
        if !fr.groups.is_empty() {
            not_ported!("pivot_wider on grouped data");
        }
        let schema = fr.lf.clone().collect_schema()?;
        let mut names_from = "name".to_string();
        let mut values_from = "value".to_string();
        let mut fill: Option<Value> = None;
        let mut prefix = String::new();
        for a in &args[1..] {
            let one = |a: &Arg| -> Result<String> {
                match &a.value {
                    A::Ident(n) | A::Str(n) => Ok(n.clone()),
                    _ => not_ported!("pivot_wider with more than one names_from/values_from column"),
                }
            };
            match a.name.as_deref() {
                Some("names_from") => names_from = one(a)?,
                Some("values_from") => values_from = one(a)?,
                Some("values_fill") => fill = Some(self.eval(&a.value)?),
                Some("names_prefix") => prefix = self.string_arg(std::slice::from_ref(a), 0, "names_prefix")?,
                Some(o) => not_ported!("pivot_wider({o} =)"),
                None => not_ported!("positional arguments to pivot_wider()"),
            }
        }
        for c in [&names_from, &values_from] {
            if !schema.contains(c) {
                bail!("Can't select columns that don't exist. Column `{c}` doesn't exist.");
            }
        }
        let ids: Vec<String> =
            schema.iter_names().map(|n| n.to_string()).filter(|n| *n != names_from && *n != values_from).collect();
        if ids.is_empty() {
            not_ported!("pivot_wider with no id columns");
        }
        // distinct names, in order of first appearance
        let names_df = fr.lf.clone().select([col(names_from.as_str())]).unique_stable(None, UniqueKeepStrategy::First).collect()?;
        let names = column_to_value(&names_df, &names_from)?;
        // (column label, key value; None = NA)
        let (labels, keys): (Vec<String>, Vec<Option<Expr>>) = match names {
            Value::Str(v) => v.into_iter().map(|s| (s.clone().unwrap_or("NA".into()), s.map(|s| lit(s.as_str())))).unzip(),
            Value::Num(v) => v.into_iter().map(|x| (x.map(fmt_num).unwrap_or("NA".into()), x.map(lit))).unzip(),
            Value::Bool(v) => v.into_iter().map(|b| (b.map(|b| if b { "TRUE" } else { "FALSE" }.to_string()).unwrap_or("NA".into()), b.map(lit))).unzip(),
            _ => not_ported!("names_from of this type"),
        };
        let id_exprs: Vec<Expr> = ids.iter().map(|c| col(c.as_str())).collect();
        // tidyr makes list-columns when an id/name pair repeats; g doesn't
        let dup = fr
            .lf
            .clone()
            .group_by([id_exprs.clone(), vec![col(names_from.as_str())]].concat())
            .agg([len().alias("n")])
            .select([col("n").max()])
            .collect()?;
        if dup.column("n")?.as_materialized_series().cast(&DataType::Int64)?.i64()?.get(0).unwrap_or(0) > 1 {
            not_ported!("pivot_wider where values aren't uniquely identified (tidyr makes list-columns)");
        }
        let fill_lit = match &fill {
            None => None,
            Some(v) => Some(value_lit(v)?),
        };
        let mut aggs = Vec::new();
        let mut out_names = Vec::new();
        for (label, key) in labels.iter().zip(keys) {
            let name = format!("{prefix}{label}");
            if ids.contains(&name) || out_names.contains(&name) {
                not_ported!("pivot_wider where a new column name clashes (`{name}`)");
            }
            let hit = match key {
                Some(k) => col(names_from.as_str()).eq(k),
                None => col(names_from.as_str()).is_null(),
            };
            let hit = hit.fill_null(lit(false));
            let v = col(values_from.as_str()).filter(hit.clone()).first();
            let v = match &fill_lit {
                Some(fl) => when(hit.sum().eq(lit(0))).then(fl.clone()).otherwise(v),
                None => v,
            };
            aggs.push(v.alias(name.as_str()));
            out_names.push(name);
        }
        let lf = fr.lf.group_by_stable(id_exprs).agg(aggs);
        Ok(Value::Frame(Frame { lf, groups: vec![] }))
    }
}
