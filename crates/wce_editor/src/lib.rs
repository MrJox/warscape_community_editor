//! The editor shell: dockspace, menus, toolbar, tool switching with a layout per tool, the viewport with gizmos, the shared panels, built-in
//! commands and scripts, first run.

pub mod art_repo;
pub mod autosave;
pub mod blender_addon;
pub mod camera_world;
pub mod changelog;
pub mod chips;
pub mod commands;
pub mod coords;
pub mod editor;
pub mod file_dialogs;
pub mod fixes;
pub mod gizmo_reach;
pub mod gui;
pub mod icons;
pub mod images;
pub mod panels;
pub mod particle_overlay;
pub mod perf;
pub mod pickers;
pub mod project_prompts;
pub mod settings_window;
pub mod shortcuts;
pub mod styled;
pub use wce_vfs::steam_detect;
pub mod theme;
pub mod thumbnails;
pub mod tool;
pub mod unit_cards;
pub mod updates;
pub mod viewport;

pub use editor::Editor;
pub use tool::Tool;
