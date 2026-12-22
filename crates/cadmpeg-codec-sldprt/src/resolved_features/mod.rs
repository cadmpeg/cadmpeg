// SPDX-License-Identifier: Apache-2.0
//! Typed views over `SolidWorks` `ResolvedFeatures` sketch records.

const SKETCH_MARKER: &[u8] = &[0xff, 0xff, 0x1f, 0x00, 0x03];

const LEGACY_SKETCH_MARKER: &[u8] = &[0xff, 0xff, 0x07, 0x00, 0x01];

pub(crate) const LEGACY_EXTENDED_SKETCH_MARKER: &[u8] = &[0xff, 0xff, 0x1f, 0x00, 0x01];

/// Four reference words of -2, which name no record.
const MINUS_TWO_QUAD: [u8; 16] = [
    0xfe, 0xff, 0xff, 0xff, 0xfe, 0xff, 0xff, 0xff, 0xfe, 0xff, 0xff, 0xff, 0xfe, 0xff, 0xff, 0xff,
];

const CLASS_MARKER: &[u8] = &[0xff, 0xff, 0x01, 0x00];

const NAME_MARKER: &[u8] = &[0x04, 0x80, 0xff, 0xfe, 0xff];

const SCALAR_HEADER: &[u8] = &[
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x40, 0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00,
    0xff, 0xfe, 0xff, 0x00, 0x00, 0x00,
];

const COMPACT_SCALAR_HEADER: &[u8] = &[
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x40, 0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00,
];

const VALUE_ONLY_SCALAR_HEADER: &[u8] = &[
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x40, 0xff, 0xff, 0xff, 0xff, 0x00, 0x00,
];

/// The id prefix of a sketch relation instance, which is also the geometry
/// carrier of a curve built from a dimension record.
pub(crate) const RELATION_INSTANCE_ID_PREFIX: &str = "sldprt:feature-input:relation-instance#";

const SKETCH_POINT_TOLERANCE: f64 = 1.0e-9;

const SKETCH_ANGLE_TOLERANCE: f64 = 1.0e-9;

const SPATIAL_VERTEX_PREFIX: &[u8] = &[
    0xff, 0xfe, 0xff, 0x06, b'V', 0x00, b'e', 0x00, b'r', 0x00, b't', 0x00, b'e', 0x00, b'x', 0x00,
];

fn is_class_token(token: u16) -> bool {
    token & 0x8000 != 0 && token != u16::MAX
}

/// The end offset one object declares, proved to lie inside the bytes that
/// carry it.
///
/// An object states where it ends. A declared end past the available bytes is
/// a contradiction inside bytes that are present: the object does not frame
/// there, and the shorter region is a different record. [`DeclaredEnd::of`] is
/// the only constructor and refuses that state, so a reader cannot decode a
/// truncated region as if it were the declared one - the overrun is not
/// representable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DeclaredEnd(usize);

impl DeclaredEnd {
    /// The declared end, or `None` when `declared_end` runs past `available`.
    fn of(declared_end: usize, available: usize) -> Option<Self> {
        (declared_end <= available).then_some(Self(declared_end))
    }

    /// The declared end offset.
    fn get(self) -> usize {
        self.0
    }
}

pub(crate) mod assembly;

pub(crate) mod axes;

pub(crate) mod base_flanges;

pub(crate) mod bindings;

pub(crate) mod classes;

pub(crate) mod compact_reference_planes;

pub(crate) mod component_paths;

pub(crate) mod conversions;

pub(crate) mod corner_reliefs;

pub(crate) mod curves;

pub(crate) mod datums;

pub(crate) mod dimensions;

pub(crate) mod extrusion_start;

pub(crate) mod direct_edits;
pub(crate) mod wrap;

pub(crate) mod drafts;

pub(crate) mod edge_flanges;

mod endpoints;

pub(crate) mod helix;

pub(crate) mod hems;

pub(crate) mod hole_profile;
pub(crate) mod holes;

pub(crate) mod hops;

pub(crate) mod lane_cache;

mod lane_objects;

pub(crate) mod lofts;

pub(crate) mod markers;

pub(crate) mod names;

pub(crate) mod operands;

pub(crate) mod operations;

pub(crate) mod parameter_classes;

pub(crate) mod parameters;

pub(crate) mod patterns;
pub(crate) mod profiles;

pub(crate) mod projections;

pub(crate) mod reference_geometry;

pub(crate) mod relation_geometry;

mod relation_loci;

mod relation_records;

pub(crate) mod relation_table;

pub(crate) mod feature_sources;

pub(crate) mod scalars;

pub(crate) mod setbacks;
pub(crate) mod sheet_classes;

pub(crate) mod scale_tail;

pub(crate) mod selections;

mod sketch_edges;

pub(crate) mod sketch_lists;

pub(crate) mod sketch_projection;

pub(crate) mod sketch_supports;

pub(crate) mod side_generators;

pub(crate) mod stream_readings;

pub(crate) mod sketch_write;

pub(crate) mod template_dimensions;

mod text_outline;

pub(crate) mod terminations;

pub(crate) mod walked_patterns;

pub(crate) mod suppression;

pub(crate) mod sweeps;

mod grid;
pub(crate) mod transforms;

pub(crate) mod turn_sense;

pub(crate) mod typed_relations;

pub(crate) mod validate;

pub(crate) mod write_prepare;

pub(crate) mod net_blend;

pub(crate) mod construction_order;

pub(crate) mod imported;
pub(crate) mod split;

pub(crate) mod split_body;

pub(crate) mod walked_profiles;
