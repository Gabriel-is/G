//! tidyselect: column selection for select(), distinct().

use super::*;

/// tidyselect, the common parts.
pub(super) fn select_names(schema: &Schema, args: &[Arg]) -> Result<Vec<String>> {
    let all: Vec<String> = schema.iter_names().map(|n| n.to_string()).collect();
    let mut out: Vec<String> = Vec::new();
    let mut excluded = Vec::new();
    let mut any_positive = false;
    fn resolve(all: &[String], schema: &Schema, e: &A) -> Result<Vec<String>> {
        Ok(match e {
            A::Call { f, args } if f == "c" => {
                let mut out: Vec<String> = Vec::new();
                for a in args {
                    for n in resolve(all, schema, &a.value)? {
                        if !out.contains(&n) {
                            out.push(n);
                        }
                    }
                }
                out
            }
            A::Call { f, args } if f == "where" => {
                let pred = match args.first().map(|a| &a.value) {
                    Some(A::Ident(p)) => p.as_str(),
                    _ => not_ported!("where() with anything but a type predicate"),
                };
                let keep = |dt: &DataType| match pred {
                    "is.numeric" => dt.is_primitive_numeric(),
                    "is.double" => dt.is_float(),
                    "is.integer" => dt.is_integer(),
                    "is.character" => dt == &DataType::String,
                    "is.logical" => dt == &DataType::Boolean,
                    _ => false,
                };
                if !["is.numeric", "is.double", "is.integer", "is.character", "is.logical"].contains(&pred) {
                    not_ported!("where({pred})");
                }
                schema.iter().filter(|(_, dt)| keep(dt)).map(|(n, _)| n.to_string()).collect()
            }
            A::Ident(n) | A::Str(n) => {
                if !all.contains(n) {
                    bail!("Column `{n}` doesn't exist.");
                }
                vec![n.clone()]
            }
            A::Binary { op, l, r } if op == ":" => {
                let a = resolve(all, schema, l)?[0].clone();
                let b = resolve(all, schema, r)?[0].clone();
                let pos = |n: &str| all.iter().position(|x| x == n).ok_or_else(|| anyhow!("Column `{n}` doesn't exist."));
                let (i, j) = (pos(&a)?, pos(&b)?);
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
            A::Num(i) if *i >= 1.0 && i.fract() == 0.0 => {
                vec![all.get(*i as usize - 1).cloned().ok_or_else(|| anyhow!("Can't select columns past the end: location {i} doesn't exist."))?]
            }
            A::Num(_) => not_ported!("selecting by zero, negative or fractional positions"),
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
            A::Unary { op, e } if op == "-" => excluded.extend(resolve(&all, schema, e)?),
            A::Unary { op, e } if op == "!" => excluded.extend(resolve(&all, schema, e)?),
            e => {
                any_positive = true;
                for n in resolve(&all, schema, e)? {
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
