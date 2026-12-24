//! stringr (and the base-R string helpers it overlaps) on Polars' string
//! namespace. stringr uses ICU regular expressions and Polars uses Rust's
//! `regex` crate: the common syntax is the same, and patterns that only ICU
//! supports (lookaround, backreferences) fall back to GNU R.

use super::*;

/// Reject ICU-only regex syntax so it falls back instead of failing or
/// silently matching differently.
fn check_regex(p: &str) -> Result<()> {
    for bad in ["(?=", "(?!", "(?<=", "(?<!", "\\1", "\\2", "\\3", "\\p{", "\\P{", "[[:"] {
        if p.contains(bad) {
            not_ported!("regex syntax {bad} (ICU-only or not yet translated)");
        }
    }
    Ok(())
}

/// stringr replacement strings use \\1 for groups; Rust regex uses ${1} and
/// treats $ as special.
fn translate_replacement(r: &str) -> String {
    let mut out = String::new();
    let mut chars = r.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '$' => out.push_str("$$"),
            '\\' => match chars.peek() {
                Some(d) if d.is_ascii_digit() => {
                    out.push_str(&format!("${{{d}}}"));
                    chars.next();
                }
                Some(&n) => {
                    out.push(n);
                    chars.next();
                }
                None => out.push('\\'),
            },
            c => out.push(c),
        }
    }
    out
}

impl<'a> Mask<'a> {
    fn str_lit_arg(&self, args: &[Arg], pos: usize, name: &str, f: &str) -> Result<String> {
        let a = args
            .iter()
            .find(|a| a.name.as_deref() == Some(name))
            .or_else(|| args.iter().filter(|a| a.name.is_none()).nth(pos))
            .ok_or_else(|| anyhow!("{f}(): argument \"{name}\" is missing"))?;
        match &a.value {
            A::Str(s) => Ok(s.clone()),
            A::Call { f: m, args } if m == "fixed" || m == "regex" => match args.first().map(|a| &a.value) {
                Some(A::Str(s)) if m == "regex" => Ok(s.clone()),
                Some(A::Str(s)) => Ok(regex_escape(s)),
                _ => not_ported!("{f}() with a computed pattern"),
            },
            _ => not_ported!("{f}() with a computed {name}"),
        }
    }

    fn num_lit_arg(&self, args: &[Arg], pos: usize, name: &str) -> Option<f64> {
        let a = args
            .iter()
            .find(|a| a.name.as_deref() == Some(name))
            .or_else(|| args.iter().filter(|a| a.name.is_none()).nth(pos))?;
        match &a.value {
            A::Num(n) => Some(*n),
            A::Int(n) => Some(*n as f64),
            A::Unary { op, e } if op == "-" => match &**e {
                A::Num(n) => Some(-n),
                A::Int(n) => Some(-(*n as f64)),
                _ => None,
            },
            _ => None,
        }
    }

    /// The string argument, converted the way R's as.character() would.
    fn text(&self, args: &[Arg], pos: usize) -> Result<Expr> {
        let a = args.iter().filter(|a| a.name.is_none()).nth(pos).ok_or_else(|| anyhow!("missing string argument"))?;
        self.as_character(&a.value)
    }

    /// R's as.character(): whole doubles print without ".0", factors as labels.
    pub fn as_character(&self, e: &A) -> Result<Expr> {
        let x = self.expr(e)?;
        Ok(if self.is_numeric(e) {
            x.cast(DataType::Float64).map(
                |c| {
                    let out: StringChunked = c.f64()?.iter().map(|v| v.map(super::value::r_num_to_string)).collect();
                    Ok(out.into_column())
                },
                |_, f| Ok(Field::new(f.name().clone(), DataType::String)),
            )
        } else {
            x.cast(DataType::String)
        })
    }

