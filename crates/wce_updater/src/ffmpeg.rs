//! ffmpeg for the Cinematic tool's MP4 export, fetched on the user's request (ffmpeg is LGPL/GPL: the editor does not ship it). The
//! builds come from BtbN's FFmpeg-Builds on GitHub (its `latest` release): the newest release branch's static GPL build for this platform
//! (`ffmpeg-n9.1-latest-win64-gpl-9.1.zip`; x264 and x265 are in the GPL builds only), else the master build. [`install`] keeps only the
//! `ffmpeg` program, in the folder given. BtbN builds Windows and Linux (x64 and arm64), not macOS: there [`latest`] says so.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::{Asset, GhRelease, Progress, agent, download};

/// BtbN's releases (GitHub redirects the old name to the repository's new one; ureq follows).
const RELEASES: &str = "https://api.github.com/repos/BtbN/FFmpeg-Builds/releases/latest";

/// The program's file name here.
pub const PROGRAM: &str = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };

/// This platform's name in BtbN's asset names and the archive's extension; none where BtbN has no build.
pub fn platform() -> Option<(&'static str, &'static str)> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some(("win64", "zip")),
        ("windows", "aarch64") => Some(("winarm64", "zip")),
        ("linux", "x86_64") => Some(("linux64", "tar.xz")),
        ("linux", "aarch64") => Some(("linuxarm64", "tar.xz")),
        _ => None,
    }
}

/// The build to fetch from BtbN's release (`json`) for `platform` (`win64`) and `ext` (`zip`): the newest release branch's static GPL
/// build, else master's.
pub fn pick(json: &str, platform: &str, ext: &str) -> Result<Asset, String> {
    let release: GhRelease = serde_json::from_str(json).map_err(|e| format!("BtbN's release can't be read: {e}"))?;
    let branch = |name: &str| -> Option<Vec<u32>> {
        // ffmpeg-n<version>-latest-<platform>-gpl-<version>.<ext>
        let rest = name.strip_prefix("ffmpeg-n")?;
        let (version, tail) = rest.split_once("-latest-")?;
        (tail == format!("{platform}-gpl-{version}.{ext}")).then(|| version.split('.').filter_map(|v| v.parse().ok()).collect())
    };
    let newest = release.assets.iter().filter_map(|a| Some((branch(&a.name)?, a))).max_by(|a, b| a.0.cmp(&b.0)).map(|(_, a)| a);
    let master = format!("ffmpeg-master-latest-{platform}-gpl.{ext}");
    newest
        .or_else(|| release.assets.iter().find(|a| a.name == master))
        .map(|a| Asset { name: a.name.clone(), url: a.browser_download_url.clone(), size: a.size })
        .ok_or_else(|| format!("BtbN's release has no {platform} build"))
}

/// The build to fetch for this platform.
///
/// # Errors
///
/// No build for this platform, or GitHub can't be reached.
pub fn latest() -> Result<Asset, String> {
    let (platform, ext) = platform().ok_or("there is no ffmpeg build to download for this system: install ffmpeg and pick it")?;
    let text = agent(Some(Duration::from_secs(30)))
        .get(RELEASES)
        .header("Accept", "application/vnd.github+json")
        .call()
        .and_then(|mut r| r.body_mut().read_to_string())
        .map_err(|e| format!("cannot reach GitHub: {e}"))?;
    pick(&text, platform, ext)
}

/// Downloads `asset` into `dir` and keeps its `ffmpeg` program there (the archive and the rest removed); the program's path.
///
/// # Errors
///
/// The download fails or is cancelled, or the archive has no ffmpeg.
pub fn install(asset: &Asset, dir: &Path, progress: &Progress) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let archive = dir.join(&asset.name);
    download(asset, &archive, progress)?;
    let program = dir.join(PROGRAM);
    let result = if asset.name.ends_with(".zip") { from_zip(&archive, &program) } else { from_tar(&archive, dir, &program) };
    let _ = std::fs::remove_file(&archive);
    result?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).map_err(|e| format!("{}: {e}", program.display()))?;
    }
    Ok(program)
}

/// The zip's `bin/ffmpeg.exe` written to `program`.
fn from_zip(zip: &Path, program: &Path) -> Result<(), String> {
    let file = std::fs::File::open(zip).map_err(|e| format!("cannot open {}: {e}", zip.display()))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("{} is not a zip: {e}", zip.display()))?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| format!("cannot read {}: {e}", zip.display()))?;
        let is_program = entry.enclosed_name().is_some_and(|p| {
            p.file_name().is_some_and(|n| n == PROGRAM) && p.parent().and_then(Path::file_name).is_some_and(|d| d == "bin")
        });
        if is_program {
            let mut out = std::fs::File::create(program).map_err(|e| format!("cannot write {}: {e}", program.display()))?;
            return std::io::copy(&mut entry, &mut out).map(|_| ()).map_err(|e| format!("cannot unpack ffmpeg: {e}"));
        }
    }

    Err(format!("{} has no bin/{PROGRAM}", zip.display()))
}

/// The tarball's `bin/ffmpeg` (unpacked by the system's `tar`, which reads xz) moved to `program`.
fn from_tar(tar: &Path, dir: &Path, program: &Path) -> Result<(), String> {
    let staging = dir.join(".unpack");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| format!("cannot create {}: {e}", staging.display()))?;
    let status = std::process::Command::new("tar")
        .arg("-xJf")
        .arg(tar)
        .arg("-C")
        .arg(&staging)
        .arg("--wildcards")
        .arg(format!("*/bin/{PROGRAM}"))
        .status()
        .map_err(|e| format!("cannot run tar: {e}"))?;
    let found = std::fs::read_dir(&staging)
        .ok()
        .and_then(|mut d| d.find_map(|e| e.ok().map(|e| e.path().join("bin").join(PROGRAM)).filter(|p| p.is_file())));
    let result = match found {
        Some(p) if status.success() => std::fs::rename(&p, program).map_err(|e| format!("cannot move ffmpeg: {e}")),
        _ => Err(format!("cannot unpack {} ({status})", tar.display())),
    };
    let _ = std::fs::remove_dir_all(&staging);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(names: &[&str]) -> String {
        let assets: Vec<String> =
            names.iter().map(|n| format!(r#"{{"name":"{n}","browser_download_url":"https://x/{n}","size":7}}"#)).collect();
        format!(r#"{{"tag_name":"latest","html_url":"h","assets":[{}]}}"#, assets.join(","))
    }

    #[test]
    fn the_newest_branch_build_is_picked() {
        let json = release(&[
            "ffmpeg-master-latest-win64-gpl.zip",
            "ffmpeg-n8.1-latest-win64-gpl-8.1.zip",
            "ffmpeg-n9.1-latest-win64-gpl-shared-9.1.zip",
            "ffmpeg-n9.1-latest-win64-lgpl-9.1.zip",
            "ffmpeg-n9.1-latest-win64-gpl-9.1.zip",
            "ffmpeg-n10.0-latest-linux64-gpl-10.0.tar.xz",
        ]);
        assert_eq!(pick(&json, "win64", "zip").unwrap().name, "ffmpeg-n9.1-latest-win64-gpl-9.1.zip");
        assert_eq!(pick(&json, "linux64", "tar.xz").unwrap().name, "ffmpeg-n10.0-latest-linux64-gpl-10.0.tar.xz");
        let json = release(&["ffmpeg-master-latest-winarm64-gpl.zip"]);
        assert_eq!(pick(&json, "winarm64", "zip").unwrap().name, "ffmpeg-master-latest-winarm64-gpl.zip");
        assert!(pick(&json, "win64", "zip").is_err());
    }
}
