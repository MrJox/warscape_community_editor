//! Typed views of the hierarchy's objects (the [`Layout`]s: bank versions 112, 125/126 and 129). A [`crate::bank::HircObject`] keeps its
//! body as bytes; [`parse`] reads it into an [`Object`] and [`Object::write`] gives the body back, byte for byte for every object the
//! gate has seen. A field only one layout has is an `Option` (or [`Event::layout`]), so an object writes back in its own layout.
//! Kinds and versions not typed ([`parse`] returns `None`) stay bytes. Layouts: docs/formats/wwise_bank.md.

use crate::io::{Put, Reader};
use crate::{FormatError, Result};

/// A typed hierarchy object (its ID is the [`crate::bank::HircObject`]'s).
#[derive(Clone, Debug, PartialEq)]
pub enum Object {
    State(State),
    Sound(Sound),
    Action(Action),
    Event(Event),
    RandomSequence(RandomSequence),
    Switch(Switch),
    ActorMixer(ActorMixer),
    Blend(Blend),
    /// Kinds 8 (bus) and 20 (auxiliary bus).
    Bus(Bus),
    Attenuation(Attenuation),
    DialogueEvent(DialogueEvent),
    /// Kinds 18 (effect share set) and 19 (effect).
    Effect(Effect),
    MusicSegment(MusicSegment),
    MusicTrack(MusicTrack),
    MusicSwitch(MusicSwitch),
    MusicPlaylist(MusicPlaylist),
}

mod music;
pub use music::{
    ClipAutomation, DestinationRule, Fade, Marker, Meter, MusicNode, MusicPlaylist, MusicSegment, MusicSwitch, MusicTrack, PlaylistItem,
    SourceRule, Stinger, TrackClip, TrackSwitch, TransitionObject, TransitionRule,
};

/// Kinds 8 and 20: a mixing bus (`aux` for an auxiliary bus).
#[derive(Clone, Debug, PartialEq)]
pub struct Bus {
    pub aux: bool,
    pub parent_bus_id: u32,
    /// Absent in a bus that is only its parent's ID.
    pub params: Option<BusParams>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BusParams {
    /// What picks the order of a few fields ([`Layout::V129`]).
    pub layout: Layout,
    /// The audio device's share set, of a bus without a parent: only in [`Layout::V129`].
    pub device_share_set: Option<u32>,
    pub props: Vec<(u8, f32)>,
    pub positioning: Positioning,
    /// The aux send bits and buses (as a node's): not in [`Layout::V112`].
    pub aux: Option<(u8, Option<[u32; 4]>)>,
    /// The bus of the early reflections, present when the aux bits' bit 4 is set: only in [`Layout::V129`].
    pub reflections_aux_bus: Option<u32>,
    pub advanced_bits: u8,
    pub max_instances: u16,
    pub channel_config: u32,
    pub hdr_bits: u8,
    pub recovery_time: i32,
    pub max_duck_volume: f32,
    pub ducks: Vec<Duck>,
    pub effects: Vec<EffectSlot>,
    /// Bypass bits of the effects; written only when there are effects.
    pub effects_bypass: u8,
    pub override_attachment: u8,
    pub effect_0_id: u32,
    pub effect_0_is_share_set: u8,
    pub rtpcs: Vec<Rtpc>,
    /// The state properties: not in [`Layout::V112`] (see [`NodeBase::state_props`]).
    pub state_props: Option<Vec<StateProp>>,
    pub state_groups: Vec<StateGroupRef>,
}

/// A bus ducking another while it plays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Duck {
    pub bus_id: u32,
    pub volume: f32,
    pub fade_out_time: i32,
    pub fade_in_time: i32,
    pub fade_curve: u8,
    pub target_prop: u8,
}

/// Kind 14: distance attenuation: a cone, curves, and which curve each property uses.
#[derive(Clone, Debug, PartialEq)]
pub struct Attenuation {
    pub cone_enabled: u8,
    /// Inside angle, outside angle, outside volume, low-pass, high-pass; present when the cone is enabled.
    pub cone: Option<[f32; 5]>,
    /// Per property (volume, aux volumes, low-pass, spread...), the curve's index or 255 for none.
    pub curve_to_use: [u8; 7],
    /// (scaling, points).
    pub curves: Vec<(u8, Vec<CurvePoint>)>,
    pub rtpcs: Option<Vec<Rtpc>>,
}

/// Kind 15: a dialogue event: picks a sound from a decision tree over state and switch groups.
#[derive(Clone, Debug, PartialEq)]
pub struct DialogueEvent {
    pub probability: u8,
    /// The groups the tree decides on, in depth order: (group ID, group type).
    pub arguments: Vec<(u32, u8)>,
    pub mode: u8,
    /// The tree's nodes, breadth first, 12 bytes each: (key, children (first u16, count u16) or the audio node's ID at a leaf,
    /// weight, probability).
    pub nodes: Vec<TreeNode>,
    /// Properties and ranged properties after the tree: not in [`Layout::V112`].
    pub props: Option<(Vec<(u8, f32)>, Vec<(u8, f32, f32)>)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TreeNode {
    pub key: u32,
    pub value: u32,
    pub weight: u16,
    pub probability: u16,
}

/// Kinds 18 and 19: an effect plug-in's parameters (`share_set` for kind 18).
#[derive(Clone, Debug, PartialEq)]
pub struct Effect {
    pub share_set: bool,
    pub plugin_id: u32,
    pub params: Vec<u8>,
    /// (index, media source ID).
    pub media: Vec<(u8, u32)>,
    pub rtpcs: Option<Vec<Rtpc>>,
    pub rtpc_init_flags: Option<u16>,
    /// [`Layout::V126`]'s initial parameter values: (two unused bytes, (parameter, value) pairs).
    pub init: Option<([u8; 2], Vec<(u32, f32)>)>,
    /// [`Layout::V129`]'s states and initial parameter values.
    pub states_and_init: Option<EffectStates>,
}

/// What follows an effect's RTPCs in [`Layout::V129`].
#[derive(Clone, Debug, PartialEq)]
pub struct EffectStates {
    pub state_props: Vec<StateProp>,
    pub state_groups: Vec<StateGroupRef>,
    /// (parameter, accumulation, value).
    pub init: Vec<(u32, u8, f32)>,
}

/// Kind 1: a state's property overrides.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub props: Vec<(u8, f32)>,
    /// The count and the property IDs are u8 up to [`Layout::V126`], u16 in [`Layout::V129`].
    pub layout: Layout,
}

/// Kind 2: one sound and where its media is.
#[derive(Clone, Debug, PartialEq)]
pub struct Sound {
    pub source: Source,
    pub node: NodeBase,
}

/// A sound's media.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    /// The codec or source plugin (0x40001 Vorbis; the low nibble 2 or 5 means the plugin has parameters).
    pub plugin_id: u32,
    /// 0 in the bank's `DATA`, 1 prefetched and streamed, 2 streamed (a loose `audio/<id>.wem`); in [`Layout::V129`] 1 is streamed and
    /// 2 prefetched ([`Layout::streamed_type`]).
    pub stream_type: u8,
    pub source_id: u32,
    /// The bank holding the media, or the media's ID for a streamed file. Only in [`Layout::V112`]: later the media is found by
    /// `source_id` alone.
    pub file_id: Option<u32>,
    /// Present unless streamed (`stream_type` 2); only in [`Layout::V112`].
    pub file_offset: Option<u32>,
    pub in_memory_size: u32,
    pub source_bits: u8,
    /// A plugin's parameter block (with its u32 size), for plugins that have one.
    pub plugin_params: Option<Vec<u8>>,
    pub layout: Layout,
}

/// Kind 3: an action an event runs (play, stop, set state...). Only its type and target are typed; the parameters that follow
/// depend on the type and are kept as bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    /// High byte the action (0x04 play, 0x01 stop, 0x12 set state...), low byte its scope.
    pub action_type: u16,
    pub target_id: u32,
    pub target_is_bus: u8,
    pub params: Vec<u8>,
}

