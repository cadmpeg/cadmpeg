// SPDX-License-Identifier: Apache-2.0
//! Welds.

use cadmpeg_core::text::NonBlankString;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::ids::{FeatureId, WeldId};
use super::names::CodecName;
use super::options::NativeOptions;
use super::selection::OrderedSelection;
use crate::ids::{Identity, ProductDefinitionId};
use crate::scalar::FinitePoint3;
use crate::scalar::{Angle, Fraction, NonNegativeLength, PositiveLength, PositiveReal};

/// A weld between members of a scope: its joint, the weld on each side of the
/// joint, and what its symbol and its procedure state. A weld is no member of
/// a container; it stands on the current geometry of its scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct Weld {
    /// The weld's identity.
    pub id: WeldId,
    /// The product definition whose scope holds the weld.
    pub scope: ProductDefinitionId,
    /// The label the source shows for the weld in place of its number.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_name"
    )]
    pub name: Option<NonBlankString>,
    /// The weld's number in its scope.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_number"
    )]
    pub number: Option<u32>,
    /// The weld's place, from 0, in the welding sequence of its scope.
    /// `None` where the sequence does not list it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_position"
    )]
    pub position: Option<u32>,
    /// Whether the weld is kept without being made.
    pub suppressed: bool,
    /// What the weld joins or runs along, one entry per role.
    pub operands: Vec<WeldOperand>,
    /// The weld on the side of the joint that the symbol's arrow points to.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_arrow_side"
    )]
    pub arrow_side: Option<WeldSide>,
    /// The weld on the opposite side of the joint.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_other_side"
    )]
    pub other_side: Option<WeldSide>,
    /// The joint preparation and the root.
    pub preparation: WeldPreparation,
    /// How the weld runs along its joint.
    pub run: WeldRun,
    /// The number of passes of each layer, the root layer first. Empty
    /// where the source states none.
    pub passes: Vec<u32>,
    /// What the weld's symbol states besides its sizes.
    pub symbol: WeldSymbol,
    /// How the weld is made and examined.
    pub procedure: WeldProcedure,
    /// The features that hold a copy of one of the weld's beads as bodies.
    pub bodies: Vec<FeatureId>,
    /// Source options whose effect is not established.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub native_options: NativeOptions,
    /// Source options that select how the source computes or shows the
    /// result.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub source_settings: NativeOptions,
    /// The source's own reference to the record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_native_ref"
    )]
    pub native_ref: Option<Identity>,
}

arena_record!(Weld, DesignWeld, id);

/// What a weld's symbol states besides its sizes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New, Default)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct WeldSymbol {
    /// Whether it states a weld all around the joint.
    pub all_around: bool,
    /// Whether it states a weld made on site.
    pub field_weld: bool,
    /// The standard that the symbol follows.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_standard"
    )]
    pub standard: Option<NonBlankString>,
    /// The free text of the tail.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_tail"
    )]
    pub tail: Option<NonBlankString>,
}

/// What a weld takes in one role: picked geometry, points, or both.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct WeldOperand {
    /// The source's name for the role.
    pub role: CodecName,
    /// The picked faces, edges, and sketch entities.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_selection"
    )]
    pub selection: Option<OrderedSelection>,
    /// The stated points, in the coordinates of the scope's definition.
    pub points: Vec<FinitePoint3>,
}

/// The weld on one side of a joint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct WeldSide {
    /// The elementary type.
    pub kind: WeldKind,
    /// How far a groove weld penetrates.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_penetration"
    )]
    pub penetration: Option<WeldPenetration>,
    /// The shape of the finished face.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_contour"
    )]
    pub contour: Option<WeldContour>,
    /// The stated sizes.
    pub size: WeldSize,
}

/// The elementary type of a weld.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::OneZero)]
pub enum WeldKind {
    /// A fillet weld.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Fillet,
    /// A groove (butt) weld.
    Groove(GrooveShape),
    /// An edge weld.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Edge,
    /// A seam weld.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Seam,
    /// A plug or slot weld.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Plug,
    /// Spot welds.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Spot,
    /// Stud welds.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Stud,
    /// A surfacing (overlay) weld.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Surfacing,
    /// Tack welds.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Tack,
    /// A source type whose meaning is not established.
    Native(NonBlankString),
}

/// The preparation of a groove weld.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::OneZero)]
pub enum GrooveShape {
    /// Square edges.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Square,
    /// A single V.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    V,
    /// A single bevel.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Bevel,
    /// A single U.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    U,
    /// A single J.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    J,
    /// A single V with a broad root face.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Y,
    /// A single bevel with a broad root face.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    HalfY,
    /// A double V, an X.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    DoubleV,
    /// A double bevel, a K.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    DoubleBevel,
    /// A double U.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    DoubleU,
    /// A double J.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    DoubleJ,
    /// A round against a flat face.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    FlareBevel,
    /// Two rounds side by side.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    FlareV,
    /// A source shape whose meaning is not established.
    Native(NonBlankString),
}

/// How far a groove weld penetrates.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::OneZero)]
pub enum WeldPenetration {
    /// Through the joint.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Full,
    /// Part of the joint's depth.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Partial,
    /// A source penetration whose meaning is not established.
    Native(NonBlankString),
}

