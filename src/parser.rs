//! Pratt parser producing an R AST. Precedence follows ?Syntax in R.

use crate::lexer::Tok;
use anyhow::{bail, Result};

#[derive(Debug, Clone)]
pub enum Expr {
    Num(f64),
    Int(i64),
    Str(String),
    Bool(bool),
    Na,
    Null,
    Ident(String),
    Call { f: String, args: Vec<Arg> },
    Binary { op: String, l: Box<Expr>, r: Box<Expr> },
    Unary { op: String, e: Box<Expr> },
    Assign { name: String, value: Box<Expr> },
    Dollar { obj: Box<Expr>, name: String },
    Index { obj: Box<Expr>, args: Vec<Arg> },
    Block(Vec<Expr>),
    /// `function(x, y) body` or `\(x) body`
    Lambda { params: Vec<String>, body: Box<Expr> },
}

#[derive(Debug, Clone)]
pub struct Arg {
    pub name: Option<String>,
    pub value: Expr,
}

pub struct Parser {
    toks: Vec<Tok>,
    pos: usize,
    depth: usize, // >0 inside parens/brackets: newlines are insignificant
}

// binding powers (left, right)
fn infix_bp(t: &Tok) -> Option<(u8, u8, String)> {
    Some(match t {
        Tok::Assign => (2, 1, "<-".into()),
        Tok::Op(o) if o == "~" => (3, 4, o.clone()),
        Tok::Op(o) if o == "||" || o == "|" => (5, 6, o.clone()),
        Tok::Op(o) if o == "&&" || o == "&" => (7, 8, o.clone()),
        Tok::Op(o) if ["==", "!=", "<", ">", "<=", ">="].contains(&o.as_str()) => (11, 12, o.clone()),
        Tok::Op(o) if o == "+" || o == "-" => (13, 14, o.clone()),
        Tok::Op(o) if o == "*" || o == "/" => (15, 16, o.clone()),
        Tok::Pipe => (17, 18, "|>".into()),
        Tok::Op(o) if o.starts_with('%') => (17, 18, o.clone()),
        Tok::Colon => (19, 20, ":".into()),
        Tok::Op(o) if o == "^" => (24, 23, o.clone()),
        _ => return None,
    })
}

impl Parser {
    pub fn new(toks: Vec<Tok>) -> Self {
        Parser { toks, pos: 0, depth: 0 }
    }

    fn peek(&self) -> &Tok {
        &self.toks[self.pos]
    }

    fn next(&mut self) -> Tok {
        let t = self.toks[self.pos].clone();
        if self.pos < self.toks.len() - 1 {
            self.pos += 1;
        }
        t
    }

    fn skip_nl(&mut self) {
        while *self.peek() == Tok::Newline {
            self.next();
        }
    }

    fn expect(&mut self, t: Tok) -> Result<()> {
        if self.depth > 0 {
            self.skip_nl();
        }
        let got = self.next();
        if got != t {
            bail!("expected {:?}, got {:?}", t, got);
        }
        Ok(())
    }

    pub fn program(&mut self) -> Result<Vec<Expr>> {
        let mut out = Vec::new();
        loop {
            self.skip_nl();
            if *self.peek() == Tok::Eof {
                break;
            }
            out.push(self.expr(0)?);
            match self.peek() {
                Tok::Newline | Tok::Eof => {}
                t => bail!("unexpected token {:?}", t),
            }
        }
        Ok(out)
    }

    pub fn expr(&mut self, min_bp: u8) -> Result<Expr> {
        if self.depth > 0 {
            self.skip_nl();
        }
        let mut lhs = self.prefix()?;
        loop {
            if self.depth > 0 {
                self.skip_nl();
            }
            // postfix: call, $, [
            match self.peek() {
                Tok::LParen => {
                    let f = match &lhs {
                        Expr::Ident(n) => n.clone(),
                        Expr::Binary { op, l, r } if op == "::" => match (&**l, &**r) {
                            (_, Expr::Ident(n)) => n.clone(),
                            _ => bail!("bad namespaced call"),
                        },
                        _ => not_ported!("calling non-name expressions"),
                    };
                    self.next();
                    let args = self.args(Tok::RParen)?;
                    lhs = Expr::Call { f, args };
                    continue;
                }
                Tok::Dollar => {
                    self.next();
                    let name = match self.next() {
                        Tok::Ident(n) | Tok::Str(n) => n,
                        t => bail!("expected name after $, got {:?}", t),
                    };
                    lhs = Expr::Dollar { obj: Box::new(lhs), name };
                    continue;
                }
                Tok::LBracket => {
                    self.next();
                    let args = self.args(Tok::RBracket)?;
                    lhs = Expr::Index { obj: Box::new(lhs), args };
                    continue;
                }
                _ => {}
            }
            let t = self.peek().clone();
            // `pkg::fn`
            if t == Tok::Colon && self.toks.get(self.pos + 1) == Some(&Tok::Colon) {
                self.next();
                self.next();
                let r = self.prefix()?;
                lhs = Expr::Binary { op: "::".into(), l: Box::new(lhs), r: Box::new(r) };
                continue;
            }
            let (lbp, rbp, op) = match infix_bp(&t) {
                Some(x) => x,
                None => break,
            };
            if lbp < min_bp {
                break;
            }
            self.next();
            self.skip_nl(); // a trailing operator always continues the expression
            let rhs = self.expr(rbp)?;
            lhs = match op.as_str() {
                "<-" => match lhs {
                    Expr::Ident(name) | Expr::Str(name) => Expr::Assign { name, value: Box::new(rhs) },
                    _ => not_ported!("assignment to anything but a plain name"),
                },
                "|>" | "%>%" => pipe(lhs, rhs)?,
                _ => Expr::Binary { op, l: Box::new(lhs), r: Box::new(rhs) },
            };
        }
        // top-level `x = value` assignment
        if min_bp == 0 && self.depth == 0 && *self.peek() == Tok::Eq {
            if let Expr::Ident(name) = lhs {
                self.next();
                let rhs = self.expr(1)?;
                return Ok(Expr::Assign { name, value: Box::new(rhs) });
            }
        }
        Ok(lhs)
    }

