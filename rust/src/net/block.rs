//! Blocking: filter lists compiled into one adblock-rust engine, and resource types blocked whole.
//! A [`Blocker`] answers each request of a page with them.
//!
//! Compiling lists takes a second or so, so the engine is kept in the cache. Each choice of lists
//! keeps one file, and a change to a list makes a new file that replaces it.

mod blocker;
#[cfg(test)]
mod tests;

use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::str::FromStr;

use adblock::Engine;
use adblock::lists::{FilterSet, ParseOptions};

use crate::error::{Error, ErrorKind, Result};
use crate::net::lists;
use crate::net::lists::write_atomically;
pub(crate) use blocker::Blocker;

/// The version of the `adblock` crate, whose engine files only the same version reads.
const ADBLOCK: &str = "0.13.6";

/// What a browser can block: presets backed by filter lists, and resource types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Blocked {
    /// Ads, with `EasyList`.
    Ads,
    /// Trackers, with `EasyPrivacy`.
    Trackers,
    /// Cookie banners, popups and social widgets, with Fanboy's Annoyance List.
    Annoyances,
    /// ads, trackers, annoyances, images, fonts and media.
    Fast,
    /// Every image.
    Images,
    /// Every web font.
    Fonts,
    /// Every audio and video file.
    Media,
    /// Every stylesheet. Pages look different, and a site can easily detect it.
    Stylesheets,
    /// Every script. Pages break, and a site can easily detect it.
    Scripts,
    /// Every `fetch` and `XMLHttpRequest`.
    Xhr,
    /// Every frame inside the page.
    Iframes,
    /// Every ping and beacon.
    Pings,
}

impl Blocked {
    /// Every preset and resource type.
    pub const ALL: &'static [Self] = &[
        Self::Ads,
        Self::Trackers,
        Self::Annoyances,
        Self::Fast,
        Self::Images,
        Self::Fonts,
        Self::Media,
        Self::Stylesheets,
        Self::Scripts,
        Self::Xhr,
        Self::Iframes,
        Self::Pings,
    ];

    /// Its name in lowercase, such as `ads`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Ads => "ads",
            Self::Trackers => "trackers",
            Self::Annoyances => "annoyances",
            Self::Fast => "fast",
            Self::Images => "images",
            Self::Fonts => "fonts",
            Self::Media => "media",
            Self::Stylesheets => "stylesheets",
            Self::Scripts => "scripts",
            Self::Xhr => "xhr",
            Self::Iframes => "iframes",
            Self::Pings => "pings",
        }
    }
}

impl FromStr for Blocked {
    type Err = Error;

    fn from_str(name: &str) -> Result<Self> {
        let named = Self::ALL.iter().find(|kind| kind.name() == name);
        named.copied().ok_or_else(|| {
            Error::new(
                ErrorKind::Usage,
                format!("nothing to block is named {name:?}"),
            )
        })
    }
}

/// What answers for `kinds`, or `None` when they are none. Only the presets backed by lists need the
/// cache folder.
pub(crate) fn compile(kinds: &[Blocked]) -> Result<Option<Blocker>> {
    let listed = lists::ALL.iter().any(|list| wants(kinds, list.blocks));
    let engine = listed.then(|| judge(&crate::home::cache_dir()?, kinds));
    Ok(Blocker::new(kinds, engine.transpose()?))
}

fn judge(root: &Path, kinds: &[Blocked]) -> Result<Engine> {
    let chosen = lists::ALL.iter().filter(|list| wants(kinds, list.blocks));
    let lists = chosen.map(|list| Ok((list.name, lists::text(root, list)?)));
    Ok(engine(root, lists.collect::<Result<_>>()?))
}

fn wants(kinds: &[Blocked], kind: Blocked) -> bool {
    use Blocked::{Ads, Annoyances, Fast, Fonts, Images, Media, Trackers};
    let fast = matches!(kind, Ads | Trackers | Annoyances | Images | Fonts | Media);
    kinds.contains(&kind) || fast && kinds.contains(&Fast)
}

/// The engine for `lists`, each by name with its text: the one the cache keeps, else compiled now
/// and kept. One that cannot be kept is only compiled again next time.
///
/// The file is named by a hash of the crate version and the names of the lists, then a hash of
/// their text. Changed lists make a new file, which removes the older files of the same first part.
fn engine(root: &Path, lists: Vec<(&'static str, String)>) -> Engine {
    let (mut kind, mut content) = (DefaultHasher::new(), DefaultHasher::new());
    let names: Vec<_> = lists.iter().map(|(name, _)| name).collect();
    (ADBLOCK, names).hash(&mut kind);
    let texts: Vec<String> = lists.into_iter().map(|(_, text)| text).collect();
    Hash::hash_slice(&texts, &mut content);
    let dir = root.join("engines");
    let prefix = format!("{:016x}-", kind.finish());
    let path = dir.join(format!("{prefix}{:016x}.dat", content.finish()));
    if let Some(kept) = fs::read(&path).ok().and_then(|bytes| loaded(&bytes)) {
        return kept;
    }
    let mut set = FilterSet::new(false);
    for text in texts {
        set.add_filter_list(text, ParseOptions::default());
    }
    let engine = Engine::new_with_filter_set(set);
    write_atomically(&path, &engine.serialize()).ok();
    for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
        let replaced = entry.file_name().to_string_lossy().starts_with(&prefix);
        if replaced && entry.path() != path {
            fs::remove_file(entry.path()).ok();
        }
    }
    engine
}

fn loaded(bytes: &[u8]) -> Option<Engine> {
    let mut engine = Engine::default();
    engine.deserialize(bytes).ok()?;
    Some(engine)
}