/// The shape of a weld's finished face.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::OneZero)]
pub enum WeldContour {
    /// Flat.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Flat,
    /// Convex.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Convex,
    /// Concave.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Concave,
    /// A source contour whose meaning is not established.
    Native(NonBlankString),
}

/// The sizes of a weld. A size that is absent is not stated.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New, Default)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct WeldSize {
    /// The throat thickness of a fillet.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_throat"
    )]
    pub throat: Option<NonNegativeLength>,
    /// The leg length of a fillet: the first leg where `second_leg` is
    /// present, else both.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_leg"
    )]
    pub leg: Option<NonNegativeLength>,
    /// The leg length on the second member.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_second_leg"
    )]
    pub second_leg: Option<NonNegativeLength>,
    /// The depth of penetration into the members.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_depth"
    )]
    pub depth: Option<NonNegativeLength>,
    /// The height of the reinforcement, or of a plug.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_height"
    )]
    pub height: Option<NonNegativeLength>,
    /// The height of the second half's reinforcement.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_second_height"
    )]
    pub second_height: Option<NonNegativeLength>,
    /// The diameter of a spot or a stud.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_diameter"
    )]
    pub diameter: Option<NonNegativeLength>,
    /// The width.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_width"
    )]
    pub width: Option<NonNegativeLength>,
    /// The thickness of an overlay, or of the plate a groove is cut in.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_thickness"
    )]
    pub thickness: Option<NonNegativeLength>,
    /// The length of one tack or seam element.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_length"
    )]
    pub length: Option<NonNegativeLength>,
    /// The distance between the centres of consecutive elements.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_pitch"
    )]
    pub pitch: Option<NonNegativeLength>,
    /// The number of elements.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_count"
    )]
    pub count: Option<u32>,
    /// The distance of a row of spots from its edge.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_inset"
    )]
    pub inset: Option<NonNegativeLength>,
    /// Whether the symbol states the leg length and not the throat.
    pub by_leg: bool,
}

/// The preparation of a welded joint and its root.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New, Default)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct WeldPreparation {
    /// How the root is finished.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_root"
    )]
    pub root: Option<WeldRoot>,
    /// The gap at the root.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_root_gap"
    )]
    pub root_gap: Option<NonNegativeLength>,
    /// The height of the root face.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_root_face"
    )]
    pub root_face: Option<NonNegativeLength>,
    /// The radius at the root of a U or a J.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_root_radius"
    )]
    pub root_radius: Option<NonNegativeLength>,
    /// The groove's opening or bevel angle, or the angle between the legs
    /// of a fillet.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_angle"
    )]
    pub angle: Option<Angle>,
}

/// How the root of a weld is finished.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::OneZero)]
pub enum WeldRoot {
    /// As welded.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    AsWelded,
    /// Melted through.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    MeltThrough,
    /// With a backing run.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    BackingRun,
    /// On a backing that stays.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    PermanentBacking,
    /// On a backing that is removed.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    RemovableBacking,
    /// A source root whose meaning is not established.
    Native(NonBlankString),
}

/// How a weld runs along its joint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New, Default)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct WeldRun {
    /// The elements of an intermittent weld. `None` for a continuous weld.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_intermittent"
    )]
    pub intermittent: Option<IntermittentWeld>,
    /// The part of the joint that the weld covers. `None` for the whole
    /// joint.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_extent"
    )]
    pub extent: Option<WeldExtent>,
    /// How the weld turns the corners of its path.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_corners"
    )]
    pub corners: Option<WeldCorner>,
    /// The shape of the start.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_start"
    )]
    pub start: Option<WeldEnd>,
    /// The shape of the end.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_end"
    )]
    pub end: Option<WeldEnd>,
}

/// The elements of an intermittent weld.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct IntermittentWeld {
    /// The number of elements.
    pub count: u32,
    /// The length of one element.
    pub length: PositiveLength,
    /// The distance between the centres of consecutive elements.
    pub pitch: PositiveLength,
    /// Whether the elements of the two sides alternate.
    pub staggered: bool,
}

/// A part of a joint's path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct WeldExtent {
    /// The distance of the weld's start from the start of the path.
    pub start: NonNegativeLength,
    /// The length of the weld.
    pub length: PositiveLength,
}

/// How a weld turns a corner of its path.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::OneZero)]
pub enum WeldCorner {
    /// Each run goes on to a sharp mitre.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Mitred,
    /// The weld bends about the inside of the corner.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Rounded,
    /// The section turns about the corner.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Wrapped,
    /// A source corner whose meaning is not established.
    Native(NonBlankString),
}

/// The shape of an end of a weld.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::OneZero)]
pub enum WeldEnd {
    /// Square.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Square,
    /// Tapered.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Tapered,
    /// Rounded.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Rounded,
    /// A source shape whose meaning is not established.
    Native(NonBlankString),
}

