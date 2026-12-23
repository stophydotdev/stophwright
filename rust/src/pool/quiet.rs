//! Pooled browsers make no requests of their own. Each context's traffic goes through its
//! own proxy or guarded relay, and Chromium's background requests to Google would go
//! there too.

/// Switches that, with those every browser starts with, stop Chromium's own background requests,
/// change nothing a page can see, and keep every request on TCP through the context's relay: no
/// QUIC, and no DNS-over-HTTPS.
///
/// Headless Chromium blocks the warning HTTPS-First's balanced mode shows when an `http` address,
/// such as a bare IP, has no HTTPS, so with `HttpsUpgrades` or that mode on the page fails with
/// `ERR_BLOCKED_BY_CLIENT` instead of loading over `http`.
///
/// `--disable-component-update` and `--disable-default-apps` are left out as they change what a
/// page can observe, and `--no-pings` as a page's own pings go through its context's relay like any
/// request.
const QUIET: [&str; 3] = [
    "--safebrowsing-disable-auto-update",
    "--disable-quic",
    "--disable-features=DnsOverHttps,HttpsUpgrades,HttpsFirstBalancedModeAutoEnable",
];

/// `args` with [`QUIET`] ahead of them, so a switch the caller passes comes later and wins.
/// A launch merges every `--disable-features`.
pub(super) fn quiet(args: &[String]) -> Vec<String> {
    let ours = QUIET.iter().map(|&switch| switch.to_owned());
    ours.chain(args.iter().cloned()).collect()
}
