//! The Total War add-on for Blender (MrJox/blender-cs2-toolkit, GPL-3.0: models, skeletons and clips as CS2), installed on the user's
//! request into the Blenders found on this computer. [`scan`] finds them and reads which add-on each has from its profile's folders,
//! without starting Blender (but for the version of one whose folder doesn't tell); [`install`] has Blender itself do the work, in the
//! background: it adds the add-on's extension repository, installs from it and saves its preferences, so that Blender updates the add-on
//! like any extension. A copy of the add-on from elsewhere (its zip, `scripts/addons`) is switched off, never deleted.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use semver::Version;
use serde::Deserialize;
use wce_foundation::sandbox;

use crate::agent;

/// The add-on's extension repository.
const REPOSITORY: &str = "https://mrjox.github.io/blender-cs2-toolkit/extensions/index.json";

/// The add-on's page, for an install by hand.
pub const PAGE: &str = "https://github.com/MrJox/blender-cs2-toolkit#installation";

/// The add-on's id: its folder's name and the last part of its module's.
const ADDON: &str = "total_war_cs2_addon";

/// The oldest Blender with extensions, which the add-on needs too.
pub const OLDEST: (u32, u32) = (4, 2);

/// How long Blender may take to download and install (a slow connection; other add-ons that load with it).
const INSTALL_LIMIT: Duration = Duration::from_secs(300);

/// What the script prints before the version installed, or before what went wrong.
const DONE: &str = "WCE_ADDON_DONE ";
const FAILED: &str = "WCE_ADDON_FAILED ";

/// What Blender's extension system prints before an error. Its operators answer that they finished all the same, so an update that could
/// not be downloaded would pass for the version that was there.
const FATAL: &str = "FATAL_ERROR ";

/// What Blender runs to install the add-on (`@URL@` and `@ADDON@` filled in). The other copies are off before this one is installed: two
/// at once register the same classes. They are on again when it fails.
const SCRIPT: &str = r#"
import os, re, sys
import bpy, addon_utils

URL, ADDON = "@URL@", "@ADDON@"

def base(url):
    return url.strip().removesuffix("index.json").rstrip("/")

def run():
    prefs = bpy.context.preferences
    repos = prefs.extensions.repos
    repo = next((r for r in repos if r.remote_url and base(r.remote_url) == base(URL)), None)
    if repo is None:
        repo = repos.new(name="Total War CS2 toolkit", module="total_war_cs2_toolkit", remote_url=URL)
        repo.use_sync_on_startup = True
    repo.enabled = True
    index = next(i for i, r in enumerate(repos) if r.module == repo.module)
    module = f"bl_ext.{repo.module}.{ADDON}"
    folder = repo.directory
    others = [a.module for a in prefs.addons if a.module != module and a.module.split(".")[-1] == ADDON]
    for other in others:
        root = os.path.dirname(getattr(sys.modules.get(other), "__file__", "") or "")
        addon_utils.disable(other, default_set=True)
        # The add-on's packages have top-level names: the other copy's, still loaded, would serve this one.
        for name, loaded in list(sys.modules.items()):
            path = getattr(loaded, "__file__", None) or ""
            if root and path.startswith(root + os.sep):
                del sys.modules[name]
        if root in sys.path:
            sys.path.remove(root)
    try:
        bpy.ops.extensions.repo_sync(repo_index=index)
        bpy.ops.extensions.package_install(repo_index=index, pkg_id=ADDON, enable_on_install=True)
        if module not in prefs.addons:
            addon_utils.enable(module, default_set=True)
        if module not in prefs.addons:
            raise RuntimeError("Blender installed the add-on but could not switch it on")
    except BaseException:
        for other in others:
            addon_utils.enable(other, default_set=True)
        raise
    bpy.ops.wm.save_userpref()
    with open(os.path.join(folder, ADDON, "blender_manifest.toml"), encoding="utf-8") as f:
        return re.search(r'^version\s*=\s*"([^"]+)"', f.read(), re.M).group(1)

