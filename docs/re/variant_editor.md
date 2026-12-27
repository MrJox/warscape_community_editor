# The Assembly Kit's Variant Editor, and the unit cards

What the Unit tool takes from them (`wce_unit_tool::preview`, `card.rs`; 2026-12-27).

## Field of view

`TWeak_VariantEditor.AssemblyKit.dll`: a whole number of degrees, 1 to 179, **60** when it opens; times pi / 180 it goes to the camera
(the function at `0x100145c0`). Whether the camera takes it as the vertical or the horizontal angle was not looked at. The Unit tool takes
it as the vertical one, as its own cameras have it (an assumption).

## Unit cards

`ui/units/icons/<unit_variants.unit_card>.png`. 1,441 of Attila's 1,458 are 64 x 152, 8 bits RGBA with soft edges; the pixels with nothing
in them have the colour ~(69, 76, 82) and alpha 0. Most show one man from above the knees to the head, lit from the front, weapon in
hand. Several units can name one card.
