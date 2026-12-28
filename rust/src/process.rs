//! Starting a Chromium and relaying its DevTools.

mod cgroup;
mod devtools;
mod endpoint;
mod environment;
mod extensions;
mod guardian;
mod owned;
mod profile;
mod sandbox;
mod status;
mod stderr;
#[cfg(test)]
mod tests;
mod trim;
mod worker;

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use rustix::process::Pid;

use crate::browser::Launch;
use crate::browser::emulate::{Overrides, Shown};
use crate::browser::identity::WEBRTC_PROXY_ONLY;
use crate::browser::stock::Stock;
use crate::browser::workers::Workers;
use crate::cdp::Connection;
use crate::net::block::Blocker;
use crate::net::proxy::guard::Guard;
use crate::net::proxy::{Local, Scheme, Upstream};
pub(crate) use cgroup::{CGROUPS, Cgroup, own_cgroup};
use endpoint::wait_until_ready;
use guardian::Guardian;
pub(crate) use owned::Started;
pub(crate) use profile::remove_profile;
use profile::{remove_singleton, temporary};
pub(crate) use status::{exited, kilobytes, members, processes_of, runs_with, stat, wait_for_exit};

pub(crate) const READY_TIMEOUT: Duration = Duration::from_secs(30);
/// Each check is a file read or a signal, so checking often costs little and ends the wait sooner.
const POLL: Duration = Duration::from_millis(5);
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

/// A headless window maximized on the desktop screen Statcounter Global Stats counted most, at 32.21%
/// of desktop page views worldwide in November 2026, less Windows 11's 48-pixel taskbar along the
/// bottom.
///
/// Headless Chromium otherwise opens 780 by 580 at 10,10 on an 800 by 600 screen, which no desktop
/// has. Detection pages count a screen with no taskbar, and a window as tall as its screen, as signs
/// of a headless browser. It also has no mouse unless told so, which only phones lack.
const DESKTOP: [&str; 2] = [
    "--screen-info={0,0 1920x1080 devicePixelRatio=1 workAreaLeft=0 workAreaTop=0 workAreaRight=0 workAreaBottom=48}",
    "--blink-settings=primaryHoverType=2,availableHoverTypes=2,primaryPointerType=4,availablePointerTypes=4",
];

/// The size of the window. Chromium gives a size it is told to every popup as well, whatever the
/// page asks for, so it is told to maximize instead, which `chrome-headless-shell` cannot.
fn window(chrome: &Path) -> &'static str {
    let name = chrome.file_name().unwrap_or_default().to_string_lossy();
    if name.contains("headless") {
        "--window-size=1920,1032"
    } else {
        "--start-maximized"
    }
}

/// Starts `$0` with its DevTools on file descriptors 3 and 4, which is where Chromium looks, and
/// nothing else to read or write.
const ON_A_PIPE: &str = r#"exec "$0" "$@" 3<&0 4>&1 </dev/null >/dev/null"#;

/// How to start the browser.
#[derive(Debug, Clone, Default)]
pub(crate) struct Options {
    pub(crate) launch: Launch,
    /// `launch.proxy`, checked.
    pub(crate) proxy: Option<Upstream>,
    /// `launch.block`, compiled.
    pub(crate) block: Option<Arc<Blocker>>,
}

/// A running browser. Dropping it stops every process left in its process group and its cgroup, and
/// removes a profile it created.
///
/// A browser on a profile it created is killed at once, as nothing in it is kept; one on a profile
/// the caller named gets the grace to exit and write it out. Its leader is never reaped before
/// then: one that exited stays a zombie, so its pid cannot name another process and still names the
/// group its children run in.
pub(crate) struct Browser {
    child: Child,
    started: Started,
    cgroup: Option<Cgroup>,
    profile: PathBuf,
    owns_profile: bool,
    pub ws_url: String,
    pub(crate) stock: Stock,
    /// It stops without the grace to exit on its own.
    hung: bool,
    /// What carries its traffic to a proxy that needs a login or TLS.
    _relay: Option<Local>,
    /// What stops it if this process dies first; called off last, once it stopped.
    _guardian: Option<Guardian>,
}

impl Browser {
    /// Stops it at once when it drops: it no longer answers, and waiting gains nothing.
    pub(crate) const fn hung(&mut self) {
        self.hung = true;
    }

    /// Whether it must exit on its own to write its profile out: the caller named it.
    pub(crate) const fn keeps_profile(&self) -> bool {
        !self.owns_profile
    }

    pub(crate) const fn started(&self) -> Started {
        self.started
    }

    /// Its leader stays unreaped either way.
    pub(crate) fn running(&self) -> bool {
        !exited(self.pid())
    }

