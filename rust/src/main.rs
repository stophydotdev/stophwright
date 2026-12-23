//! `stophwright install` downloads the browser.

use std::io::{Write, stderr, stdout};
use std::process::ExitCode;

const USAGE: &str = "\
Downloads the browser that stophwright drives, Google's Chrome for Testing, and prints where it is.

Usage: stophwright install
";

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    if arguments
        .iter()
        .any(|argument| matches!(*argument, "--help" | "-h"))
    {
        write!(stdout().lock(), "{USAGE}").ok();
        return ExitCode::SUCCESS;
    }
    if arguments != ["install"] {
        write!(stderr().lock(), "{USAGE}").ok();
        return ExitCode::FAILURE;
    }
    match stophwright::install() {
        Ok(path) => {
            writeln!(stdout().lock(), "{}", path.display()).ok();
            ExitCode::SUCCESS
        }
        Err(error) => {
            writeln!(stderr().lock(), "stophwright: {error}").ok();
            ExitCode::FAILURE
        }
    }
}