try:
    print("\nWCE_ADDON_DONE " + run(), flush=True)
except BaseException as e:
    print("\nWCE_ADDON_FAILED " + " ".join(str(e).split()), flush=True)
"#;

/// A Blender on this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blender {
    pub program: PathBuf,

    /// Its version (5, 2).
    pub version: (u32, u32),

    /// The Total War add-on in its profile.
    pub addon: Option<Addon>,
}

/// An installed copy of the add-on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Addon {
    /// Its version, when its manifest tells (copies from before it was an extension have none).
    pub version: Option<Version>,
}

impl Blender {
    /// Its name for people: `Blender 5.2`.
    pub fn name(&self) -> String {
        format!("Blender {}.{}", self.version.0, self.version.1)
    }

    /// Whether the add-on runs in it.
    pub fn supported(&self) -> bool {
        self.version >= OLDEST
    }
}

/// The repository's address: the add-on's own, or `$WCE_BLENDER_REPOSITORY` (a test's).
fn repository() -> String {
    std::env::var("WCE_BLENDER_REPOSITORY").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| REPOSITORY.to_owned())
}

// ---- finding Blender

/// The Blenders on this computer, the newest version first: `picked` (the user's choice), the usual install folders, `steam_libraries`
/// (Steam's library folders) and the `PATH`. It reads folders and may start a Blender for its version: for a thread.
pub fn scan(picked: Option<&Path>, steam_libraries: &[PathBuf]) -> Vec<Blender> {
    let mut programs: Vec<PathBuf> = vec![];
    // One picked that is gone (uninstalled, a drive away) is left out; the Flatpak can't see all of the host's.
    let there = |p: &PathBuf| sandbox::flatpak() || p.symlink_metadata().is_ok();
    for p in picked.map(program_of).filter(there).into_iter().chain(candidates(steam_libraries)) {
        // One program found twice (a link on the PATH). In the Flatpak the host's links can't be followed.
        let p = if sandbox::flatpak() { p } else { p.canonicalize().map(plain).unwrap_or(p) };
        if !programs.contains(&p) {
            programs.push(p);
        }
    }

    let mut found: Vec<Blender> = programs
        .into_iter()
        .filter_map(|program| {
            let version = version_of_folder(&program).or_else(|| version_of_program(&program))?;
            let addon = profile_dirs(&program, version).iter().filter_map(|d| addon_in(d)).max_by(|a, b| a.version.cmp(&b.version));
            Some(Blender { program, version, addon })
        })
        .collect();
    found.sort_by_key(|b| std::cmp::Reverse(b.version));
    found
}

/// The program of what the user picked: macOS's `Blender.app` holds it.
fn program_of(picked: &Path) -> PathBuf {
    if picked.extension().is_some_and(|e| e == "app") { picked.join("Contents/MacOS/Blender") } else { picked.to_path_buf() }
}

/// A canonical Windows path without its `\\?\`.
fn plain(p: PathBuf) -> PathBuf {
    match p.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(s) if !s.starts_with("UNC") => PathBuf::from(s),
        _ => p,
    }
}

/// Where Blender may be, the paths that exist.
fn candidates(steam_libraries: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = vec![];
    if cfg!(windows) {
        for var in ["ProgramFiles", "ProgramW6432"] {
            let Some(dir) = std::env::var_os(var) else { continue };
            for version in subfolders(&PathBuf::from(dir).join("Blender Foundation")) {
                out.push(version.join("blender.exe"));
            }
        }
    } else if cfg!(target_os = "macos") {
        out.push(PathBuf::from("/Applications/Blender.app/Contents/MacOS/Blender"));
        if let Some(home) = home() {
            out.push(home.join("Applications/Blender.app/Contents/MacOS/Blender"));
        }
    }

    let in_steam = if cfg!(windows) {
        "blender.exe"
    } else if cfg!(target_os = "macos") {
        "Blender.app/Contents/MacOS/Blender"
    } else {
        "blender"
    };
    out.extend(steam_libraries.iter().map(|lib| lib.join("steamapps").join("common").join("Blender").join(in_steam)));
    out.retain(|p| p.is_file());
    out.extend(on_path());
    out
}