/// Kind 4: an event: the actions it runs, in order.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub actions: Vec<u32>,
    /// The count is a u32 in [`Layout::V112`], a variable-length number later.
    pub layout: Layout,
}

/// Kind 5: plays one of its children at random, or in sequence.
#[derive(Clone, Debug, PartialEq)]
pub struct RandomSequence {
    pub node: NodeBase,
    pub loop_count: u16,
    pub loop_mod_min: u16,
    pub loop_mod_max: u16,
    pub transition_time: f32,
    pub transition_time_mod_min: f32,
    pub transition_time_mod_max: f32,
    pub avoid_repeat_count: u16,
    pub transition_mode: u8,
    pub random_mode: u8,
    /// 0 sequence, 1 random.
    pub mode: u8,
    pub bits: u8,
    pub children: Vec<u32>,
    /// (child, weight in 1/1000 %: 50,000 is the default).
    pub playlist: Vec<(u32, i32)>,
}

/// Kind 6: plays the children assigned to the current value of a switch or state group.
#[derive(Clone, Debug, PartialEq)]
pub struct Switch {
    pub node: NodeBase,
    /// 0 switch group, 1 state group.
    pub group_type: u8,
    pub group_id: u32,
    pub default_switch: u32,
    pub continuous_validation: u8,
    pub children: Vec<u32>,
    /// (switch value, the children it plays).
    pub assignments: Vec<(u32, Vec<u32>)>,
    pub child_params: Vec<SwitchChildParams>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SwitchChildParams {
    pub node_id: u32,
    pub bits_0: u8,
    pub bits_1: u8,
    pub fade_out_time: f32,
    pub fade_in_time: f32,
}

/// Kind 7: groups children to share properties.
#[derive(Clone, Debug, PartialEq)]
pub struct ActorMixer {
    pub node: NodeBase,
    pub children: Vec<u32>,
}

/// Kind 9: plays all its children together, in layers.
#[derive(Clone, Debug, PartialEq)]
pub struct Blend {
    pub node: NodeBase,
    pub children: Vec<u32>,
    pub layers: Vec<Layer>,
    /// Not in [`Layout::V112`].
    pub continuous_validation: Option<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub id: u32,
    pub rtpcs: Vec<Rtpc>,
    pub crossfade_rtpc_id: u32,
    pub crossfade_rtpc_type: u8,
    /// (child, its crossfade curve: (from, to, interpolation)).
    pub associations: Vec<(u32, Vec<CurvePoint>)>,
    /// CA's two bytes per association (after the child's ID): not in [`Layout::V112`].
    pub association_custom: Option<Vec<[u8; 2]>>,
}

/// The parameters every sound, container and actor-mixer shares.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeBase {
    pub override_effects: u8,
    pub effects: Vec<EffectSlot>,
    /// Bypass bits of the effects; written only when there are effects.
    pub effects_bypass: u8,
    pub override_attachment: u8,
    pub override_bus_id: u32,
    /// The parent in the hierarchy (an actor-mixer or container), 0 for none.
    pub parent_id: u32,
    pub priority_bits: u8,
    /// (property, value): volume, pitch, low-pass... (docs/formats/wwise_bank.md lists the property IDs).
    pub props: Vec<(u8, f32)>,
    /// (property, min, max): randomised ranges.
    pub ranged_props: Vec<(u8, f32, f32)>,
    pub positioning: Positioning,
    pub aux_bits: u8,
    /// Present when the aux bits' bit 3 is set.
    pub aux_buses: Option<[u32; 4]>,
    pub advanced: AdvancedSettings,
    /// The properties states change: not in [`Layout::V112`]; the later layouts' state chunk counts are variable-length numbers
    /// (`Some` also marks such a layout when empty).
    pub state_props: Option<Vec<StateProp>>,
    pub state_groups: Vec<StateGroupRef>,
    pub rtpcs: Vec<Rtpc>,
}

/// A property states change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StateProp {
    pub property: u32,
    pub accumulation: u8,
    /// Only in [`Layout::V129`].
    pub in_db: Option<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EffectSlot {
    pub index: u8,
    pub effect_id: u32,
    pub is_share_set: u8,
    pub rendered: u8,
}

