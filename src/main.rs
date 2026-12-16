//! g — R and tidyverse syntax on a fast columnar engine.
//!
//! Usage: g [--no-fallback] script.R
//! Anything g hasn't ported yet runs under GNU R (Rscript) instead,
//! so a script always produces an answer.

mod eval;
mod lexer;
mod parser;

use std::process::{exit, Command};

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let no_fallback = args.iter().any(|a| a == "--no-fallback");
    args.retain(|a| a != "--no-fallback");
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("g {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let path = match args.first() {
        Some(p) => p.clone(),
        None => {
            eprintln!("usage: g [--no-fallback] script.R");
            exit(2);
        }
    };
    let src = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("g: can't read {path}: {e}");
            exit(2);
        }
    };

    let result = parser::parse(&src).and_then(|prog| eval::Interp::new().run(&prog));
    match result {
        Ok(()) => {}
        Err(e) => {
            let not_ported = e.downcast_ref::<eval::NotPorted>().is_some() || is_parse_gap(&e);
            if not_ported && !no_fallback {
                eprintln!("g: {e} — running this script under GNU R instead");
                match Command::new("Rscript").arg(&path).status() {
                    Ok(s) => exit(s.code().unwrap_or(1)),
                    Err(_) => {
                        eprintln!("g: GNU R (Rscript) isn't installed, so there's nothing to fall back to");
                        exit(1);
                    }
                }
            }
            eprintln!("Error: {e}");
            exit(if not_ported { 3 } else { 1 });
        }
    }
}

/// Parser gaps (syntax R accepts but g doesn't yet) also fall back.
fn is_parse_gap(e: &anyhow::Error) -> bool {
    let m = e.to_string();
    m.contains("not ported yet") || m.contains("expected") || m.contains("unexpected")
}
