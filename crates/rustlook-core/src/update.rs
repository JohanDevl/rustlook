//! Updates of Rustlook itself: which published build is newer than the running one, and how
//! its file takes the place of the installed one.
//!
//! Nothing here uses the network: the app fetches the list of releases and the file, and
//! this module decides, checks and installs.
//!
//! An older build is never offered: a nightly may have moved the cache to a schema that an
//! older build refuses to open.

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use jiff::Timestamp;
use serde::Deserialize;
use sha2::{Digest as _, Sha256};

use crate::config::UpdateChannel;

/// The build that is running, as the release workflow made it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Build {
    /// Its tag: `v0.3.0`, `nightly-20261226-1608`.
    pub tag: String,
    /// The date of the commit it was built from.
    pub committed_at: Timestamp,
}

impl Build {
    /// The running build. `None` for one the release workflow did not make: it has no place
    /// among the published ones, so it is never updated.
    pub fn current() -> Option<Build> {
        Build::new(
            option_env!("RUSTLOOK_BUILD").unwrap_or_default(),
            option_env!("RUSTLOOK_BUILD_TIME").unwrap_or_default(),
        )
    }

    /// A build from its tag and the date of its commit, in ISO 8601 with an offset.
    pub fn new(tag: &str, committed_at: &str) -> Option<Build> {
        Some(Build {
            tag: Some(tag.trim()).filter(|tag| !tag.is_empty())?.to_owned(),
            committed_at: committed_at.trim().parse().ok()?,
        })
    }
}

/// The name of a build as people and file names say it: `0.3.0` for the tag `v0.3.0`.
pub fn display_name(tag: &str) -> &str {
    tag.strip_prefix('v').unwrap_or(tag)
}

/// A release as the API of GitHub describes it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Release {
    #[serde(rename = "tag_name")]
    pub tag: String,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    /// The date of its commit, most of the time: GitHub gives a later one to some releases.
    pub created_at: Timestamp,
    /// The page of the release.
    #[serde(rename = "html_url")]
    pub page: String,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

/// A file of a release.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Asset {
    pub name: String,
    #[serde(rename = "browser_download_url")]
    pub url: String,
    pub size: u64,
    /// `sha256:` and the checksum, computed by GitHub when the file was uploaded.
    #[serde(default)]
    pub digest: Option<String>,
}

impl Asset {
    fn sha256(&self) -> Option<&str> {
        self.digest
            .as_deref()?
            .strip_prefix("sha256:")
            .filter(|sum| sum.len() == 64)
    }
}

/// What to ask the API of GitHub for, after `repos/<owner>/<name>/`.
pub fn releases_query(channel: UpdateChannel) -> &'static str {
    match channel {
        // Nightlies would push the last release far down the list: it has an address.
        UpdateChannel::Stable => "releases/latest",
        UpdateChannel::Nightly => "releases?per_page=30",
    }
}

/// Reads the answer to [`releases_query`]: one release, or a list.
pub fn parse_releases(json: &str) -> Result<Vec<Release>, serde_json::Error> {
    if json.trim_start().starts_with('[') {
        serde_json::from_str(json)
    } else {
        serde_json::from_str(json).map(|release| vec![release])
    }
}

/// A newer build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub tag: String,
    /// The page of the release, with its changes and its files.
    pub page: String,
    /// The file to install. `None` when Rustlook cannot replace itself: the user does it.
    pub file: Option<Asset>,
}

impl Offer {
    pub fn name(&self) -> &str {
        display_name(&self.tag)
    }
}

/// The newest build of `channel` that is newer than `build` and has a file for `package`.
pub fn newest(
    releases: &[Release],
    channel: UpdateChannel,
    build: &Build,
    package: &Package,
) -> Option<Offer> {
    let nightly = channel == UpdateChannel::Nightly;
    releases
        .iter()
        .filter(|release| !release.draft && release.prerelease == nightly)
        // The running build is known by its tag: its date on GitHub may be later than the
        // one of its commit, and it would then be offered for ever.
        .filter(|release| release.tag != build.tag && release.created_at > build.committed_at)
        .filter_map(|release| {
            let file = match package.file_name(display_name(&release.tag)) {
                // No file yet, or no checksum: the release is not ready for this install.
                Some(name) => Some(
                    release
                        .assets
                        .iter()
                        .find(|asset| asset.name == name && asset.sha256().is_some())?
                        .clone(),
                ),
                None => None,
            };
            Some((release, file))
        })
        .max_by_key(|(release, _)| release.created_at)
        .map(|(release, file)| Offer {
            tag: release.tag.clone(),
            page: release.page.clone(),
            file,
        })
}

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("{path}: {source}")]
    File { path: String, source: io::Error },
    #[error("the file downloaded is not the one of the release")]
    Checksum,
    #[error("{0}")]
    Tool(String),
    #[error("the password was not given")]
    Declined,
    #[error("the previous version could not be put back: it is in {0}")]
    Stranded(String),
}

