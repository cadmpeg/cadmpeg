// SPDX-License-Identifier: Apache-2.0
//! Cell fields, living hinges, and plate joints.

#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::design::construction::{kinds, Construction};
use crate::design::dimension::Dimension;
use crate::design::ops::shared::Span;
use crate::design::options::{NativeOptions, ProfileRef, Targets};
use crate::design::selection::OrderedSelection;
use crate::scalar::{Angle, FiniteReal, Fraction, Length, NonNegativeLength, PositiveLength};

/// A field of repeated cells, cut into or raised on bodies inside closed
/// profiles of a sketch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct CellField {
    /// The profiles. An outer loop bounds the field, and a loop inside it
    /// keeps cells out.
    pub region: ProfileRef,
    /// The cells and how they are laid out.
    pub cells: CellShape,
    /// The wall between neighbouring cells.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_web"
    )]
    pub web: Option<Dimension<NonNegativeLength>>,
    /// The rotation of the lattice in the sketch's plane.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_angle"
    )]
    pub angle: Option<Dimension<Angle>>,
    /// A point where a cell has its centre. `None` where the source uses
    /// the sketch's origin.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_anchor"
    )]
    pub anchor: Option<Construction<kinds::Point>>,
    /// What becomes of a cell that the field's edge crosses.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_boundary"
    )]
    pub boundary: Option<CellBoundary>,
    /// What becomes of a cell that the edge of a keep-out crosses. `None`
    /// where it is as `boundary`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_keep_out_boundary"
    )]
    pub keep_out_boundary: Option<CellBoundary>,
    /// The least distance from a whole cell to an edge.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_margin"
    )]
    pub margin: Option<Dimension<NonNegativeLength>>,
    /// Whether the cells are cut or raised.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_form"
    )]
    pub form: Option<CellForm>,
    /// How far the cells go from the sketch's plane.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_extent"
    )]
    pub extent: Option<Span<Length>>,
    /// The bodies.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_targets"
    )]
    pub targets: Option<Targets>,
    /// Source options whose effect is not established.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub native_options: NativeOptions,
    /// Source options that select how the source computes or shows the
    /// result.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub source_settings: NativeOptions,
}

/// The cells of a field.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum CellShape {
    /// Regular hexagons.
    Hexagon {
        /// The diameter of the inscribed circle.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_size"
        )]
        size: Option<Dimension<PositiveLength>>,
    },
    /// Squares.
    Square {
        /// The side.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_size"
        )]
        size: Option<Dimension<PositiveLength>>,
    },
    /// Equilateral triangles that point up and down in turn.
    Triangle {
        /// The diameter of the inscribed circle.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_size"
        )]
        size: Option<Dimension<PositiveLength>>,
    },
    /// Circles.
    Circle {
        /// The diameter.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_size"
        )]
        size: Option<Dimension<PositiveLength>>,
        /// The lattice of the centres.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_lattice"
        )]
        lattice: Option<CellLattice>,
    },
    /// Regular polygons.
    Polygon {
        /// The diameter of the inscribed circle.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_size"
        )]
        size: Option<Dimension<PositiveLength>>,
        /// The number of sides.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_sides"
        )]
        sides: Option<Dimension<u32>>,
        /// The lattice of the centres.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_lattice"
        )]
        lattice: Option<CellLattice>,
    },
    /// The Voronoi cells of a hexagonal lattice whose centres are each moved
    /// by a pseudo-random offset.
    Voronoi {
        /// The diameter of the inscribed circle of the regular cell.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_size"
        )]
        size: Option<Dimension<PositiveLength>>,
        /// The seed of the offsets.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_seed"
        )]
        seed: Option<Dimension<FiniteReal>>,
        /// The offset as a part of the greatest one.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_irregularity"
        )]
        irregularity: Option<Dimension<Fraction>>,
        /// The radius of the cells' corners.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_corner_radius"
        )]
        corner_radius: Option<Dimension<NonNegativeLength>>,
    },
    /// A closed profile repeated in rows.
    Profile {
        /// The profile of one cell.
        profile: Box<ProfileRef>,
        /// The cell's origin in the coordinates of its sketch. `None` where
        /// it is the centroid.
        origin: [Option<Dimension<Length>>; 2],
        /// The distance between origins along a row, and between rows.
        pitch: [Option<Dimension<PositiveLength>>; 2],
        /// The shift of each row along itself, as a part of the first pitch.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_stagger"
        )]
        stagger: Option<Dimension<FiniteReal>>,
        /// The turn of each cell about its origin.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_angle"
        )]
        angle: Option<Dimension<Angle>>,
        /// Whether every other cell is mirrored.
        alternate_mirrored: bool,
    },
}

