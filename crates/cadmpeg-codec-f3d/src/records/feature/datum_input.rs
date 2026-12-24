// SPDX-License-Identifier: Apache-2.0
//! The entities that the records a datum takes as its inputs select.

use serde::{Deserialize, Serialize};

/// The kind of a B-rep entity that a datum input selects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignDatumEntityKind {
    Edge,
    Face,
    Vertex,
}

/// The B-rep entity that the recipe of a datum input names in the input state
/// of the datum, in agreement with the stored geometry of the datum.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignDatumEntity {
    pub(crate) state_id: i64,
    pub(crate) kind: DesignDatumEntityKind,
    pub(crate) slot: i64,
    /// The BREP stream whose history holds the entity.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_brep_source"
    )]
    pub(crate) brep_source: Option<String>,
    /// Whether other named entities agree or cannot be compared with the
    /// stored geometry. Of several that agree, the one whose neighbours carry
    /// the most names of the recipe is stated.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) ranked: bool,
}

/// One record that a datum takes as its input. An input that selects neither
/// an entity nor a sketch point is unresolved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignDatumInput {
    pub(crate) record_index: u32,
    /// The B-rep entity that the input selects.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_datum_entity"
    )]
    pub(crate) entity: Option<DesignDatumEntity>,
    /// The native id of the sketch point that the input selects.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_point_native_id"
    )]
    pub(crate) point_native_id: Option<String>,
}

cadmpeg_core::named_optional_field!(deserialize_brep_source, String, "brep_source");
cadmpeg_core::named_optional_field!(deserialize_datum_entity, DesignDatumEntity, "entity");
cadmpeg_core::named_optional_field!(deserialize_point_native_id, String, "point_native_id");

rewrite_native_scalar!(DesignDatumEntity);
rewrite_native_record!(DesignDatumInput, []; {record_index, entity, point_native_id});
