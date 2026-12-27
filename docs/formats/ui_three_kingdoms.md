# Three Kingdoms' UI layouts and fonts

Three Kingdoms keeps its layouts as `.twui.xml` text ([twui_xml.md](twui_xml.md): 611 files). 24 files are in the binary `Version0xx`
format: 7 layouts without an extension (versions 129, 130 and 133), 16 `.twui.images` (129), the pictures of a layout, and
`fontcategories.fc` (53).

## Binary layouts

Gate: `ui_roundtrip --game <3K folder>` with `WCE_GAME_KEY=three_kingdoms`: every binary layout of 3K converts to XML and back to the
same bytes (053 1/1, 129 18/18, 130 1/1, 133 4/4); Attila's stay 191/191. What 3K's versions add to `wce_ui_format/src/reader.rs`
(the writer replays the XML):

- `.twui.images`: 3K keeps a flag and margins in the image header that Attila zeroes. The pixels are one `<data>` a row (BGRA), not an
  element per channel: the biggest files' XML would not fit in memory.
- From version 130: an image use ends with a flag; a state has two more flags after its text insets.
- A subtemplate state is its name and one uuid from version 129 (a second uuid read the next state's name: `faction_content_pop_up`).
- Version 133:
  - no string before the font; an end-of-entry flag; a list int;
  - subtemplates: one more flag after the tooltip block;
  - states: no two ints before the mouse states (the int read there was their count: a content pop-up's state has one mouse state),
    and one string where older versions have two zero flags (empty in most states, so its two length bytes read as the flags; a style
    name in some: `UI_GBL_TMP_Square_Medium_Button_Locked`, `UI_GBL_POPUP_Generic`).

## Fonts (`font/<face>_<size>.cuf`)

A size of a face per file, in the language packs (`local_*.pack`, 1,425 files). As Attila's (`wce_ui_model::cuf`) but for:

- a glyph's metrics are 5 bytes: rows down from the top of the glyph cell (i8), columns from the pen to the bitmap (i8), width, height,
  advance (u8). The cell's height is the header's first u16 (26 for `iskra-bold_18`, whose line is 22): the game centres it on the line;
- the kerning table (352 characters from the space) holds u8 pair advances and counts for spaces; up to 56 zero bytes follow it;
- 472 files have metrics but no bitmaps (the developer font, Noto Sans CJK, the faces of the CJK languages): the editor draws their text
  in its own font. Arial Unicode's table (52 files) names 65,505 characters but is smaller: not read.

One file (`georgia_italic_22` in `local_ru.pack`) is in Attila's form. `model_check` reads every font of the mounted language.

## Reading a layout that fails

`ui_dump <layout> --trace` prints the decode with the file's offset after each field, as far as the layout can be read.
