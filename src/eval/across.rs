//! across(): expand `across(.cols, .fns, .names)` into ordinary named
//! arguments for mutate()/summarise(), the way dplyr does: columns outer,
//! functions inner; default names `{.col}` for one function and
//! `{.col}_{.fn}` for a list.

use super::*;
use super::select::select_names;

/// True if this argument is an unnamed `across(...)` call.
pub(super) fn is_across(a: &Arg) -> bool {
    a.name.is_none() && matches!(&a.value, A::Call { f, .. } if f == "across")
}

enum Fun {
    Name(String),
    Lambda(String, A),
    Formula(A),
}

fn as_fun(e: &A) -> Result<Fun> {
    Ok(match e {
        A::Ident(f) => Fun::Name(f.clone()),
        A::Lambda { params, body } if params.len() == 1 => Fun::Lambda(params[0].clone(), (**body).clone()),
        A::Lambda { .. } => not_ported!("across() functions with more than one argument"),
        A::Unary { op, e } if op == "~" => Fun::Formula((**e).clone()),
        _ => not_ported!("this kind of function in across()"),
    })
}

fn apply(f: &Fun, column: &str) -> A {
    let c = A::Ident(column.to_string());
    match f {
        Fun::Name(n) => A::Call { f: n.clone(), args: vec![Arg { name: None, value: c }] },
        Fun::Lambda(p, body) => substitute(body, &[p.as_str()], &c),
        Fun::Formula(body) => substitute(body, &[".x", "."], &c),
    }
}

/// Replace every reference to one of `names` with `with`.
fn substitute(e: &A, names: &[&str], with: &A) -> A {
    let sub = |x: &A| substitute(x, names, with);
    match e {
        A::Ident(n) if names.contains(&n.as_str()) => with.clone(),
        A::Call { f, args } => A::Call {
            f: f.clone(),
            args: args.iter().map(|a| Arg { name: a.name.clone(), value: sub(&a.value) }).collect(),
        },
        A::Binary { op, l, r } => A::Binary { op: op.clone(), l: Box::new(sub(l)), r: Box::new(sub(r)) },
        A::Unary { op, e } => A::Unary { op: op.clone(), e: Box::new(sub(e)) },
        A::Dollar { obj, name } => A::Dollar { obj: Box::new(sub(obj)), name: name.clone() },
        A::Index { obj, args } => A::Index {
            obj: Box::new(sub(obj)),
            args: args.iter().map(|a| Arg { name: a.name.clone(), value: sub(&a.value) }).collect(),
        },
        A::Block(b) => A::Block(b.iter().map(sub).collect()),
        A::Assign { name, value } => A::Assign { name: name.clone(), value: Box::new(sub(value)) },
        // an inner lambda shadows its own parameters
        A::Lambda { params, body } => {
            let inner: Vec<&str> = names.iter().copied().filter(|n| !params.iter().any(|p| p == n)).collect();
            A::Lambda { params: params.clone(), body: Box::new(substitute(body, &inner, with)) }
        }
        other => other.clone(),
    }
}

/// Expand one `across(...)` call into named arguments.
pub(super) fn expand_across(call: &A, schema: &Schema, groups: &[String]) -> Result<Vec<Arg>> {
    let A::Call { args, .. } = call else { bail!("not an across() call") };
    let mut cols: Option<&A> = None;
    let mut fns: Option<&A> = None;
    let mut names_spec: Option<String> = None;
    let mut pos = 0;
    for a in args {
        match a.name.as_deref() {
            Some(".cols") => cols = Some(&a.value),
            Some(".fns") => fns = Some(&a.value),
            Some(".names") => match &a.value {
                A::Str(s) => names_spec = Some(s.clone()),
                _ => not_ported!("computed .names in across()"),
            },
            Some(n) => not_ported!("across() argument {n} (pass extra arguments inside a lambda)"),
            None => {
                match pos {
                    0 => cols = Some(&a.value),
                    1 => fns = Some(&a.value),
                    _ => not_ported!("extra positional arguments to across()"),
                }
                pos += 1;
            }
        }
    }
    let selected = match cols {
        Some(c) => select_names(schema, &[Arg { name: None, value: c.clone() }])?,
        None => schema.iter_names().map(|n| n.to_string()).collect(),
    };
    let selected: Vec<String> = selected.into_iter().filter(|c| !groups.contains(c)).collect();

    let fns = fns.ok_or_else(|| anyhow::Error::new(NotPorted("across() without functions".into())))?;
    let (list, funs): (bool, Vec<(String, Fun)>) = match fns {
        A::Call { f, args } if f == "list" => (
            true,
            args.iter()
                .enumerate()
                .map(|(i, a)| Ok((a.name.clone().unwrap_or_else(|| (i + 1).to_string()), as_fun(&a.value)?)))
                .collect::<Result<_>>()?,
        ),
        other => (false, vec![(String::new(), as_fun(other)?)]),
    };
    let spec = names_spec.unwrap_or_else(|| if list { "{.col}_{.fn}".into() } else { "{.col}".into() });

    let mut out = Vec::new();
    for c in &selected {
        for (fname, fun) in &funs {
            let name = spec.replace("{.col}", c).replace("{col}", c).replace("{.fn}", fname).replace("{fn}", fname);
            out.push(Arg { name: Some(name), value: apply(fun, c) });
        }
    }
    Ok(out)
}
