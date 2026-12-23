//! Reads ten pages at once. The pool runs as many as the machine can take.
//!
//! ```text
//! cargo run --example many
//! ```

use std::io::{self, Write as _};
use std::thread;

use stophwright::{Pool, Read, Settings};

fn main() {
    let pool = Pool::new(Settings::default());
    thread::scope(|scope| {
        for number in 1..=10 {
            let pool = &pool;
            scope.spawn(move || show(pool, number));
        }
    });
}

fn show(pool: &Pool, number: u32) -> io::Result<()> {
    let read = Read {
        url: format!("https://quotes.toscrape.com/page/{number}/"),
        ..Read::default()
    };
    match pool.read(&read) {
        Ok(read) => writeln!(io::stdout(), "{number}: {} bytes", read.page.html.len()),
        Err(error) => writeln!(io::stdout(), "{number}: {error}"),
    }
}
