//! The user agent and client hints of a headed Chromium of the same version.

use std::sync::OnceLock;

use serde_json::{Value, json};

use super::version::Version;

const SIGNS: [&str; 11] = [" ", "(", ":", "-", ".", "/", ")", ";", "=", "?", "_"];
const ODD_VERSIONS: [&str; 3] = ["8", "99", "24"];
const ORDERS_OF_TWO: [[usize; 2]; 2] = [[0, 1], [1, 0]];
const ORDERS_OF_THREE: [[usize; 3]; 6] = [
    [0, 1, 2],
    [0, 2, 1],
    [1, 0, 2],
    [1, 2, 0],
    [2, 0, 1],
    [2, 1, 0],
];

#[derive(Debug)]
pub(crate) struct Agent {
    pub(crate) name: String,
    hints: Value,
}

impl Agent {
    pub(super) fn of(version: &Version) -> Self {
        let major = version.full.split('.').next().unwrap_or_default();
        let (platform, system) = if cfg!(target_os = "macos") {
            ("macOS", "Macintosh; Intel Mac OS X 10_15_7")
        } else {
            ("Linux", "X11; Linux x86_64")
        };
        let name = format!(
            "Mozilla/5.0 ({system}) AppleWebKit/537.36 (KHTML, like Gecko) \
             Chrome/{major}.0.0.0 Safari/537.36"
        );
        let architecture = if cfg!(target_arch = "aarch64") {
            "arm"
        } else {
            "x86"
        };
        let hints = json!({
            "brands": brands(version.brand, major, major),
            "fullVersionList": brands(version.brand, major, &version.full),
            "fullVersion": version.full,
            "platform": platform,
            "platformVersion": platform_version(),
            "architecture": architecture,
            "bitness": "64",
            "model": "",
            "mobile": false,
            "wow64": false,
            "formFactors": ["Desktop"],
        });
        Self { name, hints }
    }

    pub(super) fn params(&self) -> Value {
        json!({"userAgent": self.name, "userAgentMetadata": self.hints})
    }
}

/// Chrome gives no version for Linux.
fn platform_version() -> &'static str {
    static VERSION: OnceLock<String> = OnceLock::new();
    VERSION.get_or_init(|| {
        if cfg!(not(target_os = "macos")) {
            return String::new();
        }
        let asked = std::process::Command::new("/usr/bin/sw_vers")
            .arg("-productVersion")
            .output();
        let said = asked.map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned());
        said.map_or_default(|said| three_numbers(&said))
    })
}

/// Chromium always gives three numbers, where macOS calls itself 15.5.
fn three_numbers(version: &str) -> String {
    let numbers = version.split('.').chain(["0", "0"]);
    numbers.take(3).collect::<Vec<_>>().join(".")
}

/// Chromium's own rule for the made-up brand it lists beside the real ones, and their order.
fn brands(brand: &str, major: &str, version: &str) -> Vec<Value> {
    let seed: usize = major.parse().unwrap_or_default();
    let turn = |list: &[&'static str], at: usize| {
        list.iter()
            .cycle()
            .nth(at % list.len())
            .copied()
            .unwrap_or_default()
    };
    let odd = turn(&ODD_VERSIONS, seed);
    let odd = if version == major {
        odd.to_owned()
    } else {
        format!("{odd}.0.0.0")
    };
    let made_up = format!("Not{}A{}Brand", turn(&SIGNS, seed), turn(&SIGNS, seed + 1));
    let mut names = vec![
        json!({"brand": made_up, "version": odd}),
        json!({"brand": "Chromium", "version": version}),
    ];
    let order: &[usize] = if brand == "Chromium" {
        ORDERS_OF_TWO
            .iter()
            .cycle()
            .nth(seed % 2)
            .map_or(&[], |order| &order[..])
    } else {
        names.push(json!({"brand": brand, "version": version}));
        ORDERS_OF_THREE
            .iter()
            .cycle()
            .nth(seed % 6)
            .map_or(&[], |order| &order[..])
    };
    let mut placed: Vec<_> = order.iter().zip(names).collect();
    placed.sort_by_key(|(place, _)| **place);
    placed.into_iter().map(|(_, name)| name).collect()
}

#[cfg(test)]
mod tests {
    use super::{brands, three_numbers};

    #[test]
    fn a_mac_version_has_three_numbers() {
        assert_eq!(
            ["15", "15.5", "15.5.1"].map(three_numbers),
            ["15.0.0", "15.5.0", "15.5.1"]
        );
    }

    #[test]
    fn brands_are_those_chrome_159_lists() {
        let listed = |brand, version| {
            let brands = brands(brand, "159", version);
            let pair =
                |entry: &serde_json::Value| format!("{} {}", entry["brand"], entry["version"]);
            brands
                .iter()
                .map(pair)
                .collect::<Vec<_>>()
                .join(", ")
                .replace('"', "")
        };
        assert_eq!(
            listed("Google Chrome", "159"),
            "Google Chrome 159, Not/A)Brand 8, Chromium 159"
        );
        assert_eq!(
            listed("Chromium", "159.0.8154.112"),
            "Chromium 159.0.8154.112, Not/A)Brand 8.0.0.0"
        );
    }
}