    fn prefix(&mut self) -> Result<Expr> {
        Ok(match self.next() {
            Tok::Num(n) => Expr::Num(n),
            Tok::Int(n) => Expr::Int(n),
            Tok::Str(s) => Expr::Str(s),
            Tok::True => Expr::Bool(true),
            Tok::False => Expr::Bool(false),
            Tok::Na => Expr::Na,
            Tok::Null => Expr::Null,
            Tok::Ident(n) => Expr::Ident(n),
            Tok::LParen => {
                self.depth += 1;
                let e = self.expr(0)?;
                self.expect(Tok::RParen)?;
                self.depth -= 1;
                e
            }
            Tok::LBrace => {
                let saved = self.depth;
                self.depth = 0;
                let mut body = Vec::new();
                loop {
                    self.skip_nl();
                    if *self.peek() == Tok::RBrace {
                        self.next();
                        break;
                    }
                    body.push(self.expr(0)?);
                }
                self.depth = saved;
                Expr::Block(body)
            }
            Tok::Op(o) if o == "-" || o == "+" => {
                let e = self.expr(21)?;
                Expr::Unary { op: o, e: Box::new(e) }
            }
            Tok::Op(o) if o == "!" => {
                let e = self.expr(9)?;
                Expr::Unary { op: o, e: Box::new(e) }
            }
            Tok::Op(o) if o == "~" => {
                let e = self.expr(4)?;
                Expr::Unary { op: o, e: Box::new(e) }
            }
            Tok::Function | Tok::Backslash => {
                self.expect(Tok::LParen)?;
                let mut params = Vec::new();
                loop {
                    self.skip_nl();
                    match self.next() {
                        Tok::RParen => break,
                        Tok::Ident(p) => {
                            if *self.peek() == Tok::Eq {
                                not_ported!("default argument values");
                            }
                            params.push(p);
                            self.skip_nl();
                            match self.next() {
                                Tok::Comma => continue,
                                Tok::RParen => break,
                                t => bail!("expected ',' or ')' in function parameters, got {:?}", t),
                            }
                        }
                        t => bail!("expected a parameter name, got {:?}", t),
                    }
                }
                self.skip_nl();
                let body = self.expr(1)?;
                Expr::Lambda { params, body: Box::new(body) }
            }
            t => bail!("unexpected token {:?}", t),
        })
    }

    fn args(&mut self, close: Tok) -> Result<Vec<Arg>> {
        self.depth += 1;
        let mut args = Vec::new();
        loop {
            self.skip_nl();
            if *self.peek() == close {
                self.next();
                break;
            }
            let name = match (self.peek().clone(), self.toks.get(self.pos + 1)) {
                (Tok::Ident(n), Some(Tok::Eq)) | (Tok::Str(n), Some(Tok::Eq)) => {
                    self.next();
                    self.next();
                    Some(n)
                }
                _ => None,
            };
            let value = self.expr(1)?;
            args.push(Arg { name, value });
            self.skip_nl();
            match self.next() {
                Tok::Comma => continue,
                t if t == close => break,
                t => bail!("expected ',' or closing bracket, got {:?}", t),
            }
        }
        self.depth -= 1;
        Ok(args)
    }
}

/// `lhs |> f(args)` becomes `f(lhs, args)`.
fn pipe(lhs: Expr, rhs: Expr) -> Result<Expr> {
    match rhs {
        Expr::Call { f, mut args } => {
            args.insert(0, Arg { name: None, value: lhs });
            Ok(Expr::Call { f, args })
        }
        Expr::Ident(f) => Ok(Expr::Call { f, args: vec![Arg { name: None, value: lhs }] }),
        _ => bail!("right side of a pipe must be a function call"),
    }
}

/// Parse a script. Errors are either `NotPorted` (valid R syntax g doesn't
/// handle yet) or `ParseError` (anything else the lexer/parser rejected).
pub fn parse(src: &str) -> Result<Vec<Expr>> {
    let wrap = |e: anyhow::Error| {
        if e.downcast_ref::<crate::error::NotPorted>().is_some() {
            e
        } else {
            anyhow::Error::new(crate::error::ParseError(e.to_string()))
        }
    };
    let toks = crate::lexer::lex(src).map_err(wrap)?;
    Parser::new(toks).program().map_err(wrap)
}
