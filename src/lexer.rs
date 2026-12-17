//! Tokenizer for the R subset g understands.

use anyhow::{bail, Result};

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    Num(f64),
    Int(i64),
    Str(String),
    Ident(String),
    True,
    False,
    Na,
    Null,
    Function,
    Backslash, // \(x) lambda shorthand
    Assign,      // <- or =  (= resolved by the parser)
    Eq,          // =
    Pipe,        // |> or %>%
    Op(String),  // + - * / ^ %% %in% == != < > <= >= & && | || ! ~
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Comma,
    Dollar,
    Colon,
    Newline,
    Eof,
}

pub fn lex(src: &str) -> Result<Vec<Tok>> {
    let chars: Vec<char> = src.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    while i < chars.len() {
        let c = chars[i];
        match c {
            ' ' | '\t' | '\r' => i += 1,
            '\n' | ';' => {
                out.push(Tok::Newline);
                i += 1
            }
            '#' => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1
                }
            }
            '"' | '\'' => {
                let q = c;
                i += 1;
                let mut s = String::new();
                while i < chars.len() && chars[i] != q {
                    if chars[i] == '\\' && i + 1 < chars.len() {
                        i += 1;
                        s.push(match chars[i] {
                            'n' => '\n',
                            't' => '\t',
                            o => o,
                        });
                    } else {
                        s.push(chars[i]);
                    }
                    i += 1;
                }
                if i >= chars.len() {
                    bail!("unterminated string");
                }
                i += 1;
                out.push(Tok::Str(s));
            }
            '`' => {
                i += 1;
                let st = i;
                while i < chars.len() && chars[i] != '`' {
                    i += 1
                }
                out.push(Tok::Ident(chars[st..i].iter().collect()));
                i += 1;
            }
            '0'..='9' => {
                let st = i;
                while i < chars.len()
                    && (chars[i].is_ascii_digit()
                        || chars[i] == '.'
                        || ((chars[i] == 'e' || chars[i] == 'E')
                            && i + 1 < chars.len()
                            && (chars[i + 1].is_ascii_digit() || chars[i + 1] == '-' || chars[i + 1] == '+'))
                        || ((chars[i] == '-' || chars[i] == '+') && (chars[i - 1] == 'e' || chars[i - 1] == 'E')))
                {
                    i += 1
                }
                let txt: String = chars[st..i].iter().collect();
                if i < chars.len() && chars[i] == 'L' {
                    i += 1;
                    out.push(Tok::Int(txt.parse()?));
                } else {
                    out.push(Tok::Num(txt.parse()?));
                }
            }
            c if c.is_alphabetic() || c == '.' || c == '_' => {
                let st = i;
                while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '.' || chars[i] == '_') {
                    i += 1
                }
                let w: String = chars[st..i].iter().collect();
                out.push(match w.as_str() {
                    "TRUE" | "T" => Tok::True,
                    "FALSE" | "F" => Tok::False,
                    "NA" | "NA_real_" | "NA_integer_" | "NA_character_" => Tok::Na,
                    "NULL" => Tok::Null,
                    "function" => Tok::Function,
                    _ => Tok::Ident(w),
                });
            }
            '%' => {
                let st = i;
                i += 1;
                while i < chars.len() && chars[i] != '%' && chars[i] != '\n' {
                    i += 1
                }
                if i >= chars.len() || chars[i] != '%' {
                    bail!("unterminated %operator%");
                }
                i += 1;
                let op: String = chars[st..i].iter().collect();
                if op == "%>%" {
                    out.push(Tok::Pipe)
                } else {
                    out.push(Tok::Op(op))
                }
            }
            _ => {
                let two: String = chars[i..(i + 2).min(chars.len())].iter().collect();
                let t = match two.as_str() {
                    "<-" => Some(Tok::Assign),
                    "|>" => Some(Tok::Pipe),
                    "==" | "!=" | "<=" | ">=" | "&&" | "||" => Some(Tok::Op(two.clone())),
                    _ => None,
                };
                if let Some(t) = t {
                    out.push(t);
                    i += 2;
                    continue;
                }
                out.push(match c {
                    '(' => Tok::LParen,
                    ')' => Tok::RParen,
                    '{' => Tok::LBrace,
                    '}' => Tok::RBrace,
                    '[' => Tok::LBracket,
                    ']' => Tok::RBracket,
                    ',' => Tok::Comma,
                    '$' => Tok::Dollar,
                    ':' => Tok::Colon,
                    '\\' => Tok::Backslash,
                    '=' => Tok::Eq,
                    '+' | '-' | '*' | '/' | '^' | '<' | '>' | '&' | '|' | '!' | '~' => Tok::Op(c.to_string()),
                    _ => bail!("unexpected character '{c}'"),
                });
                i += 1;
            }
        }
    }
    out.push(Tok::Eof);
    Ok(out)
}
