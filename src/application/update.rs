//! Self-update: which published release to offer, and fetching its installer
//! only when it matches the release's `SHA256SUMS.txt`. Where releases come
//! from is a port, so tests (and another host later) can stand in for GitHub.

use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};

use semver::Version;
use sha2::{Digest, Sha256};

pub const CHECKSUMS_FILE: &str = "SHA256SUMS.txt";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    /// e.g. `v0.0.1-beta.3`.
    pub tag: String,
    pub draft: bool,
    pub prerelease: bool,
    pub page_url: String,
    pub assets: Vec<Asset>,
}

/// An offer to move to a newer version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    pub version: String,
    pub page_url: String,
    /// `None` when there is nothing to install on this system: the user can
    /// still download it from `page_url`.
    pub installer: Option<Asset>,
    pub checksums: Option<Asset>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Windows,
    MacOs,
    Other,
}

impl Platform {
    pub fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Other
        }
    }

    /// Release asset this system installs from (see release.yml).
    pub fn installer_name(self, version: &str) -> Option<String> {
        match self {
            Self::Windows => Some(format!("Flowba-{version}-windows-x64-setup.exe")),
            Self::MacOs => Some(format!("Flowba-{version}-macos-universal.dmg")),
            Self::Other => None,
        }
    }
}

/// Why looking for, downloading or verifying an update failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateError {
    /// GitHub could not be reached, or the transfer broke.
    Network(String),
    /// The answer was not what the API documents.
    InvalidResponse(String),
    /// GitHub answered with an error message (rate limit...).
    Api(String),
    /// The release has no installer for this system.
    NoInstaller,
    /// The release does not publish `SHA256SUMS.txt`.
    NoChecksums,
    /// `SHA256SUMS.txt` does not list the installer.
    NotInChecksums,
    /// The download does not match its checksum; it was deleted.
    ChecksumMismatch,
    /// Reading or writing a local file failed.
    Io(String),
}

impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Network(e) => write!(f, "could not reach GitHub: {e}"),
            Self::InvalidResponse(e) => write!(f, "invalid response: {e}"),
            Self::Api(message) => write!(f, "GitHub: {message}"),
            Self::NoInstaller => f.write_str("this release has no installer for this system"),
            Self::NoChecksums => f.write_str("this release does not publish its checksums"),
            Self::NotInChecksums => f.write_str("the installer is not listed in the checksums"),
            Self::ChecksumMismatch => {
                f.write_str("the installer does not match its checksum; it was not installed")
            }
            Self::Io(e) => write!(f, "file error: {e}"),
        }
    }
}

impl std::error::Error for UpdateError {}

pub trait UpdateSource: Send + Sync {
    /// Recent releases, any order.
    fn releases(&self) -> Result<Vec<ReleaseInfo>, UpdateError>;
    fn text(&self, url: &str) -> Result<String, UpdateError>;
    /// Writes the body of `url` to `dest`; `progress(done, total)`.
    fn download(
        &self,
        url: &str,
        dest: &Path,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<(), UpdateError>;
}

fn version_of(tag: &str) -> Option<Version> {
    Version::parse(tag.trim_start_matches('v')).ok()
}

/// The newest published release above `current`, if any. Pre-releases count:
/// Flowba is in beta.
pub fn pick_update(current: &str, releases: &[ReleaseInfo], platform: Platform) -> Option<Update> {
    let current = Version::parse(current).ok()?;
    let (version, release) = releases
        .iter()
        .filter(|r| !r.draft)
        .filter_map(|r| version_of(&r.tag).map(|v| (v, r)))
        .filter(|(v, _)| *v > current)
        .max_by(|a, b| a.0.cmp(&b.0))?;
    let version = version.to_string();
    let find = |name: &str| release.assets.iter().find(|a| a.name == name).cloned();
    Some(Update {
        installer: platform.installer_name(&version).and_then(|n| find(&n)),
        checksums: find(CHECKSUMS_FILE),
        page_url: release.page_url.clone(),
        version,
    })
}

/// The hash `sha256sum` printed for `file`, lowercase.
pub fn expected_sha256(sums: &str, file: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (hash, name) = line.trim().split_once(char::is_whitespace)?;
        let name = name.trim_start().trim_start_matches('*');
        (name == file && hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()))
            .then(|| hash.to_ascii_lowercase())
    })
}

pub fn sha256_file(path: &Path) -> Result<String, UpdateError> {
    let io = |e: std::io::Error| UpdateError::Io(e.to_string());
    let mut file = std::fs::File::open(path).map_err(io)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(io)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// Downloads the installer into `dir` and returns its path, but only if its
/// SHA-256 matches the release's checksums; otherwise deletes it.
pub fn fetch_verified(
    source: &dyn UpdateSource,
    update: &Update,
    dir: &Path,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<PathBuf, UpdateError> {
    let installer = update.installer.as_ref().ok_or(UpdateError::NoInstaller)?;
    let checksums = update.checksums.as_ref().ok_or(UpdateError::NoChecksums)?;
    let expected = expected_sha256(&source.text(&checksums.url)?, &installer.name)
        .ok_or(UpdateError::NotInChecksums)?;

    std::fs::create_dir_all(dir).map_err(|e| UpdateError::Io(e.to_string()))?;
    let dest = dir.join(&installer.name);
    let fetched = source.download(&installer.url, &dest, progress);
    let actual = fetched.and_then(|()| sha256_file(&dest));
    match actual {
        Ok(actual) if actual == expected => Ok(dest),
        Ok(_) => {
            let _ = std::fs::remove_file(&dest);
            Err(UpdateError::ChecksumMismatch)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&dest);
            Err(e)
        }
    }
}
