//! Parser tests: R's precedence table (?Syntax) and pipe desugaring.

use g::parser::{parse, Expr};
use proptest::prelude::*;

/// Render an AST as fully parenthesized R, so structure is visible in asserts.
fn show(e: &Expr) -> String {
    match e {
        Expr::Num(n) => format!("{n}"),
        Expr::Int(n) => format!("{n}L"),
        Expr::Str(s) => format!("{s:?}"),
        Expr::Bool(b) => if *b { "TRUE".into() } else { "FALSE".into() },
        Expr::Na => "NA".into(),
        Expr::Null => "NULL".into(),
        Expr::Ident(n) => n.clone(),
        Expr::Call { f, args } => {
            let a: Vec<String> = args
                .iter()
                .map(|a| match &a.name {
                    Some(n) => format!("{n}={}", show(&a.value)),
                    None => show(&a.value),
                })
                .collect();
            format!("{f}({})", a.join(", "))
        }
        Expr::Binary { op, l, r } => format!("({} {op} {})", show(l), show(r)),
        Expr::Unary { op, e } => format!("({op}{})", show(e)),
        Expr::Assign { name, value } => format!("({name} <- {})", show(value)),
        Expr::Dollar { obj, name } => format!("{}${name}", show(obj)),
        Expr::Index { obj, args } => format!("{}[{} args]", show(obj), args.len()),
        Expr::Block(b) => format!("{{{}}}", b.iter().map(show).collect::<Vec<_>>().join("; ")),
        Expr::Lambda { params, body } => format!("fn({}) {}", params.join(", "), show(body)),
    }
}

fn one(src: &str) -> String {
    let prog = parse(src).unwrap_or_else(|e| panic!("parse failed for {src:?}: {e}"));
    assert_eq!(prog.len(), 1, "expected one statement in {src:?}");
    show(&prog[0])
}

#[test]
fn arithmetic_precedence() {
    assert_eq!(one("1 + 2 * 3"), "(1 + (2 * 3))");
    assert_eq!(one("1 - 2 - 3"), "((1 - 2) - 3)");
    assert_eq!(one("2 ^ 3 ^ 2"), "(2 ^ (3 ^ 2))");
    assert_eq!(one("a / b * c"), "((a / b) * c)");
}

#[test]
fn unary_minus_binds_looser_than_power() {
    // R: -2^2 is -4
    assert_eq!(one("-2^2"), "(-(2 ^ 2))");
}

#[test]
fn specials_bind_tighter_than_arithmetic_and_comparison() {
    assert_eq!(one("a %% 3 == 0"), "((a %% 3) == 0)");
    assert_eq!(one("x %in% y == TRUE"), "((x %in% y) == TRUE)");
    assert_eq!(one("a * b %/% c"), "(a * (b %/% c))");
}

#[test]
fn logical_precedence() {
    assert_eq!(one("a | b & c"), "(a | (b & c))");
    assert_eq!(one("!a == b"), "(!(a == b))");
    assert_eq!(one("a > 1 & b < 2"), "((a > 1) & (b < 2))");
}

#[test]
fn assignment_is_right_associative() {
    assert_eq!(one("x <- y <- 1"), "(x <- (y <- 1))");
    assert_eq!(one("x = 1 + 2"), "(x <- (1 + 2))");
}

#[test]
fn native_pipe_inserts_first_argument() {
    assert_eq!(one("df |> filter(x > 1)"), "filter(df, (x > 1))");
    assert_eq!(one("df |> head()"), "head(df)");
}

#[test]
fn magrittr_pipe_matches_native_pipe() {
    assert_eq!(one("df %>% filter(x > 1)"), one("df |> filter(x > 1)"));
    assert_eq!(one("df %>% head"), "head(df)");
}

#[test]
fn pipes_chain_left_to_right() {
    assert_eq!(one("df |> f() |> g(1)"), "g(f(df), 1)");
}

#[test]
fn pipe_binds_tighter_than_arithmetic() {
    // R: x |> f() + 1  is  f(x) + 1
    assert_eq!(one("x |> f() + 1"), "(f(x) + 1)");
}

#[test]
fn multiline_pipeline_continues_after_operator() {
    let src = "result <- df |>\n  filter(a == 1) |>\n  arrange(desc(b))\n";
    assert_eq!(one(src), "(result <- arrange(filter(df, (a == 1)), desc(b)))");
}

