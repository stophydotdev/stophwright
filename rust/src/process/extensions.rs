//! Loading extensions into a browser that just started. `--load-extension` loads them while pages
//! open, so the first page would miss what they add, and leaves them out of every other context.

use std::path::PathBuf;
use std::time::Instant;

use serde_json::json;

use super::READY_TIMEOUT;
use crate::cdp::Connection;

pub(super) fn switch(folders: &[PathBuf]) -> Option<String> {
    let needed = !folders.is_empty();
    needed.then(|| "--enable-unsafe-extension-debugging".to_owned())
}

pub(super) fn load(ws_url: &str, folders: &[PathBuf]) -> Result<(), String> {
    if folders.is_empty() {
        return Ok(());
    }
    let until = Instant::now() + READY_TIMEOUT;
    let mut connection =
        Connection::open_until(ws_url, until).map_err(|error| error.to_string())?;
    for folder in folders {
        let params = json!({"path": folder, "enableInIncognito": true});
        connection
            .call("Extensions.loadUnpacked", params, None)
            .map_err(|error| format!("{}: {error}", folder.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use serde_json::json;

    use crate::browser::identity::random_seed;
    use crate::{Browser, Context, Launch, testing};

    #[test]
    fn the_first_page_of_every_context_has_what_an_extension_adds() {
        let folder =
            std::env::temp_dir().join(format!("stophwright-voices-{:016x}", random_seed()));
        fs::create_dir(&folder).unwrap();
        let manifest = json!({
            "manifest_version": 3, "name": "Voices", "version": "1",
            "permissions": ["ttsEngine"], "background": {"service_worker": "worker.js"},
            "tts_engine": {"voices": [{"voice_name": "Ada", "lang": "en-US", "event_types": ["end"]}]},
        });
        fs::write(folder.join("manifest.json"), manifest.to_string()).unwrap();
        fs::write(
            folder.join("worker.js"),
            "chrome.ttsEngine.onSpeak.addListener(() => {}); chrome.ttsEngine.onStop.addListener(() => {});",
        )
        .unwrap();
        let site = format!(
            "http://127.0.0.1:{}/",
            testing::serve(|_, _| "<!doctype html>".to_owned())
        );
        let names = "new Promise(done => {
            const look = () => speechSynthesis.getVoices().length
                && done(speechSynthesis.getVoices().map(voice => voice.name));
            speechSynthesis.onvoiceschanged = look;
            look();
            setTimeout(done, 3000, []);
        })";
        let browser = Browser::launch(&Launch {
            extensions: vec![folder.clone()],
            ..Launch::default()
        })
        .unwrap();
        let context = browser.context(Context::default()).unwrap();
        for mut page in [context.new_page().unwrap(), browser.new_page().unwrap()] {
            page.goto(&site).unwrap();
            assert_eq!(page.evaluate(names).unwrap(), json!(["Ada"]));
        }
        fs::remove_dir_all(&folder).unwrap();
    }
}