fn at(path: &Path) -> impl FnOnce(io::Error) -> UpdateError {
    let path = path.display().to_string();
    move |source| UpdateError::File { path, source }
}

/// Checks that `file` is the one `asset` describes.
pub fn verify(file: &Path, asset: &Asset) -> Result<(), UpdateError> {
    let mut reader = std::fs::File::open(file).map_err(at(file))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    let mut size = 0;
    loop {
        let read = reader.read(&mut buffer).map_err(at(file))?;
        if read == 0 {
            break;
        }
        size += read as u64;
        hasher.update(&buffer[..read]);
    }
    let sum: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let expected = asset.sha256().ok_or(UpdateError::Checksum)?;
    if size == asset.size && sum.eq_ignore_ascii_case(expected) {
        Ok(())
    } else {
        Err(UpdateError::Checksum)
    }
}

/// How Rustlook is installed, which says what an update replaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Package {
    /// The `Rustlook.app` of macOS, at this path.
    MacApp(PathBuf),
    /// The single program of Windows.
    WindowsExe(PathBuf),
    /// The AppImage file, not the program mounted from it.
    AppImage(PathBuf),
    /// The Debian package, whose program is at this path.
    Deb(PathBuf),
    /// Anything else. Rustlook says that an update exists, and the user installs it.
    Other,
}

/// The program of the Debian package.
const DEB_PROGRAM: &str = "/usr/bin/rustlook";
const DEB_FILE_LIST: &str = "/var/lib/dpkg/info/rustlook.list";

/// The bundle a program of macOS runs from. `None` outside a bundle, and in the read-only
/// copy macOS runs an app from until it is moved to a folder of the user's choice.
fn mac_bundle(program: &Path) -> Option<PathBuf> {
    let bundle = program
        .parent()
        .filter(|folder| folder.ends_with("Contents/MacOS"))?
        .parent()?
        .parent()?;
    let translocated = bundle
        .components()
        .any(|part| part.as_os_str() == "AppTranslocation");
    (bundle.extension()? == "app" && !translocated).then(|| bundle.to_path_buf())
}

/// The AppImage `program` runs from, given `APPIMAGE` and `APPDIR`. A program started by
/// another AppImage inherits these variables: the program must be inside.
fn app_image(program: &Path, image: Option<PathBuf>, mounted: Option<PathBuf>) -> Option<PathBuf> {
    let mounted = mounted.filter(|folder| folder.is_absolute())?;
    program.starts_with(mounted).then_some(image)?
}

impl Package {
    /// How the running program is installed. To be called at the start: once replaced, the
    /// program no longer knows where it is.
    pub fn detect() -> Package {
        let Ok(program) = std::env::current_exe() else {
            return Package::Other;
        };
        let found = if cfg!(target_os = "macos") {
            mac_bundle(&program).map(Package::MacApp)
        } else if cfg!(windows) {
            Some(Package::WindowsExe(program))
        } else if cfg!(target_os = "linux") {
            let variable = |name| std::env::var_os(name).map(PathBuf::from);
            app_image(&program, variable("APPIMAGE"), variable("APPDIR"))
                .map(Package::AppImage)
                .or_else(|| {
                    let owned = program == Path::new(DEB_PROGRAM)
                        && std::fs::read_to_string(DEB_FILE_LIST)
                            .is_ok_and(|files| files.lines().any(|file| file == DEB_PROGRAM));
                    owned.then_some(Package::Deb(program))
                })
        } else {
            None
        };
        found.unwrap_or(Package::Other)
    }

