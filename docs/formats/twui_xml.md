# `.twui.xml` layouts (Three Kingdoms, Warhammer III)

The text UI layouts of the later games: 611 in Three Kingdoms' packs (610 in `data.pack`, one in `data_ep.pack`; versions 129, 135 and
136), 818 in Warhammer III's (version 142). Written by CA's UIEd. The editor reads them as a
[`XmlDoc`](../../crates/wce_formats/src/xml_doc/mod.rs) (`wce_ui_model::twui`).

## Shape

```
<?xml version="1.0"?>
<!--Layout created with UIEd.  Hand edit at your peril!-->
<layout version="135" comment="" precache_condition="">
	<hierarchy>
		<root this="GUID">
			<child_id this="GUID"/>           the tree: element named after the component's id, one attribute
		</root>
	</hierarchy>
	<components>
		<root this="GUID" id="root" ... uniqueguid="GUID" currentstate="GUID" defaultstate="GUID">
			<callbackwithcontextlist> <callback_with_context callback_id context_function_id/> ...
			<componentimages> <component_image this imagepath width height uniqueguid/> ...
			<states> <newstate this name width height text font_m_* ... uniqueguid>
			           <imagemetrics> <image componentimage="GUID" width height colour dockpoint offset .../>
			           <transitionmap> <transition index transition_m_target_state="GUID"/>
			<LayoutEngine .../>, <animations>, <localised_texts>, ...
		</root>
		<child_id this="GUID" id="child_id" .../>   one per hierarchy node, flat, any order
	</components>
</layout>
```

- GUIDs: upper case 8-4-4-16 (`5BA533E1-A6E4-4513-B5D9D5E2FE9AFF99`); all zeroes is "none". A component's `uniqueguid` is its `this`.
- Every hierarchy node has exactly one component of the same GUID and element name. Of the 611 vanilla Three Kingdoms layouts, 3 break
  that already (`twui_check --list`): in `diplomacy_marriage_panel`, `custom_battle` and `tech_tree_3k_dlc06_subculture_nanman` several
  nodes share a GUID, and as many components.
- The element name is the id in lower case, `_` for anything but a letter, a digit or `_`, and a `_` before a digit at the start
  (`3K_HUD_paragraph-TEST2`: `<_3k_hud_paragraph_test2>`). So are the components of all 611 layouts but one
  (`gain__per_turn_effect_entry`, `<gain_per_turn_effect_entry>`).
- The game's components are nested up to 23 deep. The editor refuses a file nested deeper than 128 (`twui::MAX_DEPTH`).
- In attribute values UIEd writes `&`, `<`, `>` and `"` as entities and control characters as numeric references (`&#10;`: a line
  break; 137 of them and 5 `&#31;` in 41 of the 611).
- UIEd's text: CRLF, tabs; an element with one attribute on one line, with more the name alone and each attribute on a line of its own
  one level deeper; double quotes. Templated components (`template_id`, `part_of_template`, `state_uniqueguids` ...) take what
  they do not set from the template's layout. Versions 136 and 142 added attributes.

## Edits (`wce_ui_model::twui`)

Spans of the text, never a print of the whole file (files that are not quite in UIEd's form keep theirs). New elements are written in
UIEd's form at the indentation of their siblings. A value is written as UIEd writes it; a numeric reference shows as it stands in the
file, may be typed, and stays one.

An edit that names a GUID several nodes share is refused, as it does not say which is meant (also a duplicate of what holds them); what
is above them can be moved and deleted. An edit that changes nothing gives the document back as it was.

- **add_child**: a hierarchy leaf as the parent's last child (a self-closing parent opens) and a component at the end of `<components>`
  with `this, id, offset="0.00,0.00", priority="100", uniqueguid, currentstate, defaultstate` and one `<newstate>` (100 x 40,
  interactive).
- **delete**: the hierarchy subtree and the components of its GUIDs (not of one that a node elsewhere has too); a parent left empty
  closes itself (`<x .../>`), one left with a comment does not.
- **duplicate**: the subtree's lines after it, its components at the end of `<components>`; every GUID the subtree and its components
  define (`this`, `uniqueguid`) gets a new one, and so does every attribute whose whole value is one of them (`currentstate`,
  `componentimage`, `transition_m_target_state` ...).
- **move_node**: the subtree's lines, re-indented, before a sibling or last under the new parent; not into itself; `<components>` keeps
  its order.
- **rename**: `id` (trimmed, not empty), and the element names in both sections.

The gate `twui_check` (wce_ui_model example) runs them on every layout of the game: the unedited save, then add + delete, duplicate,
rename, delete, a move away and back, each read again with no new structural problem, and the undoing pairs give the file back. 611 of
611 vanilla Three Kingdoms layouts, 5,018 edits.
