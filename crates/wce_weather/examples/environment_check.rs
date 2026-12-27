//! environment_check [first path]: reads every environment file of the game's packs (`.environment`, and Three Kingdoms' campaign
//! `.environment_group`) into the parameters the renderer takes, and says which of them it cannot read. The game folder: the settings or
//! WCE_GAME.
//!
//!   cargo run --release -p wce_weather --example environment_check -- [weather/]

use wce_formats::xml_doc::XmlDoc;
use wce_foundation::settings::Settings;
use wce_scene::environment::{EnvironmentParams, read_environment};
use wce_vfs::{Config, GameProfile, Vfs};

/// The parameters of one file; an error where nothing in it was read.
fn environment(vfs: &Vfs, path: &str) -> Result<EnvironmentParams, String> {
    let doc = XmlDoc::parse(vfs.read(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let e = read_environment(&doc);
    if e == EnvironmentParams::default() { Err("nothing in it is known".to_owned()) } else { Ok(e) }
}

fn main() {
    let prefix = std::env::args().nth(1).unwrap_or_default();
    let Some(game) = Settings::load_default().game_dir() else {
        eprintln!("the game folder is not set (in the settings or WCE_GAME)");
        std::process::exit(2);
    };
    let vfs = match Vfs::mount(&Config::new(game, GameProfile::from_env().clone())) {
        Ok(vfs) => vfs,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(2);
        }
    };

    let mut failures = 0;
    for extension in [".environment", ".environment_group"] {
        let files = vfs.list(&prefix, extension);
        let (mut read, mut missing, mut auto_exposure) = (0, 0, 0);
        let (mut low, mut high) = (f32::MAX, f32::MIN);
        for path in &files {
            match environment(&vfs, path) {
                Ok(e) => {
                    read += 1;
                    low = low.min(e.sun_colour_scale);
                    high = high.max(e.sun_colour_scale);
                    let Some(tk) = &e.three_kingdoms else { continue };
                    auto_exposure += usize::from(tk.auto_exposure);
                    // Its look-up table by its name, under `lut/`.
                    if vfs.owner(&format!("lut/{}.dds", tk.lut)).is_none() {
                        missing += 1;
                        println!("{path}: its look-up table lut/{}.dds is not in the packs", tk.lut);
                    }
                }
                Err(e) => {
                    failures += 1;
                    println!("FAIL: {path}: {e}");
                }
            }
        }

        if !files.is_empty() {
            print!("{extension}: {read} of {} files read, sun scale {low} to {high}", files.len());
            println!(", {missing} without their look-up table, {auto_exposure} with an auto exposure");
        }
    }

    println!("{}", if failures != 0 { "FAILED" } else { "all passed" });
    std::process::exit(i32::from(failures != 0));
}
