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
        let over: Vec<Expr> = fr.groups.iter().map(|g| col(g.as_str())).collect();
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
                        let e = {
                            let mask = Mask { schema: &schema, env: &self.env, over: window.clone() };
                            mask.expr(&a.value)?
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
                } else if by_mode {
                    if groups_opt.is_some() {
                        bail!("Can't supply both `.by` and `.groups`.");
                    }
                    // summarise(.by =) keeps groups in order of first appearance, unsorted
                    let keys: Vec<Expr> = fr.groups.iter().map(|g| col(g.as_str())).collect();
                    Frame { lf: fr.lf.group_by_stable(keys).agg(aggs), groups: vec![] }
                } else {
                    let keys: Vec<Expr> = fr.groups.iter().map(|g| col(g.as_str())).collect();
                    let lf = fr
                        .lf
                        .group_by(keys.clone())
                        .agg(aggs)
                        .sort_by_exprs(keys, SortMultipleOptions::default().with_nulls_last(true).with_maintain_order(true));
                    let groups = match groups_opt.as_deref() {
                        None | Some("drop_last") => fr.groups[..fr.groups.len().saturating_sub(1)].to_vec(),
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
