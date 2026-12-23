use std::path::PathBuf;

use adblock::Engine;
use adblock::request::Request;
use serde_json::json;

use super::{ADBLOCK, Blocked, Blocker, compile, engine, judge};
use crate::error::ErrorKind;

fn root() -> PathBuf {
    let seed = crate::browser::identity::random_seed();
    let root = std::env::temp_dir().join(format!("stophwright-block-{seed:016x}"));
    std::fs::create_dir_all(root.join("lists")).unwrap();
    root
}

/// Whether the engine blocks a script at `url` on a page of `site.example`.
fn judged(engine: &Engine, url: &str) -> bool {
    let request = Request::new(url, "https://site.example/", "script", "GET").unwrap();
    engine.check_network_request(&request).should_block()
}

/// Whether a frame's request of the type `kind` for `url` fails.
fn blocks(blocker: &Blocker, url: &str, kind: &str) -> bool {
    let paused = json!({"requestId": "1", "resourceType": kind, "frameId": "frame",
        "request": {"url": url, "headers": {"Referer": "https://site.example/"}}});
    blocker.answer(&paused, "tab").unwrap().0 == "Fetch.failRequest"
}

#[test]
fn every_kind_reads_back_from_its_name() {
    for kind in Blocked::ALL {
        assert_eq!(kind.name().parse::<Blocked>().unwrap(), *kind);
    }
    assert_eq!(
        "adds".parse::<Blocked>().unwrap_err().code,
        ErrorKind::Usage
    );
}

#[test]
fn presets_judge_by_their_lists_and_types_are_blocked_whole() {
    let root = root();
    let list = "[Adblock Plus 2.0]\n||ads.example^\n@@||ads.example/allowed.js\n";
    for (name, text) in [
        ("easylist", list),
        ("easyprivacy", ""),
        ("fanboy-annoyance", ""),
    ] {
        std::fs::write(root.join(format!("lists/{name}.txt")), text).unwrap();
    }
    let made = |kinds: &[Blocked]| Blocker::new(kinds, Some(judge(&root, kinds).unwrap())).unwrap();
    let ads = made(&[Blocked::Ads, Blocked::Images]);
    assert!(blocks(&ads, "https://ads.example/banner.js", "Script"));
    assert!(!blocks(&ads, "https://ads.example/allowed.js", "Script"));
    assert!(blocks(&ads, "https://site.example/logo.png", "Image"));
    assert!(!blocks(&ads, "https://site.example/app.js", "Script"));

    let fast = made(&[Blocked::Fast]);
    for kind in ["Image", "Font", "Media"] {
        assert!(blocks(&fast, "https://site.example/x", kind), "{kind}");
    }
    assert!(!blocks(&fast, "https://site.example/x", "Stylesheet"));
    assert!(blocks(&fast, "https://ads.example/banner.js", "Script"));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn whole_types_need_no_engine() {
    assert!(compile(&[]).unwrap().is_none());
    let types = compile(&[Blocked::Images]).unwrap().unwrap();
    assert!(blocks(&types, "https://site.example/logo.png", "Image"));
    assert!(!blocks(&types, "https://ads.example/banner.js", "Script"));
}

#[test]
fn a_changed_list_replaces_its_kept_engine_and_leaves_the_others() {
    let root = root();
    let compile = |name, list: &str| engine(&root, vec![(name, list.to_owned())]);
    let kept = || {
        let files = std::fs::read_dir(root.join("engines")).unwrap();
        let mut files: Vec<PathBuf> = files.map(|file| file.unwrap().path()).collect();
        files.sort();
        files
    };
    compile("easylist", "||ads.example^\n");
    let old = kept();
    compile("easyprivacy", "");
    assert!(judged(
        &compile("easylist", "||ads.example^\n"),
        "https://ads.example/a.js"
    ));
    assert_eq!(kept().len(), 2, "an engine is read back");
    let new = compile("easylist", "||more.example^\n");
    assert!(judged(&new, "https://more.example/a.js"));
    assert!(!judged(&new, "https://ads.example/a.js"));
    assert_eq!(kept().len(), 2);
    assert!(
        !kept().contains(&old[0]),
        "the engine it replaces is removed"
    );
    std::fs::write(&kept()[0], "damaged").unwrap();
    std::fs::write(&kept()[1], "damaged").unwrap();
    assert!(judged(
        &compile("easylist", "||more.example^\n"),
        "https://more.example/a.js"
    ));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn an_engine_that_cannot_be_kept_still_judges() {
    let lists = vec![("easylist", "||ads.example^\n".to_owned())];
    let engine = engine("/proc/none".as_ref(), lists);
    assert!(judged(&engine, "https://ads.example/a.js"));
}

#[test]
fn engines_are_named_for_the_version_that_reads_them() {
    let manifest = include_str!("../../../Cargo.toml");
    assert!(manifest.contains(&format!("adblock = {{ version = \"={ADBLOCK}\"")));
}