    /// The file of the release `name` that updates this install, as `release.yml` names it.
    fn file_name(&self, name: &str) -> Option<String> {
        let arm = cfg!(target_arch = "aarch64");
        Some(match self {
            Package::MacApp(_) => {
                let arch = if arm { "arm64" } else { "x86_64" };
                format!("rustlook-{name}-macos-{arch}.zip")
            }
            Package::WindowsExe(_) => format!("rustlook-{name}-windows-x64.exe"),
            Package::AppImage(_) => format!("rustlook-{name}-linux-x86_64.AppImage"),
            Package::Deb(_) => format!("rustlook_{name}_amd64.deb"),
            Package::Other => return None,
        })
    }

    /// What to start to run Rustlook again.
    pub fn program(&self) -> Option<&Path> {
        match self {
            Package::MacApp(path)
            | Package::WindowsExe(path)
            | Package::AppImage(path)
            | Package::Deb(path) => Some(path),
            Package::Other => None,
        }
    }

    /// Whether Rustlook can put another version in place of this one.
    pub fn can_be_replaced(&self) -> bool {
        match self {
            Package::MacApp(path) | Package::WindowsExe(path) | Package::AppImage(path) => {
                // Not the staging folder: an update may be on its way there.
                path.parent().is_some_and(|folder| {
                    tempfile::Builder::new()
                        .prefix(".rustlook-")
                        .tempdir_in(folder)
                        .is_ok()
                })
            }
            // apt can, once the user gave the password.
            Package::Deb(_) => true,
            Package::Other => false,
        }
    }

    /// Removes what the last update left: on Windows, the previous program could not be
    /// deleted while it was running.
    pub fn clean(&self) {
        if let Some(folder) = self.staging_folder() {
            _ = std::fs::remove_dir_all(folder);
        }
    }

    /// The folder next to what is replaced, so that every move stays on one volume.
    fn staging_folder(&self) -> Option<PathBuf> {
        match self {
            Package::MacApp(path) | Package::WindowsExe(path) | Package::AppImage(path) => {
                Some(path.parent()?.join(STAGING_FOLDER))
            }
            // Installed by apt from any folder.
            Package::Deb(_) | Package::Other => None,
        }
    }
}

const STAGING_FOLDER: &str = ".rustlook-update";

/// The folder an update is prepared in. Removed with everything in it when dropped.
#[derive(Debug)]
pub struct Staging {
    folder: PathBuf,
    keep: bool,
}

impl Staging {
    /// Fails where the user cannot write: Rustlook cannot replace itself there.
    pub fn create(package: &Package) -> Result<Staging, UpdateError> {
        let folder = match package.staging_folder() {
            Some(folder) => {
                match std::fs::remove_dir_all(&folder) {
                    Err(error) if error.kind() != io::ErrorKind::NotFound => {
                        return Err(at(&folder)(error));
                    }
                    _ => {}
                }
                std::fs::create_dir(&folder).map_err(at(&folder))?;
                folder
            }
            // Its content is installed as root: a name nobody can guess, for the user only.
            None => tempfile::tempdir()
                .map_err(at(&std::env::temp_dir()))?
                .keep(),
        };
        Ok(Staging {
            folder,
            keep: false,
        })
    }

    /// Where to download the file of the update.
    pub fn file(&self, asset: &Asset) -> PathBuf {
        // The name was compared to the expected one: it holds no separator.
        self.folder.join(&asset.name)
    }

    /// Puts `new` in the place of `target`, or leaves `target` as it was.
    fn swap(&mut self, target: &Path, new: &Path) -> Result<(), UpdateError> {
        let previous = self.folder.join("previous");
        std::fs::rename(target, &previous).map_err(at(target))?;
        std::fs::rename(new, target).map_err(|error| {
            if std::fs::rename(&previous, target).is_err() {
                self.keep = true;
                return UpdateError::Stranded(previous.display().to_string());
            }
            at(target)(error)
        })
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if !self.keep {
            _ = std::fs::remove_dir_all(&self.folder);
        }
    }
}

