# Drawing `.twui.xml` layouts

How the UI canvas places the components of a [`.twui.xml` layout](twui_xml.md), and what it makes of the layout's expressions.

## Where a layout draws (`wce_ui_model::twui_layout`)

The placement rules without a document are in `twui_rules.rs`. A list (`<LayoutEngine>`) places its children itself: `List` and
`HorizontalList` by `spacing`, `margins`, `itemsperrow` and the alignment; `RadialList` on a circle of `radius` from `starting_angle`
on, `spacing` radians apart, against the clock unless `clockwise="true"` (as the offsets say that UIEd saved in the children of the
game's 20 such lists). A layout embedded by a `ComponentCreator` that embeds itself, by others too, is entered once.

## Contexts (`wce_ui_model::cco`)

`context_function_id` holds an expression over the game's state. The editor evaluates the forms the layouts use over what the packs
hold; what it cannot decide stays undecided, and the component's own text, picture and visibility stand:

- a context the preview has nothing for: `UnitList.Size`, `X.IsValidContext`, `IsContextValid(X)`, `IsValidContext` outside a row;
- `Format` with an undecided value or a directive other than `%s`, `%S`, `%d`, `%+d`, `%.1f`, `%+.1f` and `%%`; `GetIf` and `GetIfElse`
  with an undecided condition; calls nested deeper than 64 (the game's own go to 7).

`+` adds numbers and joins texts. A callback whose id starts with `#` is switched off. `PlayersFaction`,
`CampaignRoot.CurrentCampaignKey` and `FactionRecordContext`, `SubcultureRecordContext` and `CultureRecordContext` by themselves are
the player's the preview is drawn for; `FactionContext.FactionRecordContext` is another faction's and not known. The data of a script
is the table that it passes to `set_context_value("<script id>", <table>)`, read as text, not run: a field that is not a literal is not
known. A list over such a table shows all its rows, without the list's own `.Filter` or `.Sort`. Of rows or texts with one key in
several files the one of the file whose name sorts first counts, whatever pack it is in.

Two gates over the game's layouts: `twui_contexts_check` counts the decided and undecided expressions, `twui_layout_check` lays each
out as written and with contexts, and fails on a template or an embedded layout that is in no pack. Of the visibility
setters, trash conditions, text labels and image setters in the game's 611 layouts 715 are decided and 15,815 are not: most ask for the
state of a running game.
