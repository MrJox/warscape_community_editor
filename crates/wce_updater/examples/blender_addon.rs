//! The Blenders on this computer and their Total War add-on; with `install`, installs it into the newest that can take it
//! (`install-beside-open`: with a Blender open too).
//! `scripts/blender_addon_check.sh` runs it on a throwaway profile (`BLENDER_USER_RESOURCES`) and a local copy of the add-on's repository
//! (`WCE_BLENDER_REPOSITORY`): without those it changes the user's own Blender.

use wce_updater::blender;

fn main() -> Result<(), String> {
    let picked = std::env::var_os("WCE_BLENDER").map(std::path::PathBuf::from);
    let show = || {
        let found = blender::scan(picked.as_deref(), &[]);
        for b in &found {
            println!("{}\t{}\t{:?}", b.name(), b.program.display(), b.addon);
        }
        found
    };

    let found = show();
    println!("newest {:?}, a Blender is open: {}", blender::latest().map(|v| v.to_string()), blender::running());
    let how = std::env::args().nth(1);
    if let Some(how @ ("install" | "install-beside-open")) = how.as_deref() {
        let target = found.iter().find(|b| b.supported()).ok_or("no Blender the add-on runs in")?;
        let install = if how == "install" { blender::install } else { blender::install_beside_open };
        println!("installed {}", install(target)?);
        show();
    }

    Ok(())
}