/// Checks the file downloaded to [`Staging::file`] and puts it in place of the installed
/// version. The running program goes on; the next start is the new one. Blocks.
pub fn install(package: &Package, asset: &Asset, mut staging: Staging) -> Result<(), UpdateError> {
    let file = staging.file(asset);
    verify(&file, asset)?;
    match package {
        Package::MacApp(bundle) => {
            let unpacked = staging.folder.join("unpacked");
            // What the bundle was packed with: it keeps the links, the rights and the seal.
            run(Command::new("/usr/bin/ditto")
                .args(["-x", "-k"])
                .arg(&file)
                .arg(&unpacked))?;
            let app = unpacked.join("Rustlook.app");
            run(Command::new("/usr/bin/codesign")
                .args(["--verify", "--deep", "--strict"])
                .arg(&app))?;
            staging.swap(bundle, &app)
        }
        // Windows lets a running program be moved, but neither written to nor deleted.
        Package::WindowsExe(program) => staging.swap(program, &file),
        Package::AppImage(image) => {
            let rights = std::fs::metadata(image).map_err(at(image))?.permissions();
            std::fs::set_permissions(&file, rights).map_err(at(&file))?;
            // The mounted image stays readable until Rustlook quits.
            std::fs::rename(&file, image).map_err(at(image))
        }
        Package::Deb(_) => {
            let output = Command::new("pkexec")
                .args(["/usr/bin/apt-get", "install", "--yes"])
                .arg(&file)
                .stdin(Stdio::null())
                .output()
                .map_err(at(Path::new("pkexec")))?;
            match output.status.code() {
                Some(0) => Ok(()),
                // The window that asks for the password was closed.
                Some(126) => Err(UpdateError::Declined),
                _ => Err(UpdateError::Tool(complaint("apt-get", &output.stderr))),
            }
        }
        Package::Other => Err(UpdateError::Tool("Rustlook cannot replace itself".into())),
    }
}

/// The last thing a program said before it failed.
fn complaint(program: &str, stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let last = text.lines().rfind(|line| !line.trim().is_empty());
    format!("{program}: {}", last.unwrap_or("failed").trim())
}

