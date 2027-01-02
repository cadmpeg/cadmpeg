// SPDX-License-Identifier: Apache-2.0
//! The entities that the input records of a datum, the limits of an Extrude and
//! the targets of a Decal select.

use cadmpeg_ir::scalar::FinitePoint3;
use serde::{Deserialize, Serialize};

/// The kind of a B-rep entity that a datum input selects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignDatumEntityKind {
    Edge,
    Face,
    Vertex,
}

/// The B-rep entity that the recipe of a datum input or of a Decal target names
/// in the input state, in agreement with the stored geometry of the datum or
/// with the placement of the Decal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignDatumEntity {
    pub state_id: i64,
    pub kind: DesignDatumEntityKind,
    pub slot: i64,
    /// The BREP stream whose history holds the entity.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_brep_source"
    )]
    pub brep_source: Option<String>,
    /// Whether other named entities agree or cannot be compared with the
    /// stored geometry. Of several that agree, the one whose neighbours carry
    /// the most names of the recipe is stated. Also set for the face of a Decal
    /// target that the names alone select, because no named face agrees.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ranked: bool,
}

/// One record that a datum takes as its input, that limits an Extrude at a
/// point, or that is a target of a Decal. An input that selects no entity, no
/// sketch point and no Sketch plane is unresolved.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignDatumInput {
    pub record_index: u32,
    /// The B-rep entity that the input selects.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_datum_entity"
    )]
    pub entity: Option<DesignDatumEntity>,
    /// The native id of the sketch point that the input selects.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_point_native_id"
    )]
    pub point_native_id: Option<String>,
    /// The record index of the scope of the Sketch whose plane the input
    /// selects by a profile.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_sketch_scope_record_index"
    )]
    pub sketch_scope_record_index: Option<u32>,
    /// The position in millimetres of the vertex that limits an Extrude.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_position"
    )]
    pub position: Option<FinitePoint3>,
}

cadmpeg_core::named_optional_field!(deserialize_brep_source, String, "brep_source");
cadmpeg_core::named_optional_field!(deserialize_datum_entity, DesignDatumEntity, "entity");
cadmpeg_core::named_optional_field!(deserialize_point_native_id, String, "point_native_id");
cadmpeg_core::named_optional_field!(
    deserialize_sketch_scope_record_index,
    u32,
    "sketch_scope_record_index"
);
cadmpeg_core::named_optional_field!(deserialize_position, FinitePoint3, "position");
