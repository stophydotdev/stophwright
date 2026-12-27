//! Browser and page handles, and what they are built on: how a browser starts, its contexts
//! and its tabs.

pub(crate) mod blank;
pub(crate) mod caps;
pub(crate) mod chromium;
pub(crate) mod context;
mod cookies;
pub(crate) mod emulate;
pub(crate) mod identity;
mod launch;
pub(crate) mod navigate;
mod page;
pub(crate) mod stock;
pub(crate) mod tab;
pub(crate) mod viewport;
pub(crate) mod workers;

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use crate::browser::stock::Stock;
use crate::cdp::Connection;
use crate::error::{Error, ErrorKind, Result};
use crate::process;
pub use caps::Caps;
pub use context::{BrowserContext, Context};
pub use launch::Launch;
pub use page::{Page, Response};
pub use viewport::Viewport;

/// Starts a headless browser: the one `STOPHWRIGHT_CHROME` names, else the installed Chromium.
///
/// # Errors
/// Returns an error if the browser is missing or fails to start.
pub fn launch() -> Result<Browser> {
    Browser::launch(&Launch::default())
}

/// A Chromium to control: one this process started, or one [`Browser::connect`] reached.
///
/// Dropping the handle of a started one terminates it, and removes its profile unless
/// [`Launch::profile`] named one. Dropping a connected one leaves it running.
///
/// A started browser runs in its own process group and does not die with this process: if this
/// process is killed with `SIGKILL`, nothing drops the handle and the browser keeps running. Run a
/// service under a supervisor that ends the whole process tree, such as a container or a cgroup.
pub struct Browser {
    pub(crate) connection: Connection,
    pub(crate) cdp_url: String,
    pub(crate) group: i32,
    pub(crate) process: Option<process::Browser>,
    pub(crate) memory: Option<u64>,
    pub(crate) caps: Caps,
    pub(crate) stock: Stock,
}

impl Browser {
    /// Starts a headless browser as `launch` asks.
    ///
    /// # Errors
    /// Returns an error if Chromium is missing, cannot start, or its `block` lists cannot be
    /// fetched.
    pub fn launch(launch: &Launch) -> Result<Self> {
        Self::start(&launch.options()?)
    }

    /// Starts a headless browser from an explicit Chromium executable.
    ///
    /// # Errors
    /// Returns an error if Chromium cannot be started or connected to.
    pub fn launch_with_path(path: impl AsRef<Path>) -> Result<Self> {
        Self::launch(&Launch {
            chrome: Some(path.as_ref().to_owned()),
            ..Launch::default()
        })
    }

    /// Controls a browser that already runs, at its DevTools address, as [`Browser::cdp_url`] gives
    /// it. Its shared workers show the browser's own language and time zone, not their context's.
    ///
    /// A `wss://` address needs a certificate the OS trusts. Plain `ws://` is for this machine or a
    /// private network: anyone on the way can take over the browser.
    ///
    /// # Errors
    /// Returns an error if the address is not a `ws://` or `wss://` one, or no browser answers at
    /// it within 30 seconds.
    pub fn connect(cdp_url: &str) -> Result<Self> {
        let until = Instant::now() + process::READY_TIMEOUT;
        Self::attach(cdp_url, 0, Caps::default(), until)
    }

    /// The browser's DevTools address, for Playwright, Puppeteer or any CDP client: the one given to
    /// [`Browser::connect`], or one that this process serves on 127.0.0.1 for a browser it launched,
    /// which nobody learns from the port alone. Whoever has it controls the browser and reads the
    /// files it can, so keep it private.
    #[must_use]
    pub fn cdp_url(&self) -> &str {
        &self.cdp_url
    }

    fn start(options: &process::Options) -> Result<Self> {
        let process = process::start(options, &AtomicBool::new(false))
            .map_err(|message| Error::new(ErrorKind::Launch, message))?;
        let group = process.pid().as_raw_nonzero().get();
        let until = Instant::now() + process::READY_TIMEOUT;
        let mut browser = Self::attach(&process.ws_url, group, Caps::default(), until)?;
        browser.memory = options.launch.memory;
        browser.stock = process.stock.clone();
        browser.process = Some(process);
        Ok(browser)
    }

    /// A handle on a browser another one owns: dropping it only closes its connection.
    fn attach(ws_url: &str, group: i32, caps: Caps, until: Instant) -> Result<Self> {
        let connection = Connection::open_capped(ws_url, until, caps.message)?;
        Ok(Self::over(
            connection,
            ws_url,
            group,
            (caps, Stock::default()),
        ))
    }