/// 2D/3D positioning. The 3D block is present when bit 0 and bit 3 ([`Layout::V112`]) or 4 (later) are set; its path block
/// when the 3D bits' low two bits are not 1 (V112), or their bit 4 (V126) or 6 (V129) is not set.
#[derive(Clone, Debug, PartialEq)]
pub struct Positioning {
    pub bits: u8,
    pub three_d: Option<Positioning3d>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Positioning3d {
    pub bits: u8,
    pub attenuation_id: u32,
    pub path: Option<Path>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Path {
    pub mode: u8,
    pub transition_time: i32,
    /// (x, y, z, duration).
    pub vertices: Vec<(f32, f32, f32, i32)>,
    /// (first vertex, vertex count) per playlist item, then a random range (x, y, z) per item.
    pub items: Vec<(u32, u32)>,
    pub ranges: Vec<(f32, f32, f32)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdvancedSettings {
    pub bits: u8,
    pub virtual_queue_behavior: u8,
    pub max_instances: u16,
    pub below_threshold_behavior: u8,
    pub hdr_bits: u8,
}

/// A state group the node reacts to: (state, the state's property object) pairs.
#[derive(Clone, Debug, PartialEq)]
pub struct StateGroupRef {
    pub group_id: u32,
    pub sync_type: u8,
    pub states: Vec<(u32, u32)>,
}

/// A game parameter driving a property along a curve.
#[derive(Clone, Debug, PartialEq)]
pub struct Rtpc {
    pub rtpc_id: u32,
    pub rtpc_type: u8,
    pub accumulation: u8,
    /// A u8 in [`Layout::V112`], a variable-length number later (read only below 128, where both are one byte).
    pub param_id: u8,
    pub curve_id: u32,
    pub scaling: u8,
    pub points: Vec<CurvePoint>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurvePoint {
    pub from: f32,
    pub to: f32,
    pub interpolation: u32,
}

/// The object layouts typed, by the Wwise that wrote the bank.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// Wwise 2014.1, bank version 112: Attila, Rome 2's patch banks.
    V112,
    /// CA's bank version 126 (`0x8000007E`): Wwise 2017.1's layout (bank version 125) with CA's own fields (in blend layers'
    /// associations, music transition rules and segments). Thrones of Britannia.
    V126,
    /// CA's bank version 129 (`0x80000081`): Wwise 2017.2's layout with CA's own fields of V126. Three Kingdoms.
    V129,
}

impl Layout {
    /// The layout of a bank version (CA's custom versions have the high bit set); `None` for a version not typed.
    pub fn of(bank_version: u32) -> Option<Self> {
        match bank_version {
            112 => Some(Self::V112),
            0x8000_007E => Some(Self::V126),
            0x8000_0081 => Some(Self::V129),
            _ => None,
        }
    }

    /// An action's delay and fade-time property IDs, and whether their values are milliseconds as i32 bits (else seconds as f32):
    /// V112 0x0E and 0x0F in seconds; V126 0x0F and 0x10 in milliseconds (Thrones' banks: delays 50 to 25,000, fades 100 to 6,000),
    /// and V129 the same.
    pub fn action_time_props(self) -> (u8, u8, bool) {
        match self {
            Self::V112 => (0x0E, 0x0F, false),
            Self::V126 | Self::V129 => (0x0F, 0x10, true),
        }
    }

    /// The stream type of a source that plays a loose file: 2 in V112 and V126, 1 in V129, whose 2 is prefetched and then streamed.
    pub fn streamed_type(self) -> u8 {
        match self {
            Self::V112 | Self::V126 => 2,
            Self::V129 => 1,
        }
    }

    /// The kind whose reading an object of this layout has: Wwise renumbered the kinds after 15 by version 129 (`bank::kind_name_in`).
    /// `None` for a kind not typed.
    fn typed_kind(self, kind: u8) -> Option<u8> {
        match (self, kind) {
            (Self::V129, 16) => Some(18),
            (Self::V129, 17) => Some(19),
            (Self::V129, 18) => Some(20),
            (Self::V129, 19..) => None,
            _ => Some(kind),
        }
    }
}

/// Reads an object's body (after its ID) of a bank of the given version. `None`: the version or the kind is not typed (yet).
pub fn parse(bank_version: u32, kind: u8, body: &[u8]) -> Option<Result<Object>> {
    let l = Layout::of(bank_version)?;
    let mut r = Reader::new(body);
    let object = match l.typed_kind(kind)? {
        1 => read_state(&mut r, l).map(Object::State),
        2 => read_sound(&mut r, l).map(Object::Sound),
        3 => read_action(&mut r).map(Object::Action),
        4 => read_event(&mut r, l).map(Object::Event),
        5 => read_random_sequence(&mut r, l).map(Object::RandomSequence),
        6 => read_switch(&mut r, l).map(Object::Switch),
        7 => read_actor_mixer(&mut r, l).map(Object::ActorMixer),
        9 => read_blend(&mut r, l).map(Object::Blend),
        k @ (8 | 20) => read_bus(&mut r, k == 20, l).map(Object::Bus),
        14 => read_attenuation(&mut r, l).map(Object::Attenuation),
        15 => read_dialogue_event(&mut r, l).map(Object::DialogueEvent),
        k @ (18 | 19) => read_effect(&mut r, k == 18, l).map(Object::Effect),
        10 => music::read_segment(&mut r, l).map(Object::MusicSegment),
        11 => music::read_track(&mut r, l).map(Object::MusicTrack),
        12 => music::read_switch(&mut r, l).map(Object::MusicSwitch),
        13 => music::read_playlist(&mut r, l).map(Object::MusicPlaylist),
        _ => return None,
    };

    Some(
        object.and_then(
            |o| {
                if r.left() == 0 { Ok(o) } else { Err(FormatError::Invalid(format!("{} bytes left after the object", r.left()))) }
            },
        ),
    )
}

impl Object {
    /// The hierarchy kind this object is written as, in the numbering of versions 112 and 126 ([`Layout::V129`]'s differs after 15); a
    /// bank keeps each object's own.
    pub fn kind(&self) -> u8 {
        match self {
            Object::State(_) => 1,
            Object::Sound(_) => 2,
            Object::Action(_) => 3,
            Object::Event(_) => 4,
            Object::RandomSequence(_) => 5,
            Object::Switch(_) => 6,
            Object::ActorMixer(_) => 7,
            Object::Blend(_) => 9,
            Object::Bus(b) => {
                if b.aux {
                    20
                } else {
                    8
                }
            }
            Object::Attenuation(_) => 14,
            Object::DialogueEvent(_) => 15,
            Object::MusicSegment(_) => 10,
            Object::MusicTrack(_) => 11,
            Object::MusicSwitch(_) => 12,
            Object::MusicPlaylist(_) => 13,
            Object::Effect(e) => {
                if e.share_set {
                    18
                } else {
                    19
                }
            }
        }
    }

    /// The node parameters, for the kinds that have them.
    pub fn node(&self) -> Option<&NodeBase> {
        match self {
            Object::Sound(o) => Some(&o.node),
            Object::RandomSequence(o) => Some(&o.node),
            Object::Switch(o) => Some(&o.node),
            Object::ActorMixer(o) => Some(&o.node),
            Object::Blend(o) => Some(&o.node),
            Object::MusicSegment(o) => Some(&o.base.node),
            Object::MusicTrack(o) => Some(&o.node),
            Object::MusicSwitch(o) => Some(&o.base.node),
            Object::MusicPlaylist(o) => Some(&o.base.node),
            _ => None,
        }
    }

    /// The object's children in the hierarchy (containers and actor-mixers).
    pub fn children(&self) -> &[u32] {
        match self {
            Object::RandomSequence(o) => &o.children,
            Object::Switch(o) => &o.children,
            Object::ActorMixer(o) => &o.children,
            Object::Blend(o) => &o.children,
            Object::MusicSegment(o) => &o.base.children,
            Object::MusicSwitch(o) => &o.base.children,
            Object::MusicPlaylist(o) => &o.base.children,
            _ => &[],
        }
    }

    /// Writes the body (after the ID).
    pub fn write(&self) -> Vec<u8> {
        let mut w = vec![];
        match self {
            Object::State(o) => write_state(&mut w, o),
            Object::Sound(o) => {
                write_source(&mut w, &o.source);
                write_node(&mut w, &o.node);
            }
            Object::Action(o) => {
                w.put_u16(o.action_type);
                w.put_u32(o.target_id);
                w.put_u8(o.target_is_bus);
                w.extend_from_slice(&o.params);
            }
            Object::Event(o) => match o.layout {
                Layout::V112 => put_ids32(&mut w, &o.actions),
                Layout::V126 | Layout::V129 => {
                    put_var(&mut w, o.actions.len() as u32);
                    o.actions.iter().for_each(|id| w.put_u32(*id));
                }
            },
            Object::RandomSequence(o) => {
                write_node(&mut w, &o.node);
                w.put_u16(o.loop_count);
                w.put_u16(o.loop_mod_min);
                w.put_u16(o.loop_mod_max);
                w.put_f32(o.transition_time);
                w.put_f32(o.transition_time_mod_min);
                w.put_f32(o.transition_time_mod_max);
                w.put_u16(o.avoid_repeat_count);
                w.put_u8(o.transition_mode);
                w.put_u8(o.random_mode);
                w.put_u8(o.mode);
                w.put_u8(o.bits);
                put_ids32(&mut w, &o.children);
                w.put_u16(o.playlist.len() as u16);
                for (id, weight) in &o.playlist {
                    w.put_u32(*id);
                    w.put_u32(*weight as u32);
                }
            }
            Object::Switch(o) => {
                write_node(&mut w, &o.node);
                w.put_u8(o.group_type);
                w.put_u32(o.group_id);
                w.put_u32(o.default_switch);
                w.put_u8(o.continuous_validation);
                put_ids32(&mut w, &o.children);
                w.put_u32(o.assignments.len() as u32);
                for (switch, nodes) in &o.assignments {
                    w.put_u32(*switch);
                    put_ids32(&mut w, nodes);
                }
                w.put_u32(o.child_params.len() as u32);
                for p in &o.child_params {
                    w.put_u32(p.node_id);
                    w.put_u8(p.bits_0);
                    w.put_u8(p.bits_1);
                    w.put_f32(p.fade_out_time);
                    w.put_f32(p.fade_in_time);
                }
            }
            Object::ActorMixer(o) => {
                write_node(&mut w, &o.node);
                put_ids32(&mut w, &o.children);
            }
            Object::Blend(o) => {
                write_node(&mut w, &o.node);
                put_ids32(&mut w, &o.children);
                w.put_u32(o.layers.len() as u32);
                for l in &o.layers {
                    w.put_u32(l.id);
                    w.put_u16(l.rtpcs.len() as u16);
                    l.rtpcs.iter().for_each(|rtpc| write_rtpc(&mut w, rtpc));
                    w.put_u32(l.crossfade_rtpc_id);
                    w.put_u8(l.crossfade_rtpc_type);
                    w.put_u32(l.associations.len() as u32);
                    for (i, (child, points)) in l.associations.iter().enumerate() {
                        w.put_u32(*child);
                        if let Some(custom) = &l.association_custom {
                            w.extend_from_slice(&custom.get(i).copied().unwrap_or_default());
                        }
                        w.put_u32(points.len() as u32);
                        points.iter().for_each(|p| put_point(&mut w, p));
                    }
                }
                if let Some(v) = o.continuous_validation {
                    w.put_u8(v);
                }
            }
            Object::Bus(o) => write_bus(&mut w, o),
            Object::Attenuation(o) => {
                w.put_u8(o.cone_enabled);
                if let Some(cone) = o.cone {
                    cone.iter().for_each(|v| w.put_f32(*v));
                }
                w.extend_from_slice(&o.curve_to_use);
                w.put_u8(o.curves.len() as u8);
                for (scaling, points) in &o.curves {
                    w.put_u8(*scaling);
                    w.put_u16(points.len() as u16);
                    points.iter().for_each(|p| put_point(&mut w, p));
                }
                if let Some(rtpcs) = &o.rtpcs {
                    put_rtpcs(&mut w, rtpcs);
                }
            }
            Object::DialogueEvent(o) => {
                w.put_u8(o.probability);
                write_tree(&mut w, &o.arguments, o.mode, &o.nodes);
                if let Some((props, ranged)) = &o.props {
                    put_props(&mut w, props);
                    put_ranged(&mut w, ranged);
                }
            }
            Object::MusicSegment(o) => music::write_segment(&mut w, o),
            Object::MusicTrack(o) => music::write_track(&mut w, o),
            Object::MusicSwitch(o) => music::write_switch(&mut w, o),
            Object::MusicPlaylist(o) => music::write_playlist(&mut w, o),
            Object::Effect(o) => {
                w.put_u32(o.plugin_id);
                w.put_u32(o.params.len() as u32);
                w.extend_from_slice(&o.params);
                w.put_u8(o.media.len() as u8);
                for (index, source) in &o.media {
                    w.put_u8(*index);
                    w.put_u32(*source);
                }
                if let Some(rtpcs) = &o.rtpcs {
                    put_rtpcs(&mut w, rtpcs);
                }
                if let Some(flags) = o.rtpc_init_flags {
                    w.put_u16(flags);
                }
                if let Some((unused, values)) = &o.init {
                    w.extend_from_slice(unused);
                    w.put_u16(values.len() as u16);
                    for (param, value) in values {
                        put_var(&mut w, *param);
                        w.put_f32(*value);
                    }
                }
                if let Some(s) = &o.states_and_init {
                    put_state_chunk(&mut w, Some(&s.state_props), &s.state_groups);
                    w.put_u16(s.init.len() as u16);
                    for (param, accumulation, value) in &s.init {
                        put_var(&mut w, *param);
                        w.put_u8(*accumulation);
                        w.put_f32(*value);
                    }
                }
            }
        }

        w
    }
}

/// The paths of a decision tree (dialogue events, music switches) of `depth` levels: (keys, the leaf's value).
/// The node a path ends at (its leaf, at `depth` keys), if the tree has that path.
pub fn tree_leaf(depth: usize, nodes: &[TreeNode], keys: &[u32]) -> Option<usize> {
    if keys.len() != depth {
        return None;
    }
    let mut i = 0;
    for key in keys {
        let n = nodes.get(i)?;
        let (first, count) = ((n.value & 0xFFFF) as usize, (n.value >> 16) as usize);
        i = (first..first + count).find(|c| nodes.get(*c).is_some_and(|x| x.key == *key))?;
    }
    Some(i)
}

/// Every node's path but the root's: (keys, value) with a leaf's value (what plays, 0 for nothing), and branches without children
/// (shorter paths, value 0): what [`tree_from_paths`] needs to lay a tree out again as it was.
pub fn tree_all_paths(depth: usize, nodes: &[TreeNode]) -> Vec<(Vec<u32>, u32)> {
    let mut out = vec![];
    let mut stack = vec![(0usize, vec![])];
    while let Some((i, keys)) = stack.pop() {
        let Some(n) = nodes.get(i) else { continue };
        let leaf = keys.len() == depth;
        let (first, count) = ((n.value & 0xFFFF) as usize, (n.value >> 16) as usize);
        if leaf || (count == 0 && !keys.is_empty()) {
            out.push((keys, if leaf { n.value } else { 0 }));
            continue;
        }
        for c in (first..first + count).rev() {
            if let Some(child) = nodes.get(c) {
                let mut k = keys.clone();
                k.push(child.key);
                stack.push((c, k));
            }
        }
    }
    out
}

/// A decision tree made from its paths ([`tree_all_paths`]; a leaf's value is what plays), laid out as Wwise does: the root, a
/// node's children together (sorted by key: the engine searches them by key), each child's own block before the next sibling's; a
/// node's weight and probability kept from `old` where it had the same path, else 50 and 100. Every tree of Attila's banks comes
/// out byte for byte (gate `audio_formats_check`).
pub fn tree_from_paths(depth: usize, paths: &[(Vec<u32>, u32)], old: &[TreeNode]) -> Vec<TreeNode> {
    use std::collections::BTreeMap;
    // The old tree's nodes by path, for their weights.
    let mut kept: std::collections::HashMap<Vec<u32>, (u16, u16)> = std::collections::HashMap::new();
    let mut stack = vec![(0usize, vec![])];
    while let Some((i, keys)) = stack.pop() {
        let Some(n) = old.get(i) else { continue };
        kept.insert(keys.clone(), (n.weight, n.probability));
        if keys.len() < depth {
            let (first, count) = ((n.value & 0xFFFF) as usize, (n.value >> 16) as usize);
            for c in first..first + count {
                if let Some(child) = old.get(c) {
                    let mut k = keys.clone();
                    k.push(child.key);
                    stack.push((c, k));
                }
            }
        }
    }
    let weights = |keys: &[u32]| kept.get(keys).copied().unwrap_or((50, 100));

    // A node's children together, then each child's own block before the next sibling's (as the game's trees are).
    fn place(
        node: usize,
        prefix: &[u32],
        depth: usize,
        paths: &[(Vec<u32>, u32)],
        weights: &dyn Fn(&[u32]) -> (u16, u16),
        nodes: &mut Vec<TreeNode>,
    ) {
        let d = prefix.len();
        if d == depth {
            return;
        }
        let children: BTreeMap<u32, ()> = paths.iter().filter(|(k, _)| k.len() > d && k[..d] == *prefix).map(|(k, _)| (k[d], ())).collect();
        let first = nodes.len();
        for key in children.keys() {
            let mut keys = prefix.to_vec();
            keys.push(*key);
            let (weight, probability) = weights(&keys);
            let value = if d + 1 == depth { paths.iter().find(|(k, _)| *k == keys).map_or(0, |(_, v)| *v) } else { 0 };
            nodes.push(TreeNode { key: *key, value, weight, probability });
        }
        // A branch without children keeps its first index at the end of the nodes placed so far (as the game's do).
        nodes[node].value = ((children.len() as u32) << 16) | first as u32;
        for (k, key) in children.keys().enumerate() {
            let mut keys = prefix.to_vec();
            keys.push(*key);
            place(first + k, &keys, depth, paths, weights, nodes);
        }
    }
    let mut nodes = vec![{
        let (weight, probability) = weights(&[]);
        TreeNode { key: old.first().map_or(0, |n| n.key), value: 0, weight, probability }
    }];
    place(0, &[], depth, paths, &weights, &mut nodes);
    nodes
}

pub fn tree_paths(depth: usize, nodes: &[TreeNode]) -> Vec<(Vec<u32>, u32)> {
    let mut out = vec![];
    let mut stack = vec![(0usize, vec![])];
    while let Some((i, keys)) = stack.pop() {
        let Some(n) = nodes.get(i) else { continue };
        if keys.len() == depth {
            if n.value != 0 {
                out.push((keys, n.value));
            }
            continue;
        }
        let (first, count) = ((n.value & 0xFFFF) as usize, (n.value >> 16) as usize);
        for c in (first..first + count).rev() {
            if let Some(child) = nodes.get(c) {
                let mut k = keys.clone();
                k.push(child.key);
                stack.push((c, k));
            }
        }
    }
    out
}

impl DialogueEvent {
    /// Every path of the tree to a leaf: the keys (state or switch IDs, one per argument; 0 for "any") and the audio node played.
    pub fn paths(&self) -> Vec<(Vec<u32>, u32)> {
        tree_paths(self.arguments.len(), &self.nodes)
    }

    /// The audio nodes the tree's leaves play (the nodes at the tree's full depth), in tree order, without repeats.
    pub fn leaves(&self) -> Vec<u32> {
        let mut out = vec![];
        let mut level = vec![0usize];
        for _ in 0..self.arguments.len() {
            let mut next = vec![];
            for &i in &level {
                let Some(n) = self.nodes.get(i) else { continue };
                let (first, count) = ((n.value & 0xFFFF) as usize, (n.value >> 16) as usize);
                next.extend(first..first + count);
            }
            level = next;
        }

        for i in level {
            if let Some(n) = self.nodes.get(i)
                && n.value != 0
                && !out.contains(&n.value)
            {
                out.push(n.value);
            }
        }

        out
    }
}

// ---------------------------------------------------------------------------------------------------------------- readers

fn ids32(r: &mut Reader) -> Result<Vec<u32>> {
    let n = r.count(4)?;
    (0..n).map(|_| r.u32()).collect()
}

fn put_ids32(w: &mut Vec<u8>, ids: &[u32]) {
    w.put_u32(ids.len() as u32);
    ids.iter().for_each(|id| w.put_u32(*id));
}

/// A variable-length number: 7 bits a byte, most significant first, the high bit set on every byte but the last.
fn read_var(r: &mut Reader) -> Result<u32> {
    let mut v = 0u32;
    for _ in 0..5 {
        let b = r.u8()?;
        v = (v << 7) | u32::from(b & 0x7F);
        if b & 0x80 == 0 {
            return Ok(v);
        }
    }

    Err(FormatError::Invalid(format!("a variable-length number longer than 5 bytes at byte {}", r.pos())))
}

/// A variable-length count of items each at least `min_item` bytes long, checked against what is left.
fn var_count(r: &mut Reader, min_item: usize) -> Result<usize> {
    let n = read_var(r)? as usize;
    if n.saturating_mul(min_item) > r.left() {
        return Err(FormatError::Invalid(format!("a count of {n} at byte {} is more than the object holds", r.pos())));
    }

    Ok(n)
}

fn put_var(w: &mut Vec<u8>, v: u32) {
    let mut groups = vec![(v & 0x7F) as u8];
    let mut rest = v >> 7;
    while rest > 0 {
        groups.push((rest & 0x7F) as u8 | 0x80);
        rest >>= 7;
    }
    w.extend(groups.iter().rev());
}

fn read_ranged(r: &mut Reader) -> Result<Vec<(u8, f32, f32)>> {
    let n = r.u8()? as usize;
    let ids = r.take(n)?.to_vec();
    ids.into_iter().map(|id| Ok((id, r.f32()?, r.f32()?))).collect()
}

fn put_ranged(w: &mut Vec<u8>, ranged: &[(u8, f32, f32)]) {
    w.put_u8(ranged.len() as u8);
    ranged.iter().for_each(|(id, _, _)| w.put_u8(*id));
    for (_, min, max) in ranged {
        w.put_f32(*min);
        w.put_f32(*max);
    }
}

fn read_props(r: &mut Reader) -> Result<Vec<(u8, f32)>> {
    let n = r.u8()? as usize;
    let ids = r.take(n)?.to_vec();
    ids.into_iter().map(|id| Ok((id, r.f32()?))).collect()
}

fn put_props(w: &mut Vec<u8>, props: &[(u8, f32)]) {
    w.put_u8(props.len() as u8);
    props.iter().for_each(|(id, _)| w.put_u8(*id));
    props.iter().for_each(|(_, v)| w.put_f32(*v));
}

fn read_state(r: &mut Reader, l: Layout) -> Result<State> {
    let props = match l {
        Layout::V112 | Layout::V126 => read_props(r)?,
        Layout::V129 => {
            let n = r.u16()? as usize;
            let ids = (0..n).map(|_| r.u16()).collect::<Result<Vec<_>>>()?;
            let narrow = |id| u8::try_from(id).map_err(|_| FormatError::Invalid(format!("a state's property ID of {id} (not typed)")));
            ids.into_iter().map(|id| Ok((narrow(id)?, r.f32()?))).collect::<Result<_>>()?
        }
    };
    Ok(State { props, layout: l })
}

fn write_state(w: &mut Vec<u8>, s: &State) {
    match s.layout {
        Layout::V112 | Layout::V126 => put_props(w, &s.props),
        Layout::V129 => {
            w.put_u16(s.props.len() as u16);
            s.props.iter().for_each(|(id, _)| w.put_u16(u16::from(*id)));
            s.props.iter().for_each(|(_, v)| w.put_f32(*v));
        }
    }
}

fn read_point(r: &mut Reader) -> Result<CurvePoint> {
    Ok(CurvePoint { from: r.f32()?, to: r.f32()?, interpolation: r.u32()? })
}

fn put_point(w: &mut Vec<u8>, p: &CurvePoint) {
    w.put_f32(p.from);
    w.put_f32(p.to);
    w.put_u32(p.interpolation);
}

fn read_rtpc(r: &mut Reader, l: Layout) -> Result<Rtpc> {
    let (rtpc_id, rtpc_type, accumulation) = (r.u32()?, r.u8()?, r.u8()?);
    let param_id = match l {
        Layout::V112 => r.u8()?,
        Layout::V126 | Layout::V129 => u8::try_from(read_var(r)?)
            .ok()
            .filter(|p| *p < 0x80)
            .ok_or_else(|| FormatError::Invalid("an RTPC parameter ID of 128 or more (not typed)".into()))?,
    };
    let (curve_id, scaling) = (r.u32()?, r.u8()?);
    let n = r.u16()? as usize;
    let points = (0..n).map(|_| read_point(r)).collect::<Result<_>>()?;
    Ok(Rtpc { rtpc_id, rtpc_type, accumulation, param_id, curve_id, scaling, points })
}

fn write_rtpc(w: &mut Vec<u8>, rtpc: &Rtpc) {
    w.put_u32(rtpc.rtpc_id);
    w.put_u8(rtpc.rtpc_type);
    w.put_u8(rtpc.accumulation);
    w.put_u8(rtpc.param_id);
    w.put_u32(rtpc.curve_id);
    w.put_u8(rtpc.scaling);
    w.put_u16(rtpc.points.len() as u16);
    rtpc.points.iter().for_each(|p| put_point(w, p));
}

fn read_positioning(r: &mut Reader, l: Layout) -> Result<Positioning> {
    let bits = r.u8()?;
    let has_3d = match l {
        Layout::V112 => (bits >> 3) & 1 == 1,
        Layout::V126 | Layout::V129 => (bits >> 4) & 1 == 1,
    };
    let three_d = if bits & 1 == 1 && has_3d {
        let bits_3d = r.u8()?;
        let attenuation_id = r.u32()?;
        let has_path = match l {
            Layout::V112 => bits_3d & 3 != 1,
            Layout::V126 => (bits_3d >> 4) & 1 != 1,
            Layout::V129 => (bits_3d >> 6) & 1 != 1,
        };
        let path = if has_path {
            let mode = r.u8()?;
            let transition_time = r.u32()? as i32;
            let n = r.count(16)?;
            let vertices = (0..n).map(|_| Ok((r.f32()?, r.f32()?, r.f32()?, r.u32()? as i32))).collect::<Result<_>>()?;
            let n = r.count(20)?;
            let items = (0..n).map(|_| Ok((r.u32()?, r.u32()?))).collect::<Result<_>>()?;
            let ranges = (0..n).map(|_| Ok((r.f32()?, r.f32()?, r.f32()?))).collect::<Result<_>>()?;
            Some(Path { mode, transition_time, vertices, items, ranges })
        } else {
            None
        };
        Some(Positioning3d { bits: bits_3d, attenuation_id, path })
    } else {
        None
    };

    Ok(Positioning { bits, three_d })
}

fn write_positioning(w: &mut Vec<u8>, p: &Positioning) {
    w.put_u8(p.bits);
    if let Some(t) = &p.three_d {
        w.put_u8(t.bits);
        w.put_u32(t.attenuation_id);
        if let Some(path) = &t.path {
            w.put_u8(path.mode);
            w.put_u32(path.transition_time as u32);
            w.put_u32(path.vertices.len() as u32);
            for (x, y, z, d) in &path.vertices {
                w.put_f32(*x);
                w.put_f32(*y);
                w.put_f32(*z);
                w.put_u32(*d as u32);
            }
            w.put_u32(path.items.len() as u32);
            for (first, count) in &path.items {
                w.put_u32(*first);
                w.put_u32(*count);
            }
            for (x, y, z) in &path.ranges {
                w.put_f32(*x);
                w.put_f32(*y);
                w.put_f32(*z);
            }
        }
    }
}

fn read_node(r: &mut Reader, l: Layout) -> Result<NodeBase> {
    let override_effects = r.u8()?;
    let n_fx = r.u8()? as usize;
    let mut effects_bypass = 0;
    let mut effects = vec![];
    if n_fx > 0 {
        effects_bypass = r.u8()?;
        for _ in 0..n_fx {
            effects.push(EffectSlot { index: r.u8()?, effect_id: r.u32()?, is_share_set: r.u8()?, rendered: r.u8()? });
        }
    }

    let (override_attachment, override_bus_id, parent_id, priority_bits) = (r.u8()?, r.u32()?, r.u32()?, r.u8()?);
    let props = read_props(r)?;
    let ranged_props = read_ranged(r)?;
    let positioning = read_positioning(r, l)?;
    let aux_bits = r.u8()?;
    let aux_buses = if (aux_bits >> 3) & 1 == 1 { Some([r.u32()?, r.u32()?, r.u32()?, r.u32()?]) } else { None };
    let advanced = AdvancedSettings {
        bits: r.u8()?,
        virtual_queue_behavior: r.u8()?,
        max_instances: r.u16()?,
        below_threshold_behavior: r.u8()?,
        hdr_bits: r.u8()?,
    };
    let (state_props, state_groups) = read_state_chunk(r, l)?;
    let rtpcs = read_rtpcs(r, l)?;
    Ok(NodeBase {
        override_effects,
        effects,
        effects_bypass,
        override_attachment,
        override_bus_id,
        parent_id,
        priority_bits,
        props,
        ranged_props,
        positioning,
        aux_bits,
        aux_buses,
        advanced,
        state_props,
        state_groups,
        rtpcs,
    })
}

fn write_node(w: &mut Vec<u8>, n: &NodeBase) {
    w.put_u8(n.override_effects);
    w.put_u8(n.effects.len() as u8);
    if !n.effects.is_empty() {
        w.put_u8(n.effects_bypass);
        for e in &n.effects {
            w.put_u8(e.index);
            w.put_u32(e.effect_id);
            w.put_u8(e.is_share_set);
            w.put_u8(e.rendered);
        }
    }

    w.put_u8(n.override_attachment);
    w.put_u32(n.override_bus_id);
    w.put_u32(n.parent_id);
    w.put_u8(n.priority_bits);
    put_props(w, &n.props);
    put_ranged(w, &n.ranged_props);

    write_positioning(w, &n.positioning);
    w.put_u8(n.aux_bits);
    if let Some(buses) = n.aux_buses {
        buses.iter().for_each(|b| w.put_u32(*b));
    }

    let a = &n.advanced;
    w.put_u8(a.bits);
    w.put_u8(a.virtual_queue_behavior);
    w.put_u16(a.max_instances);
    w.put_u8(a.below_threshold_behavior);
    w.put_u8(a.hdr_bits);
    put_state_chunk(w, n.state_props.as_deref(), &n.state_groups);
    put_rtpcs(w, &n.rtpcs);
}

fn read_source(r: &mut Reader, l: Layout) -> Result<Source> {
    let (plugin_id, stream_type, source_id) = (r.u32()?, r.u8()?, r.u32()?);
    let (file_id, file_offset) = match l {
        Layout::V112 => {
            let file_id = r.u32()?;
            (Some(file_id), if stream_type != 2 { Some(r.u32()?) } else { None })
        }
        Layout::V126 | Layout::V129 => (None, None),
    };
    let (in_memory_size, source_bits) = (r.u32()?, r.u8()?);
    let has_params = plugin_id & 0x0F == 2 || (plugin_id & 0x0F == 5 && l != Layout::V129);
    let plugin_params = if has_params {
        let n = r.u32()? as usize;
        Some(r.take(n)?.to_vec())
    } else {
        None
    };

    Ok(Source { plugin_id, stream_type, source_id, file_id, file_offset, in_memory_size, source_bits, plugin_params, layout: l })
}

fn write_source(w: &mut Vec<u8>, s: &Source) {
    w.put_u32(s.plugin_id);
    w.put_u8(s.stream_type);
    w.put_u32(s.source_id);
    if let Some(file_id) = s.file_id {
        w.put_u32(file_id);
    }
    if let Some(offset) = s.file_offset {
        w.put_u32(offset);
    }

    w.put_u32(s.in_memory_size);
    w.put_u8(s.source_bits);
    if let Some(params) = &s.plugin_params {
        w.put_u32(params.len() as u32);
        w.extend_from_slice(params);
    }
}

fn read_sound(r: &mut Reader, l: Layout) -> Result<Sound> {
    Ok(Sound { source: read_source(r, l)?, node: read_node(r, l)? })
}

impl Source {
    /// Points the source at a streamed loose file of media `media` (`<audio folder>/<media>.wem`), in the source's own layout.
    pub fn stream_loose(&mut self, media: u32) {
        self.source_id = media;
        self.stream_type = self.layout.streamed_type();
        if self.file_id.is_some() {
            self.file_id = Some(media);
        }
        self.file_offset = None;
        self.in_memory_size = 0;
    }
}

fn read_event(r: &mut Reader, l: Layout) -> Result<Event> {
    let actions = match l {
        Layout::V112 => ids32(r)?,
        Layout::V126 | Layout::V129 => {
            let n = var_count(r, 4)?;
            (0..n).map(|_| r.u32()).collect::<Result<_>>()?
        }
    };
    Ok(Event { actions, layout: l })
}

/// An action's parameters read field by field (Wwise 2014): its properties (delay 0x0E, fade time 0x0F... as a node's), ranged
/// modifiers (property, min, max), then by type: Play its fade curve and bank, Set State / Set Switch the group and value, the
/// others kept as bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct ActionParts {
    pub props: Vec<(u8, f32)>,
    pub ranged: Vec<(u8, f32, f32)>,
    pub specific: ActionSpecific,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ActionSpecific {
    Play { fade_curve: u8, bank_id: u32 },
    SetState { group: u32, value: u32 },
    SetSwitch { group: u32, value: u32 },
    Other(Vec<u8>),
}

impl Action {
    /// The parameters read field by field; None when they do not read as Wwise 2014's (kept as bytes then).
    pub fn parts(&self) -> Option<ActionParts> {
        let mut r = Reader::new(&self.params);
        let props = read_props(&mut r).ok()?;
        let n = r.u8().ok()? as usize;
        let ids = r.take(n).ok()?.to_vec();
        let ranged = ids.into_iter().map(|id| Some((id, r.f32().ok()?, r.f32().ok()?))).collect::<Option<Vec<_>>>()?;
        let rest = r.rest();
        let word = |at: usize| rest.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let specific = match (self.action_type >> 8, rest.len()) {
            (0x04, 5) => ActionSpecific::Play { fade_curve: rest[0], bank_id: word(1)? },
            (0x12, 8) => ActionSpecific::SetState { group: word(0)?, value: word(4)? },
            (0x19, 8) => ActionSpecific::SetSwitch { group: word(0)?, value: word(4)? },
            _ => ActionSpecific::Other(rest.to_vec()),
        };
        let parts = ActionParts { props, ranged, specific };
        // Only a reading that writes back the same bytes counts.
        (Self::encode_parts(&parts) == self.params).then_some(parts)
    }

    pub fn set_parts(&mut self, parts: &ActionParts) {
        self.params = Self::encode_parts(parts);
    }

    fn encode_parts(parts: &ActionParts) -> Vec<u8> {
        let mut w = vec![];
        put_props(&mut w, &parts.props);
        w.put_u8(parts.ranged.len() as u8);
        parts.ranged.iter().for_each(|(id, _, _)| w.put_u8(*id));
        parts.ranged.iter().for_each(|(_, lo, hi)| {
            w.put_f32(*lo);
            w.put_f32(*hi);
        });
        match &parts.specific {
            ActionSpecific::Play { fade_curve, bank_id } => {
                w.put_u8(*fade_curve);
                w.put_u32(*bank_id);
            }
            ActionSpecific::SetState { group, value } | ActionSpecific::SetSwitch { group, value } => {
                w.put_u32(*group);
                w.put_u32(*value);
            }
            ActionSpecific::Other(bytes) => w.extend_from_slice(bytes),
        }
        w
    }
}

fn read_action(r: &mut Reader) -> Result<Action> {
    Ok(Action { action_type: r.u16()?, target_id: r.u32()?, target_is_bus: r.u8()?, params: r.rest().to_vec() })
}

fn read_random_sequence(r: &mut Reader, l: Layout) -> Result<RandomSequence> {
    let node = read_node(r, l)?;
    let (loop_count, loop_mod_min, loop_mod_max) = (r.u16()?, r.u16()?, r.u16()?);
    let (transition_time, transition_time_mod_min, transition_time_mod_max) = (r.f32()?, r.f32()?, r.f32()?);
    let avoid_repeat_count = r.u16()?;
    let (transition_mode, random_mode, mode, bits) = (r.u8()?, r.u8()?, r.u8()?, r.u8()?);
    let children = ids32(r)?;
    let n = r.u16()? as usize;
    let playlist = (0..n).map(|_| Ok((r.u32()?, r.u32()? as i32))).collect::<Result<_>>()?;
    Ok(RandomSequence {
        node,
        loop_count,
        loop_mod_min,
        loop_mod_max,
        transition_time,
        transition_time_mod_min,
        transition_time_mod_max,
        avoid_repeat_count,
        transition_mode,
        random_mode,
        mode,
        bits,
        children,
        playlist,
    })
}

fn read_switch(r: &mut Reader, l: Layout) -> Result<Switch> {
    let node = read_node(r, l)?;
    let (group_type, group_id, default_switch, continuous_validation) = (r.u8()?, r.u32()?, r.u32()?, r.u8()?);
    let children = ids32(r)?;
    let n = r.count(8)?;
    let assignments = (0..n).map(|_| Ok((r.u32()?, ids32(r)?))).collect::<Result<_>>()?;
    let n = r.count(14)?;
    let child_params = (0..n)
        .map(|_| {
            Ok(SwitchChildParams { node_id: r.u32()?, bits_0: r.u8()?, bits_1: r.u8()?, fade_out_time: r.f32()?, fade_in_time: r.f32()? })
        })
        .collect::<Result<_>>()?;
    Ok(Switch { node, group_type, group_id, default_switch, continuous_validation, children, assignments, child_params })
}

fn read_actor_mixer(r: &mut Reader, l: Layout) -> Result<ActorMixer> {
    Ok(ActorMixer { node: read_node(r, l)?, children: ids32(r)? })
}

fn read_blend(r: &mut Reader, l: Layout) -> Result<Blend> {
    let node = read_node(r, l)?;
    let children = ids32(r)?;
    let n = r.count(13)?;
    let layers = (0..n)
        .map(|_| {
            let id = r.u32()?;
            let count = r.u16()? as usize;
            let rtpcs = (0..count).map(|_| read_rtpc(r, l)).collect::<Result<_>>()?;
            let (crossfade_rtpc_id, crossfade_rtpc_type) = (r.u32()?, r.u8()?);
            let count = r.count(8)?;
            let mut custom = vec![];
            let associations = (0..count)
                .map(|_| {
                    let child = r.u32()?;
                    if l != Layout::V112 {
                        custom.push(r.array::<2>()?);
                    }
                    let points = r.count(12)?;
                    Ok((child, (0..points).map(|_| read_point(r)).collect::<Result<_>>()?))
                })
                .collect::<Result<_>>()?;
            let association_custom = (l != Layout::V112).then_some(custom);
            Ok(Layer { id, rtpcs, crossfade_rtpc_id, crossfade_rtpc_type, associations, association_custom })
        })
        .collect::<Result<_>>()?;
    let continuous_validation = if l != Layout::V112 { Some(r.u8()?) } else { None };
    Ok(Blend { node, children, layers, continuous_validation })
}

fn read_rtpcs(r: &mut Reader, l: Layout) -> Result<Vec<Rtpc>> {
    let n = r.u16()? as usize;
    (0..n).map(|_| read_rtpc(r, l)).collect()
}

fn put_rtpcs(w: &mut Vec<u8>, rtpcs: &[Rtpc]) {
    w.put_u16(rtpcs.len() as u16);
    rtpcs.iter().for_each(|rtpc| write_rtpc(w, rtpc));
}

/// The state chunk: [`Layout::V112`] u32 and u16 counts; later the state properties first, and variable-length counts.
fn read_state_chunk(r: &mut Reader, l: Layout) -> Result<(Option<Vec<StateProp>>, Vec<StateGroupRef>)> {
    let state_props = match l {
        Layout::V112 => None,
        Layout::V126 | Layout::V129 => {
            let n = var_count(r, 2)?;
            let prop = |_| -> Result<StateProp> {
                let (property, accumulation) = (read_var(r)?, r.u8()?);
                Ok(StateProp { property, accumulation, in_db: if l == Layout::V129 { Some(r.u8()?) } else { None } })
            };
            Some((0..n).map(prop).collect::<Result<_>>()?)
        }
    };
    let n = if l == Layout::V112 { r.count(7)? } else { var_count(r, 6)? };
    let groups = (0..n)
        .map(|_| {
            let (group_id, sync_type) = (r.u32()?, r.u8()?);
            let count = if l == Layout::V112 { r.u16()? as usize } else { var_count(r, 8)? };
            let states = (0..count).map(|_| Ok((r.u32()?, r.u32()?))).collect::<Result<_>>()?;
            Ok(StateGroupRef { group_id, sync_type, states })
        })
        .collect::<Result<_>>()?;
    Ok((state_props, groups))
}

/// Writes a state chunk in the layout `state_props` marks (`Some`: later than [`Layout::V112`]).
fn put_state_chunk(w: &mut Vec<u8>, state_props: Option<&[StateProp]>, groups: &[StateGroupRef]) {
    let v125 = state_props.is_some();
    if let Some(props) = state_props {
        put_var(w, props.len() as u32);
        for p in props {
            put_var(w, p.property);
            w.put_u8(p.accumulation);
            if let Some(in_db) = p.in_db {
                w.put_u8(in_db);
            }
        }
        put_var(w, groups.len() as u32);
    } else {
        w.put_u32(groups.len() as u32);
    }
    for g in groups {
        w.put_u32(g.group_id);
        w.put_u8(g.sync_type);
        if v125 {
            put_var(w, g.states.len() as u32);
        } else {
            w.put_u16(g.states.len() as u16);
        }
        for (state, props) in &g.states {
            w.put_u32(*state);
            w.put_u32(*props);
        }
    }
}

fn read_effect_slots(r: &mut Reader) -> Result<(Vec<EffectSlot>, u8)> {
    let n = r.u8()? as usize;
    if n == 0 {
        return Ok((vec![], 0));
    }

    let bypass = r.u8()?;
    let slots = (0..n)
        .map(|_| Ok(EffectSlot { index: r.u8()?, effect_id: r.u32()?, is_share_set: r.u8()?, rendered: r.u8()? }))
        .collect::<Result<_>>()?;
    Ok((slots, bypass))
}

fn put_effect_slots(w: &mut Vec<u8>, slots: &[EffectSlot], bypass: u8) {
    w.put_u8(slots.len() as u8);
    if !slots.is_empty() {
        w.put_u8(bypass);
        for e in slots {
            w.put_u8(e.index);
            w.put_u32(e.effect_id);
            w.put_u8(e.is_share_set);
            w.put_u8(e.rendered);
        }
    }
}

fn read_bus(r: &mut Reader, aux: bool, l: Layout) -> Result<Bus> {
    let parent_bus_id = r.u32()?;
    if r.left() == 0 {
        return Ok(Bus { aux, parent_bus_id, params: None });
    }

    let device_share_set = if l == Layout::V129 && parent_bus_id == 0 { Some(r.u32()?) } else { None };
    let props = read_props(r)?;
    let positioning = read_positioning(r, l)?;
    let aux_sends = match l {
        Layout::V112 => None,
        Layout::V126 | Layout::V129 => {
            let bits = r.u8()?;
            Some((bits, if (bits >> 3) & 1 == 1 { Some([r.u32()?, r.u32()?, r.u32()?, r.u32()?]) } else { None }))
        }
    };
    let reflections_aux_bus = match aux_sends {
        Some((bits, _)) if l == Layout::V129 && (bits >> 4) & 1 == 1 => Some(r.u32()?),
        _ => None,
    };
    let (advanced_bits, max_instances, channel_config, hdr_bits) = (r.u8()?, r.u16()?, r.u32()?, r.u8()?);
    let (recovery_time, max_duck_volume) = (r.u32()? as i32, r.f32()?);
    let n = r.count(18)?;
    let ducks = (0..n)
        .map(|_| {
            Ok(Duck {
                bus_id: r.u32()?,
                volume: r.f32()?,
                fade_out_time: r.u32()? as i32,
                fade_in_time: r.u32()? as i32,
                fade_curve: r.u8()?,
                target_prop: r.u8()?,
            })
        })
        .collect::<Result<_>>()?;
    let (effects, effects_bypass) = read_effect_slots(r)?;
    // V129: the first effect before the override byte.
    let (override_attachment, effect_0_id, effect_0_is_share_set) = if l == Layout::V129 {
        let (id, share_set) = (r.u32()?, r.u8()?);
        (r.u8()?, id, share_set)
    } else {
        (r.u8()?, r.u32()?, r.u8()?)
    };
    let rtpcs = read_rtpcs(r, l)?;
    let (state_props, state_groups) = read_state_chunk(r, l)?;
    let params = BusParams {
        layout: l,
        device_share_set,
        props,
        positioning,
        aux: aux_sends,
        reflections_aux_bus,
        advanced_bits,
        max_instances,
        channel_config,
        hdr_bits,
        recovery_time,
        max_duck_volume,
        ducks,
        effects,
        effects_bypass,
        override_attachment,
        effect_0_id,
        effect_0_is_share_set,
        rtpcs,
        state_props,
        state_groups,
    };
    Ok(Bus { aux, parent_bus_id, params: Some(params) })
}

fn write_bus(w: &mut Vec<u8>, b: &Bus) {
    w.put_u32(b.parent_bus_id);
    let Some(p) = &b.params else { return };
    if let Some(id) = p.device_share_set {
        w.put_u32(id);
    }
    put_props(w, &p.props);
    write_positioning(w, &p.positioning);
    if let Some((bits, buses)) = p.aux {
        w.put_u8(bits);
        buses.iter().flatten().chain(&p.reflections_aux_bus).for_each(|b| w.put_u32(*b));
    }
    w.put_u8(p.advanced_bits);
    w.put_u16(p.max_instances);
    w.put_u32(p.channel_config);
    w.put_u8(p.hdr_bits);
    w.put_u32(p.recovery_time as u32);
    w.put_f32(p.max_duck_volume);
    w.put_u32(p.ducks.len() as u32);
    for d in &p.ducks {
        w.put_u32(d.bus_id);
        w.put_f32(d.volume);
        w.put_u32(d.fade_out_time as u32);
        w.put_u32(d.fade_in_time as u32);
        w.put_u8(d.fade_curve);
        w.put_u8(d.target_prop);
    }
    put_effect_slots(w, &p.effects, p.effects_bypass);
    if p.layout == Layout::V129 {
        w.put_u32(p.effect_0_id);
        w.put_u8(p.effect_0_is_share_set);
        w.put_u8(p.override_attachment);
    } else {
        w.put_u8(p.override_attachment);
        w.put_u32(p.effect_0_id);
        w.put_u8(p.effect_0_is_share_set);
    }
    put_rtpcs(w, &p.rtpcs);
    put_state_chunk(w, p.state_props.as_deref(), &p.state_groups);
}

fn read_attenuation(r: &mut Reader, l: Layout) -> Result<Attenuation> {
    let cone_enabled = r.u8()?;
    let cone = if cone_enabled != 0 { Some([r.f32()?, r.f32()?, r.f32()?, r.f32()?, r.f32()?]) } else { None };
    let curve_to_use = r.array::<7>()?;
    let n = r.u8()? as usize;
    let curves = (0..n)
        .map(|_| {
            let scaling = r.u8()?;
            let count = r.u16()? as usize;
            Ok((scaling, (0..count).map(|_| read_point(r)).collect::<Result<_>>()?))
        })
        .collect::<Result<_>>()?;
    let rtpcs = if r.left() > 0 { Some(read_rtpcs(r, l)?) } else { None };
    Ok(Attenuation { cone_enabled, cone, curve_to_use, curves, rtpcs })
}

/// A decision tree (dialogue events, music switches): (arguments, mode, nodes).
type Tree = (Vec<(u32, u8)>, u8, Vec<TreeNode>);

fn read_tree(r: &mut Reader) -> Result<Tree> {
    let depth = r.count(5)?;
    let groups = (0..depth).map(|_| r.u32()).collect::<Result<Vec<_>>>()?;
    let kinds = (0..depth).map(|_| r.u8()).collect::<Result<Vec<_>>>()?;
    let tree_size = r.u32()? as usize;
    if !tree_size.is_multiple_of(12) {
        return Err(FormatError::Invalid(format!("a decision tree of {tree_size} bytes is not whole 12-byte nodes")));
    }

    let mode = r.u8()?;
    let nodes = (0..tree_size / 12)
        .map(|_| Ok(TreeNode { key: r.u32()?, value: r.u32()?, weight: r.u16()?, probability: r.u16()? }))
        .collect::<Result<_>>()?;
    Ok((groups.into_iter().zip(kinds).collect(), mode, nodes))
}

fn write_tree(w: &mut Vec<u8>, arguments: &[(u32, u8)], mode: u8, nodes: &[TreeNode]) {
    w.put_u32(arguments.len() as u32);
    arguments.iter().for_each(|(group, _)| w.put_u32(*group));
    arguments.iter().for_each(|(_, kind)| w.put_u8(*kind));
    w.put_u32(nodes.len() as u32 * 12);
    w.put_u8(mode);
    for n in nodes {
        w.put_u32(n.key);
        w.put_u32(n.value);
        w.put_u16(n.weight);
        w.put_u16(n.probability);
    }
}

fn read_dialogue_event(r: &mut Reader, l: Layout) -> Result<DialogueEvent> {
    let probability = r.u8()?;
    let (arguments, mode, nodes) = read_tree(r)?;
    let props = if l != Layout::V112 { Some((read_props(r)?, read_ranged(r)?)) } else { None };
    Ok(DialogueEvent { probability, arguments, mode, nodes, props })
}

fn read_effect(r: &mut Reader, share_set: bool, l: Layout) -> Result<Effect> {
    let plugin_id = r.u32()?;
    let size = r.u32()? as usize;
    let params = r.take(size)?.to_vec();
    let n = r.u8()? as usize;
    let media = (0..n).map(|_| Ok((r.u8()?, r.u32()?))).collect::<Result<_>>()?;
    let rtpcs = if r.left() > 0 { Some(read_rtpcs(r, l)?) } else { None };
    let (rtpc_init_flags, init) = match l {
        Layout::V112 => (if r.left() >= 2 { Some(r.u16()?) } else { None }, None),
        Layout::V126 if r.left() > 0 => {
            let unused = r.array::<2>()?;
            let n = r.u16()? as usize;
            let values = (0..n).map(|_| Ok((read_var(r)?, r.f32()?))).collect::<Result<_>>()?;
            (None, Some((unused, values)))
        }
        Layout::V126 | Layout::V129 => (None, None),
    };
    let states_and_init = if l == Layout::V129 {
        let (state_props, state_groups) = read_state_chunk(r, l)?;
        let n = r.u16()? as usize;
        let init = (0..n).map(|_| Ok((read_var(r)?, r.u8()?, r.f32()?))).collect::<Result<_>>()?;
        Some(EffectStates { state_props: state_props.unwrap_or_default(), state_groups, init })
    } else {
        None
    };
    Ok(Effect { share_set, plugin_id, params, media, rtpcs, rtpc_init_flags, init, states_and_init })
}
