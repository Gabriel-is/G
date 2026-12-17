//! Error taxonomy. The CLI maps each kind to an exit code and decides
//! whether to fall back to GNU R:
//!
//! | kind | meaning | fallback | exit (--no-fallback) |
//! |---|---|---|---|
//! | `NotPorted` | valid R that g can't run yet | yes | 3 |
//! | `ParseError` | g's parser rejected the script | yes (R decides if it's valid) | 4 |
//! | panic | bug in g | yes, with a bug notice | 101 |
//! | anything else | runtime error (bad input, R-level error) | no | 1 |

#[derive(Debug)]
pub struct NotPorted(pub String);
impl std::fmt::Display for NotPorted {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "not ported yet: {}", self.0)
    }
}
impl std::error::Error for NotPorted {}

#[derive(Debug)]
pub struct ParseError(pub String);
impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "parse error: {}", self.0)
    }
}
impl std::error::Error for ParseError {}

/// Return early with a `NotPorted` error.
#[macro_export]
macro_rules! not_ported {
    ($($t:tt)*) => { return Err(anyhow::Error::new($crate::error::NotPorted(format!($($t)*)))) };
}

#[derive(Debug, PartialEq, Eq)]
pub enum Kind {
    NotPorted,
    Parse,
    Runtime,
}

pub fn kind(e: &anyhow::Error) -> Kind {
    if e.downcast_ref::<NotPorted>().is_some() {
        Kind::NotPorted
    } else if e.downcast_ref::<ParseError>().is_some() {
        Kind::Parse
    } else {
        Kind::Runtime
    }
}
