//! The CLI's error taxonomy (src/error.rs): each kind gets its own exit code
//! with --no-fallback, and only runtime errors skip the GNU R fallback.

use std::process::Command;

fn run(src: &str, no_fallback: bool) -> (i32, String) {
    let dir = std::env::temp_dir().join(format!("g-err-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("s{}.R", src.len()));
    std::fs::write(&path, src).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_g"));
    if no_fallback {
        cmd.arg("--no-fallback");
    }
    let out = cmd.arg(&path).output().unwrap();
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stderr).into_owned())
}

#[test]
fn success_exits_zero() {
    assert_eq!(run("x <- 1 + 1\n", true).0, 0);
}

#[test]
fn unported_syntax_exits_3() {
    let (code, err) = run("f <- function(x) x\n", true);
    assert_eq!(code, 3, "{err}");
    assert!(err.contains("not ported yet"), "{err}");
}

#[test]
fn unported_function_exits_3() {
    assert_eq!(run("x <- some_unknown_fn(1)\n", true).0, 3);
}

#[test]
fn unported_select_position_exits_3() {
    let src = "d <- read_csv(\"tests/data/birds.csv\")\nresult <- d |> select(0)\n";
    assert_eq!(run(src, true).0, 3);
}

#[test]
fn parse_error_exits_4() {
    let (code, err) = run("x <- (1 + \n", true);
    assert_eq!(code, 4, "{err}");
    assert!(err.contains("parse"), "{err}");
}

#[test]
fn runtime_error_exits_1_and_does_not_fall_back() {
    let (code, err) = run("d <- read_csv(\"does/not/exist.csv\")\n", false);
    assert_eq!(code, 1, "{err}");
    assert!(err.starts_with("Error:"), "{err}");
    assert!(!err.contains("GNU R instead"), "runtime errors must not fall back: {err}");
}

#[test]
fn missing_object_is_a_runtime_error() {
    assert_eq!(run("print(nope)\n", true).0, 1);
}

#[test]
fn not_ported_falls_back_to_r_without_the_flag() {
    if Command::new("Rscript").arg("--version").output().is_err() {
        eprintln!("skipping: Rscript not installed");
        return;
    }
    let (code, err) = run("f <- function(x) x + 1\ncat(f(41))\n", false);
    assert_eq!(code, 0, "{err}");
    assert!(err.contains("GNU R instead"), "{err}");
}

#[test]
fn date_time_columns_fall_back() {
    let dir = std::env::temp_dir().join(format!("g-dt-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let csv = dir.join("t.csv");
    std::fs::write(&csv, "a,t\n1,2024-01-02 10:00:00\n2,NA\n").unwrap();
    let (code, err) = run(&format!("d <- read_csv(\"{}\")\nprint(nrow(d))\n", csv.display()), true);
    assert_eq!(code, 3, "{err}");
}
