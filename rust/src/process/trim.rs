//! What every browser starts without: parts of Chromium that no page can see and that neither
//! scraping nor an agent uses, but that cost memory or CPU in every browser or every window.

const OFF: &str = "--disable-features=";
const ON: &str = "--enable-features=";

/// Switches that stop Chromium's own background work: its requests to Google, sync, metrics, crash
/// reports and phishing models.
///
/// `--disable-field-trial-config` stays out: it gives pages `Fence` and `HTMLFencedFrameElement`
/// and takes `navigator.globalPrivacyControl` from them, unlike Chrome 159, and it starts an
/// extension worker for every context. Also out are `--disable-extensions` and
/// `--disable-component-extensions-with-background-pages`, which take `chrome.runtime` from pages
/// on `google.com`. `--enable-unsafe-swiftshader` lets a machine without a GPU draw WebGL in
/// software: without it `getContext('webgl')` gives `null` there, which no desktop's browser does.
const SWITCHES: [&str; 14] = [
    "--disable-background-networking",
    "--disable-sync",
    "--disable-domain-reliability",
    "--metrics-recording-only",
    "--disable-breakpad",
    "--disable-client-side-phishing-detection",
    "--no-service-autorun",
    "--enable-unsafe-swiftshader",
    "--mute-audio",
    "--disable-default-apps",
    "--disable-hang-monitor",
    "--disk-cache-size=16777216",
    "--media-cache-size=16777216",
    "--num-raster-threads=2",
];

/// Features off: an extension page of its own for each context, a connection to `www.google.com`
/// through every context's proxy, about 10 kB a page, in case someone searches from the address
/// bar, a renderer nobody asked for kept ready behind each page, and the renderer of every page
/// that closed. The next two share one more renderer for each window, which draws the address
/// bar's suggestions and the reload button. `AimEnabled`, the address bar's AI Mode, asks
/// `www.google.com` whether it may show for every new context, and the rest turn off background
/// subsystems (hints, translation, Cast, autofill server, captions, heavy-ad intervention) that no
/// page can observe.
const FEATURES: [&str; 16] = [
    "ApiContextualTasksPrivate",
    "PreconnectToSearch",
    "SpareRendererForSitePerProcess",
    "TrackEmptyRendererProcessesForReuse",
    "WebUIOmniboxPopup",
    "WebUIReloadButton",
    "AimEnabled",
    "NetworkTimeServiceQuerying",
    "OptimizationHints",
    "OptimizationGuideModelDownloading",
    "Translate",
    "MediaRouter",
    "AutofillServerCommunication",
    "CertificateTransparencyComponentUpdater",
    "LiveCaption",
    "HeavyAdIntervention",
];

/// Sends the component updater to a port nothing answers on, which Chromium refuses to open. A
/// fresh profile otherwise downloads every component again, over 100 megabytes through the
/// browser's proxy and seconds of CPU, and throws them away with the profile.
/// `--disable-component-update` would also unregister the components that ship with
/// Chromium, which a page can observe.
const NO_UPDATES: &str = "--component-updater=url-source=https://127.0.0.1:9/";

/// `args` behind [`SWITCHES`], so one the caller passes comes later and wins, with one merged
/// `--disable-features`: Chromium reads only the last. A feature `args` turn on is left on.
///
/// Only a browser on a `throwaway` profile goes without component updates.
pub(super) fn trimmed(args: Vec<String>, throwaway: bool) -> Vec<String> {
    let on: Vec<&str> = args
        .iter()
        .filter_map(|arg| arg.strip_prefix(ON))
        .flat_map(|names| names.split(','))
        .filter_map(|name| name.split(['<', ':']).next())
        .collect();
    let ours = FEATURES.into_iter().filter(|name| !on.contains(name));
    let theirs = args.iter().filter_map(|arg| arg.strip_prefix(OFF));
    let off: Vec<&str> = ours.chain(theirs).collect();
    let merged = format!("{OFF}{}", off.join(","));
    let rest = args.into_iter().filter(|arg| !arg.starts_with(OFF));
    let updates = throwaway.then_some(NO_UPDATES);
    let switches = SWITCHES.into_iter().chain(updates).map(str::to_owned);
    switches.chain([merged]).chain(rest).collect()
}

#[cfg(test)]
mod tests {
    use super::{NO_UPDATES, trimmed};

    #[test]
    fn every_feature_turned_off_is_in_the_one_switch_chromium_reads_unless_the_caller_wants_it() {
        let args = [
            "--disable-features=Foo",
            "--lang=de",
            "--enable-features=Bar,WebUIReloadButton<Trial",
            "--disable-features=Baz",
        ];
        let args = args.map(str::to_owned).to_vec();
        for throwaway in [true, false] {
            let started = trimmed(args.clone(), throwaway);
            let off: Vec<&String> = started
                .iter()
                .filter(|arg| arg.starts_with("--disable-features="))
                .collect();
            let merged = "--disable-features=ApiContextualTasksPrivate,PreconnectToSearch,\
                 SpareRendererForSitePerProcess,TrackEmptyRendererProcessesForReuse,\
                 WebUIOmniboxPopup,AimEnabled,NetworkTimeServiceQuerying,OptimizationHints,\
                 OptimizationGuideModelDownloading,Translate,MediaRouter,\
                 AutofillServerCommunication,CertificateTransparencyComponentUpdater,\
                 LiveCaption,HeavyAdIntervention,Foo,Baz";
            assert_eq!(off, [merged]);
            assert!(started.iter().any(|arg| arg == "--lang=de"));
            assert_eq!(started.iter().any(|arg| arg == NO_UPDATES), throwaway);
        }
    }
}
