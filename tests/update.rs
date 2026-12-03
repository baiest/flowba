//! Self-update decisions: which release to offer, and never installing a file
//! whose checksum does not match the release's SHA256SUMS.txt.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use flowba::application::update::{
    Asset, CHECKSUMS_FILE, Platform, ReleaseInfo, Update, UpdateError, UpdateSource,
    expected_sha256, fetch_verified, pick_update,
};
use sha2::{Digest, Sha256};

fn asset(name: &str) -> Asset {
    Asset {
        name: name.into(),
        url: format!("https://example.test/{name}"),
        size: 10,
    }
}

fn release(tag: &str, draft: bool) -> ReleaseInfo {
    let v = tag.trim_start_matches('v');
    ReleaseInfo {
        tag: tag.into(),
        draft,
        prerelease: v.contains('-'),
        page_url: format!("https://github.com/baiest/flowba/releases/tag/{tag}"),
        assets: vec![
            asset(&format!("Flowba-{v}-windows-x64-setup.exe")),
            asset(&format!("Flowba-{v}-windows-x64-portable.zip")),
            asset(&format!("Flowba-{v}-macos-universal.dmg")),
            asset(CHECKSUMS_FILE),
        ],
    }
}

#[test]
fn offers_the_newest_published_release_above_the_current_one() {
    let releases = [
        release("v0.0.1-beta.2", false),
        release("v0.0.1-beta.4", true), // draft: not offered
        release("v0.0.1-beta.3", false),
        release("not-a-version", false),
    ];
    let update = pick_update("0.0.1-beta.2", &releases, Platform::Windows).unwrap();
    assert_eq!(update.version, "0.0.1-beta.3");
    assert_eq!(
        update.installer.unwrap().name,
        "Flowba-0.0.1-beta.3-windows-x64-setup.exe"
    );
    assert_eq!(update.checksums.unwrap().name, CHECKSUMS_FILE);
    assert!(update.page_url.ends_with("v0.0.1-beta.3"));

    assert_eq!(
        pick_update("0.0.1-beta.3", &releases, Platform::Windows),
        None
    );
    assert_eq!(pick_update("0.0.2", &releases, Platform::Windows), None);
}

#[test]
fn versions_compare_numerically_and_stable_beats_its_betas() {
    let releases = [release("v0.0.1-beta.10", false)];
    let up = pick_update("0.0.1-beta.9", &releases, Platform::MacOs).unwrap();
    assert_eq!(up.version, "0.0.1-beta.10");
    assert_eq!(
        up.installer.unwrap().name,
        "Flowba-0.0.1-beta.10-macos-universal.dmg"
    );

    let stable = [release("v0.0.1", false)];
    assert_eq!(
        pick_update("0.0.1-beta.10", &stable, Platform::Windows)
            .unwrap()
            .version,
        "0.0.1"
    );
}

#[test]
fn without_an_installer_for_this_system_it_still_points_to_the_page() {
    let mut r = release("v0.0.1-beta.3", false);
    r.assets.retain(|a| !a.name.ends_with(".exe"));
    let up = pick_update("0.0.1-beta.2", &[r.clone()], Platform::Windows).unwrap();
    assert_eq!(up.installer, None);
    assert!(up.page_url.contains("beta.3"));

    let other = pick_update("0.0.1-beta.2", &[r], Platform::Other).unwrap();
    assert_eq!(other.installer, None);
}

#[test]
fn checksum_lines_are_read_in_sha256sum_format() {
    let sums = "\
AAAA1111aaaa1111aaaa1111aaaa1111aaaa1111aaaa1111aaaa1111aaaa1111  Flowba-x-setup.exe
bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222 *Flowba-x.dmg
";
    assert_eq!(
        expected_sha256(sums, "Flowba-x-setup.exe").as_deref(),
        Some("aaaa1111aaaa1111aaaa1111aaaa1111aaaa1111aaaa1111aaaa1111aaaa1111")
    );
    assert_eq!(
        expected_sha256(sums, "Flowba-x.dmg").as_deref(),
        Some("bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222")
    );
    assert_eq!(expected_sha256(sums, "Flowba-x"), None);
    assert_eq!(expected_sha256("garbage", "Flowba-x.dmg"), None);
}

/// Serves fixed bytes per URL.
struct FakeSource {
    files: HashMap<String, Vec<u8>>,
    downloads: Mutex<Vec<String>>,
}

impl UpdateSource for FakeSource {
    fn releases(&self) -> Result<Vec<ReleaseInfo>, UpdateError> {
        Ok(vec![])
    }

    fn text(&self, url: &str) -> Result<String, UpdateError> {
        self.files
            .get(url)
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .ok_or_else(|| UpdateError::Network(format!("404 {url}")))
    }

    fn download(
        &self,
        url: &str,
        dest: &Path,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<(), UpdateError> {
        self.downloads.lock().unwrap().push(url.to_string());
        let bytes = self
            .files
            .get(url)
            .ok_or_else(|| UpdateError::Network(format!("404 {url}")))?;
        std::fs::write(dest, bytes).map_err(|e| UpdateError::Io(e.to_string()))?;
        progress(bytes.len() as u64, Some(bytes.len() as u64));
        Ok(())
    }
}

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn update_with(installer: &[u8], sums_hash: &str) -> (Update, FakeSource) {
    let up = pick_update(
        "0.0.1-beta.2",
        &[release("v0.0.1-beta.3", false)],
        Platform::Windows,
    )
    .unwrap();
    let inst = up.installer.clone().unwrap();
    let sums = up.checksums.clone().unwrap();
    let files = HashMap::from([
        (inst.url.clone(), installer.to_vec()),
        (
            sums.url.clone(),
            format!("{sums_hash}  {}\n", inst.name).into_bytes(),
        ),
    ]);
    (
        up,
        FakeSource {
            files,
            downloads: Mutex::default(),
        },
    )
}

#[test]
fn a_verified_installer_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let body = b"installer bytes";
    let (up, source) = update_with(body, &hex(body));
    let mut seen = 0;
    let path = fetch_verified(&source, &up, dir.path(), &mut |done, _| seen = done).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), body);
    assert!(path.ends_with("Flowba-0.0.1-beta.3-windows-x64-setup.exe"));
    assert_eq!(seen, body.len() as u64);
}

#[test]
fn a_tampered_installer_is_deleted_and_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (up, source) = update_with(b"evil bytes", &hex(b"installer bytes"));
    let err = fetch_verified(&source, &up, dir.path(), &mut |_, _| {}).unwrap_err();
    assert_eq!(err, UpdateError::ChecksumMismatch);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn an_update_without_checksums_is_never_installed() {
    let dir = tempfile::tempdir().unwrap();
    let (mut up, source) = update_with(b"x", &hex(b"x"));
    up.checksums = None;
    assert!(fetch_verified(&source, &up, dir.path(), &mut |_, _| {}).is_err());
    assert!(
        source.downloads.lock().unwrap().is_empty(),
        "nothing downloaded without a checksum to check against"
    );
}
