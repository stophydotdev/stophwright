//! Fills in a login form and saves a picture of the page behind it.
//!
//! ```text
//! cargo run --example login
//! ```

use std::fs;
use std::time::Duration;

use stophwright::{PageOptions, Pool, Settings};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let pool = Pool::new(Settings::default());
    let picture = pool.with_page(Duration::from_secs(60), &PageOptions::default(), |page| {
        page.goto("https://quotes.toscrape.com/login")?;
        page.click("#username")?;
        page.type_text("demo")?;
        page.click("#password")?;
        page.type_text("demo")?;
        page.press("Enter")?;
        page.wait_for("a[href='/logout']", Duration::from_secs(10))?;
        page.screenshot_full()
    })?;
    fs::write("login.png", picture)?;
    Ok(())
}
