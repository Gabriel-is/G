//! dplyr two-table verbs: mutating joins (`left_join`, `inner_join`,
//! `right_join`, `full_join`) and filtering joins (`semi_join`,
//! `anti_join`).
//!
//! dplyr semantics kept here:
//! - output columns are x's columns, then y's non-key columns;
//! - non-key columns found in both tables get `suffix` (".x", ".y");
//! - rows come in x order, each x row followed by its matches in y order;
//!   `full_join` then appends y rows with no match, in y order, and
//!   `right_join` keeps matched rows in x order followed by unmatched y rows;
//! - NA keys match each other (`na_matches = "na"`, dplyr's default);
//! - x's groups are kept.

use super::*;

const JOINS: &[&str] = &["left_join", "inner_join", "right_join", "full_join", "semi_join", "anti_join"];

/// Marker column used to tell which full-join rows came from y.
const FROM_Y: &str = "__g_from_y";

impl Interp {
    /// Returns None if `f` isn't a join.
    pub(super) fn join(&mut self, f: &str, args: &[Arg]) -> Result<Option<Value>> {
        if !JOINS.contains(&f) {
            return Ok(None);
        }
        let x = self.frame_arg(args)?;
        let y_arg = args
            .iter()
            .skip(1)
            .find(|a| a.name.as_deref() == Some("y"))
            .or_else(|| args.iter().skip(1).find(|a| a.name.is_none()))
            .ok_or_else(|| anyhow!("argument \"y\" is missing, with no default"))?;
        let y = match self.eval(&y_arg.value)? {
            Value::Frame(f) => f,
            v => bail!("`y` must be a data frame, not {}", v.type_name()),
        };
        let mut by_arg = None;
        let mut suffix = (".x".to_string(), ".y".to_string());
        for a in args.iter().skip(1) {
            match a.name.as_deref() {
                None | Some("y") => {}
                Some("by") => by_arg = Some(a.value.clone()),
                Some("suffix") => match self.eval(&a.value)? {
                    Value::Str(s) if s.len() == 2 && s.iter().all(|x| x.is_some()) => {
                        suffix = (s[0].clone().unwrap_or_default(), s[1].clone().unwrap_or_default())
                    }
                    _ => bail!("`suffix` must be a character vector of length 2"),
                },
                // na_matches = "na" is the default and what g does
                Some("na_matches") if matches!(&a.value, A::Str(s) if s == "na") => {}
                Some(o) => not_ported!("{f}({o} =)"),
            }
        }

        let xs = x.lf.clone().collect_schema()?;
        let ys = y.lf.clone().collect_schema()?;
        let x_names: Vec<String> = xs.iter_names().map(|n| n.to_string()).collect();
        let y_names: Vec<String> = ys.iter_names().map(|n| n.to_string()).collect();
        let by = match &by_arg {
            Some(e) => self.join_keys(e)?,
            None => {
                let common: Vec<(String, String)> =
                    x_names.iter().filter(|n| y_names.contains(n)).map(|n| (n.clone(), n.clone())).collect();
                if common.is_empty() {
                    bail!("`by` must be supplied when `x` and `y` have no common variables.");
                }
                let list: Vec<&str> = common.iter().map(|(a, _)| a.as_str()).collect();
                eprintln!("Joining with `by = join_by({})`", list.join(", "));
                common
            }
        };
        for (a, b) in &by {
            if !x_names.contains(a) {
                bail!("Join columns in `x` must be present in the data. Problem with `{a}`.");
            }
            if !y_names.contains(b) {
                bail!("Join columns in `y` must be present in the data. Problem with `{b}`.");
            }
        }
        let x_keys: Vec<&str> = by.iter().map(|(a, _)| a.as_str()).collect();
        let y_keys: Vec<&str> = by.iter().map(|(_, b)| b.as_str()).collect();

        let filtering = matches!(f, "semi_join" | "anti_join");
        if let Some(n) = y_names.iter().find(|n| !y_keys.contains(&n.as_str()) && x_keys.contains(&n.as_str())) {
            if !filtering && by.iter().any(|(a, b)| a == n && a != b) {
                not_ported!("{f} where a y column shares a name with a renamed x key (`{n}`)");
            }
        }
        // y's key columns take x's key names, so keys line up and coalesce.
        let mut y_old = Vec::new();
        let mut y_new = Vec::new();
        let mut x_old = Vec::new();
        let mut x_new = Vec::new();
        let y_rest: Vec<&String> = y_names.iter().filter(|n| !y_keys.contains(&n.as_str())).collect();
        for (a, b) in &by {
            if a != b {
                y_old.push(b.clone());
                y_new.push(a.clone());
            }
        }
        if !filtering {
            for n in &y_rest {
                // a y column clashes with any x column that isn't itself a key
                // carrying the same name after the key rename
                if x_names.contains(n) {
                    if !x_keys.contains(&n.as_str()) {
                        x_old.push((*n).clone());
                        x_new.push(format!("{n}{}", suffix.0));
                    }
                    y_old.push((*n).clone());
                    y_new.push(format!("{n}{}", suffix.1));
                }
            }
        }
        // final column order: x columns (renamed), then y non-key columns (renamed)
        let mut out_cols: Vec<String> = x_names
            .iter()
            .map(|n| x_old.iter().position(|o| o == n).map(|i| x_new[i].clone()).unwrap_or(n.clone()))
            .collect();
        if !filtering {
            for n in &y_rest {
                let n = y_old.iter().position(|o| o == *n).map(|i| y_new[i].clone()).unwrap_or((*n).clone());
                if out_cols.contains(&n) {
                    not_ported!("{f} where suffixed names collide with existing columns (`{n}`)");
                }
                out_cols.push(n);
            }
        }

        let xl = if x_old.is_empty() { x.lf } else { x.lf.rename(x_old, x_new, true) };
        let yl = if y_old.is_empty() { y.lf } else { y.lf.rename(y_old, y_new, true) };
        let on: Vec<Expr> = x_keys.iter().map(|k| col(*k)).collect();
        let args_for = |how: JoinType, order: MaintainOrderJoin| {
            let mut ja = JoinArgs::new(how).with_coalesce(JoinCoalesce::CoalesceColumns);
            ja.nulls_equal = true;
            ja.maintain_order = order;
            ja
        };
        let lf = match f {
            "left_join" => xl.join(yl, on.clone(), on, args_for(JoinType::Left, MaintainOrderJoin::LeftRight)),
            "inner_join" => xl.join(yl, on.clone(), on, args_for(JoinType::Inner, MaintainOrderJoin::LeftRight)),
            "full_join" => xl.join(yl, on.clone(), on, args_for(JoinType::Full, MaintainOrderJoin::LeftRight)),
            "right_join" => {
                // full join, then drop x rows that found no y row
                let yl = yl.with_columns([lit(true).alias(FROM_Y)]);
                xl.join(yl, on.clone(), on, args_for(JoinType::Full, MaintainOrderJoin::LeftRight))
                    .filter(col(FROM_Y).is_not_null())
            }
            "semi_join" => xl.join(yl, on.clone(), on, args_for(JoinType::Semi, MaintainOrderJoin::Left)),
            "anti_join" => xl.join(yl, on.clone(), on, args_for(JoinType::Anti, MaintainOrderJoin::Left)),
            _ => unreachable!(),
        };
        let lf = lf.select(out_cols.iter().map(|c| col(c.as_str())).collect::<Vec<_>>());
        Ok(Some(Value::Frame(Frame { lf, groups: x.groups })))
    }

