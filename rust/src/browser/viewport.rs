//! The size of a context's pages, and the phone they are on when it is a mobile one.

#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::browser::stock::Agent;
use crate::cdp::{Connection, field};
use crate::error::{Error, ErrorKind, Result};

const DESKTOP: (u32, u32) = (1920, 1080);

/// The size of a page, and whether a phone shows it. In a browser that [`crate::Browser::connect`]
/// joined, a popup does not get it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Viewport {
    /// The width in CSS pixels. On a phone it is the screen's: a page that does not ask for
    /// `width=device-width` lays itself out wider, as on a real one.
    pub width: u32,
    /// The height in CSS pixels.
    pub height: u32,
    /// Shows the page as Chrome does on a Pixel 8, whose screen is 412 by 915: a touch screen of
    /// this size, and the user agent and client hints of that phone with the browser's own version.
    ///
    /// The screen keeps one physical pixel for each CSS pixel, where a Pixel 8 has 2.625: Chromium
    /// would draw every iframe of another site that much too small. It can show the desktop's
    /// screen to the first script of such an iframe. Shared and service workers keep the desktop's
    /// `navigator.userAgent`, and every worker its `navigator.platform`.
    pub mobile: bool,
}

impl Viewport {
    /// The user agent of a mobile viewport, with the version the browser says it is.
    pub(crate) fn agent(self, connection: &mut Connection) -> Result<Option<Agent>> {
        if self.width == 0 || self.height == 0 {
            let message = "a viewport needs a width and a height";
            return Err(Error::new(ErrorKind::Usage, message));
        }
        if !self.mobile {
            return Ok(None);
        }
        let method = "Browser.getVersion";
        let said = connection.call(method, json!({}), None)?;
        let product: String = field(&said, "/product", method)?;
        let version = product.rsplit('/').next().unwrap_or_default();
        Ok(Some(Agent::phone(version)))
    }

    /// Only a tab takes the first: Chromium refuses it for an iframe or a worker, which needs none.
    pub(crate) fn calls(self) -> Vec<(&'static str, Value)> {
        let (width, height) = (self.width, self.height);
        let metrics = "Emulation.setDeviceMetricsOverride";
        if !self.mobile {
            let (wide, high) = (width.max(DESKTOP.0), height.max(DESKTOP.1));
            let desktop = json!({"width": width, "height": height, "deviceScaleFactor": 1,
                "mobile": false, "screenWidth": wide, "screenHeight": high});
            return vec![(metrics, desktop)];
        }
        let (held, angle) = if width > height {
            ("landscapePrimary", 90)
        } else {
            ("portraitPrimary", 0)
        };
        let phone = json!({"width": width, "height": height, "deviceScaleFactor": 1,
            "mobile": true, "screenWidth": width, "screenHeight": height,
            "screenOrientation": {"type": held, "angle": angle}});
        let touch = json!({"enabled": true, "maxTouchPoints": 5});
        vec![
            (metrics, phone),
            ("Emulation.setTouchEmulationEnabled", touch),
        ]
    }
}