    /// stringr and string helpers. Ok(None) if `f` isn't one of them.
    pub(super) fn stringr(&self, f: &str, args: &[Arg]) -> Result<Option<Expr>> {
        Ok(Some(match f {
            "str_detect" | "grepl" => {
                let (x, pat) = if f == "grepl" {
                    (self.text(args, 1)?, self.str_lit_arg(args, 0, "pattern", f)?)
                } else {
                    (self.text(args, 0)?, self.str_lit_arg(args, 1, "pattern", f)?)
                };
                check_regex(&pat)?;
                let hit = x.str().contains(lit(pat), true);
                let negate = args.iter().any(|a| a.name.as_deref() == Some("negate") && matches!(a.value, A::Bool(true)));
                // base grepl() gives FALSE for NA; stringr keeps NA
                let hit = if f == "grepl" { hit.fill_null(lit(false)) } else { hit };
                if negate { hit.not() } else { hit }
            }
            "str_starts" | "str_ends" => {
                let pat = self.str_lit_arg(args, 1, "pattern", f)?;
                check_regex(&pat)?;
                let anchored = if f == "str_starts" { format!("^(?:{pat})") } else { format!("(?:{pat})$") };
                let hit = self.text(args, 0)?.str().contains(lit(anchored), true);
                let negate = args.iter().any(|a| a.name.as_deref() == Some("negate") && matches!(a.value, A::Bool(true)));
                if negate { hit.not() } else { hit }
            }
            "str_extract" => {
                let pat = self.str_lit_arg(args, 1, "pattern", f)?;
                check_regex(&pat)?;
                if args.iter().any(|a| a.name.as_deref() == Some("group")) {
                    not_ported!("str_extract(group =)");
                }
                self.text(args, 0)?.str().extract(lit(format!("({pat})")), 1)
            }
            "str_replace" | "str_replace_all" | "sub" | "gsub" => {
                let base = f == "sub" || f == "gsub";
                let (x, pat, rep) = if base {
                    (self.text(args, 2)?, self.str_lit_arg(args, 0, "pattern", f)?, self.str_lit_arg(args, 1, "replacement", f)?)
                } else {
                    (self.text(args, 0)?, self.str_lit_arg(args, 1, "pattern", f)?, self.str_lit_arg(args, 2, "replacement", f)?)
                };
                check_regex(&pat)?;
                if args.iter().any(|a| a.name.as_deref() == Some("fixed") || a.name.as_deref() == Some("perl")) {
                    not_ported!("{f}() with fixed/perl options");
                }
                let rep = lit(translate_replacement(&rep));
                if f == "str_replace" || f == "sub" {
                    x.str().replace(lit(pat), rep, false)
                } else {
                    x.str().replace_all(lit(pat), rep, false)
                }
            }
            "str_count" => {
                let pat = self.str_lit_arg(args, 1, "pattern", f)?;
                check_regex(&pat)?;
                self.text(args, 0)?.str().count_matches(lit(pat), false).cast(DataType::Int32)
            }
            "str_length" | "nchar" => self.text(args, 0)?.str().len_chars().cast(DataType::Int32),
            "str_to_upper" | "toupper" => self.text(args, 0)?.str().to_uppercase(),
            "str_to_lower" | "tolower" => self.text(args, 0)?.str().to_lowercase(),
            "str_trim" | "trimws" => {
                let side = args.iter().find(|a| a.name.as_deref() == Some("side") || a.name.as_deref() == Some("which"));
                let x = self.text(args, 0)?;
                match side.map(|a| &a.value) {
                    None => x.str().strip_chars(lit(NULL)),
                    Some(A::Str(s)) if s == "both" => x.str().strip_chars(lit(NULL)),
                    Some(A::Str(s)) if s == "left" => x.str().strip_chars_start(lit(NULL)),
                    Some(A::Str(s)) if s == "right" => x.str().strip_chars_end(lit(NULL)),
                    _ => not_ported!("{f}() side"),
                }
            }
            "str_squish" => self.text(args, 0)?.str().replace_all(lit(r"\s+"), lit(" "), false).str().strip_chars(lit(NULL)),
            "str_sub" | "substr" | "substring" => {
                let start = self.num_lit_arg(args, 1, if f == "str_sub" { "start" } else { "start" }).unwrap_or(1.0);
                let end = self.num_lit_arg(args, 2, if f == "str_sub" { "end" } else { "stop" }).unwrap_or(-1.0);
                if f != "str_sub" && (start < 1.0 || end < 0.0) {
                    not_ported!("{f}() with negative positions");
                }
                let x = self.text(args, 0)?;
                let n = x.clone().str().len_chars().cast(DataType::Int64);
                // 1-based, inclusive, negatives count from the end
                let pos = |p: f64| if p < 0.0 { n.clone() + lit(p as i64 + 1) } else { lit(p as i64) };
                let s = pos(start);
                let e = pos(end);
                let offset = when(s.clone().lt(lit(1i64))).then(lit(0i64)).otherwise(s - lit(1i64));
                let length = when((e.clone() - offset.clone()).lt(lit(0i64))).then(lit(0i64)).otherwise(e - offset.clone());
                x.str().slice(offset, length.cast(DataType::UInt64))
            }
            "str_pad" => {
                let width = self.num_lit_arg(args, 1, "width").ok_or_else(|| anyhow::Error::new(NotPorted("str_pad() with computed width".into())))?;
                let pad = match args.iter().find(|a| a.name.as_deref() == Some("pad")) {
                    Some(Arg { value: A::Str(s), .. }) if s.chars().count() == 1 => s.chars().next().unwrap_or(' '),
                    Some(_) => not_ported!("str_pad() pad other than one character"),
                    None => ' ',
                };
                let x = self.text(args, 0)?;
                match args.iter().find(|a| a.name.as_deref() == Some("side")).map(|a| &a.value) {
                    None => x.str().pad_start(lit(width as i64), pad),
                    Some(A::Str(s)) if s == "left" => x.str().pad_start(lit(width as i64), pad),
                    Some(A::Str(s)) if s == "right" => x.str().pad_end(lit(width as i64), pad),
                    _ => not_ported!("str_pad() side"),
                }
            }
            "str_c" => {
                if args.iter().any(|a| a.name.as_deref() == Some("collapse")) {
                    not_ported!("str_c(collapse =)");
                }
                let sep = match args.iter().find(|a| a.name.as_deref() == Some("sep")) {
                    Some(Arg { value: A::Str(s), .. }) => s.clone(),
                    Some(_) => not_ported!("str_c() with a computed sep"),
                    None => String::new(),
                };
                let parts: Vec<Expr> = args
                    .iter()
                    .filter(|a| a.name.is_none())
                    .map(|a| self.as_character(&a.value))
                    .collect::<Result<_>>()?;
                // stringr: any NA makes the result NA
                concat_str(parts, &sep, false)
            }
            "coalesce" => {
                let parts: Vec<Expr> = args.iter().filter(|a| a.name.is_none()).map(|a| self.expr(&a.value)).collect::<Result<_>>()?;
                if parts.is_empty() {
                    bail!("coalesce() needs at least one argument");
                }
                coalesce(&parts)
            }
            _ => return Ok(None),
        }))
    }
}

fn regex_escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if "\\.+*?()|[]{}^$#&-~".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}