/// How a weld is made and examined, in the terms of the standards that the
/// texts name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New, Default)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct WeldProcedure {
    /// The welding process: an ISO 4063 number, or the source's name.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_process"
    )]
    pub process: Option<NonBlankString>,
    /// The welding position, as ISO 6947 names it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_position"
    )]
    pub position: Option<NonBlankString>,
    /// The quality standard and level.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_quality"
    )]
    pub quality: Option<NonBlankString>,
    /// The welding procedure specification.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_specification"
    )]
    pub specification: Option<NonBlankString>,
    /// The filler metal's designation.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_filler"
    )]
    pub filler: Option<NonBlankString>,
    /// The preheat and the interpass temperature.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_preheat"
    )]
    pub preheat: Option<NonBlankString>,
    /// The heat treatment after welding.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_post_heat"
    )]
    pub post_heat: Option<NonBlankString>,
    /// Whether low-hydrogen consumables and practice are required.
    pub low_hydrogen: bool,
    /// The density of the weld metal, in kilograms per cubic millimetre.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_density"
    )]
    pub density: Option<PositiveReal>,
    /// The non-destructive examinations.
    pub examinations: Vec<WeldExamination>,
    /// A note on the examinations.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_examination_note"
    )]
    pub examination_note: Option<NonBlankString>,
}

/// One non-destructive examination of a weld.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct WeldExamination {
    /// The method, such as VT, PT, MT, UT, or RT.
    pub method: NonBlankString,
    /// The examined part of the weld's length.
    pub extent: Fraction,
}

cadmpeg_core::named_optional_field!(deserialize_angle<T>, T, "angle");
cadmpeg_core::named_optional_field!(deserialize_arrow_side<T>, T, "arrow_side");
cadmpeg_core::named_optional_field!(deserialize_contour<T>, T, "contour");
cadmpeg_core::named_optional_field!(deserialize_corners<T>, T, "corners");
cadmpeg_core::named_optional_field!(deserialize_count<T>, T, "count");
cadmpeg_core::named_optional_field!(deserialize_density<T>, T, "density");
cadmpeg_core::named_optional_field!(deserialize_depth<T>, T, "depth");
cadmpeg_core::named_optional_field!(deserialize_diameter<T>, T, "diameter");
cadmpeg_core::named_optional_field!(deserialize_end<T>, T, "end");
cadmpeg_core::named_optional_field!(deserialize_examination_note<T>, T, "examination_note");
cadmpeg_core::named_optional_field!(deserialize_extent<T>, T, "extent");
cadmpeg_core::named_optional_field!(deserialize_filler<T>, T, "filler");
cadmpeg_core::named_optional_field!(deserialize_height<T>, T, "height");
cadmpeg_core::named_optional_field!(deserialize_inset<T>, T, "inset");
cadmpeg_core::named_optional_field!(deserialize_intermittent<T>, T, "intermittent");
cadmpeg_core::named_optional_field!(deserialize_leg<T>, T, "leg");
cadmpeg_core::named_optional_field!(deserialize_length<T>, T, "length");
cadmpeg_core::named_optional_field!(deserialize_name<T>, T, "name");
cadmpeg_core::named_optional_field!(deserialize_native_ref<T>, T, "native_ref");
cadmpeg_core::named_optional_field!(deserialize_number<T>, T, "number");
cadmpeg_core::named_optional_field!(deserialize_other_side<T>, T, "other_side");
cadmpeg_core::named_optional_field!(deserialize_penetration<T>, T, "penetration");
cadmpeg_core::named_optional_field!(deserialize_pitch<T>, T, "pitch");
cadmpeg_core::named_optional_field!(deserialize_position<T>, T, "position");
cadmpeg_core::named_optional_field!(deserialize_post_heat<T>, T, "post_heat");
cadmpeg_core::named_optional_field!(deserialize_preheat<T>, T, "preheat");
cadmpeg_core::named_optional_field!(deserialize_process<T>, T, "process");
cadmpeg_core::named_optional_field!(deserialize_quality<T>, T, "quality");
cadmpeg_core::named_optional_field!(deserialize_root<T>, T, "root");
cadmpeg_core::named_optional_field!(deserialize_root_face<T>, T, "root_face");
cadmpeg_core::named_optional_field!(deserialize_root_gap<T>, T, "root_gap");
cadmpeg_core::named_optional_field!(deserialize_root_radius<T>, T, "root_radius");
cadmpeg_core::named_optional_field!(deserialize_second_height<T>, T, "second_height");
cadmpeg_core::named_optional_field!(deserialize_second_leg<T>, T, "second_leg");
cadmpeg_core::named_optional_field!(deserialize_selection<T>, T, "selection");
cadmpeg_core::named_optional_field!(deserialize_specification<T>, T, "specification");
cadmpeg_core::named_optional_field!(deserialize_start<T>, T, "start");
cadmpeg_core::named_optional_field!(deserialize_standard<T>, T, "standard");
cadmpeg_core::named_optional_field!(deserialize_tail<T>, T, "tail");
cadmpeg_core::named_optional_field!(deserialize_thickness<T>, T, "thickness");
cadmpeg_core::named_optional_field!(deserialize_throat<T>, T, "throat");
cadmpeg_core::named_optional_field!(deserialize_width<T>, T, "width");
