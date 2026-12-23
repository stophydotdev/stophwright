//! What a browser sees of this process's environment. A program keeps its keys and passwords
//! there, and a page that broke out of its renderer could read them, so only what a browser
//! uses goes on.

use std::ffi::{OsStr, OsString};
use std::process::Command;

const NAMES: [&str; 13] = [
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "LANG",
    "LANGUAGE",
    "TZ",
    "TMPDIR",
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XAUTHORITY",
    "DBUS_SESSION_BUS_ADDRESS",
    "PULSE_SERVER",
];

/// Locale, desktop, loader, font, certificate and graphics driver settings.
const PREFIXES: [&str; 20] = [
    "LC_",
    "XDG_",
    "LD_",
    "DYLD_",
    "FONTCONFIG_",
    "GTK_",
    "GDK_",
    "SSL_CERT_",
    "CHROME_",
    "MESA_",
    "LIBGL_",
    "GALLIUM_",
    "LP_",
    "DRI_",
    "EGL_",
    "__EGL_",
    "__GL",
    "VK_",
    "NVIDIA_",
    "LIBVA_",
];

/// The proxy settings Chromium reads when it is given no proxy, in either case.
const PROXIES: [&str; 6] = [
    "http_proxy",
    "https_proxy",
    "ftp_proxy",
    "all_proxy",
    "no_proxy",
    "auto_proxy",
];

/// The keys that Google's own builds carry. A build without them hides
/// `HTMLAnchorElement.prototype.hrefTranslate`, which every Chrome has. Any value brings it back,
/// so a browser never gets the program's own, which it would send to Google.
const KEYS: [&str; 3] = [
    "GOOGLE_API_KEY",
    "GOOGLE_DEFAULT_CLIENT_ID",
    "GOOGLE_DEFAULT_CLIENT_SECRET",
];

/// Call it before setting any variable of its own.
pub(super) fn confine(command: &mut Command) -> &mut Command {
    let kept = std::env::vars_os().filter(|(name, _)| uses(name));
    let kept: Vec<(OsString, OsString)> = kept.collect();
    command.env_clear().envs(kept).envs(brand_keys())
}

/// A stand-in for each of [`KEYS`].
fn brand_keys() -> impl Iterator<Item = (&'static str, String)> {
    KEYS.into_iter().map(|name| (name, "no".to_owned()))
}

fn uses(name: &OsStr) -> bool {
    let Some(name) = name.to_str() else {
        return false;
    };
    NAMES.contains(&name)
        || PREFIXES.iter().any(|prefix| name.starts_with(prefix))
        || PROXIES.iter().any(|proxy| proxy.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::uses;

    #[test]
    fn a_browser_gets_what_it_uses_and_none_of_the_programs_secrets() {
        for name in [
            "PATH",
            "LC_ALL",
            "XDG_RUNTIME_DIR",
            "HTTPS_PROXY",
            "no_proxy",
        ] {
            assert!(uses(name.as_ref()), "{name}");
        }
        let secrets = [
            "ANTHROPIC_API_KEY",
            "AWS_SECRET_ACCESS_KEY",
            "DATABASE_URL",
            "GOOGLE_API_KEY",
            "STOPHWRIGHT_KEY",
            "STRIPE_SECRET",
        ];
        for name in secrets {
            assert!(!uses(name.as_ref()), "{name}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_running_browser_holds_no_variable_of_the_program_that_started_it() {
        assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
        let options = crate::testing::browser_options();
        let browser = crate::process::start(&options, &false.into()).unwrap();
        let pid = browser.pid().as_raw_nonzero();
        let held = std::fs::read(format!("/proc/{pid}/environ")).unwrap();
        let held = String::from_utf8_lossy(&held);
        assert!(
            held.split('\0').any(|set| set.starts_with("PATH=")),
            "{held}"
        );
        assert!(!held.contains("CARGO_"), "{held}");
        for name in super::KEYS {
            let set = format!("{name}=no");
            assert!(held.split('\0').any(|held| held == set), "{set}");
        }
    }

    /// The names are those of Chrome 159: a new Chromium version may need others.
    #[test]
    fn a_page_finds_the_names_that_chrome_has_and_none_that_it_dropped() {
        let browser = crate::browser::launch().unwrap();
        let port = crate::testing::serve(|_, _| "<p>names</p>".to_owned());
        let mut page = browser.new_page().unwrap();
        page.goto(&format!("http://127.0.0.1:{port}/")).unwrap();
        let names = "[[HTMLAnchorElement.prototype, 'hrefTranslate'], \
                      [Navigator.prototype, 'globalPrivacyControl'], \
                      [window, 'Fence'], [window, 'fence'], [window, 'FencedFrameConfig'], \
                      [window, 'HTMLFencedFrameElement']].map(([on, name]) => name in on)";
        let found = page.evaluate(names).unwrap();
        assert_eq!(found, json!([true, true, false, false, false, false]));
    }
}