/// The Blenders the `PATH` has. On Linux the host's shell looks (the Flatpak's own `PATH` is the sandbox's), for Flathub's Blender too.
fn on_path() -> Vec<PathBuf> {
    if cfg!(windows) {
        let path = std::env::var_os("PATH").unwrap_or_default();
        // The Microsoft Store's programs are links that can't be read as files, only seen.
        return std::env::split_paths(&path).map(|d| d.join("blender.exe")).filter(|p| p.symlink_metadata().is_ok()).collect();
    }

    let mut c = Command::new("sh");
    c.args(["-c", "command -v blender; command -v org.blender.Blender; true"]);
    let out = run(sandbox::on_host(c), Duration::from_secs(10)).unwrap_or_default();
    out.lines().map(str::trim).filter(|l| l.starts_with('/')).map(PathBuf::from).collect()
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

fn subfolders(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return vec![] };
    entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()
}

/// `5.2` as numbers.
fn parse_version(text: &str) -> Option<(u32, u32)> {
    let mut parts = text.split('.');
    let version = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    Some(version)
}

/// The version of the Blender at `program`, from the folder of its scripts, named after it: beside the program, or in a Mac's bundle.
fn version_of_folder(program: &Path) -> Option<(u32, u32)> {
    let dir = program.parent()?;
    [dir.to_path_buf(), dir.join("../Resources")]
        .iter()
        .flat_map(|d| subfolders(d))
        .filter(|d| d.join("scripts").is_dir())
        .find_map(|d| parse_version(d.file_name()?.to_str()?))
}

/// The version `program` says it is (a Linux distribution's, Flathub's, the Microsoft Store's): `Blender 5.2.0 LTS`.
fn version_of_program(program: &Path) -> Option<(u32, u32)> {
    let mut c = Command::new(program);
    c.arg("--version");
    let out = run(sandbox::on_host(c), Duration::from_secs(20)).ok()?;
    out.lines().find_map(|l| parse_version(l.trim().strip_prefix("Blender ")?.split_whitespace().next()?))
}

// ---- the add-on in a profile

/// The folders where the Blender at `program` keeps the user's add-ons.
fn profile_dirs(program: &Path, version: (u32, u32)) -> Vec<PathBuf> {
    if let Some(dir) = std::env::var_os("BLENDER_USER_RESOURCES").filter(|d| !d.is_empty() && !sandbox::flatpak()) {
        return vec![dir.into()];
    }

    // A portable Blender keeps its profile beside itself.
    if let Some(portable) = program.parent().map(|d| d.join("portable")).filter(|d| d.is_dir()) {
        return vec![portable];
    }

    let version = format!("{}.{}", version.0, version.1);
    let mut dirs = vec![];
    if cfg!(windows) {
        dirs.extend(std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("Blender Foundation").join("Blender")));
    } else if let Some(home) = home() {
        if cfg!(target_os = "macos") {
            dirs.push(home.join("Library/Application Support/Blender"));
        } else if program.file_name().is_some_and(|n| n == "org.blender.Blender") {
            dirs.push(home.join(".var/app/org.blender.Blender/config/blender"));
        } else {
            // The Flatpak's own XDG_CONFIG_HOME is the sandbox's.
            let config = std::env::var_os("XDG_CONFIG_HOME").filter(|_| !sandbox::flatpak()).map(PathBuf::from);
            dirs.push(config.unwrap_or_else(|| home.join(".config")).join("blender"));
        }
    }

    dirs.into_iter().map(|d| d.join(&version)).collect()
}

