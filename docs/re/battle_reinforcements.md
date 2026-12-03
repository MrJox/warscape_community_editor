# Reinforcements in the battle XML (Attila, 2026-12-03)

What the battle XML says about reinforcing armies, for Launch in game's reinforcement test
([plans/launch_in_game.md](../plans/launch_in_game.md), `tile_launch_game --reinforcements`). From the strings and the code of
`empire.retail.dll` (Attila 1.6); **not yet seen in game** (the status is at the end).

## The elements

The battle XML reader's strings (RVA 0x1b0d440, wide strings) run `army`, `approach_angle`, `reinforcement_army`, `victory_condition`,
`starting_tickets`, `rout_position`, `non_playable`, `deploys_first`. The code that uses the two new ones is at RVA 0x125d00..0x1260a0
(the function that builds a battle's setup from the XML's alliance node):

- `<alliance>` holds `<army>` elements, then `<reinforcement_army>` elements. Both go through the same army parser (`FUN_10129980`, a
  flag says reinforcing: 0 for `army`, 1 for `reinforcement_army`), so a reinforcing army has the same children as an army (`faction`,
  `deployment_area_alliance_index`, `deployment_area`, `unit`s).
- `<approach_angle>` is a **child of the army** (`army` or `reinforcement_army`): its text is read as a float in **degrees** and
  multiplied by pi/180 (the constant at RVA 0x1b0ef88 is 0.0174532924), then stored in the parsed army (+0x1dc, with a flag at +0x1cc
  and a byte at +0x1e0 that mark it set). An army without one has the flag cleared.
- Which direction an angle points (0 degrees = north, east, the deployment side ...) and what the engine does with it (the entry point
  on the playable area's edge, the march in) is **not traced**: the test launch shows it.

The custom battle lobby has the same idea as tweaks (`SPGameLobby.cpp`): `sp_lobby_enable_reinforcements` ("Set true to have extra
armies come on as reinforcement") and `sp_lobby_reinforcement_0_angle_deg`, `_1_`, `_2_` ("the approach angle in degrees for the first,
second, third reinforcement army"). So an alliance has **three reinforcing armies at most**, each with an angle. The campaign's own
battles pass them through `BATTLE_SETUP_INFO` / `REINFORCEMENT_LIST` (the battle setup the campaign builds), with the angle from where
the armies came from on the campaign map; the battle UI has `reinforcement_entry<n>` rows and the radar `radar_reinforcement_<n>`.

No vanilla or TDD battle XML uses either element: the historical battles (data.pack `script/*/*_battle.xml`) and TDD's (Fords of
Isen, the Battle of the Five Armies) spawn their reinforcements from Lua (`enable(SUnits_..., true)` on units placed off the map).

## What Launch in game writes

With a side's **Reinforcements** set to 1, 2 or 3 armies in the dialog Tile > Launch in game opens (or `tile_launch_game --reinforcements [defender|attacker|both] [1-3]`; the count rules out whether the number of armies matters to the crash below),
the alliance gets three `<reinforcement_army>` after its `<army>`: the side's unit key, a unit of its own (`wce_defender_r1`..`r3`, `wce_attacker_r1`..`r3`)
80, 160 and 240 metres along the army's line inside its deployment zone, and an `<approach_angle>`: the defender's 0, 120 and 240
degrees, the attacker's 60, 180 and 300, so the six arrive from six directions 60 degrees apart (`launch::reinforcement_angles`).
Games whose engine was not checked (Rome 2) ignore the setting (`LaunchFacts::reinforcements`).

## Status

- [ ] A launch in game: does the game accept `reinforcement_army` in the XML, do the six armies arrive after the start (is it timed, or
      at once), from which sides, and which way is 0 degrees. Check what the reinforcing armies' own `<unit>` positions and
      `<deployment_area>` do (the parser is shared: they may be ignored, or the units may stand there at the start).
- [ ] **2026-12-03, two launches of the plains 8x8 tile alone with both sides' reinforcements (the XML of `launch::battle_xml`, TDD 1.2.0
      packs) crashed the game at the same place** while the battle loaded (an access violation reading 0x104 at `Empire.Retail.dll+0x17f270`,
      called from `+0x2f0759`: a getter on the object a lookup (`+0x307c00`, a walk over a list) returned null). Not yet known whether the
      reinforcing armies cause it: the same tile with no reinforcements was not launched in the same session. To check: launch with and
      without them (the dialog's checkboxes), one side only, and a `reinforcement_army` with no `deployment_area`.
      What the crash site is (static): `FUN_102f00f0` (called from `+0x16f8ef`) walks the battle setup's teams (0x1c bytes each, an
      alliance's armies) and their 0x54-byte slot records, and `+0x2f0730` asks each slot for an army with `+0x307c00`, which skips the
      armies already taken and the ones flagged at +0x29 and returns null when none is left; `+0x17f270` then reads `[army+0x104]`. So a
      slot that finds no army crashes: the extra armies of the alliance changed the count of slots or of armies they can take. `BATTLE_SETUP_ARMY`
      has `m_alliance_reinforcement`, `m_approach_angle(_provided)`, `m_reinforcements` (the army's own list) and
      `m_deployment_area_from_bmd_army_index`; the engine's `REINFORCEMENT_ARMY` has a parent army (`m_parent`).
- [ ] Next launch: `reinforcement_army` that says less (`--reinforcement-xml minimal`, the default since 2026-12-03: no `deployment_area`, no
      `deployment_area_alliance_index`; `bare`: no unit place either; `full`: the first version, which crashed). Which one the game takes,
      if any.
- [ ] Still crashing with `minimal` (2026-12-03). Next: the count per side (0 to 3, a dropdown in the dialog): one army on one side first.
