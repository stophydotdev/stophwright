//! The folder for what can be made again: the browser, filter lists and proxy exits.

use std::env;
use std::path::PathBuf;

use crate::error::{Error, ErrorKind, Result};

/// `STOPHWRIGHT_HOME`, else `stophwright` in `XDG_CACHE_HOME`, else `~/.cache/stophwright`.
pub(crate) fn cache_dir() -> Result<PathBuf> {
    let var = |name| env::var_os(name).filter(|value| !value.is_empty());
    let named = var("STOPHWRIGHT_HOME").map(PathBuf::from);
    let xdg = var("XDG_CACHE_HOME").map(PathBuf::from);
    choose(named, xdg, env::home_dir()).ok_or_else(|| {
        let message = "no home folder is known: set STOPHWRIGHT_HOME to a folder for the cache";
        Error::new(ErrorKind::Io, message)
    })
}

/// The XDG spec says to ignore a relative XDG folder.
fn choose(named: Option<PathBuf>, xdg: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    let xdg = xdg.filter(|folder| folder.is_absolute());
    let cache = xdg.or_else(|| home.map(|home| home.join(".cache")));
    named.or_else(|| cache.map(|cache| cache.join("stophwright")))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::choose;

    #[test]
    fn the_named_folder_wins_then_the_xdg_cache_then_home() {
        let path = |value: &str| Some(PathBuf::from(value));
        let home = || path("/home/u");
        let kept = path("/home/u/.cache/stophwright");
        assert_eq!(choose(path("/opt/s"), path("/xdg"), home()), path("/opt/s"));
        assert_eq!(choose(None, path("/xdg"), home()), path("/xdg/stophwright"));
        assert_eq!(choose(None, path("relative"), home()), kept);
        assert_eq!(choose(None, None, home()), kept);
        assert_eq!(choose(None, None, None), None);
    }
}