/// The add-on in the profile `dir`: in any extension repository, or copied among the old-style add-ons; the newest of several.
fn addon_in(dir: &Path) -> Option<Addon> {
    let mut places: Vec<PathBuf> = subfolders(&dir.join("extensions")).into_iter().map(|repo| repo.join(ADDON)).collect();
    places.push(dir.join("scripts").join("addons").join(ADDON));
    places
        .into_iter()
        .filter(|p| p.join("__init__.py").is_file())
        .map(|p| Addon { version: std::fs::read_to_string(p.join("blender_manifest.toml")).ok().and_then(|t| manifest_version(&t)) })
        .max_by(|a, b| a.version.cmp(&b.version))
}

/// The version in an extension's manifest: its `version = "1.3.0"` line (not `schema_version`).
fn manifest_version(toml: &str) -> Option<Version> {
    toml.lines().find_map(|l| {
        let value = l.trim().strip_prefix("version")?.trim_start().strip_prefix('=')?;
        Version::parse(value.split('"').nth(1)?).ok()
    })
}

// ---- the newest version

#[derive(Deserialize)]
struct Index {
    data: Vec<IndexEntry>,
}

#[derive(Deserialize)]
struct IndexEntry {
    id: String,
    version: String,
}

/// The newest version of the add-on in its repository.
///
/// # Errors
///
/// The repository can't be reached or doesn't have the add-on.
pub fn latest() -> Result<Version, String> {
    let text = agent(Some(Duration::from_secs(30)))
        .get(&repository())
        .call()
        .and_then(|mut r| r.body_mut().read_to_string())
        .map_err(|e| format!("cannot reach the add-on's repository: {e}"))?;
    newest(&text)
}

fn newest(json: &str) -> Result<Version, String> {
    let index: Index = serde_json::from_str(json).map_err(|e| format!("the add-on's repository can't be read: {e}"))?;
    let versions = index.data.iter().filter(|e| e.id == ADDON).filter_map(|e| Version::parse(&e.version).ok());
    versions.max().ok_or_else(|| "the repository does not have the add-on".to_owned())
}

// ---- installing

/// Whether a Blender is open: it writes its preferences when it closes, over what an install changed.
pub fn running() -> bool {
    let c = if cfg!(windows) {
        let mut c = Command::new("tasklist");
        c.args(["/NH", "/FO", "CSV", "/FI", "IMAGENAME eq blender.exe"]);
        c
    } else {
        let mut c = Command::new("pgrep");
        c.args(["-ix", "blender"]);
        c
    };
    let out = run(sandbox::on_host(c), Duration::from_secs(10)).unwrap_or_default();
    if cfg!(windows) { out.to_lowercase().contains("\"blender.exe\"") } else { !out.trim().is_empty() }
}

/// Installs the add-on's newest version into `blender`, or updates it, and switches it on; the version installed. Takes seconds to
/// minutes: for a thread.
///
/// # Errors
///
/// Blender is open, can't be started, or could not install the add-on (its message).
pub fn install(blender: &Blender) -> Result<Version, String> {
    if running() {
        return Err("Blender is open: close it, then try again".to_owned());
    }

    install_beside_open(blender)
}

/// [`install`] without looking for an open Blender (the check installs into several throwaway profiles at once).
///
/// # Errors
///
/// As [`install`]'s.
pub fn install_beside_open(blender: &Blender) -> Result<Version, String> {
    let script = SCRIPT.replace("@URL@", &repository()).replace("@ADDON@", ADDON);
    let mut c = Command::new(&blender.program);
    // Online for this run only: the user's own setting stays as it is.
    c.args(["--background", "--online-mode", "--python-expr", &script]);
    outcome(&run(sandbox::on_host(c), INSTALL_LIMIT)?)
}

