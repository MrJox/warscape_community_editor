# Settlement zones: when a town's slots are put to use

How the campaign gives a settlement its hexes, and why the cards of the province panel stay blank for some (Attila's Linux build,
2026-12-31; Thrones of Britannia's `empire.retail.dll` holds the same table of patterns, byte for byte). `wce_terrain_io`'s
`map_source::zone` is this rule; all 833 settlements of Attila's three maps, Thrones' and The Dawnless Days' pass it.

## What happens at a new campaign

`SETTLEMENT_EXPANSION_MANAGER::setup_new_campaign` works from what the start has of the town (`SETTLEMENT_EXPANSION_MAP_DATA`: each
slot's hexes, and the sprawl) and its zone (`ZOE_BLOCK`):

1. `apply_initial_expansion` adds the hexes of the main slot and of the port to the zone, both at once. When it can't, neither slot is
   attached: `REGION_SLOT::m_active` stays false, and the province panel (`CampaignSettlementCallback::Initialize`) shows neither card.
2. `expand_into_active_secondary_slots` adds the other built slots one by one, in a random order of those that touch. When one can't be
   added, the hexes of the next ones are added to it, and at last all the sprawl: only then does the slot stay blank.

A slot's hexes that are not in the sprawl are left out.

## The rule

`CAMPAIGN_PATHFINDER::hexes_can_be_made_part_of_settlement`, by the kinds of `pathfinding.ppd` (0 land, 1 sea, 2 impassable and cliffs,
3 beach, 5 beside a bridge, 6 river). *Free land* is kind 0 outside the zone: a beach, a river or a cliff isn't.

- **No narrow way.** For each free land hex beside the zone, the free land among its six neighbours has to be one unbroken stretch, or
  none (`valid_edge_masks`, 64 booleans by the mask of the neighbours). Two stretches: whoever goes past the town has that hex alone to
  go through.
- **No cut.** Any two stretches of the free land beside the zone that are joined without the zone have to be joined with it. The search
  goes from land to land within the region, and between land and river.
- **One piece.** The zone's outline is walked and filled; it has to give all its hexes back.

When one of the first two fails, `create_valid_zoe` adds the sprawl's hexes around the zone's hex of the narrow way, or those of the
two stretches, and looks again; with none to add it gives up. So sprawl painted beside a narrow way is what makes a town valid: 20 of
Thrones' towns need it.

Nothing asks how far a port is from its town, nor for a beach. The port's building is turned to the first two neighbours of its hex,
one after the other, that are of a sea region; its fleet is shown on the first of its hexes at sea.