/// A lattice of cell centres.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum CellLattice {
    /// Rows offset by half a pitch.
    Hexagonal,
    /// A square lattice.
    Square,
}

/// What becomes of a cell that an edge crosses.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum CellBoundary {
    /// It is left out.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    Whole,
    /// The edge moves to the nearest line of the lattice and cuts the cell
    /// along a chord.
    Snapped {
        /// How many lines of the lattice further inward the edge moves.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_inset"
        )]
        inset: Option<Dimension<FiniteReal>>,
    },
    /// The edge as drawn trims it.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    Trimmed,
}

/// Whether cells are cut or raised.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum CellForm {
    /// The cells are cut from the bodies.
    Cut,
    /// The cells are material joined to the bodies.
    Raised,
}

/// Rows of staggered slots cut through a plate inside closed profiles of a
/// sketch, so that the plate bends there about the direction of the slots.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct LivingHinge {
    /// The profiles. An outer loop bounds the hinge, and a loop inside it
    /// keeps slots out.
    pub region: ProfileRef,
    /// The length of a slot from tip to tip.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_slot_length"
    )]
    pub slot_length: Option<Dimension<PositiveLength>>,
    /// The material between two slots of a row.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_bridge"
    )]
    pub bridge: Option<Dimension<PositiveLength>>,
    /// The distance between the centre lines of neighbouring rows.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_row_spacing"
    )]
    pub row_spacing: Option<Dimension<PositiveLength>>,
    /// The width of a slot. `None` where the source uses its own default.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_slot_width"
    )]
    pub slot_width: Option<Dimension<PositiveLength>>,
    /// The direction of the slots in the sketch's plane, from its x axis.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_angle"
    )]
    pub angle: Option<Dimension<Angle>>,
    /// A point where a slot of the first row has its centre. `None` where
    /// the rows are centred.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_anchor"
    )]
    pub anchor: Option<Construction<kinds::Point>>,
    /// What becomes of a slot that an edge crosses.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_boundary"
    )]
    pub boundary: Option<HingeBoundary>,
    /// The least material between the end of a slot and an edge.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_margin"
    )]
    pub margin: Option<Dimension<NonNegativeLength>>,
    /// The plates.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_targets"
    )]
    pub targets: Option<Targets>,
    /// Source options whose effect is not established.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub native_options: NativeOptions,
    /// Source options that select how the source computes or shows the
    /// result.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub source_settings: NativeOptions,
}

/// What becomes of a hinge slot that an edge crosses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum HingeBoundary {
    /// Every other row runs out through the edge, and the slots of the rows
    /// between are shortened.
    RunOut,
    /// It is shortened, so that a border stays along the edge.
    Shortened,
    /// It is left out.
    Whole,
}

/// A joint of plates cut into interlocking parts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct PlateJoint {
    /// The joint.
    pub kind: PlateJointKind,
    /// The room between two mating faces.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_clearance"
    )]
    pub clearance: Option<Dimension<NonNegativeLength>>,
    /// Source options whose effect is not established.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub native_options: NativeOptions,
    /// Source options that select how the source computes or shows the
    /// result.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub source_settings: NativeOptions,
}

/// The form of a plate joint.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum PlateJointKind {
    /// Alternating cuts through the intersection of two crossing plates.
    Finger {
        /// The two plates.
        plates: OrderedSelection,
        /// The number of fingers.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_count"
        )]
        count: Option<Dimension<u32>>,
        /// Whether the first finger is on the second plate.
        inverted: bool,
        /// The distance of the fingers from the ends of the intersection.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_edge_offset"
        )]
        edge_offset: Option<Dimension<Length>>,
    },
    /// Tabs on the edges of plates that stand in slots of other plates.
    TabSlot(Box<TabSlot>),
}

/// Tabs on the edges of plates, and the slots they stand in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct TabSlot {
    /// The plates that carry the tabs.
    pub tabbed: OrderedSelection,
    /// The plates that carry the slots.
    pub slotted: OrderedSelection,
    /// The number of tabs on each contact.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_count"
    )]
    pub count: Option<Dimension<u32>>,
    /// The distance between the centres of neighbouring tabs.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_spacing"
    )]
    pub spacing: Option<Dimension<PositiveLength>>,
    /// The width of a tab.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_tab_width"
    )]
    pub tab_width: Option<Dimension<PositiveLength>>,
    /// The distance from the end of a contact to the nearest tab.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_end_distance"
    )]
    pub end_distance: Option<Dimension<NonNegativeLength>>,
    /// The room across the thickness of a tab. `None` where it is the
    /// clearance.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_thickness_clearance"
    )]
    pub thickness_clearance: Option<Dimension<NonNegativeLength>>,
    /// How far a tab stands out of the far face.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_protrusion"
    )]
    pub protrusion: Option<Dimension<NonNegativeLength>>,
    /// The chamfer of the outer corners of a tab.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_tip_chamfer"
    )]
    pub tip_chamfer: Option<Dimension<NonNegativeLength>>,
    /// The pseudo-random variation of the widths.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_variation"
    )]
    pub variation: Option<TabVariation>,
    /// The relief of the inside corners for a round cutter.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_relief"
    )]
    pub relief: Option<TabRelief>,
}

