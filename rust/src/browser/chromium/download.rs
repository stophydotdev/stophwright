//! Downloads the browser, checks it against the checksum pinned here, and unpacks it.

use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{self, BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};
use ureq::Proxy;
use zip::ZipArchive;

use super::{EXECUTABLE, VERSION, folder};
use crate::browser::identity::random_seed;
use crate::error::{Error, ErrorKind, Result};
use crate::net::proxy;

const FROM: &str = "https://storage.googleapis.com/chrome-for-testing-public";
const DOWNLOAD_TIMEOUT: Duration = Duration::from_mins(30);

/// Google's name for this machine and the SHA-256 of its download.
const BUILD: Option<(&str, &str)> = if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    Some((
        "linux64",
        "6b10f4a9d82f26bff4c2ad4884f3ff955245de7cd8c9ec0745eee485fdd2f4eb",
    ))
} else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
    Some((
        "linux-arm64",
        "e843c235a8544e90d5db31d8113d49b3cffc40e57e3701280791a455c2994b5d",
    ))
} else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    Some((
        "mac-arm64",
        "5e17989f49537c43cc79c976d395f59fdae24d3e5c819922fd7ead662d9ad743",
    ))
} else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
    Some((
        "mac-x64",
        "01d22a50096e9d46979845ec0b71ae54c2bc13334a474575ef7c7bd3f6c3a2dd",
    ))
} else {
    None
};

/// Several calls at once are safe: a whole build is moved into place, and the first stays.
pub(crate) fn install() -> Result<PathBuf> {
    let folder = folder()?;
    if folder.join(EXECUTABLE).is_file() {
        return Ok(folder.join(EXECUTABLE));
    }
    let Some((platform, sha256)) = BUILD else {
        let message = "Chromium is not built for this machine";
        return Err(Error::new(ErrorKind::Install, message));
    };
    let url = format!("{FROM}/{VERSION}/{platform}/chrome-{platform}.zip");
    fetch(&url, sha256, &format!("chrome-{platform}"), &folder)
}

/// Puts what `root` holds in the archive at `url` at `folder`.
fn fetch(url: &str, sha256: &str, root: &str, folder: &Path) -> Result<PathBuf> {
    let staging = folder.with_extension(format!("{:016x}", random_seed()));
    fs::create_dir_all(&staging).map_err(|error| Error::io(&staging, error))?;
    let archive = staging.join("chrome.zip");
    let unpacked = download(url, sha256, &archive).and_then(|()| {
        let failed = |error: &dyn std::fmt::Display| install_error(url, error);
        let file = File::open(&archive).map_err(|error| Error::io(&archive, error))?;
        let mut zip = ZipArchive::new(file).map_err(|error| failed(&error))?;
        zip.extract(&staging).map_err(|error| failed(&error))
    });
    let chrome = folder.join(EXECUTABLE);
    let moved = unpacked.and_then(|()| {
        let moved = fs::rename(staging.join(root), folder);
        let there = |error| chrome.is_file().then_some(()).ok_or(error);
        moved
            .or_else(there)
            .map_err(|error| Error::io(folder, error))
    });
    fs::remove_dir_all(&staging).ok();
    moved.map(|()| chrome)
}

fn download(url: &str, sha256: &str, to: &Path) -> Result<()> {
    let agent = proxy::agent(Proxy::try_from_env(), DOWNLOAD_TIMEOUT);
    let answer = agent.get(url).call();
    let mut answer = answer.map_err(|error| install_error(url, &error))?;
    let mut file = File::create(to).map_err(|error| Error::io(to, error))?;
    let copied = io::copy(&mut answer.body_mut().as_reader(), &mut file);
    copied.map_err(|error| install_error(url, &error))?;
    let actual = digest(to).map_err(|error| Error::io(to, error))?;
    if actual == sha256 {
        return Ok(());
    }
    let mismatch = format!("its SHA-256 is {actual}, not {sha256}");
    Err(install_error(url, &mismatch))
}

fn digest(file: &Path) -> io::Result<String> {
    let mut hasher = Sha256::new();
    let mut reader = BufReader::with_capacity(1 << 16, File::open(file)?);
    while !reader.fill_buf()?.is_empty() {
        let read = reader.buffer().len();
        hasher.update(reader.buffer());
        reader.consume(read);
    }
    let bytes = hasher.finalize();
    Ok(bytes.iter().fold(String::new(), |mut hex, byte| {
        write!(hex, "{byte:02x}").ok();
        hex
    }))
}

fn install_error(url: &str, why: &dyn std::fmt::Display) -> Error {
    Error::new(ErrorKind::Install, format!("{url}: {why}"))
}
