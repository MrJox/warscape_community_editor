//! Walking a campaign's ESF files (`startpos.esf`, `map_data.esf`): what every reader of them here shares.
//!
//! A leaf's name is RPFM's: `NAME+n` the n-th leaf after the record `NAME` in its group (records skipped), `^+n` the n-th before any.

use std::io::Cursor;

use rpfm_lib::files::Decodeable;
use rpfm_lib::files::esf::{ESF, NodeType, RecordNode};

/// The names the files go by in the errors.
pub(crate) const STARTPOS: &str = "startpos.esf";
pub(crate) const MAP_DATA: &str = "map_data.esf";

/// An ESF file, decoded (`file` its name, for the error).
pub(crate) fn decode(file: &str, bytes: &[u8]) -> Result<ESF, String> {
    ESF::decode(&mut Cursor::new(bytes), &None).map_err(|e| format!("{file}: {e}"))
}

/// Its root record.
pub(crate) fn root<'a>(file: &str, esf: &'a ESF) -> Result<&'a RecordNode, String> {
    as_record(esf.root_node()).ok_or_else(|| format!("{file}: no root record"))
}

/// The record at a path of names under `r`, each the first of its name.
pub(crate) fn at<'a>(r: &'a RecordNode, path: &[&str]) -> Option<&'a RecordNode> {
    path.iter().try_fold(r, |r, n| child(r, n))
}

/// `CAMPAIGN_ENV/CAMPAIGN_MODEL/WORLD` of a startpos's root.
pub(crate) fn world(root: &RecordNode) -> Result<&RecordNode, String> {
    at(root, &["CAMPAIGN_ENV", "CAMPAIGN_MODEL", "WORLD"]).ok_or_else(|| format!("{STARTPOS}: no WORLD"))
}

/// The world's regions: a group of `REGION_MANAGER/REGIONS_ARRAY`'s `REGION`s each.
pub(crate) fn regions(world: &RecordNode) -> Result<impl Iterator<Item = &[NodeType]>, String> {
    let array = at(world, &["REGION_MANAGER", "REGIONS_ARRAY"]).ok_or_else(|| format!("{STARTPOS}: no REGIONS_ARRAY"))?;
    Ok(records_named(array, "REGION").flat_map(|r| r.children().iter().map(Vec::as_slice)))
}

/// `REGIONS_DATA` of a `map_data.esf`'s root.
pub(crate) fn regions_data(root: &RecordNode) -> Result<&RecordNode, String> {
    child(root, "REGIONS_DATA").ok_or_else(|| format!("{MAP_DATA}: no REGIONS_DATA"))
}

/// The hex grid's record of a map's `REGIONS_DATA`.
pub(crate) fn hex_map_data(regions_data: &RecordNode) -> Option<&RecordNode> {
    at(regions_data, &["theatres", "CAMPAIGN_THEATRE", "HEX_MAP_DATA"])
}

pub(crate) fn as_record(n: &NodeType) -> Option<&RecordNode> {
    match n {
        NodeType::Record(r) => Some(r),
        _ => None,
    }
}

/// The records under a record's groups.
pub(crate) fn records(r: &RecordNode) -> impl Iterator<Item = &RecordNode> {
    r.children().iter().flatten().filter_map(as_record)
}

/// Those of a name.
pub(crate) fn records_named<'a>(r: &'a RecordNode, name: &'a str) -> impl Iterator<Item = &'a RecordNode> + 'a {
    records(r).filter(move |c| c.name() == name)
}

/// The first of a name.
pub(crate) fn child<'a>(r: &'a RecordNode, name: &str) -> Option<&'a RecordNode> {
    records(r).find(|c| c.name() == name)
}

/// The records of a name in one group.
pub(crate) fn records_in<'a>(group: &'a [NodeType], name: &'a str) -> impl Iterator<Item = &'a RecordNode> + 'a {
    group.iter().filter_map(as_record).filter(move |c| c.name() == name)
}

/// The first of a name in one group.
pub(crate) fn record_in<'a>(group: &'a [NodeType], name: &str) -> Option<&'a RecordNode> {
    group.iter().filter_map(as_record).find(|c| c.name() == name)
}

pub(crate) fn u32_of(n: &NodeType) -> Option<u32> {
    match n {
        NodeType::U8(v) => Some(u32::from(*v)),
        NodeType::U16(v) => Some(u32::from(*v)),
        NodeType::U32(v) => Some(*v.value()),
        NodeType::I32(v) => u32::try_from(*v.value()).ok(),
        _ => None,
    }
}

pub(crate) fn str_of(n: &NodeType) -> Option<&str> {
    match n {
        NodeType::Ascii(v) | NodeType::Utf16(v) => Some(v),
        _ => None,
    }
}

/// Whether a leaf is there and true.
pub(crate) fn is_true(n: Option<&NodeType>) -> bool {
    matches!(n, Some(NodeType::Bool(b)) if *b.value())
}

/// A group's leaves, its records left out.
pub(crate) fn leaves(group: &[NodeType]) -> impl DoubleEndedIterator<Item = &NodeType> {
    group.iter().filter(|n| as_record(n).is_none())
}

/// The `n`-th leaf (1-based) after the record `after` in a group (`None`: before any record), records skipped (RPFM's `NAME+n`, `^+n`).
pub(crate) fn leaf<'a>(group: &'a [NodeType], after: Option<&str>, n: usize) -> Option<&'a NodeType> {
    let start = match after {
        None => 0,
        Some(name) => group.iter().position(|c| as_record(c).is_some_and(|r| r.name() == name))? + 1,
    };

    group[start..].iter().take_while(|c| after.is_some() || as_record(c).is_none()).filter(|c| as_record(c).is_none()).nth(n - 1)
}

/// A `FACTION` record group's key: its first text (Attila's and TDD's `^+2`; Thrones' after a `CAMPAIGN_EFFECT_BUNDLES` record, which
/// comes between the runtime id and the key: read as `^+2`, every Thrones faction had no key, as the rebels, and its map no borders).
pub(crate) fn faction_key(group: &[NodeType]) -> Option<&str> {
    leaves(group).find_map(str_of)
}