/// A pseudo-random variation of the widths of tabs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct TabVariation {
    /// The greatest change of a width either way.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_width"
    )]
    pub width: Option<Dimension<NonNegativeLength>>,
    /// The seed.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_seed"
    )]
    pub seed: Option<Dimension<FiniteReal>>,
}

/// The relief of the inside corners of a tab and slot joint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct TabRelief {
    /// The form of the relief.
    pub style: TabReliefStyle,
    /// The cutter's diameter.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_diameter"
    )]
    pub diameter: Option<Dimension<PositiveLength>>,
    /// Whether the roots of the tabs are relieved too. `None` where the
    /// source uses its own default.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_tab_roots"
    )]
    pub tab_roots: Option<bool>,
}

/// The form of a corner relief.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum TabReliefStyle {
    /// A round across the corner.
    Dogbone,
    /// A round into one wall of the corner.
    TBone,
}

cadmpeg_core::named_optional_field!(deserialize_anchor<T>, T, "anchor");
cadmpeg_core::named_optional_field!(deserialize_angle<T>, T, "angle");
cadmpeg_core::named_optional_field!(deserialize_boundary<T>, T, "boundary");
cadmpeg_core::named_optional_field!(deserialize_bridge<T>, T, "bridge");
cadmpeg_core::named_optional_field!(deserialize_clearance<T>, T, "clearance");
cadmpeg_core::named_optional_field!(deserialize_corner_radius<T>, T, "corner_radius");
cadmpeg_core::named_optional_field!(deserialize_count<T>, T, "count");
cadmpeg_core::named_optional_field!(deserialize_diameter<T>, T, "diameter");
cadmpeg_core::named_optional_field!(deserialize_edge_offset<T>, T, "edge_offset");
cadmpeg_core::named_optional_field!(deserialize_end_distance<T>, T, "end_distance");
cadmpeg_core::named_optional_field!(deserialize_extent<T>, T, "extent");
cadmpeg_core::named_optional_field!(deserialize_form<T>, T, "form");
cadmpeg_core::named_optional_field!(deserialize_inset<T>, T, "inset");
cadmpeg_core::named_optional_field!(deserialize_irregularity<T>, T, "irregularity");
cadmpeg_core::named_optional_field!(deserialize_keep_out_boundary<T>, T, "keep_out_boundary");
cadmpeg_core::named_optional_field!(deserialize_lattice<T>, T, "lattice");
cadmpeg_core::named_optional_field!(deserialize_margin<T>, T, "margin");
cadmpeg_core::named_optional_field!(deserialize_protrusion<T>, T, "protrusion");
cadmpeg_core::named_optional_field!(deserialize_relief<T>, T, "relief");
cadmpeg_core::named_optional_field!(deserialize_row_spacing<T>, T, "row_spacing");
cadmpeg_core::named_optional_field!(deserialize_seed<T>, T, "seed");
cadmpeg_core::named_optional_field!(deserialize_sides<T>, T, "sides");
cadmpeg_core::named_optional_field!(deserialize_size<T>, T, "size");
cadmpeg_core::named_optional_field!(deserialize_slot_length<T>, T, "slot_length");
cadmpeg_core::named_optional_field!(deserialize_slot_width<T>, T, "slot_width");
cadmpeg_core::named_optional_field!(deserialize_spacing<T>, T, "spacing");
cadmpeg_core::named_optional_field!(deserialize_stagger<T>, T, "stagger");
cadmpeg_core::named_optional_field!(deserialize_tab_roots<T>, T, "tab_roots");
cadmpeg_core::named_optional_field!(deserialize_tab_width<T>, T, "tab_width");
cadmpeg_core::named_optional_field!(deserialize_targets<T>, T, "targets");
cadmpeg_core::named_optional_field!(deserialize_thickness_clearance<T>, T, "thickness_clearance");
cadmpeg_core::named_optional_field!(deserialize_tip_chamfer<T>, T, "tip_chamfer");
cadmpeg_core::named_optional_field!(deserialize_variation<T>, T, "variation");
cadmpeg_core::named_optional_field!(deserialize_web<T>, T, "web");
cadmpeg_core::named_optional_field!(deserialize_width<T>, T, "width");
