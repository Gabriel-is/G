//! g — R and tidyverse syntax on a fast columnar engine.
//!
//! Usage: g [--no-fallback] script.R
//! Anything g can't run natively runs under GNU R (Rscript) instead, so a
//! script always produces an answer. See src/error.rs for the exit codes.

use g::error::{kind, Kind};

// Polars allocates heavily; mimalloc is much faster than the system allocator
// (Polars' own Python wheels ship with a custom allocator too).
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;
use g::{eval, parser};
use std::panic::{catch_unwind, AssertUnwindSafe};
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

    // Keep the default panic message off stderr; we report panics ourselves.
    std::panic::set_hook(Box::new(|_| {}));
    let outcome = catch_unwind(AssertUnwindSafe(|| parser::parse(&src).and_then(|prog| eval::Interp::new().run(&prog))));

    let (reason, code) = match outcome {
        Ok(Ok(())) => return,
        Ok(Err(e)) => match kind(&e) {
            Kind::NotPorted => (format!("{e}"), 3),
            Kind::Parse => (format!("g couldn't parse this script ({e})"), 4),
            Kind::Runtime => {
                eprintln!("Error: {e}");
                exit(1);
            }
        },
        Err(p) => {
            let msg = p
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_else(|| "unknown panic".into());
            (format!("internal error in g, please report it: {msg}"), 101)
        }
    };

    if no_fallback {
        eprintln!("g: {reason}");
        exit(code);
    }
    eprintln!("g: {reason} — running this script under GNU R instead");
    match Command::new("Rscript").arg(&path).status() {
        Ok(s) => exit(s.code().unwrap_or(1)),
        Err(_) => {
            eprintln!("g: GNU R (Rscript) isn't installed, so there's nothing to fall back to");
            exit(code);
        }
    }
}