    /// `by =` as (x column, y column) pairs: "k", c("a" = "b", "k"), a
    /// character variable, or join_by(a == b, k).
    fn join_keys(&mut self, e: &A) -> Result<Vec<(String, String)>> {
        Ok(match e {
            A::Str(s) => vec![(s.clone(), s.clone())],
            A::Call { f, args } if f == "c" => {
                let mut out = Vec::new();
                for a in args {
                    let v = match &a.value {
                        A::Str(s) => s.clone(),
                        _ => not_ported!("computed `by` entries"),
                    };
                    out.push((a.name.clone().unwrap_or(v.clone()), v));
                }
                out
            }
            A::Call { f, args } if f == "join_by" => {
                let mut out = Vec::new();
                for a in args {
                    match &a.value {
                        A::Ident(k) => out.push((k.clone(), k.clone())),
                        A::Binary { op, l, r } if op == "==" => match (&**l, &**r) {
                            (A::Ident(a), A::Ident(b)) => out.push((a.clone(), b.clone())),
                            _ => not_ported!("join_by() with computed sides"),
                        },
                        _ => not_ported!("join_by() inequality, rolling or overlap conditions"),
                    }
                }
                out
            }
            // a variable could hold a named vector, and g's values don't keep
            // names yet, so `by = keys` would silently join on the wrong pair
            A::Ident(_) => not_ported!("`by =` given as a variable"),
            _ => not_ported!("this kind of `by`"),
        })
    }
}