/// What the script said among the rest of Blender's output, unless Blender printed an error of its own.
fn outcome(output: &str) -> Result<Version, String> {
    if let Some(message) = output.lines().find_map(|l| l.strip_prefix(FATAL)) {
        let offline = message.contains("URL error") || message.contains("HTTP error");
        return Err(if offline {
            "the add-on can't be downloaded: check the internet connection".to_owned()
        } else {
            message.trim().to_owned()
        });
    }

    for line in output.lines().rev() {
        if let Some(version) = line.strip_prefix(DONE) {
            return Version::parse(version.trim()).map_err(|e| format!("the add-on's version '{}' can't be read: {e}", version.trim()));
        }

        if let Some(message) = line.strip_prefix(FAILED) {
            return Err(message.trim().to_owned());
        }
    }

    Err("Blender ended before it installed the add-on".to_owned())
}

/// Runs `c` without a window and returns what it printed; it is ended after `limit`.
fn run(mut c: Command, limit: Duration) -> Result<String, String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }

    let name = c.get_program().to_string_lossy().into_owned();
    let mut child =
        c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| format!("cannot run {name}: {e}"))?;
    let mut stdout = child.stdout.take().ok_or_else(|| format!("cannot read what {name} prints"))?;
    let reader = std::thread::spawn(move || {
        let mut bytes = vec![];
        let _ = stdout.read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    });

    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(30)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{name} did not finish in {} seconds", limit.as_secs()));
            }
        }
    }

    reader.join().map_err(|_| format!("cannot read what {name} printed"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn versions_are_read_from_folders_and_text() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("blender.exe");
        assert_eq!(version_of_folder(&program), None);
        std::fs::create_dir_all(dir.path().join("license")).unwrap();
        std::fs::create_dir_all(dir.path().join("5.2/scripts")).unwrap();
        assert_eq!(version_of_folder(&program), Some((5, 2)));
        assert_eq!(parse_version("4.10.1"), Some((4, 10)));
        assert_eq!(parse_version("portable"), None);
    }

    #[test]
    fn the_newest_copy_of_the_addon_counts() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(addon_in(dir.path()), None);

        // A copy from before the add-on was an extension: no manifest.
        write(&dir.path().join("scripts/addons/total_war_cs2_addon/__init__.py"), "");
        assert_eq!(addon_in(dir.path()), Some(Addon { version: None }));

        for (repo, version) in [("user_default", "1.2.0"), ("mrjox_github_io", "1.10.0")] {
            let addon = dir.path().join("extensions").join(repo).join(ADDON);
            write(&addon.join("__init__.py"), "");
            write(&addon.join("blender_manifest.toml"), &format!("schema_version = \"1.0.0\"\nid = \"x\"\nversion = \"{version}\"\n"));
        }
        assert_eq!(addon_in(dir.path()), Some(Addon { version: Some(Version::new(1, 10, 0)) }));
    }

    #[test]
    fn the_repository_gives_the_newest_version() {
        let json = r#"{"version":"v1","data":[{"id":"other","version":"9.0.0"},{"id":"total_war_cs2_addon","version":"1.3.0"},
            {"id":"total_war_cs2_addon","version":"1.12.0"}]}"#;
        assert_eq!(newest(json), Ok(Version::new(1, 12, 0)));
        assert!(newest(r#"{"data":[]}"#).is_err());
        assert!(newest("<html>").is_err());
    }

    #[test]
    fn blenders_answer_is_found_among_its_output() {
        assert_eq!(outcome("Blender 5.2.0\n\nWCE_ADDON_DONE 1.3.0\n\nBlender quit\n"), Ok(Version::new(1, 3, 0)));
        assert_eq!(outcome("x\r\nWCE_ADDON_FAILED no network\r\n"), Err("no network".to_owned()));
        assert!(outcome("Blender quit\n").is_err());
        let offline = "FATAL_ERROR install: URL error (<urlopen error>) reading 'x'!\nWCE_ADDON_DONE 1.2.0\n";
        assert!(outcome(offline).is_err_and(|e| e.contains("internet connection")));
        // The script prints what `outcome` looks for.
        assert!(SCRIPT.contains(DONE) && SCRIPT.contains(FAILED));
    }
}