fn run(command: &mut Command) -> Result<(), UpdateError> {
    let program = PathBuf::from(command.get_program());
    let output = command
        .stdin(Stdio::null())
        .output()
        .map_err(at(&program))?;
    if output.status.success() {
        return Ok(());
    }
    let name = program.file_name().unwrap_or_default().to_string_lossy();
    Err(UpdateError::Tool(complaint(&name, &output.stderr)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn time(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    fn sum(content: &[u8]) -> String {
        let hash = Sha256::digest(content);
        hash.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn asset(name: &str, content: &[u8]) -> Asset {
        Asset {
            name: name.into(),
            url: format!("https://example.com/{name}"),
            size: content.len() as u64,
            digest: Some(format!("sha256:{}", sum(content))),
        }
    }

    /// A release with the files `release.yml` publishes.
    fn release(tag: &str, created_at: &str) -> Release {
        let name = display_name(tag);
        let files = [
            format!("rustlook-dev-{name}-macos-arm64.zip"),
            format!("rustlook-dev-{name}-windows-x64.zip"),
            format!("rustlook-{name}-linux-x86_64.AppImage"),
            format!("rustlook-{name}-linux-x86_64.tar.gz"),
            format!("rustlook-{name}-macos-arm64.dmg"),
            format!("rustlook-{name}-macos-arm64.zip"),
            format!("rustlook-{name}-macos-x86_64.zip"),
            format!("rustlook-{name}-windows-x64.exe"),
            format!("rustlook_{name}_amd64.deb"),
            "SHA256SUMS.txt".into(),
        ];
        Release {
            tag: tag.into(),
            draft: false,
            prerelease: tag.contains('-'),
            created_at: time(created_at),
            page: format!("https://example.com/{tag}"),
            assets: files.iter().map(|name| asset(name, b"content")).collect(),
        }
    }

    fn exe() -> Package {
        Package::WindowsExe("rustlook.exe".into())
    }

    fn offered(
        releases: &[Release],
        channel: UpdateChannel,
        build: (&str, &str),
    ) -> Option<String> {
        let build = Build::new(build.0, build.1).unwrap();
        newest(releases, channel, &build, &exe()).map(|offer| offer.tag)
    }

    /// The releases of the project as they were on 2026-12-26, with one more of each kind.
    fn published() -> Vec<Release> {
        vec![
            release("nightly-20261226-1621", "2026-12-26T16:21:44Z"),
            release("nightly-20261226-1608", "2026-12-26T16:07:35Z"),
            release("v0.2.0", "2026-12-17T14:40:50Z"),
            release("v0.1.0", "2026-12-17T12:49:39Z"),
        ]
    }

    #[test]
    fn each_channel_offers_the_newest_of_its_own_builds() {
        let old = ("v0.1.0", "2026-12-17T12:28:18Z");
        let stable = offered(&published(), UpdateChannel::Stable, old);
        assert_eq!(stable.as_deref(), Some("v0.2.0"));
        let nightly = offered(&published(), UpdateChannel::Nightly, old);
        assert_eq!(nightly.as_deref(), Some("nightly-20261226-1621"));
        let mut shuffled = published();
        shuffled.reverse();
        assert_eq!(offered(&shuffled, UpdateChannel::Nightly, old), nightly);
    }

    #[test]
    fn the_running_build_is_not_offered_even_when_github_dates_it_after_its_commit() {
        // The real dates of v0.2.0: ten minutes apart.
        let running = ("v0.2.0", "2026-12-17T14:30:55Z");
        assert_eq!(offered(&published(), UpdateChannel::Stable, running), None);
    }

    #[test]
    fn an_older_build_is_never_offered_whatever_the_channel() {
        let newest = ("nightly-20261226-1621", "2026-12-26T17:21:44+01:00");
        // Leaving nightly for stable waits for the next release.
        assert_eq!(offered(&published(), UpdateChannel::Stable, newest), None);
        assert_eq!(offered(&published(), UpdateChannel::Nightly, newest), None);
        let mut releases = published();
        releases.push(release("v0.3.0", "2026-12-27T09:00:00Z"));
        let offer = offered(&releases, UpdateChannel::Stable, newest);
        assert_eq!(offer.as_deref(), Some("v0.3.0"));
        // A nightly from before the running release is behind it.
        let release = ("v0.3.0", "2026-12-27T09:00:00Z");
        assert_eq!(offered(&releases, UpdateChannel::Nightly, release), None);
    }

    #[test]
    fn a_release_without_its_file_or_checksum_is_not_ready() {
        let old = ("v0.1.0", "2026-12-17T12:28:18Z");
        let mut releases = published();
        releases[0].assets.clear();
        let offer = offered(&releases, UpdateChannel::Nightly, old);
        assert_eq!(offer.as_deref(), Some("nightly-20261226-1608"));
        for asset in &mut releases[1].assets {
            asset.digest = None;
        }
        assert_eq!(offered(&releases, UpdateChannel::Nightly, old), None);
        releases[0].draft = true;
        let build = Build::new(old.0, old.1).unwrap();
        let offer = newest(&releases, UpdateChannel::Nightly, &build, &Package::Other).unwrap();
        assert_eq!(offer.tag, "nightly-20261226-1608", "a draft is not public");
        assert_eq!(offer.file, None, "the user takes the file from the page");
    }

    #[test]
    fn each_install_gets_its_own_file() {
        let build = Build::new("v0.1.0", "2026-12-17T12:28:18Z").unwrap();
        let file = |package: Package| {
            newest(&published(), UpdateChannel::Stable, &build, &package)
                .and_then(|offer| offer.file)
                .map(|file| file.name)
                .unwrap()
        };
        let mac = file(Package::MacApp("Rustlook.app".into()));
        assert!(mac.starts_with("rustlook-0.2.0-macos-") && mac.ends_with(".zip"));
        assert_eq!(file(exe()), "rustlook-0.2.0-windows-x64.exe");
        assert_eq!(
            file(Package::AppImage("a".into())),
            "rustlook-0.2.0-linux-x86_64.AppImage"
        );
        assert_eq!(
            file(Package::Deb(DEB_PROGRAM.into())),
            "rustlook_0.2.0_amd64.deb"
        );
    }

    #[test]
    fn the_answers_of_github_are_read() {
        let one = r#"{
            "tag_name": "v0.2.0", "draft": false, "prerelease": false,
            "created_at": "2026-12-17T14:40:50Z", "published_at": "2026-12-17T14:56:14Z",
            "html_url": "https://github.com/JohanDevl/rustlook/releases/tag/v0.2.0",
            "assets": [{
                "name": "rustlook-0.2.0-windows-x64.exe", "size": 44571648,
                "digest": "sha256:66477619f41b26d34b85cccb17e1f6dd3200d12136ae3d909274e994375d2ea7",
                "browser_download_url": "https://github.com/JohanDevl/rustlook/releases/download/v0.2.0/rustlook-0.2.0-windows-x64.exe"
            }]
        }"#;
        let read = parse_releases(one).unwrap();
        assert_eq!(read, parse_releases(&format!("[{one}]")).unwrap());
        assert_eq!(read[0].tag, "v0.2.0");
        assert!(read[0].assets[0].sha256().is_some());
        assert!(parse_releases(r#"{"message": "API rate limit exceeded"}"#).is_err());
    }

    #[test]
    fn a_build_needs_a_tag_and_a_date() {
        // As `git log --format=%cI` writes it.
        let build = Build::new("v0.3.0", "2026-12-26T17:07:35+01:00\n").unwrap();
        assert_eq!(build.committed_at, time("2026-12-26T16:07:35Z"));
        assert_eq!(Build::new("", "2026-12-26T17:07:35Z"), None);
        assert_eq!(Build::new("v0.3.0", ""), None);
    }

    #[test]
    fn the_place_of_the_program_says_how_it_is_installed() {
        let bundle = |path: &str| mac_bundle(Path::new(path));
        assert_eq!(
            bundle("/Applications/Rustlook.app/Contents/MacOS/rustlook"),
            Some("/Applications/Rustlook.app".into())
        );
        assert_eq!(bundle("/Users/ada/rustlook/target/release/rustlook"), None);
        assert_eq!(
            bundle(
                "/private/var/folders/x/AppTranslocation/y/d/Rustlook.app/Contents/MacOS/rustlook"
            ),
            None,
            "macOS runs it from a read-only copy"
        );

        let folder = tempfile::tempdir().unwrap();
        let mounted = folder.path().join("mount");
        let image = Some(PathBuf::from("Rustlook.AppImage"));
        let inside = mounted.join("usr/bin/rustlook");
        assert_eq!(
            app_image(&inside, image.clone(), Some(mounted.clone())),
            image
        );
        // Started from a terminal that is an AppImage itself.
        let outside = folder.path().join("rustlook");
        assert_eq!(app_image(&outside, image.clone(), Some(mounted)), None);
        assert_eq!(app_image(&inside, image, None), None);
    }

    /// An installed file and an update for it, ready to install.
    struct Install {
        folder: tempfile::TempDir,
        program: PathBuf,
    }

    impl Install {
        fn new() -> Install {
            let folder = tempfile::tempdir().unwrap();
            let program = folder.path().join("rustlook-0.2.0");
            std::fs::write(&program, "old").unwrap();
            Install { folder, program }
        }

        /// Downloads `content` where `asset` is expected, then installs it.
        fn update(
            &self,
            package: &Package,
            asset: &Asset,
            content: &[u8],
        ) -> Result<(), UpdateError> {
            let staging = Staging::create(package)?;
            std::fs::write(staging.file(asset), content).unwrap();
            install(package, asset, staging)
        }

        fn installed(&self) -> String {
            std::fs::read_to_string(&self.program).unwrap()
        }

        /// The names in the folder of the program.
        fn files(&self) -> Vec<String> {
            std::fs::read_dir(self.folder.path())
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect()
        }
    }

    #[test]
    fn a_single_file_is_replaced_at_the_same_path() {
        for package in [Package::WindowsExe, Package::AppImage] {
            let install = Install::new();
            let package = package(install.program.clone());
            assert!(package.can_be_replaced());
            install
                .update(&package, &asset("new", b"the new one"), b"the new one")
                .unwrap();
            assert_eq!(install.installed(), "the new one");
            assert_eq!(
                install.files(),
                ["rustlook-0.2.0"],
                "nothing is left behind"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_new_appimage_can_be_run_like_the_one_it_replaces() {
        use std::os::unix::fs::PermissionsExt as _;
        let install = Install::new();
        let rights = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(&install.program, rights).unwrap();
        install
            .update(
                &Package::AppImage(install.program.clone()),
                &asset("new", b"new"),
                b"new",
            )
            .unwrap();
        let mode = std::fs::metadata(&install.program)
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o755);
    }

    #[test]
    fn a_file_that_is_not_the_one_of_the_release_is_not_installed() {
        let install = Install::new();
        let package = Package::WindowsExe(install.program.clone());
        let expected = asset("new", b"the new one");
        for content in [&b"the bad one"[..], b"the new", b""] {
            let outcome = install.update(&package, &expected, content);
            assert!(matches!(outcome, Err(UpdateError::Checksum)), "{outcome:?}");
        }
        let without_sum = Asset {
            digest: None,
            ..expected
        };
        assert!(
            install
                .update(&package, &without_sum, b"the new one")
                .is_err()
        );
        assert_eq!(install.installed(), "old");
        assert_eq!(install.files(), ["rustlook-0.2.0"]);
    }

    #[test]
    fn a_replacement_that_fails_halfway_puts_the_previous_version_back() {
        let install = Install::new();
        let package = Package::WindowsExe(install.program.clone());
        let mut staging = Staging::create(&package).unwrap();
        let missing = install.folder.path().join("missing");
        assert!(staging.swap(&install.program, &missing).is_err());
        drop(staging);
        assert_eq!(install.installed(), "old");
        assert_eq!(install.files(), ["rustlook-0.2.0"]);
    }

    #[test]
    fn what_the_last_update_left_is_removed_and_does_not_stop_the_next_one() {
        let install = Install::new();
        let package = Package::WindowsExe(install.program.clone());
        let left = install.folder.path().join(STAGING_FOLDER);
        std::fs::create_dir(&left).unwrap();
        std::fs::write(left.join("previous"), "older").unwrap();
        // Looking whether an update is possible does not touch one on its way.
        assert!(package.can_be_replaced());
        assert!(left.join("previous").exists());
        package.clean();
        assert_eq!(install.files(), ["rustlook-0.2.0"]);

        std::fs::create_dir(&left).unwrap();
        std::fs::write(left.join("previous"), "older").unwrap();
        install
            .update(&package, &asset("new", b"new"), b"new")
            .unwrap();
        assert_eq!(install.installed(), "new");
        assert_eq!(install.files(), ["rustlook-0.2.0"]);
    }

    #[test]
    fn a_place_that_cannot_be_written_is_left_to_the_user() {
        let folder = tempfile::tempdir().unwrap();
        let gone = folder.path().join("gone").join("rustlook.exe");
        assert!(!Package::WindowsExe(gone).can_be_replaced());
        assert!(!Package::Other.can_be_replaced());
    }

    /// The real tools of macOS on a small bundle, packed as `scripts/package/macos.sh` does.
    #[cfg(target_os = "macos")]
    #[test]
    fn an_app_of_macos_is_replaced_whole_and_only_with_its_seal_intact() {
        let folder = tempfile::tempdir().unwrap();
        let bundle = |parent: &str, version: &str| {
            let app = folder.path().join(parent).join("Rustlook.app");
            let contents = app.join("Contents");
            std::fs::create_dir_all(contents.join("MacOS")).unwrap();
            std::fs::create_dir_all(contents.join("Resources")).unwrap();
            std::fs::copy("/usr/bin/true", contents.join("MacOS/rustlook")).unwrap();
            std::fs::write(contents.join("Resources/version"), version).unwrap();
            std::fs::write(
                contents.join("Info.plist"),
                "<plist version=\"1.0\"><dict>\
                 <key>CFBundleExecutable</key><string>rustlook</string>\
                 <key>CFBundleIdentifier</key><string>com.example.rustlook</string>\
                 <key>CFBundlePackageType</key><string>APPL</string></dict></plist>",
            )
            .unwrap();
            run(Command::new("codesign")
                .args(["--force", "--sign", "-"])
                .arg(&app))
            .unwrap();
            app
        };
        let pack = |app: &Path, name: &str| {
            let zip = folder.path().join(name);
            run(Command::new("ditto")
                .args(["-c", "-k", "--keepParent"])
                .arg(app)
                .arg(&zip))
            .unwrap();
            std::fs::read(zip).unwrap()
        };
        let installed = bundle("installed", "old");
        let version = || std::fs::read_to_string(installed.join("Contents/Resources/version"));
        let package = Package::MacApp(installed.clone());
        let update = |content: &[u8]| {
            let asset = asset("new.zip", content);
            let staging = Staging::create(&package).unwrap();
            std::fs::write(staging.file(&asset), content).unwrap();
            install(&package, &asset, staging)
        };

        let new = bundle("new", "new");
        let good = pack(&new, "good.zip");
        std::fs::write(new.join("Contents/Resources/version"), "altered").unwrap();
        let altered = pack(&new, "altered.zip");

        assert!(matches!(update(&altered), Err(UpdateError::Tool(_))));
        assert_eq!(version().unwrap(), "old");
        update(&good).unwrap();
        assert_eq!(version().unwrap(), "new");
        let left = std::fs::read_dir(folder.path().join("installed")).unwrap();
        assert_eq!(left.count(), 1, "nothing is left beside the app");
    }
}