    pub(crate) fn pid(&self) -> Pid {
        Pid::from_child(&self.child)
    }

    pub(crate) fn cgroup(&self) -> Option<PathBuf> {
        self.cgroup.as_ref().map(|cgroup| cgroup.path().to_owned())
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        owned::end_child(self.pid(), self.hung || self.owns_profile);
        drop(self.cgroup.take());
        remove_singleton(&self.profile, self.pid());
        if self.owns_profile {
            remove_profile(&self.profile);
        }
    }
}

/// Starts a browser this process supervises: in a cgroup of its own where one can be made, so
/// dropping it ends every process it started, and stopped too if this process is killed.
///
/// The profile is made last, once nothing else can fail before the spawn.
pub(crate) fn start(options: &Options, stop: &AtomicBool) -> Result<Browser, String> {
    let chrome = options.launch.browser().map_err(|error| error.message)?;
    let mut stock = Stock::of(&chrome, options.block.clone(), options.launch.google_chrome);
    stock.cores = options.launch.cores;
    let needs_relay = |proxy: &&Upstream| proxy.login.is_some() || proxy.scheme == Scheme::Https;
    let relay = (options.proxy.as_ref())
        .filter(needs_relay)
        .map(|proxy| Local::start(Some(proxy), Guard::default()))
        .transpose()?;
    let (tail, stderr) = stderr::Tail::pipe()?;
    let (profile, owns_profile) = profile::prepared(options.launch.profile.as_deref())?;
    let relayed = relay.as_ref().map(Local::upstream);
    let proxy = relayed.as_ref().or(options.proxy.as_ref());
    let mut command = Command::new("/bin/sh");
    let mut arguments = arguments(&profile, proxy);
    arguments.push(window(&chrome).to_owned());
    arguments.extend(options.launch.stock(&stock));
    arguments.extend(WEBRTC_PROXY_ONLY.map(str::to_owned));
    arguments.extend(extensions::switch(&options.launch.extensions));
    arguments.extend(options.launch.args.iter().cloned());
    arguments.push("--no-startup-window".to_owned());
    environment::confine(&mut command)
        .args(["-c", ON_A_PIPE])
        .arg(&chrome)
        .args(trim::trimmed(arguments, owns_profile))
        .envs(options.launch.env())
        .envs(temporary(&profile, owns_profile))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(stderr)
        .process_group(0);
    let spawned = command.spawn();
    drop(command);
    let mut child = spawned.map_err(|error| {
        if owns_profile {
            remove_profile(&profile);
        }
        format!("{}: {error}", chrome.display())
    })?;
    let pid = i32::try_from(child.id()).unwrap_or_default();
    let guardian = Guardian::over(pid, owns_profile.then_some(profile.as_path()));
    let started = Started::of(pid);
    let cgroup = Cgroup::make().filter(|group| group.adopt(pid));
    if let Some(own) = &cgroup {
        own.adopt_group(pid);
    }
    let pipe = child.stdin.take().zip(child.stdout.take());
    let mut browser = Browser {
        child,
        started,
        hung: false,
        _relay: relay,
        _guardian: guardian,
        cgroup,
        profile,
        owns_profile,
        ws_url: String::new(),
        stock,
    };
    let (to, from) = pipe.ok_or("chromium's DevTools pipe is missing")?;
    let (devtools, url) =
        devtools::relay(to, from).map_err(|error| format!("DevTools relay: {error}"))?;
    browser.ws_url = url;
    let ready = wait_until_ready(browser.pid(), &devtools, stop);
    if let Err(error) =
        ready.and_then(|()| extensions::load(&browser.ws_url, &options.launch.extensions))
    {
        drop(browser);
        return Err(tail.explain(error));
    }
    let any = Overrides::new(&browser.stock, &Shown::default());
    let first = move |connection: &mut Connection| {
        if owns_profile {
            worker::end(connection);
        }
    };
    browser.stock.workers = Some(Workers::attend(&browser.ws_url, any, first));
    Ok(browser)
}

/// The switches every browser starts with.
fn arguments(profile: &Path, proxy: Option<&Upstream>) -> Vec<String> {
    let mut switches = vec![
        "--remote-debugging-pipe".to_owned(),
        format!("--user-data-dir={}", profile.display()),
        "--no-first-run".to_owned(),
        "--no-default-browser-check".to_owned(),
        "--headless".to_owned(),
    ];
    switches.extend(DESKTOP.map(str::to_owned));
    switches.extend(proxy.map(|proxy| format!("--proxy-server={}", proxy.server())));
    switches
}
