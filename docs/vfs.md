# VFS: the game's files

`wce_vfs` gives the editor and its tools one view of a game's files. It has no pack reader of its own: packs are read in-process with
rpfm_lib, lazily (a pack's file data stays on disk until a file is read). There is no server, no index cache and no extract cache.

## Pieces

| Piece | Where | Role |
|---|---|---|
| `GameProfile` | `wce_foundation::game` (re-exported by `wce_vfs`) | the game's packs and their order (`pack_order`, `pack_order_with`): the mods first (first listed wins), then the vanilla packs: the patch packs, then the rest, each group in the order of `data/manifest.txt` (after the DLC packs it does not list) or of the profile's list. The engine's exact order between mods and between vanilla packs of one kind is not verified. |
| `ModSource`, `ModPack` | `wce_foundation::mod_packs` (re-exported by `wce_vfs`) | where the mod packs are (below): `GameProfile::mod_sources`, `find_mods`, `available_mod_packs`, `launcher_mods`; the language of the game's texts, `text_language`. |
| `Config`, `Vfs` | `wce_vfs` (`lib.rs`) | `Vfs::mount(&Config)`: the game folder, its profile, the mod packs (by file name; `None`: the launcher's `used_mods.txt` when `use_mods`), and loose overlay folders mounted above every pack, highest priority first. `packs`, `files`, `list`, `owner`, `owners`, `read`, `read_from`, `missing_mods`, `refresh_loose` (a loose file written: that path indexed again, no remount). Paths compare lower-case with forward slashes, a run of separators as one (`normalize`); each pack keeps its own spelling for reading. An empty file in a pack removes the path from the packs below it (the patch packs remove files that way), unless a pack above has it again. |
| `Files` | `wce_vfs::files` | what the tools read through, from any thread: `read`, `exists`, `list`, `game`, `mount_id` (another mount has another id, for caches of what was found). `Vfs` implements it; `FolderFiles` reads an extracted copy of the packs (tools and comparisons). |
| generated files | `wce_vfs::generated` | files made in memory and read before the packs and folders by every `Files` here (the procedural walls' preview pieces), process-wide. |
| `mod_pack` | `wce_vfs::mod_pack` | writing files into a mod pack of a game (`write_file`, `write_files`, `write_new`), and reading some of one (`read_files`). |
| `uses` | `wce_vfs::uses` | the files that game files name, followed through the mounted packs: the user's own, the mods', and what nothing has. |
| `steam_detect` | `wce_vfs::steam_detect` | first-run helpers: the game found through Steam's libraries; where a file dialog starts (`dialog_start`; the dialogs are `wce_editor::file_dialogs`). |

## Where the mods are

A mod is known by its pack's file name: in the settings, in the launcher's list and in the game. `GameProfile::mod_sources` lists the
folders it is looked for in, for every game alike; the first that has the name wins:

1. the game's data folder. In Three Kingdoms a pack there also wins over one of the same name in a working directory (seen in game);
2. the `add_working_directory "<folder>";` lines of the launcher's `used_mods.txt`, in their order (absolute, or below the game's
   folder);
3. the Steam Workshop's folders of the game, by item number: `steamapps/workshop/content/<app id>/<item>`, when the game is in
   `steamapps/common/<game>`. Three Kingdoms' launcher doesn't copy these packs into the data folder: it names their folders in its
   list. The other games' launchers were not looked at (no Workshop mod of theirs was at hand).

`available_mod_packs` leaves out the game's own packs: the release's (`release_pack_names`) and every pack whose header says boot,
release or patch (types 0 to 2). Three Kingdoms' packs of the languages the manifest doesn't list are such. A Workshop pack is read
only: `mod_pack`'s writers refuse a path in a Workshop folder, since Steam puts its own copy back over it (a movie export asks before it
starts).

**Language.** Three Kingdoms installs every language's `local_<xx>.pack` (13 of them), its manifest lists English only. The pack of the
language the game shows (`language_text` in the player's preferences, else `data/language.txt`) is mounted before the English one,
whose texts stay for what it lacks. A manifest that lists the language's pack keeps its order. For the other games the packs are read as
their manifest or list says.

## What the editor mounts

`Editor::vfs_config`: the game folder of the settings, the mod packs chosen in the editor (the game's `mod_packs`, in that order; the
launcher's list is taken over only by the check list's button), and as overlay folders the project's `loose/` first (what Save writes,
[editor.md](editor.md), "Saving and exporting"), then the game's `overlay_folders`. No machine paths in code: the settings and their
environment overrides are in [editor.md](editor.md), "Settings and first run".

## Examples

- `vfs_probe` (`WCE_GAME=<game folder> [WCE_GAME_KEY=<key>] cargo run -p wce_vfs --example vfs_probe [--find <substring>]...
  [--extract <prefix> <folder>]... [path...]`): mounts the packs and prints what the editor would see.
- `mod_list_check [<game folder>] [--language <xx>]`: the mod packs offered for the installed game, by folder; exits 1 when one of the
  game's own packs is among them, a Workshop pack is not, or the smallest pack from outside the data folder does not mount; with a
  language, when its texts are not used.
- `vfs_ls <game dir> <prefix> [--vanilla] [--extract <path> <out file>]`: the pack files under a prefix with their sizes, or one written out.
- `vfs_exists <list file>`: which paths of a list the packs lack.

## History

2026-10-09: a C++ VFS over RPFM 4.5 (MCP, with an rpfm_cli fallback); 2026-10-13: over rpfm_server 5.2's WebSocket API with its own index
and extract caches, checked by `vfs_compare` (`docs/baseline.md`). The Rust port reads the packs with rpfm_lib in-process, which retired the
server, the caches and that gate. The detail is in the git history of this file.