#[test]
fn newlines_inside_calls_are_ignored() {
    assert_eq!(one("f(\n  a = 1,\n  b\n)"), "f(a=1, b)");
}

#[test]
fn named_arguments_and_namespaces() {
    assert_eq!(one("mean(x, na.rm = TRUE)"), "mean(x, na.rm=TRUE)");
    assert_eq!(one("dplyr::filter(df, x)"), "filter(df, x)");
}

#[test]
fn literals() {
    assert_eq!(one("5L"), "5L");
    assert_eq!(one("1e3"), "1000");
    assert_eq!(one("2.5e-1"), "0.25");
    assert_eq!(one("'it\\'s'"), "\"it's\"");
    assert_eq!(one("NA"), "NA");
    assert_eq!(one("T"), "TRUE");
    assert_eq!(one("`odd name`"), "odd name");
}

#[test]
fn comments_and_semicolons() {
    let prog = parse("a <- 1 # comment\nb <- 2; c <- 3\n# trailing").unwrap();
    assert_eq!(prog.len(), 3);
}

#[test]
fn formulas_for_case_when() {
    assert_eq!(one("case_when(x > 1 ~ \"a\", TRUE ~ \"b\")"), "case_when(((x > 1) ~ \"a\"), (TRUE ~ \"b\"))");
}

#[test]
fn dollar_access() {
    assert_eq!(one("mean(df$x)"), "mean(df$x)");
}

#[test]
fn lambdas() {
    assert_eq!(one("f <- function(x) x + 1"), "(f <- fn(x) (x + 1))");
    assert_eq!(one("\\(x, y) x * y"), "fn(x, y) (x * y)");
    assert_eq!(one("across(a, \\(x) mean(x), .names = \"m\")"), "across(a, fn(x) mean(x), .names=\"m\")");
    assert_eq!(one("function() {\n  1\n}"), "fn() {1}");
}

#[test]
fn unported_syntax_is_an_error_not_a_panic() {
    assert!(parse("f <- function(x = 1) x").is_err());
    assert!(parse("x <- (1 + ").is_err());
    assert!(parse("\"unterminated").is_err());
}

// ---------- property tests ----------

#[derive(Debug, Clone)]
enum Arith {
    Lit(u8),
    Var(u8),
    Bin(&'static str, Box<Arith>, Box<Arith>),
}

fn arith() -> impl Strategy<Value = Arith> {
    let leaf = prop_oneof![(0u8..100).prop_map(Arith::Lit), (0u8..3).prop_map(Arith::Var)];
    leaf.prop_recursive(5, 40, 2, |inner| {
        (prop::sample::select(vec!["+", "-", "*", "/", "^", "%%", "==", "<", "&", "|"]), inner.clone(), inner)
            .prop_map(|(op, l, r)| Arith::Bin(op, Box::new(l), Box::new(r)))
    })
}

fn render(a: &Arith) -> String {
    match a {
        Arith::Lit(n) => n.to_string(),
        Arith::Var(v) => ["a", "b", "c"][*v as usize].to_string(),
        Arith::Bin(op, l, r) => format!("({} {op} {})", render(l), render(r)),
    }
}

proptest! {
    /// A fully parenthesized expression parses back to exactly its own structure.
    #[test]
    fn parenthesized_expressions_round_trip(a in arith()) {
        let src = render(&a);
        prop_assert_eq!(one(&src), src);
    }

    /// The parser returns Ok or Err for any input; it never panics.
    #[test]
    fn parser_never_panics(src in "\\PC{0,60}") {
        let _ = parse(&src);
    }

    /// Same, for inputs built from R-ish tokens, which reach deeper code paths.
    #[test]
    fn parser_never_panics_on_token_soup(toks in prop::collection::vec(prop::sample::select(vec![
        "x", "1", "\"s\"", "(", ")", "{", "}", "[", "]", ",", "+", "-", "*", "^", "<-", "=", "|>", "%>%",
        "%in%", "!", "~", "$", "::", ":", "\n", "f(", "TRUE", "NA", "function", "\\",
    ]), 0..25)) {
        let _ = parse(&toks.join(" "));
    }
}
