//! The Cinematic tool (docs/plans/cinematic.md). Step 2: the movie viewer (any `.ca_vp8` of the packs with its sound and subtitles).

mod burn;
mod create;
mod export;
mod file_export;
mod frames;
mod ground;
mod inspect;
mod items;
mod keys;
mod launch;
mod logic_ui;
mod map_pick;
mod matched;
mod movie_tools;
mod outliner;
mod pickers;
mod preview;
mod scene_audio;
mod scene_doc;
mod scene_ui;
mod timeline;
mod tool;
mod video_export;
mod view;
mod viewer;

pub use tool::CinematicTool;