    /// [`Browser::attach`] on a connection that is already open.
    pub(crate) fn over(
        connection: Connection,
        ws_url: &str,
        group: i32,
        (caps, stock): (Caps, Stock),
    ) -> Self {
        Self {
            connection,
            cdp_url: ws_url.to_owned(),
            group,
            process: None,
            memory: None,
            caps,
            stock,
        }
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        let Some(process) = &self.process else {
            return;
        };
        if process.keeps_profile()
            && self
                .connection
                .send("Browser.close", serde_json::json!({}), None)
                .is_ok()
        {
            process::wait_for_exit(process.pid());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use crate::browser::{Browser, Launch, launch, tab};
    use crate::error::ErrorKind;
    use crate::testing;

    #[test]
    fn pages_share_one_process_and_close_independently() {
        let browser = launch().unwrap();
        let count = || {
            tab::list(&mut browser.connection.clone(), None)
                .unwrap()
                .len()
        };
        let initial = count();
        let mut guide = browser.new_page().unwrap();
        guide
            .goto(&testing::data_url("<title>Guide</title><p>Hello</p>"))
            .unwrap();
        {
            let other = browser.new_page().unwrap();
            assert_eq!(other.title().unwrap(), "");
            assert_eq!(count(), initial + 2);
            other.evaluate("throw Error('test')").unwrap_err();
        }
        assert_eq!(count(), initial + 1);
        assert_eq!(guide.title().unwrap(), "Guide");
        assert_eq!(guide.text().unwrap(), "Hello");
        assert_eq!(guide.evaluate("Promise.resolve(2+2)").unwrap(), 4);
        assert!(
            guide
                .screenshot()
                .unwrap()
                .starts_with(b"\x89PNG\r\n\x1a\n")
        );
        drop(guide);
        assert_eq!(count(), initial);
    }

    #[test]
    fn a_connected_handle_drives_the_browser_and_leaves_it_running() {
        let browser = launch().unwrap();
        {
            let other = Browser::connect(browser.cdp_url()).unwrap();
            assert_eq!(other.cdp_url(), browser.cdp_url());
            let mut page = other.new_page().unwrap();
            page.goto(&testing::data_url("<title>Remote</title>"))
                .unwrap();
            assert_eq!(page.title().unwrap(), "Remote");
        }
        assert_eq!(browser.new_page().unwrap().title().unwrap(), "");
        let address = browser.cdp_url().to_owned();
        drop(browser);
        assert!(Browser::connect(&address).is_err_and(|error| error.code == ErrorKind::Connection));
    }

    /// What `script` gives on `site` in the default context of a browser started as `launch`.
    fn read(launch: &Launch, site: &str, script: &str) -> Option<String> {
        let browser = Browser::launch(launch).unwrap();
        let mut connection = browser.connection.clone();
        let tab = tab::create(&mut connection, site, None, false).unwrap();
        let session = connection.attach(&tab.id).unwrap();
        let asked = serde_json::json!({"expression": script, "returnByValue": true});
        let (limit, every) = (Duration::from_secs(10), Duration::from_millis(50));
        crate::poll::until(limit, every, || {
            let answer = connection.call("Runtime.evaluate", asked.clone(), Some(&session));
            let answer = answer.ok()?;
            answer.pointer("/result/value")?.as_str().map(str::to_owned)
        })
    }

    #[test]
    fn a_named_profile_outlives_its_browser_and_brings_its_storage_back() {
        let seed = crate::browser::identity::random_seed();
        let profile = std::env::temp_dir().join(format!("stophwright-kept-profile-{seed:016x}"));
        let site = format!(
            "http://127.0.0.1:{}/",
            testing::serve(|_, _| "<p>site</p>".to_owned())
        );
        let launch = Launch {
            profile: Some(profile.clone()),
            timezone: Some("Asia/Tokyo".to_owned()),
            ..Launch::default()
        };
        let visit = |script: &str| read(&launch, &site, script);
        let zone = "location.protocol === 'http:' ? (localStorage.kept = 'yes', Intl.DateTimeFormat().resolvedOptions().timeZone) : null";
        assert_eq!(visit(zone).as_deref(), Some("Asia/Tokyo"));
        let kept = "location.protocol === 'http:' ? localStorage.kept : null";
        assert_eq!(visit(kept).as_deref(), Some("yes"));
        std::fs::remove_dir_all(profile).unwrap();
    }
}
