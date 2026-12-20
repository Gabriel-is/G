//! dplyr verbs. Each verb takes a frame and returns a frame (lazy).

use super::*;
use super::across::{expand_across, is_across};
use super::select::select_names;

impl Interp {
    /// dplyr verbs. Returns None if `f` isn't a verb.
    pub(super) fn verb(&mut self, f: &str, args: &[Arg]) -> Result<Option<Value>> {
        let verbs = [
            "filter", "mutate", "select", "rename", "group_by", "ungroup", "summarise", "summarize", "arrange", "head",
            "slice_head", "count", "distinct", "transmute", "pull",
        ];
        if !verbs.contains(&f) {
            return Ok(None);
        }
        let fr = self.frame_arg(args)?;
        let mut schema = fr.lf.clone().collect_schema()?;
        // `.by = cols`: group for this one operation, return ungrouped
        let mut by: Option<Vec<String>> = None;
        let mut rest_owned: Vec<Arg> = Vec::new();
        for a in &args[1..] {
            if a.name.as_deref() == Some(".by") {
                if !["filter", "mutate", "transmute", "summarise", "summarize"].contains(&f) {
                    not_ported!(".by in {f}()");
                }
                if !fr.groups.is_empty() {
                    bail!("Can't supply `.by` when `.data` is a grouped data frame.");
                }
                by = Some(select_names(&schema, &[Arg { name: None, value: a.value.clone() }])?);
            } else {
                rest_owned.push(a.clone());
            }
        }
        let rest = &rest_owned[..];
        let by_mode = by.is_some();
        let fr = match by {
            Some(b) => Frame { lf: fr.lf, groups: b },
            None => fr,
        };
        // window keys: factors as labels (Polars can't window on Enum with other keys)
        let over: Vec<Expr> = fr
            .groups
            .iter()
            .map(|g| match schema.get(g) {
                Some(DataType::Enum(_, _)) => col(g.as_str()).cast(DataType::String),
                _ => col(g.as_str()),
            })
            .collect();
        let window = if over.is_empty() { None } else { Some(over.clone()) };
        let out = match f {
            "filter" => {
                let mask = Mask { schema: &schema, env: &self.env, over: window };
                let mut pred: Option<Expr> = None;
                for a in rest {
                    match a.name.as_deref() {
                        Some(n) if n.starts_with('.') => not_ported!("filter option {n}"),
                        Some(_) => bail!("We detected a named input. This usually means that you've used `=` instead of `==`."),
                        None => {}
                    }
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
                for a0 in rest {
                  let items = if is_across(a0) { expand_across(&a0.value, &schema, &fr.groups)? } else { vec![a0.clone()] };
                  for a in &items {
                    let name = match &a.name {
                        Some(n) if n.starts_with('.') => not_ported!("mutate option {n}"),
                        Some(n) => n.clone(),
                        None => not_ported!("unnamed mutate expressions"),
                    };
                    if let A::Null = a.value {
                        lf = lf.drop(by_name([name.as_str()], true, false));
                    } else {
                        let value = self.resolve_factor_levels(&a.value, &lf, &schema)?;
                        let e = {
                            let mask = Mask { schema: &schema, env: &self.env, over: window.clone() };
                            mask.expr(&value)?
                        };
                        lf = lf.with_columns([e.alias(name.as_str())]);
                        created.push(name);
                    }
                    schema = lf.collect_schema()?;
                  }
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
                        (None, _) => not_ported!("group_by on unnamed computed expressions"),
                        (Some(_), _) => {}
                    }
                }
                // group_by(name = expr): computed like mutate (with the current groups)
                let mut lf = fr.lf;
                let mut groups2 = Vec::new();
                for a in rest {
                    match (&a.name, &a.value) {
                        (None, A::Ident(n)) | (None, A::Str(n)) => groups2.push(n.clone()),
                        (Some(n), e) => {
                            let e = self.resolve_factor_levels(e, &lf, &schema)?;
                            let ex = {
                                let mask = Mask { schema: &schema, env: &self.env, over: window.clone() };
                                mask.expr(&e)?
                            };
                            lf = lf.with_columns([ex.alias(n.as_str())]);
                            schema = lf.collect_schema()?;
                            groups2.push(n.clone());
                        }
                        _ => {}
                    }
                }
                let _ = groups;
                Frame { lf, groups: groups2 }
            }
            "ungroup" => Frame { lf: fr.lf, groups: vec![] },
            "summarise" | "summarize" => {
                let mut groups_opt = None;
                // Stage 1 (per-group aggregates) and stage 2 (expressions over the
                // summary row: earlier summaries, group keys, constants).
                let mut aggs: Vec<Expr> = Vec::new();
                let mut post: Vec<(String, A)> = Vec::new();
                let mut names: Vec<String> = Vec::new();
                {
                    let mask = Mask { schema: &schema, env: &self.env, over: None };
                    let mut expanded = Vec::new();
                    for a in rest {
                        if is_across(a) {
                            expanded.extend(expand_across(&a.value, &schema, &fr.groups)?);
                        } else {
                            expanded.push(a.clone());
                        }
                    }
                    for a in &expanded {
                        match &a.name {
                            Some(n) if n == ".groups" => groups_opt = Some(lit_string(&a.value)?),
                            Some(n) if n.starts_with('.') => not_ported!("summarise option {n}"),
                            Some(n) => {
                                let uses_earlier = names.iter().any(|x| expr_mentions(&a.value, x));
                                let data_cols: Vec<String> = idents(&a.value)
                                    .into_iter()
                                    .filter(|i| schema.contains(i) && !names.contains(i)) // group keys are per-row vectors here too
                                    .collect();
                                if uses_earlier || (!contains_agg(&a.value) && data_cols.is_empty()) {
                                    if !data_cols.is_empty() {
                                        not_ported!("summarise expressions mixing earlier summaries with data columns");
                                    }
                                    post.push((n.clone(), a.value.clone()));
                                } else if !contains_agg(&a.value) {
                                    not_ported!("summarise expressions that return more than one row per group");
                                } else {
                                    aggs.push(mask.expr(&a.value)?.alias(n.as_str()));
                                }
                                if !names.contains(n) {
                                    names.push(n.clone());
                                }
                            }
                            None => not_ported!("unnamed summarise expressions"),
                        }
                    }
                }
                let keys: Vec<Expr> = fr.groups.iter().map(|g| col(g.as_str())).collect();
                let (gkeys, restore) = group_key_exprs(&schema, &fr.groups);
                let (lf, groups) = if fr.groups.is_empty() {
                    let lf = if aggs.is_empty() { fr.lf.select([len().alias("__g_one")]) } else { fr.lf.select(aggs) };
                    (lf, vec![])
                } else if by_mode {
                    if groups_opt.is_some() {
                        bail!("Can't supply both `.by` and `.groups`.");
                    }
                    // summarise(.by =) keeps groups in order of first appearance, unsorted
                    (fr.lf.group_by_stable(gkeys.clone()).agg(aggs).with_columns(restore.clone()), vec![])
                } else {
                    let lf = fr
                        .lf
                        .group_by(gkeys.clone())
                        .agg(aggs)
                        .with_columns(restore.clone())
                        .sort_by_exprs(self.key_sort(&schema, &fr.groups)?, SortMultipleOptions::default().with_nulls_last(true).with_maintain_order(true));
                    let groups = match groups_opt.as_deref() {
                        None | Some("drop_last") => fr.groups[..fr.groups.len().saturating_sub(1)].to_vec(),
                        Some("drop") => vec![],
                        Some("keep") => fr.groups.clone(),
                        Some(o) => not_ported!(".groups = \"{o}\""),
                    };
                    (lf, groups)
                };
                // Stage 2, in argument order, each seeing the ones before it.
                let mut lf = lf;
                let window = if fr.groups.is_empty() { None } else { Some(keys.clone()) };
                for (n, e) in &post {
                    let sch = lf.collect_schema()?;
                    let expr = {
                        let mask = Mask { schema: &sch, env: &self.env, over: window.clone() };
                        mask.expr(e)?
                    };
                    lf = lf.with_columns([expr.alias(n.as_str())]);
                }
                // dplyr column order: group keys, then summaries in argument order
                let mut order: Vec<Expr> = keys;
                order.extend(names.iter().map(|n| col(n.as_str())));
                Frame { lf: lf.select(order), groups }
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
                            let a = args.first().ok_or_else(|| anyhow!("desc() needs an argument"))?;
                            by.push(mask.sort_key(&a.value)?);
                            desc.push(true);
                        }
                        v => {
                            by.push(mask.sort_key(v)?);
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
                    let (k, restore) = group_key_exprs(&schema, &keys);
                    fr.lf
                        .group_by(k)
                        .agg([n_expr])
                        .with_columns(restore)
                        .sort_by_exprs(self.key_sort(&schema, &keys)?, SortMultipleOptions::default().with_nulls_last(true).with_maintain_order(true))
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
                let (labels, restore) = group_key_exprs(&schema, &names);
                let _ = exprs;
                Frame {
                    lf: fr.lf.select(labels).unique_stable(None, UniqueKeepStrategy::First).with_columns(restore),
                    groups: vec![],
                }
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
        let out = if by_mode { Frame { lf: out.lf, groups: vec![] } } else { out };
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

impl Interp {
    /// Sort expressions for group keys: factors sort by level order (as codes).
    fn key_sort(&self, schema: &Schema, keys: &[String]) -> Result<Vec<Expr>> {
        let mask = Mask { schema, env: &self.env, over: None };
        keys.iter().map(|k| mask.sort_key(&A::Ident(k.clone()))).collect()
    }

    /// `factor(x)` with no levels needs the data: R's levels are the sorted
    /// unique values. Compute them and rewrite to `factor(x, levels = c(...))`.
    fn resolve_factor_levels(&self, e: &A, lf: &LazyFrame, schema: &Schema) -> Result<A> {
        let rec = |x: &A| self.resolve_factor_levels(x, lf, schema);
        Ok(match e {
            A::Call { f, args }
                if f == "factor" && args.len() == 1 && args[0].name.is_none() =>
            {
                let inner = rec(&args[0].value)?;
                let ex = Mask { schema, env: &self.env, over: None }.expr(&inner)?;
                let df = lf.clone().select([ex.alias("__lv")]).collect()?;
                let col0 = df.column("__lv")?;
                if col0.dtype() != &DataType::String {
                    not_ported!("factor() of non-character values without levels");
                }
                // R sorts levels with the C locale here (byte order), dropping NA
                let mut levels: Vec<String> = col0.str()?.iter().flatten().map(String::from).collect();
                levels.sort();
                levels.dedup();
                let lv = A::Call { f: "c".into(), args: levels.into_iter().map(|l| Arg { name: None, value: A::Str(l) }).collect() };
                A::Call { f: f.clone(), args: vec![Arg { name: None, value: inner }, Arg { name: Some("levels".into()), value: lv }] }
            }
            A::Call { f, args } => A::Call {
                f: f.clone(),
                args: args.iter().map(|a| Ok(Arg { name: a.name.clone(), value: rec(&a.value)? })).collect::<Result<_>>()?,
            },
            A::Binary { op, l, r } => A::Binary { op: op.clone(), l: Box::new(rec(l)?), r: Box::new(rec(r)?) },
            A::Unary { op, e } => A::Unary { op: op.clone(), e: Box::new(rec(e)?) },
            other => other.clone(),
        })
    }
}

/// Group-by key expressions. Polars can't group on a factor (Enum) mixed
/// with other keys, so factors are grouped by label and cast back after.
fn group_key_exprs(schema: &Schema, keys: &[String]) -> (Vec<Expr>, Vec<Expr>) {
    let mut gk = Vec::new();
    let mut restore = Vec::new();
    for k in keys {
        match schema.get(k) {
            Some(dt @ DataType::Enum(_, _)) => {
                gk.push(col(k.as_str()).cast(DataType::String).alias(k.as_str()));
                restore.push(col(k.as_str()).cast(dt.clone()));
            }
            _ => gk.push(col(k.as_str())),
        }
    }
    (gk, restore)
}

/// Identifiers an expression refers to (outside lambdas).
fn idents(e: &A) -> Vec<String> {
    let mut out = Vec::new();
    fn walk(e: &A, out: &mut Vec<String>) {
        match e {
            A::Ident(n) => out.push(n.clone()),
            A::Call { args, .. } => args.iter().for_each(|a| walk(&a.value, out)),
            A::Binary { l, r, .. } => {
                walk(l, out);
                walk(r, out)
            }
            A::Unary { e, .. } => walk(e, out),
            _ => {}
        }
    }
    walk(e, &mut out);
    out
}

/// Does the expression call an aggregate (one value per group)?
fn contains_agg(e: &A) -> bool {
    const AGG: &[&str] = &["mean", "sum", "min", "max", "median", "sd", "var", "n", "n_distinct", "first", "last"];
    match e {
        A::Call { f, args } => AGG.contains(&f.as_str()) || args.iter().any(|a| contains_agg(&a.value)),
        A::Binary { l, r, .. } => contains_agg(l) || contains_agg(r),
        A::Unary { e, .. } => contains_agg(e),
        _ => false,
    }
}
