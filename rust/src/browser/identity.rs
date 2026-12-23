//! Which browser starts and who it claims to be: the switches and environment every launch shares.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::path::PathBuf;

use crate::browser::stock::Stock;
use crate::browser::{Launch, chromium};
use crate::error::Result;

/// Keeps WebRTC off every route but a proxy, which carries no UDP, so a page gathers no
/// address at all: neither the machine's own, which would give it away, nor one that could
/// disagree with the exit of a context's proxy. One browser serves contexts on many proxies,
/// so no single address could match them all. The second is for `chrome-headless-shell`, which takes
/// no notice of the first.
pub(crate) const WEBRTC_PROXY_ONLY: [&str; 2] = [
    "--webrtc-ip-handling-policy=disable_non_proxied_udp",
    "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
];

impl Launch {
    /// `chrome`, else the installed Chromium.
    pub(crate) fn browser(&self) -> Result<PathBuf> {
        self.chrome.clone().map_or_else(chromium::locate, Ok)
    }

    /// The switches that keep the browser from saying it is automated or headless. The user
    /// agent goes to workers that no tab starts too, but it empties the client hints, which `stock`
    /// puts back.
    pub(crate) fn stock(&self, stock: &Stock) -> Vec<String> {
        let agent = stock.agent.as_ref();
        let switches = [
            Some("--disable-blink-features=AutomationControlled".to_owned()),
            agent.map(|agent| format!("--user-agent={}", agent.name)),
            self.language(),
        ];
        switches.into_iter().flatten().collect()
    }

    fn language(&self) -> Option<String> {
        self.locale
            .as_ref()
            .map(|locale| format!("--lang={locale}"))
    }

    /// Chromium reads the time zone from `TZ` at startup, so every Intl and Date API in pages and
    /// workers agrees with it. On Linux it ignores `--lang`, takes its locale from `LANGUAGE`, and
    /// derives Accept-Language from that as a localized install would.
    pub(crate) fn env(&self) -> Vec<(&'static str, String)> {
        let variables = [("TZ", &self.timezone), ("LANGUAGE", &self.locale)];
        let set = variables
            .into_iter()
            .map(|(name, value)| Some((name, value.clone()?)));
        set.flatten().collect()
    }
}

pub(crate) fn random_seed() -> u64 {
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u32(std::process::id());
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use crate::browser::Launch;
    use crate::browser::stock::Stock;

    #[test]
    fn a_launch_hides_automation_and_sets_its_language_and_time_zone() {
        let launch = Launch {
            timezone: Some("America/New_York".to_owned()),
            locale: Some("de-DE".to_owned()),
            ..Launch::default()
        };
        assert_eq!(
            launch.stock(&Stock::default()),
            [
                "--disable-blink-features=AutomationControlled",
                "--lang=de-DE"
            ]
        );
        let (zone, locale) = ("America/New_York".to_owned(), "de-DE".to_owned());
        assert_eq!(launch.env(), [("TZ", zone), ("LANGUAGE", locale)]);
    }
}
