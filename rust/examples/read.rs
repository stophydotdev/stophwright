//! Reads one page and prints its HTML.
//!
//! ```text
//! cargo run --example read -- https://quotes.toscrape.com
//! ```

use std::env;
use std::io::{self, Write as _};

use stophwright::{Pool, Read, Settings};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let url = env::args().nth(1).ok_or("pass the address of a page")?;
    let pool = Pool::new(Settings::default());
    let read = Read {
        url,
        ..Read::default()
    };
    let page = pool.read(&read)?.page;
    writeln!(io::stdout(), "{} {}", page.status, page.html)?;
    Ok(())
}
