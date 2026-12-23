//! The filter lists behind blocking: downloaded into the cache on first use, or all at once
//! by [`update`]. Their licences (GPL and CC BY-SA) keep them out of the repository.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use ureq::{Agent, Proxy};

use crate::browser::identity::random_seed;
use crate::error::{Error, ErrorKind, Result};
use crate::net::block::Blocked;
use crate::net::proxy;

/// A list is a few megabytes; a slow link still gets a full minute.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(60);

/// Far above any list we fetch, so a runaway answer cannot fill the disk.
const MAX_LIST_BYTES: u64 = 64 * 1024 * 1024;

/// A filter list in Adblock Plus syntax, and the blocking preset it backs.
pub(crate) struct List {
    pub(crate) name: &'static str,
    url: &'static str,
    pub(crate) blocks: Blocked,
}

/// Every list, in the order engines compile them. `fanboy-annoyance` covers cookie banners,
/// popups, newsletters and social widgets, and already includes the `EasyList` Cookie List.
pub(crate) const ALL: [List; 3] = [
    List {
        name: "easylist",
        url: "https://easylist.to/easylist/easylist.txt",
        blocks: Blocked::Ads,
    },
    List {
        name: "easyprivacy",
        url: "https://easylist.to/easylist/easyprivacy.txt",
        blocks: Blocked::Trackers,
    },
    List {
        name: "fanboy-annoyance",
        url: "https://easylist.to/easylist/fanboy-annoyance.txt",
        blocks: Blocked::Annoyances,
    },
];

/// A filter list that [`crate::Blocked`] presets use, and the copy in the cache.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct FilterList {
    /// Its name, such as `easylist`.
    pub name: &'static str,
    /// Where it is published.
    pub url: &'static str,
    /// How long ago the cached copy was downloaded, or `None` when there is none.
    pub age: Option<Duration>,
    /// The size of the cached copy in bytes, or `None` when there is none.
    pub bytes: Option<u64>,
}

/// Every filter list, and how old its cached copy is.
///
/// # Errors
/// Returns an error if no cache folder is known.
pub fn status() -> Result<Vec<FilterList>> {
    let root = crate::home::cache_dir()?;
    Ok(ALL.iter().map(|list| cached(&root, list)).collect())
}

/// Downloads every filter list again. A [`crate::Browser`] launched or a [`crate::Pool`] made after
/// that blocks with the new ones.
///
/// # Errors
/// Returns `lists` if one cannot be downloaded; those before it are kept.
pub fn update() -> Result<Vec<FilterList>> {
    let root = crate::home::cache_dir()?;
    for list in &ALL {
        download(&agent(), list.url, &path(&root, list))?;
    }
    status()
}

fn cached(root: &Path, list: &List) -> FilterList {
    let file = fs::metadata(path(root, list)).ok();
    let modified = file.as_ref().and_then(|file| file.modified().ok());
    let age = modified.map(|at| SystemTime::now().duration_since(at).unwrap_or_default());
    FilterList {
        name: list.name,
        url: list.url,
        age,
        bytes: file.map(|file| file.len()),
    }
}

/// Downloads the list first when the cache under `root` has none.
pub(crate) fn text(root: &Path, list: &List) -> Result<String> {
    let path = path(root, list);
    match fs::read_to_string(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            download(&agent(), list.url, &path)?;
            fs::read_to_string(&path).map_err(|unreadable| Error::io(&path, unreadable))
        }
        read => read.map_err(|error| Error::io(&path, error)),
    }
}

fn agent() -> Agent {
    proxy::agent(Proxy::try_from_env(), DOWNLOAD_TIMEOUT)
}

/// Refuses an answer that is not a filter list, such as a captive portal's page.
fn download(agent: &Agent, url: &str, path: &Path) -> Result<()> {
    let failed =
        |error: &dyn std::fmt::Display| Error::new(ErrorKind::Lists, format!("{url}: {error}"));
    let mut answer = agent.get(url).call().map_err(|error| failed(&error))?;
    let body = answer.body_mut().with_config().limit(MAX_LIST_BYTES);
    let text = body.read_to_string().map_err(|error| failed(&error))?;
    let is_list = text.trim_start().starts_with("[Adblock")
        || text
            .lines()
            .take(20)
            .any(|line| line.starts_with("! Title:"));
    if !is_list {
        return Err(failed(&"the answer is not a filter list"));
    }
    write_atomically(path, text.as_bytes())
}

/// Writes through a temporary file of its own next to `path`, so a reader never sees half of it,
/// however many write at once.
pub(crate) fn write_atomically(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|error| Error::io(dir, error))?;
    }
    let partial = path.with_extension(format!("{:016x}", random_seed()));
    let written = fs::write(&partial, bytes).and_then(|()| fs::rename(&partial, path));
    written.map_err(|error| {
        fs::remove_file(&partial).ok();
        Error::io(path, error)
    })
}

fn path(root: &Path, list: &List) -> PathBuf {
    root.join("lists").join(format!("{}.txt", list.name))
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead as _, BufReader, Write as _};
    use std::sync::mpsc;
    use std::time::Duration;

    use super::download;
    use crate::browser::identity::random_seed;
    use crate::error::ErrorKind;
    use crate::net::proxy;

    /// Answers each request with `body` and hands over the request's head.
    fn serve(body: &'static str) -> (String, mpsc::Receiver<String>) {
        let (sender, heads) = mpsc::channel();
        let address = crate::testing::listen(move |stream| {
            let lines = BufReader::new(&stream).lines().map_while(Result::ok);
            let head: Vec<String> = lines.take_while(|line| !line.is_empty()).collect();
            let length = body.len();
            let reply = format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\n\r\n{body}");
            (&stream).write_all(reply.as_bytes()).ok();
            sender.send(head.join("\n")).ok();
        });
        (format!("http://{address}/list.txt"), heads)
    }

    #[test]
    fn a_list_is_saved_and_the_request_says_nothing_about_us() {
        let dir = std::env::temp_dir().join(format!("stophwright-lists-{:016x}", random_seed()));
        let path = dir.join("lists/easylist.txt");
        let list = "[Adblock Plus 2.0]\n! Title: Fixture\n||ads.example^\n";
        let (url, heads) = serve(list);
        let agent = proxy::agent(None, Duration::from_secs(5));
        download(&agent, &url, &path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), list);
        let request = heads.recv().unwrap().to_ascii_lowercase();
        assert!(request.starts_with("get /list.txt http/1.1\n"), "{request}");
        for header in ["user-agent", "accept", "cookie"] {
            assert!(!request.contains(&format!("\n{header}")), "{request}");
        }

        let (portal, _) = serve("<html>sign in to the wifi</html>");
        let refused = download(&agent, &portal, &path).unwrap_err();
        assert_eq!(refused.code, ErrorKind::Lists);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), list);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn many_writers_of_one_file_all_succeed_and_leave_it_whole() {
        let dir = std::env::temp_dir().join(format!("stophwright-writes-{:016x}", random_seed()));
        let (path, bytes) = (dir.join("list.txt"), vec![7_u8; 1 << 20]);
        let write = || {
            super::write_atomically(&path, &bytes).unwrap();
            assert_eq!(std::fs::read(&path).unwrap().len(), bytes.len());
        };
        std::thread::scope(|scope| {
            [(); 8]
                .map(|()| scope.spawn(write))
                .into_iter()
                .for_each(|writer| writer.join().unwrap());
        });
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
