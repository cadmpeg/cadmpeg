// SPDX-License-Identifier: Apache-2.0
//! Component insert, derived instance, occurrence and copy-paste component features.

use crate::layout::local_component_occurrence_empty_attributes_prefix as empty_prefix;
use crate::layout::local_component_occurrence_empty_attributes_sourced_prefix as empty_sourced_prefix;
use crate::layout::local_component_occurrence_leading_flag_body as leading_body;
use crate::layout::local_component_occurrence_leading_flag_prefix as leading_prefix;
use crate::layout::local_component_occurrence_prefix as fixed_prefix;
use crate::layout::local_component_occurrence_sourced_prefix as sourced_prefix;
use crate::records::identity::{Located, IDENTITY_MATRIX};
use crate::records::mesh::{DesignGuidText, DesignOccurrenceKey, DesignRelaxedGuidText};
use crate::records::references::DesignClassTag;
use crate::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_ir::ids::OccurrenceId;
use serde::{Deserialize, Serialize};
use std::num::{NonZeroU32, NonZeroU64};

pub(crate) const OCCURRENCE_PLACEMENT_TYPE_GUID: &str = "CE2913AA-CFE0-4F04-9102-24424ED3BCFA";
pub(crate) const DERIVED_INSTANCE_RELATION_TYPE_GUID: &str = "2D6E13A1-BBEF-4FB3-9277-00D99F634136";
/// Whether a 261-byte `Component Insert` scope of this primary class can be
/// the identity frame that stores the 272-byte prefix. The class-keyed compact
/// identity generations own the other 261-byte frames.
pub(crate) fn legacy_identity_insert_class(class_tag: &str) -> bool {
    !matches!(class_tag, "296" | "410" | "414" | "426" | "434")
}

/// Frame length of the typed-reference `Component Insert` scope.
pub(crate) const TYPED_COMPONENT_INSERT_FRAME_LENGTH: u64 = 584;

/// The scope tail of the typed `Component Insert` frame.
const TYPED_INSERT_SCOPE_TAIL: u64 = 196;

/// The bytes of a `Component Insert` prologue before the occurrence identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InsertPrologueHead {
    /// Ten zero bytes.
    TenZero,
    /// Nine zero bytes and `01 00 00 00 00`.
    Marked,
    /// Nine zero bytes, `01 00 00 00 00` and four zero bytes.
    MarkedShifted,
}

/// The fields of a `Component Insert` prologue that select its frames: the
/// head, the plain or typed relation reference, and the matrix or identity
/// placement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct InsertPrologueForm {
    pub(crate) head: InsertPrologueHead,
    pub(crate) typed: bool,
    pub(crate) matrix: bool,
}

impl InsertPrologueForm {
    const fn new(head: InsertPrologueHead, typed: bool, matrix: bool) -> Self {
        Self {
            head,
            typed,
            matrix,
        }
    }

    /// The byte length from the primary header through the null GUID.
    pub(crate) fn length(self) -> u64 {
        use crate::layout::component_insert_identity_scope_272_prefix as fourteen_byte_head_identity;
        use crate::layout::component_insert_identity_scope_276_prefix as shifted_identity;
        use crate::layout::component_insert_identity_scope_shifted_prefix as ten_zero_identity;
        use crate::layout::component_insert_matrix_scope_400_prefix as fourteen_byte_head_matrix;
        use crate::layout::component_insert_matrix_scope_404_prefix as shifted_matrix;
        use crate::layout::component_insert_scope_283_262_385 as ten_zero_matrix;
        use InsertPrologueHead::{Marked, MarkedShifted, TenZero};
        let plain = match (self.head, self.matrix) {
            (TenZero, false) => ten_zero_identity::LEN,
            (TenZero, true) => ten_zero_matrix::ZERO_AFTER_NULL_GUID,
            (Marked, false) => fourteen_byte_head_identity::LEN,
            (Marked, true) => fourteen_byte_head_matrix::LEN,
            (MarkedShifted, false) => shifted_identity::LEN,
            (MarkedShifted, true) => shifted_matrix::LEN,
        };
        let typed_extra = crate::bytes::TYPED_LOCAL_REFERENCE_LEN - PLAIN_LOCAL_REFERENCE_LEN;
        u64_from_index(if self.typed {
            plain + typed_extra
        } else {
            plain
        })
    }
}

/// The bytes by which the marked head moves the fields after it, against
/// the ten-zero head.
pub(crate) const MARKED_HEAD_SHIFT: usize =
    crate::layout::component_insert_identity_scope_compact::OCCURRENCE_IDENTITY
        - crate::layout::component_insert_identity_scope_shifted_prefix::OCCURRENCE_IDENTITY;

/// The byte length of a plain marked reference: `01`, u32 target, six zero
/// bytes.
pub(crate) const PLAIN_LOCAL_REFERENCE_LEN: usize =
    crate::layout::component_insert_identity_scope_272_prefix::IDENTITY_MARKERS
        - crate::layout::component_insert_identity_scope_272_prefix::RELATION_REFERENCE;

/// A `Component Insert` frame outside the generation map that the decoder
/// reads as the frame of the map `read_as`: its stored frame length, its
/// scope tail and its prologue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct InsertTailForm {
    pub(crate) frame_length: u64,
    pub(crate) tail: u64,
    pub(crate) prologue: InsertPrologueForm,
    pub(crate) read_as: u64,
    /// The offset of the scope transform in a matrix prologue.
    pub(crate) transform: Option<usize>,
}

impl InsertTailForm {
    /// Whether a construction of `scope` fits the frame of the map that this
    /// form reads it as: the scope matrix at its offset and the carrier
    /// placement on that frame's side of the role.
    pub(crate) fn admits(
        &self,
        scope: &super::scope::DesignParameterScope,
        construction: &DesignComponentInsertConstruction,
    ) -> bool {
        let role = construction.neutron_role_offset;
        match (self.transform, construction.placement.as_ref()) {
            (None, None) => true,
            (Some(transform), Some(matrix)) => {
                scope.byte_offset().checked_add(u64_from_index(transform))
                    == Some(matrix.scope.offset)
                    && match self.read_as {
                        393 | 404 => matrix.carrier_offset.is_some_and(|offset| offset < role),
                        395 => matrix.carrier_offset.is_some_and(|offset| role < offset),
                        TYPED_COMPONENT_INSERT_FRAME_LENGTH => {
                            matrix.carrier_offset.is_none_or(|offset| role < offset)
                        }
                        _ => false,
                    }
            }
            _ => false,
        }
    }
}

/// The `Component Insert` frames outside the generation map that the decoder
/// reads as a frame of the map.
pub(crate) const INSERT_TAIL_FORMS: [InsertTailForm; 7] = {
    use crate::layout::component_insert_matrix_scope_404_prefix as shifted_matrix;
    use crate::layout::component_insert_scope_283_262_385 as ten_zero_matrix;
    use crate::layout::component_insert_typed_matrix_scope_584_prefix as typed_matrix;
    use InsertPrologueHead::{Marked, MarkedShifted, TenZero};
    const fn form(
        frame_length: u64,
        tail: u64,
        prologue: InsertPrologueForm,
        read_as: u64,
        transform: Option<usize>,
    ) -> InsertTailForm {
        InsertTailForm {
            frame_length,
            tail,
            prologue,
            read_as,
            transform,
        }
    }
    [
        form(
            403,
            87,
            InsertPrologueForm::new(MarkedShifted, false, true),
            393,
            Some(shifted_matrix::TRANSFORM),
        ),
        form(
            394,
            78,
            InsertPrologueForm::new(MarkedShifted, false, true),
            404,
            Some(shifted_matrix::TRANSFORM),
        ),
        form(
            384,
            76,
            InsertPrologueForm::new(TenZero, false, true),
            395,
            Some(ten_zero_matrix::TRANSFORM),
        ),
        form(
            266,
            78,
            InsertPrologueForm::new(MarkedShifted, false, false),
            276,
            None,
        ),
        form(
            588,
            TYPED_INSERT_SCOPE_TAIL,
            InsertPrologueForm::new(Marked, true, true),
            TYPED_COMPONENT_INSERT_FRAME_LENGTH,
            Some(typed_matrix::TRANSFORM + MARKED_HEAD_SHIFT),
        ),
        form(
            456,
            TYPED_INSERT_SCOPE_TAIL,
            InsertPrologueForm::new(TenZero, true, false),
            TYPED_COMPONENT_INSERT_FRAME_LENGTH,
            None,
        ),
        form(
            460,
            TYPED_INSERT_SCOPE_TAIL,
            InsertPrologueForm::new(Marked, true, false),
            TYPED_COMPONENT_INSERT_FRAME_LENGTH,
            None,
        ),
    ]
};

/// The entry of [`INSERT_TAIL_FORMS`] that an unlabeled one-reference scope
/// matches by its stored frame length, scope tail and prologue length.
pub(crate) fn component_insert_tail_form(
    scope: &super::scope::DesignParameterScope,
) -> Option<&'static InsertTailForm> {
    if scope.label.is_some() || scope.reference_members().len() != 1 {
        return None;
    }
    let frame_length = scope.canonical_name_frame_length()?;
    let tail = scope
        .paired_byte_offset()
        .checked_sub(scope.feature_ordinal_offset())?;
    let prologue_length = component_insert_prologue_length(scope)?;
    INSERT_TAIL_FORMS.iter().find(|form| {
        form.frame_length == frame_length
            && form.tail == tail
            && form.prologue.length() == prologue_length
    })
}

/// The prologue length of a `Component Insert` scope: its reference table
/// stands three zero bytes after the null GUID.
fn component_insert_prologue_length(scope: &super::scope::DesignParameterScope) -> Option<u64> {
    use crate::layout::component_insert_scope_283_262_385 as ten_zero_matrix;
    scope
        .reference_count_offset()
        .checked_sub(scope.byte_offset())?
        .checked_sub(u64_from_index(
            ten_zero_matrix::REFERENCE_COUNT - ten_zero_matrix::ZERO_AFTER_NULL_GUID,
        ))
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct DesignComponentInsertScope {
    pub(crate) construction: Option<DesignComponentInsertConstruction>,
    pub(crate) unresolved_placement: Option<DesignComponentInsertPlacement>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignComponentInsertPlacement {
    pub(crate) occurrence_identity: u64,
    pub(crate) matrix: Option<Located<SketchPlacementMatrix>>,
    /// Carrier record that the scope's exact relation record names.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_placement_carrier_record_index"
    )]
    pub(crate) carrier_record_index: Option<u32>,
}

cadmpeg_core::named_optional_field!(
    deserialize_placement_carrier_record_index,
    u32,
    "carrier_record_index"
);

impl DesignComponentInsertPlacement {
    pub(crate) fn transform(&self) -> &SketchPlacementMatrix {
        self.matrix
            .as_ref()
            .map_or(&SketchPlacementMatrix::IDENTITY, |matrix| &matrix.value)
    }
}

cadmpeg_core::named_optional_field!(
    deserialize_carrier_transform_offset,
    u64,
    "carrier_transform_offset"
);
cadmpeg_core::named_optional_field!(deserialize_occurrence_identity, u64, "occurrence_identity");
cadmpeg_core::named_optional_field!(deserialize_transform, SketchPlacementMatrix, "transform");
cadmpeg_core::named_optional_field!(deserialize_transform_offset, u64, "transform_offset");
cadmpeg_core::named_optional_field!(
    deserialize_occurrence_key,
    DesignRelaxedGuidText,
    "occurrence_key"
);
cadmpeg_core::named_optional_field!(
    deserialize_occurrence_key_offset,
    u64,
    "occurrence_key_offset"
);
/// External occurrence and placement joined through a `Component Insert` scope.
#[derive(Debug, PartialEq, Deserialize)]
#[cfg_attr(not(test), derive(Clone))]
#[serde(try_from = "DesignComponentInsertConstructionWire")]
pub(crate) struct DesignComponentInsertConstruction {
    /// Scope-owned relation record.
    pub(crate) relation_record_index: u32,
    /// Grouped occurrence carrier named by the relation record.
    pub(crate) carrier_record_index: u32,
    /// Eight-byte occurrence identity carried by the scope prologue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) occurrence_identity: Option<u64>,
    /// Occurrence role joining the carrier to the external-reference table.
    /// A role can be a GUID, a GUID with a URN suffix, or a version URN.
    pub(crate) neutron_role: String,
    /// Byte offset of the occurrence-role string payload.
    pub(crate) neutron_role_offset: u64,
    /// Source occurrence key of an attributed legacy carrier and the offset of
    /// its string payload.
    pub(crate) occurrence_key: Option<Located<DesignRelaxedGuidText>>,
    /// Explicit scope-local placement and its optional repeated carrier location.
    /// Absence is the encoded identity form.
    pub(crate) placement: Option<DesignComponentInsertMatrix>,
}

#[cfg(test)]
thread_local! {
    static COMPONENT_INSERT_CLONE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
impl Clone for DesignComponentInsertConstruction {
    fn clone(&self) -> Self {
        COMPONENT_INSERT_CLONE_COUNT.with(|count| count.set(count.get() + 1));
        Self {
            relation_record_index: self.relation_record_index,
            carrier_record_index: self.carrier_record_index,
            occurrence_identity: self.occurrence_identity,
            neutron_role: self.neutron_role.clone(),
            neutron_role_offset: self.neutron_role_offset,
            occurrence_key: self.occurrence_key.clone(),
            placement: self.placement.clone(),
        }
    }
}

/// Scope-local matrix with an optional equal matrix in the grouped carrier.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DesignComponentInsertMatrix {
    pub(crate) scope: Located<SketchPlacementMatrix>,
    pub(crate) carrier_offset: Option<u64>,
}

impl DesignComponentInsertConstruction {
    /// Whether the occurrence moved after the insertion: the scope keeps its
    /// insertion matrix while the attributed carrier it names keeps another,
    /// current one (a joint or move placed the occurrence later). The carrier
    /// then holds the occurrence's pose and the scope matrix is history.
    #[must_use]
    pub(crate) fn carrier_moved(&self) -> bool {
        self.occurrence_key.is_some()
            && self
                .placement
                .as_ref()
                .is_some_and(|matrix| matrix.carrier_offset.is_none())
    }

    #[must_use]
    pub(crate) fn transform(&self) -> &SketchPlacementMatrix {
        self.placement
            .as_ref()
            .map_or(&SketchPlacementMatrix::IDENTITY, |matrix| {
                &matrix.scope.value
            })
    }

    #[must_use]
    pub(crate) fn transform_offset(&self) -> Option<u64> {
        self.placement.as_ref().map(|matrix| matrix.scope.offset)
    }

    #[must_use]
    pub(crate) fn carrier_transform_offset(&self) -> Option<u64> {
        self.placement
            .as_ref()
            .and_then(|matrix| matrix.carrier_offset)
    }
}

/// External occurrence and placement joined through a `Component Insert` scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct DesignComponentInsertConstructionWire {
    /// Scope-owned relation record.
    relation_record_index: u32,
    /// Grouped occurrence carrier named by the relation record.
    carrier_record_index: u32,
    /// Eight-byte occurrence identity carried by the scope prologue.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_occurrence_identity"
    )]
    occurrence_identity: Option<u64>,
    /// Occurrence-role GUID joining the carrier to the external-reference table.
    /// The role also accepts a GUID prefix followed by an underscore and URN, beyond relaxed GUID text.
    neutron_role: String,
    /// Byte offset of the occurrence-role string payload.
    neutron_role_offset: u64,
    /// Source occurrence key of an attributed legacy carrier.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_occurrence_key"
    )]
    occurrence_key: Option<DesignRelaxedGuidText>,
    /// Byte offset of the source occurrence key's string payload.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_occurrence_key_offset"
    )]
    occurrence_key_offset: Option<u64>,
    /// Row-major local occurrence transform in centimetres.
    transform: SketchPlacementMatrix,
    /// Byte offset of the first scope-local transform scalar. `None` is the
    /// stored identity form, which has no scalar block.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_transform_offset"
    )]
    transform_offset: Option<u64>,
    /// Byte offset of the equal transform's first scalar in the grouped
    /// carrier; absent when the carrier stores no scalar block.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_carrier_transform_offset"
    )]
    carrier_transform_offset: Option<u64>,
}

impl Serialize for DesignComponentInsertConstruction {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct WireRef<'a> {
            relation_record_index: u32,
            carrier_record_index: u32,
            #[serde(skip_serializing_if = "Option::is_none")]
            occurrence_identity: Option<u64>,
            neutron_role: &'a str,
            neutron_role_offset: u64,
            #[serde(skip_serializing_if = "Option::is_none")]
            occurrence_key: Option<&'a DesignRelaxedGuidText>,
            #[serde(skip_serializing_if = "Option::is_none")]
            occurrence_key_offset: Option<u64>,
            transform: SketchPlacementMatrix,
            #[serde(skip_serializing_if = "Option::is_none")]
            transform_offset: Option<u64>,
            #[serde(skip_serializing_if = "Option::is_none")]
            carrier_transform_offset: Option<u64>,
        }
        WireRef {
            relation_record_index: self.relation_record_index,
            carrier_record_index: self.carrier_record_index,
            occurrence_identity: self.occurrence_identity,
            neutron_role: &self.neutron_role,
            neutron_role_offset: self.neutron_role_offset,
            occurrence_key: self.occurrence_key.as_ref().map(|key| &key.value),
            occurrence_key_offset: self.occurrence_key.as_ref().map(|key| key.offset),
            transform: *self.transform(),
            transform_offset: self.transform_offset(),
            carrier_transform_offset: self.carrier_transform_offset(),
        }
        .serialize(serializer)
    }
}

impl TryFrom<DesignComponentInsertConstructionWire> for DesignComponentInsertConstruction {
    type Error = String;
    fn try_from(wire: DesignComponentInsertConstructionWire) -> Result<Self, Self::Error> {
        let placement = match (wire.transform_offset, wire.carrier_transform_offset) {
            (Some(offset), carrier_offset) => Some(DesignComponentInsertMatrix {
                scope: Located {
                    value: wire.transform,
                    offset,
                },
                carrier_offset,
            }),
            (None, None) => {
                if wire
                    .transform
                    .iter()
                    .flatten()
                    .zip(IDENTITY_MATRIX.iter().flatten())
                    .any(|(value, identity)| value.to_bits() != identity.to_bits())
                {
                    return Err("transform must be identity when transform_offset is absent".into());
                }
                None
            }
            (None, Some(_)) => {
                return Err("carrier_transform_offset requires transform_offset".into())
            }
        };
        let occurrence_key = match (wire.occurrence_key, wire.occurrence_key_offset) {
            (Some(value), Some(offset)) => Some(Located { value, offset }),
            (None, None) => None,
            _ => return Err("occurrence_key and occurrence_key_offset occur together".into()),
        };
        Ok(Self {
            relation_record_index: wire.relation_record_index,
            carrier_record_index: wire.carrier_record_index,
            occurrence_identity: wire.occurrence_identity,
            neutron_role: wire.neutron_role,
            neutron_role_offset: wire.neutron_role_offset,
            occurrence_key,
            placement,
        })
    }
}

#[cfg(test)]
impl From<DesignComponentInsertConstruction> for DesignComponentInsertConstructionWire {
    fn from(record: DesignComponentInsertConstruction) -> Self {
        let transform = *record.transform();
        let transform_offset = record.transform_offset();
        let carrier_transform_offset = record.carrier_transform_offset();
        Self {
            relation_record_index: record.relation_record_index,
            carrier_record_index: record.carrier_record_index,
            occurrence_identity: record.occurrence_identity,
            neutron_role: record.neutron_role,
            neutron_role_offset: record.neutron_role_offset,
            occurrence_key: record.occurrence_key.as_ref().map(|key| key.value.clone()),
            occurrence_key_offset: record.occurrence_key.as_ref().map(|key| key.offset),
            transform,
            transform_offset,
            carrier_transform_offset,
        }
    }
}

/// The projected occurrences that a scope places, in stored order, each once.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignPlacedOccurrences {
    pub(crate) occurrences: Vec<OccurrenceId>,
    /// Records of the placed sources that join no projected occurrence.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) unjoined: Vec<u64>,
}

impl DesignPlacedOccurrences {
    pub(crate) fn joined(occurrence: OccurrenceId) -> Self {
        Self {
            occurrences: vec![occurrence],
            unjoined: Vec::new(),
        }
    }

    pub(crate) fn complete(&self) -> bool {
        !self.occurrences.is_empty() && self.unjoined.is_empty()
    }
}

/// Local component occurrence joined through a `DerivedInstance` scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignDerivedInstanceConstruction {
    /// Scope prologue record referenced by the fixed field at scope offset 22.
    pub(crate) reference: DesignDerivedInstanceReference,
    pub(crate) placements: Vec<DesignDerivedInstanceSourcePlacement>,
    pub(crate) auxiliary_pairs: Vec<DesignDerivedInstanceAuxiliaryPair>,
    pub(crate) repeated_references: Vec<DesignDerivedInstanceReference>,
    pub(crate) primary_reference: DesignDerivedInstanceReference,
    pub(crate) context_placement: DesignDerivedInstancePlacement,
    pub(crate) trailer_guid: DesignRelaxedGuidText,
    pub(crate) sources: Vec<DesignDerivedInstanceSource>,
}

impl DesignDerivedInstanceConstruction {
    /// Whether the source placement run is empty.
    pub(crate) fn places_no_source(&self) -> bool {
        self.placements.is_empty()
    }

    pub(crate) fn placement_for(&self, target: u64) -> Option<DesignDerivedInstancePlacement> {
        let mut placements = self
            .placements
            .iter()
            .filter(|entry| {
                entry.reference.target == target
                    && entry
                        .reference
                        .matches_type(DERIVED_INSTANCE_RELATION_TYPE_GUID)
            })
            .map(|entry| entry.placement);
        let first = placements.next()?;
        placements
            .all(|placement| placement.value() == first.value())
            .then_some(first)
    }
}

cadmpeg_core::named_optional_field!(
    deserialize_derived_source_relation,
    DesignDerivedInstanceRelation,
    "relation"
);
cadmpeg_core::named_optional_field!(
    deserialize_derived_relation_carrier,
    DesignDerivedInstanceCarrier,
    "carrier"
);
cadmpeg_core::named_optional_field!(
    deserialize_derived_reference_type_guid,
    DesignGuidText,
    "type_guid"
);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignDerivedInstanceSource {
    pub(crate) reference: DesignDerivedInstanceReference,
    #[serde(
        default,
        deserialize_with = "deserialize_derived_source_relation",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) relation: Option<DesignDerivedInstanceRelation>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignDerivedInstanceSourcePlacement {
    pub(crate) reference: DesignDerivedInstanceReference,
    pub(crate) placement: DesignDerivedInstancePlacement,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DesignDerivedInstanceAuxiliaryPair {
    pub(crate) auxiliary: DesignDerivedInstanceReference,
    pub(crate) relation: DesignDerivedInstanceReference,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignDerivedInstanceRelation {
    pub(crate) carrier_reference: DesignDerivedInstanceReference,
    pub(crate) middle_reference: DesignDerivedInstanceReference,
    pub(crate) scope_reference: DesignDerivedInstanceReference,
    #[serde(
        default,
        deserialize_with = "deserialize_derived_relation_carrier",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) carrier: Option<DesignDerivedInstanceCarrier>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignDerivedInstanceCarrier {
    pub(crate) component_record_index: u64,
    pub(crate) component_guid: DesignRelaxedGuidText,
    pub(crate) occurrence_guid: DesignOccurrenceKey,
    pub(crate) transform: SketchPlacementMatrix,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum DesignDerivedInstancePlacement {
    Identity {
        flag_offset: u64,
    },
    Matrix {
        value: [[cadmpeg_ir::scalar::FiniteReal; 4]; 4],
        offset: u64,
    },
}

impl DesignDerivedInstancePlacement {
    pub(crate) fn value(&self) -> [[f64; 4]; 4] {
        match self {
            Self::Identity { .. } => SketchPlacementMatrix::IDENTITY.into(),
            Self::Matrix { value, .. } => {
                value.map(|row| row.map(cadmpeg_ir::scalar::FiniteReal::get))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DesignDerivedInstanceReference {
    pub(crate) target: u64,
    #[serde(
        default,
        deserialize_with = "deserialize_derived_reference_type_guid",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) type_guid: Option<DesignGuidText>,
}

impl DesignDerivedInstanceReference {
    pub(crate) fn plain(target: u64) -> Self {
        Self {
            target,
            type_guid: None,
        }
    }

    pub(crate) fn matches_type(&self, expected: &str) -> bool {
        self.type_guid
            .as_ref()
            .is_none_or(|guid| guid.as_str().eq_ignore_ascii_case(expected))
    }
}

/// Owner-entity offset in the identity-placement frame.
const BASE_OWNER_OFFSET: u64 = 219;
/// Owner-entity offset in the matrix-placement frame.
const PLACED_OWNER_OFFSET: u64 = 347;
/// Bytes of one row-major 4 x 4 f64 matrix.
const MATRIX_BYTES: u64 = 128;
/// Bytes that the reference to a source record adds to a fixed frame.
pub(crate) const SOURCE_REFERENCE_SHIFT: usize =
    sourced_prefix::COMPONENT_REFERENCE_REPEAT - fixed_prefix::COMPONENT_REFERENCE_REPEAT;
/// Bytes of the reference to a source record.
pub(crate) const SOURCE_REFERENCE_BYTES: usize =
    sourced_prefix::COMPONENT_REFERENCE_REPEAT - sourced_prefix::SOURCE_REFERENCE;
const _: () = assert!(
    SOURCE_REFERENCE_SHIFT == sourced_prefix::LEN - fixed_prefix::LEN
        && SOURCE_REFERENCE_SHIFT == empty_sourced_prefix::LEN - empty_prefix::LEN
        && SOURCE_REFERENCE_BYTES
            == empty_sourced_prefix::COMPONENT_REFERENCE_REPEAT
                - empty_sourced_prefix::SOURCE_REFERENCE
);
/// UTF-16 code units of a hyphenated GUID occurrence key.
const GUID_KEY_UNITS: usize = 36;

/// One exact local component-occurrence carrier.
#[derive(Debug, PartialEq, Deserialize)]
#[cfg_attr(not(test), derive(Clone))]
#[serde(try_from = "DesignComponentOccurrenceWire")]
pub(crate) struct DesignComponentOccurrence {
    /// Stable native record identity.
    pub(crate) id: String,
    /// Indexed-record class carrying this occurrence.
    pub(crate) class_tag: DesignClassTag,
    /// Indexed carrier record.
    pub(crate) record_index: u32,
    /// Byte offset of the indexed header.
    byte_offset: u64,
    /// Referenced component-definition record.
    pub(crate) component_record_index: u64,
    /// Carrier GUID.
    pub(crate) component_guid: DesignRelaxedGuidText,
    /// Stable placed-occurrence identity: a GUID or a decimal key.
    pub(crate) occurrence_guid: DesignOccurrenceKey,
    /// Base occurrence or a placed occurrence with its ordinal and matrix.
    placement: DesignComponentOccurrencePlacement,
    /// Root entity of the component naming space that contains this occurrence.
    pub(crate) owner_entity: u64,
    /// The carrier frame form.
    frame: DesignComponentOccurrenceFrame,
    pub(crate) path_discriminator: Option<NonZeroU32>,
    pub(crate) owner_type_guid: Option<DesignRelaxedGuidText>,
    /// The current world pose from a component-path carrier.
    pub(crate) current_pose: Option<crate::records::xref::XrefCurrentPose>,
    /// The definition-local pose retained from a direct operation table.
    pub(crate) operation_pose: Option<crate::records::xref::XrefOperationPose>,
    /// The nonempty instance name the frame stores before its owner.
    instance_name: Option<String>,
    /// The source record that a fixed untyped frame references.
    fixed_source_record_index: Option<NonZeroU64>,
}

/// The carrier that a reader takes from several candidates.
pub(crate) struct CarrierChoice<'a> {
    pub(crate) carrier: &'a DesignComponentOccurrence,
    /// The fixed frames with a source reference that the choice leaves out.
    passed_over: Vec<&'a DesignComponentOccurrence>,
}

impl CarrierChoice<'_> {
    /// The loss that names the frames left out, for the `role` that the
    /// carrier takes.
    pub(crate) fn loss(&self, role: &str) -> Option<cadmpeg_ir::report::loss::LossNote> {
        if self.passed_over.is_empty() {
            return None;
        }
        let ids = self
            .passed_over
            .iter()
            .map(|carrier| carrier.id.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        Some(
            crate::loss::F3dLossCode::LocalOccurrenceCarrierAssumed.note(format!(
                "{role} is assumed to be local occurrence {}; {} fixed local component-occurrence frame(s) with a source reference place the same component and are passed over: {ids}.",
                self.carrier.id,
                self.passed_over.len(),
            )),
        )
    }
}

/// The one carrier of `candidates`. Among several, the one that is no fixed
/// frame with a source reference.
pub(crate) fn unique_carrier<'a>(
    candidates: impl Iterator<Item = &'a DesignComponentOccurrence>,
) -> Option<CarrierChoice<'a>> {
    let (mut sourced, others) =
        candidates.partition::<Vec<_>, _>(|carrier| carrier.has_fixed_source_record());
    let carrier = match (others.as_slice(), sourced.len()) {
        ([carrier], _) => *carrier,
        ([], 1) => sourced.pop()?,
        _ => return None,
    };
    Some(CarrierChoice {
        carrier,
        passed_over: sourced,
    })
}

pub(crate) const OCCURRENCE_OWNER_TYPE_GUID: &str = "904F885E-D859-4755-A7EF-6EBED8732FAD";
/// Registered type of the record that an occurrence's source reference names.
pub(crate) const OCCURRENCE_SOURCE_TYPE_GUID: &str = "8ACBA2E5-5A4C-4438-8351-276DE96E6982";

/// The frame form of a local component-occurrence carrier.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum DesignComponentOccurrenceFrame {
    /// The 229-byte identity frame or the 357-byte matrix frame.
    Fixed,
    EmptyAttributes,
    /// A fixed frame with typed definition and owner references. A
    /// non-empty `role` lengthens the frame by its code units.
    FixedTyped {
        separated: bool,
        role: Option<String>,
    },
    /// The attributed frame, with a counted attribute run and an occurrence
    /// key that can be a decimal key.
    Attributed(Box<DesignAttributedOccurrenceFrame>),
    /// A frame with a source placement before the GUIDs and a local placement
    /// after the repeated component reference.
    LeadingFlag(DesignLeadingFlagOccurrenceFrame),
}

/// Source frame and references of a leading-flag occurrence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignLeadingFlagOccurrenceFrame {
    /// The little-endian u16 before the occurrence ordinal.
    pub(crate) ordinal_prefix: u16,
    /// Marked same-segment record reference after the occurrence GUID.
    pub(crate) record_reference: u64,
    /// Source placement when it differs from the closing local placement.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source_placement"
    )]
    pub(crate) source_placement: Option<DesignOccurrenceSourcePlacement>,
}

cadmpeg_core::named_optional_field!(
    deserialize_source_placement,
    DesignOccurrenceSourcePlacement,
    "source_placement"
);

/// The saved source frame before the occurrence metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignOccurrenceSourcePlacement {
    /// An absent matrix is the source identity flag.
    pub(crate) transform: Option<SketchPlacementMatrix>,
}

/// The members of an attributed occurrence frame that the fixed frames do not
/// have, and its field offsets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignAttributedOccurrenceFrame {
    /// The counted attribute run, in record order.
    pub(crate) attributes: Vec<DesignOccurrenceAttribute>,
    /// Ordered property names in the optional object prelude.
    pub(crate) property_names: Vec<String>,
    /// Persistent object key in that prelude.
    pub(crate) persistent_key: Option<String>,
    /// Record that maps the prelude's property names to GUIDs.
    pub(crate) property_map_record_index: Option<u64>,
    /// Source identity flag between the ordinal and carrier GUID.
    pub(crate) guid_marker: Option<u8>,
    pub(crate) source_transform: Option<SketchPlacementMatrix>,
    /// The ordinal prefix, widened to u16 for a one-byte prefix.
    pub(crate) ordinal_prefix: u16,
    /// Stored width of the ordinal prefix: 1 or 2 bytes.
    pub(crate) ordinal_prefix_bytes: u8,
    pub(crate) path_discriminator: u32,
    /// Cross-segment identity target after the occurrence key; zero for null.
    pub(crate) key_record_index: u64,
    /// Segment ID of the identity target; zero with a null target.
    pub(crate) key_segment_index: u32,
    /// Local reference to the source design record, when the frame stores one.
    pub(crate) source_record_index: Option<u64>,
    /// Byte offset of the carrier GUID payload.
    pub(crate) component_guid_offset: u64,
    /// Byte offset of the occurrence key payload.
    pub(crate) occurrence_guid_offset: u64,
    /// Byte offset of the matrix, when the frame stores one.
    pub(crate) transform_offset: Option<u64>,
    /// Byte offset of the owner-entity value.
    pub(crate) owner_entity_offset: u64,
}

/// One named attribute of an attributed occurrence frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignOccurrenceAttribute {
    /// LP-ASCII attribute name.
    pub(crate) name: String,
    /// The attribute value.
    pub(crate) value: DesignOccurrenceAttributeValue,
}

/// The value of an occurrence attribute, by its stored type.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(rename_all = "snake_case", tag = "type", content = "value")]
pub(crate) enum DesignOccurrenceAttributeValue {
    /// `IntrinsicMetaTypebool`: one byte, `0` or `1`.
    Bool(bool),
    /// `IntrinsicMetaTypeHString`: an LP-ASCII string.
    Text(String),
    /// `IntrinsicMetaTypeIString`: an LP-UTF16 string.
    InternedText(String),
}

#[cfg(test)]
thread_local! {
    static COMPONENT_OCCURRENCE_CLONE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
impl Clone for DesignComponentOccurrence {
    fn clone(&self) -> Self {
        COMPONENT_OCCURRENCE_CLONE_COUNT.with(|count| count.set(count.get() + 1));
        Self {
            id: self.id.clone(),
            class_tag: self.class_tag.clone(),
            record_index: self.record_index,
            byte_offset: self.byte_offset,
            component_record_index: self.component_record_index,
            component_guid: self.component_guid.clone(),
            occurrence_guid: self.occurrence_guid.clone(),
            placement: self.placement,
            owner_entity: self.owner_entity,
            frame: self.frame.clone(),
            path_discriminator: self.path_discriminator,
            owner_type_guid: self.owner_type_guid.clone(),
            current_pose: self.current_pose.clone(),
            operation_pose: self.operation_pose.clone(),
            instance_name: self.instance_name.clone(),
            fixed_source_record_index: self.fixed_source_record_index,
        }
    }
}

/// Local occurrence payload before checked frame admission.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DesignComponentOccurrenceDraft {
    /// Stable native record identity.
    pub(crate) id: String,
    /// Indexed-record class carrying this occurrence.
    pub(crate) class_tag: DesignClassTag,
    /// Indexed carrier record.
    pub(crate) record_index: u32,
    /// Byte offset of the indexed header.
    pub(crate) byte_offset: u64,
    /// Referenced component-definition record.
    pub(crate) component_record_index: u64,
    /// Carrier GUID.
    pub(crate) component_guid: DesignRelaxedGuidText,
    /// Stable placed-occurrence identity: a GUID or a decimal key.
    pub(crate) occurrence_guid: DesignOccurrenceKey,
    /// Base occurrence or a placed occurrence with its ordinal and matrix.
    pub(crate) placement: DesignComponentOccurrencePlacement,
    /// Root entity of the component naming space that contains this occurrence.
    pub(crate) owner_entity: u64,
}

/// Placement envelope of a local component occurrence.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum DesignComponentOccurrencePlacement {
    /// Identity placement of the first occurrence; the frame stores no matrix.
    Base,
    /// A later occurrence with a stored identity marker.
    Identity { ordinal: NonZeroU32 },
    /// Explicit matrix and one-based occurrence ordinal.
    Explicit {
        ordinal: NonZeroU32,
        transform: SketchPlacementMatrix,
    },
}

impl DesignComponentOccurrence {
    /// Admit a local occurrence with representable GUID and placement offsets.
    pub(crate) fn try_new(draft: DesignComponentOccurrenceDraft) -> Result<Self, String> {
        if matches!(draft.placement, DesignComponentOccurrencePlacement::Identity { ordinal } if ordinal.get() == 1)
        {
            return Err("a later identity occurrence must have an ordinal greater than one".into());
        }
        let last_offset = match draft.placement {
            DesignComponentOccurrencePlacement::Base
            | DesignComponentOccurrencePlacement::Identity { .. } => BASE_OWNER_OFFSET,
            DesignComponentOccurrencePlacement::Explicit { .. } => PLACED_OWNER_OFFSET,
        };
        draft
            .byte_offset
            .checked_add(last_offset)
            .ok_or("component occurrence offsets overflow byte_offset")?;
        Ok(Self {
            id: draft.id,
            class_tag: draft.class_tag,
            record_index: draft.record_index,
            byte_offset: draft.byte_offset,
            component_record_index: draft.component_record_index,
            component_guid: draft.component_guid,
            occurrence_guid: draft.occurrence_guid,
            placement: draft.placement,
            owner_entity: draft.owner_entity,
            frame: DesignComponentOccurrenceFrame::Fixed,
            path_discriminator: None,
            owner_type_guid: None,
            current_pose: None,
            operation_pose: None,
            instance_name: None,
            fixed_source_record_index: None,
        })
    }

    /// Whether a class-256 carrier stores this matrix frame at ordinal one. A
    /// class-256 carrier places a matrix only after its first occurrence;
    /// every other carrier class can place ordinal one.
    pub(crate) fn is_class_256_first_matrix(&self) -> bool {
        self.class_tag.as_str() == "256"
            && matches!(
                self.placement,
                DesignComponentOccurrencePlacement::Explicit { ordinal, .. } if ordinal.get() == 1
            )
    }

    pub(crate) fn has_unresolved_identity_ordinal(&self) -> bool {
        matches!(
            self.frame,
            DesignComponentOccurrenceFrame::Fixed
                | DesignComponentOccurrenceFrame::EmptyAttributes
                | DesignComponentOccurrenceFrame::FixedTyped { .. }
                | DesignComponentOccurrenceFrame::LeadingFlag(_)
        ) && matches!(
            self.placement,
            DesignComponentOccurrencePlacement::Identity { .. }
        )
    }

    pub(crate) fn with_empty_attributes(mut self) -> Result<Self, String> {
        self.owner_entity_offset()
            .checked_add(Self::empty_attributes_shift())
            .ok_or("component occurrence offsets overflow byte_offset")?;
        self.frame = DesignComponentOccurrenceFrame::EmptyAttributes;
        Ok(self)
    }

    /// Give a fixed untyped frame the source record that it references. The
    /// reference moves the matrix and the owner entity.
    pub(crate) fn with_source_record(mut self, source: NonZeroU64) -> Result<Self, String> {
        if !matches!(
            self.frame,
            DesignComponentOccurrenceFrame::Fixed | DesignComponentOccurrenceFrame::EmptyAttributes
        ) {
            return Err("only a fixed untyped frame stores this source reference".into());
        }
        if !crate::bytes::is_guid_relaxed(self.occurrence_guid.as_str())
            || self.instance_name.is_some()
        {
            return Err("a frame with this source reference stores a GUID key and no name".into());
        }
        self.fixed_source_record_index = Some(source);
        self.instance_name_bytes()
            .and_then(|bytes| self.owner_entity_offset_checked(bytes))
            .ok_or("component occurrence offsets overflow byte_offset")?;
        Ok(self)
    }

    /// Whether this is a fixed untyped frame with a source reference.
    pub(crate) fn has_fixed_source_record(&self) -> bool {
        self.fixed_source_record_index.is_some()
    }

    /// Bytes that the source reference of a fixed untyped frame adds.
    fn source_reference_shift(&self) -> u64 {
        self.fixed_source_record_index.map_or(0, |_| {
            cadmpeg_core::decode::u64_from_index(SOURCE_REFERENCE_SHIFT)
        })
    }

    /// Give a fixed frame its nonempty instance name, which moves its owner
    /// entity by two bytes per UTF-16 code unit.
    pub(crate) fn with_instance_name(mut self, name: String) -> Result<Self, String> {
        if matches!(self.frame, DesignComponentOccurrenceFrame::LeadingFlag(_)) {
            return Err("a leading-flag frame stores no instance name".into());
        }
        if name.is_empty() {
            return Err("a stored instance name is nonempty".into());
        }
        if self.fixed_source_record_index.is_some() {
            return Err("a fixed frame with a source reference stores no instance name".into());
        }
        self.instance_name = Some(name);
        self.instance_name_bytes()
            .and_then(|bytes| self.owner_entity_offset_checked(bytes))
            .ok_or("component occurrence offsets overflow byte_offset")?;
        Ok(self)
    }

    /// How many bytes earlier than a GUID key a shorter occurrence key of a
    /// fixed frame ends.
    fn short_key_bytes(&self) -> u64 {
        let units = self.occurrence_guid.as_str().encode_utf16().count();
        GUID_KEY_UNITS.checked_sub(units).map_or(0, |shorter| {
            cadmpeg_core::decode::u64_from_index(shorter * 2)
        })
    }

    /// The instance name a fixed frame stores, when it is nonempty.
    pub(crate) fn instance_name(&self) -> Option<&str> {
        self.instance_name.as_deref()
    }

    /// The bytes of the instance name's UTF-16 code units.
    fn instance_name_bytes(&self) -> Option<u64> {
        self.instance_name.as_deref().map_or(Some(0), |name| {
            u64::try_from(name.encode_utf16().count())
                .ok()?
                .checked_mul(2)
        })
    }

    fn owner_entity_offset_checked(&self, name_bytes: u64) -> Option<u64> {
        self.byte_offset
            .checked_add(Self::empty_attributes_shift())?
            .checked_add(PLACED_OWNER_OFFSET)?
            .checked_add(self.source_reference_shift())?
            .checked_add(name_bytes)
    }

    fn empty_attributes_shift() -> u64 {
        cadmpeg_core::decode::u64_from_index(
            crate::layout::local_component_occurrence_empty_attributes_prefix::LEN
                - crate::layout::local_component_occurrence_prefix::LEN,
        )
    }

    pub(crate) fn try_new_typed(
        draft: DesignComponentOccurrenceDraft,
        separated: bool,
        role: Option<String>,
    ) -> Result<Self, String> {
        if role.as_deref().is_some_and(str::is_empty) {
            return Err("a typed occurrence states a non-empty role or none".into());
        }
        let last_offset = Self::typed_owner_offset(&draft.placement, separated, role.as_deref());
        draft
            .byte_offset
            .checked_add(last_offset)
            .ok_or("component occurrence offsets overflow byte_offset")?;
        let mut record = Self::try_new(draft)?;
        record.frame = DesignComponentOccurrenceFrame::FixedTyped { separated, role };
        record.owner_type_guid = Some(OCCURRENCE_OWNER_TYPE_GUID.to_owned().try_into()?);
        Ok(record)
    }

    /// Frame offset of the owner reference's target. The role is an LP-UTF16
    /// string, so each of its code units adds two bytes to the empty frame.
    fn typed_owner_offset(
        placement: &DesignComponentOccurrencePlacement,
        separated: bool,
        role: Option<&str>,
    ) -> u64 {
        use crate::layout::{
            local_component_occurrence_typed_compact_prefix as compact,
            local_component_occurrence_typed_identity_tail as identity,
            local_component_occurrence_typed_matrix_tail as matrix,
            local_component_occurrence_typed_prefix as typed,
        };
        let role_bytes = role.map_or(0, |role| 2 * role.encode_utf16().count());
        cadmpeg_core::decode::u64_from_index(
            role_bytes
                + match placement {
                    DesignComponentOccurrencePlacement::Explicit { .. } => {
                        (if separated { typed::LEN } else { compact::LEN })
                            + matrix::OWNER_REFERENCE
                            + 1
                    }
                    _ if separated => typed::LEN + identity::OWNER_REFERENCE + 1,
                    _ => compact::LEN + identity::OWNER_REFERENCE + 1,
                },
        )
    }

    /// Admit a local occurrence read from an attributed frame. Its field
    /// offsets strictly increase after the indexed header, and a placed
    /// occurrence stores its matrix offset.
    pub(crate) fn try_new_attributed(
        draft: DesignComponentOccurrenceDraft,
        frame: DesignAttributedOccurrenceFrame,
    ) -> Result<Self, String> {
        let placed = matches!(
            draft.placement,
            DesignComponentOccurrencePlacement::Explicit { .. }
        );
        if placed != frame.transform_offset.is_some() {
            return Err("transform_offset must be present exactly for a placed occurrence".into());
        }
        if frame.guid_marker.is_some_and(|marker| marker > 1)
            || (frame.guid_marker == Some(0)) != frame.source_transform.is_some()
        {
            return Err("an occurrence source flag is Boolean and flag zero has a matrix".into());
        }
        if frame.property_names.is_empty() != frame.persistent_key.is_none() {
            return Err("an occurrence property prelude has names and a persistent key".into());
        }
        if frame.property_map_record_index == Some(0)
            || (frame.property_map_record_index.is_some() && frame.property_names.is_empty())
        {
            return Err("a property map reference names a nonzero record of a prelude".into());
        }
        match (frame.ordinal_prefix_bytes, frame.ordinal_prefix) {
            (2, _) => {}
            (1, 0 | 1) if frame.guid_marker.is_none() => {}
            (1, _) => {
                return Err(
                    "a one-byte ordinal prefix is zero or one and has no source flag".into(),
                );
            }
            _ => return Err("an ordinal prefix is one or two bytes".into()),
        }
        let offsets = [
            Some(draft.byte_offset),
            Some(frame.component_guid_offset),
            Some(frame.occurrence_guid_offset),
            frame.transform_offset,
            Some(frame.owner_entity_offset),
        ];
        if !offsets
            .iter()
            .flatten()
            .collect::<Vec<_>>()
            .windows(2)
            .all(|pair| pair[0] < pair[1])
        {
            return Err("attributed occurrence offsets must strictly increase".into());
        }
        let mut record = Self::try_new(draft)?;
        record.frame = DesignComponentOccurrenceFrame::Attributed(Box::new(frame));
        Ok(record)
    }

    /// Admit a local occurrence read from a leading-flag frame.
    pub(crate) fn try_new_leading_flag(
        draft: DesignComponentOccurrenceDraft,
        frame: DesignLeadingFlagOccurrenceFrame,
    ) -> Result<Self, String> {
        draft
            .byte_offset
            .checked_add(Self::leading_flag_owner_offset(&draft.placement, &frame))
            .ok_or("component occurrence offsets overflow byte_offset")?;
        let mut record = Self::try_new(draft)?;
        record.frame = DesignComponentOccurrenceFrame::LeadingFlag(frame);
        Ok(record)
    }

    /// Width of an explicit placement matrix.
    fn leading_flag_matrix_bytes(placement: &DesignComponentOccurrencePlacement) -> u64 {
        match placement {
            DesignComponentOccurrencePlacement::Explicit { .. } => MATRIX_BYTES,
            DesignComponentOccurrencePlacement::Base
            | DesignComponentOccurrencePlacement::Identity { .. } => 0,
        }
    }

    /// Offset of the leading-flag body after the prefix and the first matrix.
    fn leading_flag_body_offset(
        placement: &DesignComponentOccurrencePlacement,
        frame: &DesignLeadingFlagOccurrenceFrame,
    ) -> u64 {
        cadmpeg_core::decode::u64_from_index(leading_prefix::LEN)
            + frame.source_placement.as_ref().map_or_else(
                || Self::leading_flag_matrix_bytes(placement),
                |source| {
                    if source.transform.is_some() {
                        MATRIX_BYTES
                    } else {
                        0
                    }
                },
            )
    }

    fn leading_flag_owner_offset(
        placement: &DesignComponentOccurrencePlacement,
        frame: &DesignLeadingFlagOccurrenceFrame,
    ) -> u64 {
        Self::leading_flag_body_offset(placement, frame)
            + cadmpeg_core::decode::u64_from_index(
                leading_body::LEN
                    + crate::layout::local_component_occurrence_identity_tail::OWNER_ENTITY,
            )
            + Self::leading_flag_matrix_bytes(placement)
    }

    /// Source design record that an attributed or a fixed untyped frame
    /// references.
    #[must_use]
    pub(crate) fn source_record_index(&self) -> Option<u64> {
        match &self.frame {
            DesignComponentOccurrenceFrame::Attributed(frame) => frame.source_record_index,
            _ => self.fixed_source_record_index.map(NonZeroU64::get),
        }
    }

    /// Whether the stored body frame needs an independent current pose.
    pub(crate) fn needs_object_pose_proof(&self) -> bool {
        matches!(&self.frame, DesignComponentOccurrenceFrame::Attributed(frame) if !frame.property_names.is_empty() && frame.guid_marker.is_none())
    }

    /// Whether this occurrence was read from an untyped attributed frame that
    /// stores the path terminator in place of the attribute run.
    pub(crate) fn lacks_attribute_run(&self) -> bool {
        matches!(&self.frame, DesignComponentOccurrenceFrame::Attributed(frame)
        if frame.component_guid_offset.checked_sub(self.byte_offset)
            == Some(cadmpeg_core::decode::u64_from_index(
                crate::layout::local_component_occurrence_unmarked_prefix::CARRIER_GUID + 4,
            )))
    }

    /// Whether the occurrence is grounded to its parent: the first byte of the
    /// two-byte ordinal prefix. `None` in a frame with another prefix.
    pub(crate) fn grounded_to_parent(&self) -> Option<bool> {
        let prefix = match &self.frame {
            DesignComponentOccurrenceFrame::Attributed(frame)
                if frame.ordinal_prefix_bytes == 2 =>
            {
                frame.ordinal_prefix
            }
            DesignComponentOccurrenceFrame::LeadingFlag(frame) => frame.ordinal_prefix,
            _ => return None,
        };
        match prefix.to_le_bytes()[0] {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    /// Whether the stored frame has the one-byte ordinal prefix value `1`,
    /// read with the placement rules of value `0`.
    pub(crate) fn has_one_byte_ordinal_prefix_one(&self) -> bool {
        matches!(&self.frame, DesignComponentOccurrenceFrame::Attributed(frame) if frame.ordinal_prefix_bytes == 1 && frame.ordinal_prefix == 1)
    }

    /// Whether the stored body frame follows an object prelude and a source
    /// marker, a form placed from its closing matrix without a proof.
    pub(crate) fn has_marked_object_prelude(&self) -> bool {
        matches!(&self.frame, DesignComponentOccurrenceFrame::Attributed(frame) if !frame.property_names.is_empty() && frame.guid_marker.is_some())
    }

    /// Attributed-frame members on the wire, for an attributed frame.
    fn attributed_wire(&self) -> Option<DesignAttributedOccurrenceWire> {
        match &self.frame {
            DesignComponentOccurrenceFrame::Fixed
            | DesignComponentOccurrenceFrame::EmptyAttributes
            | DesignComponentOccurrenceFrame::FixedTyped { .. }
            | DesignComponentOccurrenceFrame::LeadingFlag(_) => None,
            DesignComponentOccurrenceFrame::Attributed(frame) => {
                Some(DesignAttributedOccurrenceWire {
                    attributes: frame.attributes.clone(),
                    property_names: frame.property_names.clone(),
                    persistent_key: frame.persistent_key.clone(),
                    property_map_record_index: frame.property_map_record_index,
                    guid_marker: frame.guid_marker,
                    source_transform: frame.source_transform,
                    ordinal_prefix: frame.ordinal_prefix,
                    ordinal_prefix_bytes: frame.ordinal_prefix_bytes,
                    path_discriminator: frame.path_discriminator,
                    key_record_index: frame.key_record_index,
                    key_segment_index: frame.key_segment_index,
                    source_record_index: frame.source_record_index,
                })
            }
        }
    }

    /// Whether this occurrence was read from a leading-flag frame.
    pub(crate) fn is_leading_flag(&self) -> bool {
        self.leading_flag_frame().is_some()
    }

    /// Leading-flag members, for a leading-flag frame.
    fn leading_flag_frame(&self) -> Option<&DesignLeadingFlagOccurrenceFrame> {
        match &self.frame {
            DesignComponentOccurrenceFrame::LeadingFlag(frame) => Some(frame),
            DesignComponentOccurrenceFrame::Fixed
            | DesignComponentOccurrenceFrame::EmptyAttributes
            | DesignComponentOccurrenceFrame::FixedTyped { .. }
            | DesignComponentOccurrenceFrame::Attributed(_) => None,
        }
    }

    /// The non-empty role string that a typed frame stores before its owner
    /// reference.
    pub(crate) fn typed_role(&self) -> Option<&str> {
        match &self.frame {
            DesignComponentOccurrenceFrame::FixedTyped { role, .. } => role.as_deref(),
            _ => None,
        }
    }

    /// Indexed header byte offset.
    pub(crate) fn byte_offset(&self) -> u64 {
        self.byte_offset
    }

    /// Component GUID byte offset.
    pub(crate) fn component_guid_offset(&self) -> u64 {
        match &self.frame {
            DesignComponentOccurrenceFrame::Fixed => self.byte_offset + 48,
            DesignComponentOccurrenceFrame::EmptyAttributes => self.byte_offset
                + cadmpeg_core::decode::u64_from_index(
                    crate::layout::local_component_occurrence_empty_attributes_prefix::CARRIER_GUID
                        + 4,
                ),
            DesignComponentOccurrenceFrame::FixedTyped { .. } => {
                self.byte_offset
                    + cadmpeg_core::decode::u64_from_index(
                        crate::layout::local_component_occurrence_typed_prefix::CARRIER_GUID + 4,
                    )
            }
            DesignComponentOccurrenceFrame::Attributed(frame) => frame.component_guid_offset,
            DesignComponentOccurrenceFrame::LeadingFlag(frame) => {
                self.byte_offset
                    + Self::leading_flag_body_offset(&self.placement, frame)
                    + cadmpeg_core::decode::u64_from_index(leading_body::CARRIER_GUID + 4)
            }
        }
    }

    /// Occurrence GUID byte offset.
    fn occurrence_guid_offset(&self) -> u64 {
        match &self.frame {
            DesignComponentOccurrenceFrame::Fixed => self.byte_offset + 124,
            DesignComponentOccurrenceFrame::EmptyAttributes => {
                self.byte_offset + cadmpeg_core::decode::u64_from_index(crate::layout::local_component_occurrence_empty_attributes_prefix::OCCURRENCE_GUID + 4)
            }
            DesignComponentOccurrenceFrame::FixedTyped { .. } => {
                self.byte_offset
                    + cadmpeg_core::decode::u64_from_index(
                        crate::layout::local_component_occurrence_typed_prefix::OCCURRENCE_GUID + 4,
                    )
            }
            DesignComponentOccurrenceFrame::Attributed(frame) => frame.occurrence_guid_offset,
            DesignComponentOccurrenceFrame::LeadingFlag(frame) => {
                self.byte_offset
                    + Self::leading_flag_body_offset(&self.placement, frame)
                    + cadmpeg_core::decode::u64_from_index(
                        leading_body::OCCURRENCE_GUID
                            + 4,
                    )
            }
        }
    }

    /// Owner-entity byte offset.
    fn owner_entity_offset(&self) -> u64 {
        match &self.frame {
            DesignComponentOccurrenceFrame::Fixed
            | DesignComponentOccurrenceFrame::EmptyAttributes => {
                self.byte_offset
                    + if matches!(self.frame, DesignComponentOccurrenceFrame::EmptyAttributes) {
                        Self::empty_attributes_shift()
                    } else {
                        0
                    }
                    + match self.placement {
                        DesignComponentOccurrencePlacement::Base
                        | DesignComponentOccurrencePlacement::Identity { .. } => BASE_OWNER_OFFSET,
                        DesignComponentOccurrencePlacement::Explicit { .. } => PLACED_OWNER_OFFSET,
                    }
                    + self.instance_name_bytes().unwrap_or_default()
                    + self.source_reference_shift()
                    - self.short_key_bytes()
            }
            DesignComponentOccurrenceFrame::FixedTyped { separated, role } => {
                self.byte_offset
                    + Self::typed_owner_offset(&self.placement, *separated, role.as_deref())
                    + self.instance_name_bytes().unwrap_or_default()
            }
            DesignComponentOccurrenceFrame::Attributed(frame) => frame.owner_entity_offset,
            DesignComponentOccurrenceFrame::LeadingFlag(frame) => {
                self.byte_offset + Self::leading_flag_owner_offset(&self.placement, frame)
            }
        }
    }

    /// Base or explicit local placement.
    pub(crate) fn placement(&self) -> &DesignComponentOccurrencePlacement {
        &self.placement
    }

    #[must_use]
    pub(crate) fn occurrence_ordinal(&self) -> u32 {
        match self.placement {
            DesignComponentOccurrencePlacement::Base => 1,
            DesignComponentOccurrencePlacement::Identity { ordinal } => ordinal.get(),
            DesignComponentOccurrencePlacement::Explicit { ordinal, .. } => ordinal.get(),
        }
    }

    #[must_use]
    pub(crate) fn transform(&self) -> Option<Located<SketchPlacementMatrix>> {
        match self.placement {
            DesignComponentOccurrencePlacement::Base
            | DesignComponentOccurrencePlacement::Identity { .. } => None,
            DesignComponentOccurrencePlacement::Explicit { transform, .. } => Some(Located {
                value: transform,
                offset: match &self.frame {
                    DesignComponentOccurrenceFrame::Attributed(frame) => {
                        frame.transform_offset.unwrap_or(self.byte_offset + 209)
                    }
                    DesignComponentOccurrenceFrame::Fixed => {
                        self.byte_offset + 209 + self.source_reference_shift()
                            - self.short_key_bytes()
                    }
                    DesignComponentOccurrenceFrame::EmptyAttributes => self.byte_offset
                        + cadmpeg_core::decode::u64_from_index(
                            crate::layout::local_component_occurrence_empty_attributes_prefix::LEN,
                        )
                        + self.source_reference_shift()
                        - self.short_key_bytes(),
                    DesignComponentOccurrenceFrame::FixedTyped { separated, .. } => {
                        self.byte_offset
                            + cadmpeg_core::decode::u64_from_index(if *separated {
                                crate::layout::local_component_occurrence_typed_prefix::LEN
                            } else {
                                crate::layout::local_component_occurrence_typed_compact_prefix::LEN
                            })
                    }
                    DesignComponentOccurrenceFrame::LeadingFlag(frame) => {
                        self.byte_offset
                            + if frame.source_placement.is_some() {
                                Self::leading_flag_body_offset(&self.placement, frame)
                                    + cadmpeg_core::decode::u64_from_index(leading_body::LEN)
                            } else {
                                cadmpeg_core::decode::u64_from_index(leading_prefix::LEN)
                            }
                    }
                },
            }),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct DesignComponentOccurrenceWire {
    /// Stable native record identity.
    id: String,
    /// Indexed-record class carrying this occurrence.
    class_tag: String,
    /// Indexed carrier record.
    record_index: u32,
    /// Byte offset of the indexed header.
    byte_offset: u64,
    /// Referenced component-definition record.
    component_record_index: u64,
    /// Carrier GUID at frame offset 44.
    component_guid: DesignRelaxedGuidText,
    /// Byte offset of the component GUID payload.
    component_guid_offset: u64,
    /// Stable placed-occurrence identity: a GUID or a decimal key.
    occurrence_guid: DesignOccurrenceKey,
    /// Byte offset of the occurrence GUID payload.
    occurrence_guid_offset: u64,
    /// One-based occurrence ordinal within the component definition.
    occurrence_ordinal: u32,
    /// Explicit local-to-model placement for placed occurrences.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_transform"
    )]
    transform: Option<SketchPlacementMatrix>,
    /// Byte offset of the explicit placement.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_transform_offset"
    )]
    transform_offset: Option<u64>,
    /// Root entity of the component naming space that contains this occurrence.
    owner_entity: u64,
    /// Byte offset of the owner-entity value.
    owner_entity_offset: u64,
    /// Members of an attributed frame; absent for the fixed frames.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_attributed_frame"
    )]
    attributed: Option<DesignAttributedOccurrenceWire>,
    /// Members of a leading-flag frame; absent for the other frames.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_leading_flag_frame"
    )]
    leading_flag: Option<DesignLeadingFlagOccurrenceFrame>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_fixed_path_discriminator"
    )]
    path_discriminator: Option<NonZeroU32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_occurrence_owner_type_guid"
    )]
    owner_type_guid: Option<DesignRelaxedGuidText>,
    /// Non-empty role string of a typed frame.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_occurrence_role"
    )]
    role: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_occurrence_current_pose"
    )]
    current_pose: Option<crate::records::xref::XrefCurrentPose>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_occurrence_operation_pose"
    )]
    operation_pose: Option<crate::records::xref::XrefOperationPose>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_occurrence_instance_name"
    )]
    instance_name: Option<String>,
    /// Source record of a fixed untyped frame; an attributed frame states its
    /// own in `attributed`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_fixed_source_record_index"
    )]
    source_record_index: Option<NonZeroU64>,
}

cadmpeg_core::named_optional_field!(
    deserialize_fixed_source_record_index,
    NonZeroU64,
    "source_record_index"
);

cadmpeg_core::named_optional_field!(deserialize_persistent_key, String, "persistent_key");
cadmpeg_core::named_optional_field!(deserialize_guid_marker, u8, "guid_marker");
cadmpeg_core::named_optional_field!(
    deserialize_source_transform,
    SketchPlacementMatrix,
    "source_transform"
);

/// Members of an attributed occurrence frame on the wire.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct DesignAttributedOccurrenceWire {
    /// The counted attribute run, in record order.
    attributes: Vec<DesignOccurrenceAttribute>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    property_names: Vec<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_persistent_key"
    )]
    persistent_key: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_property_map_record_index"
    )]
    property_map_record_index: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_guid_marker"
    )]
    guid_marker: Option<u8>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source_transform"
    )]
    source_transform: Option<SketchPlacementMatrix>,
    /// The ordinal prefix, widened to u16 for a one-byte prefix.
    ordinal_prefix: u16,
    /// Stored width of the ordinal prefix: 1 or 2 bytes.
    ordinal_prefix_bytes: u8,
    path_discriminator: u32,
    /// Cross-segment identity target after the occurrence key; zero for null.
    key_record_index: u64,
    key_segment_index: u32,
    /// Local reference to the source design record, when the frame stores one.
    #[serde(
        default,
        deserialize_with = "deserialize_source_record_index",
        skip_serializing_if = "Option::is_none"
    )]
    source_record_index: Option<u64>,
}

cadmpeg_core::named_optional_field!(deserialize_source_record_index, u64, "source_record_index");
cadmpeg_core::named_optional_field!(
    deserialize_property_map_record_index,
    u64,
    "property_map_record_index"
);

cadmpeg_core::named_optional_field!(
    deserialize_attributed_frame,
    DesignAttributedOccurrenceWire,
    "attributed"
);

cadmpeg_core::named_optional_field!(
    deserialize_leading_flag_frame,
    DesignLeadingFlagOccurrenceFrame,
    "leading_flag"
);

cadmpeg_core::named_optional_field!(
    deserialize_fixed_path_discriminator,
    NonZeroU32,
    "path_discriminator"
);
cadmpeg_core::named_optional_field!(
    deserialize_occurrence_owner_type_guid,
    DesignRelaxedGuidText,
    "owner_type_guid"
);
cadmpeg_core::named_optional_field!(deserialize_occurrence_role, String, "role");
cadmpeg_core::named_optional_field!(
    deserialize_occurrence_current_pose,
    crate::records::xref::XrefCurrentPose,
    "current_pose"
);

cadmpeg_core::named_optional_field!(
    deserialize_occurrence_operation_pose,
    crate::records::xref::XrefOperationPose,
    "operation_pose"
);

cadmpeg_core::named_optional_field!(
    deserialize_occurrence_instance_name,
    String,
    "instance_name"
);

impl Serialize for DesignComponentOccurrence {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct WireRef<'a> {
            id: &'a str,
            class_tag: &'a str,
            record_index: u32,
            byte_offset: u64,
            component_record_index: u64,
            component_guid: &'a DesignRelaxedGuidText,
            component_guid_offset: u64,
            occurrence_guid: &'a DesignOccurrenceKey,
            occurrence_guid_offset: u64,
            occurrence_ordinal: u32,
            #[serde(skip_serializing_if = "Option::is_none")]
            transform: Option<SketchPlacementMatrix>,
            #[serde(skip_serializing_if = "Option::is_none")]
            transform_offset: Option<u64>,
            owner_entity: u64,
            owner_entity_offset: u64,
            #[serde(skip_serializing_if = "Option::is_none")]
            attributed: Option<DesignAttributedOccurrenceWire>,
            #[serde(skip_serializing_if = "Option::is_none")]
            leading_flag: Option<&'a DesignLeadingFlagOccurrenceFrame>,
            #[serde(skip_serializing_if = "Option::is_none")]
            path_discriminator: Option<NonZeroU32>,
            #[serde(skip_serializing_if = "Option::is_none")]
            owner_type_guid: Option<&'a DesignRelaxedGuidText>,
            #[serde(skip_serializing_if = "Option::is_none")]
            role: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            current_pose: Option<&'a crate::records::xref::XrefCurrentPose>,
            #[serde(skip_serializing_if = "Option::is_none")]
            operation_pose: Option<&'a crate::records::xref::XrefOperationPose>,
            #[serde(skip_serializing_if = "Option::is_none")]
            instance_name: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            source_record_index: Option<NonZeroU64>,
        }
        let transform = self.transform();
        WireRef {
            id: &self.id,
            class_tag: self.class_tag.as_str(),
            record_index: self.record_index,
            byte_offset: self.byte_offset,
            component_record_index: self.component_record_index,
            component_guid: &self.component_guid,
            component_guid_offset: self.component_guid_offset(),
            occurrence_guid: &self.occurrence_guid,
            occurrence_guid_offset: self.occurrence_guid_offset(),
            occurrence_ordinal: self.occurrence_ordinal(),
            transform: transform.map(|frame| frame.value),
            transform_offset: transform.map(|frame| frame.offset),
            owner_entity: self.owner_entity,
            owner_entity_offset: self.owner_entity_offset(),
            attributed: self.attributed_wire(),
            leading_flag: self.leading_flag_frame(),
            path_discriminator: self.path_discriminator,
            owner_type_guid: self.owner_type_guid.as_ref(),
            role: self.typed_role(),
            current_pose: self.current_pose.as_ref(),
            operation_pose: self.operation_pose.as_ref(),
            instance_name: self.instance_name.as_deref(),
            source_record_index: self.fixed_source_record_index,
        }
        .serialize(serializer)
    }
}

#[cfg(test)]
impl From<DesignComponentOccurrence> for DesignComponentOccurrenceWire {
    fn from(value: DesignComponentOccurrence) -> Self {
        let occurrence_ordinal = value.occurrence_ordinal();
        let attributed = value.attributed_wire();
        let leading_flag = value.leading_flag_frame().cloned();
        let component_guid_offset = value.component_guid_offset();
        let occurrence_guid_offset = value.occurrence_guid_offset();
        let owner_entity_offset = value.owner_entity_offset();
        let transform = value.transform();
        let role = value.typed_role().map(str::to_owned);
        Self {
            id: value.id,
            class_tag: value.class_tag.into(),
            record_index: value.record_index,
            byte_offset: value.byte_offset,
            component_record_index: value.component_record_index,
            component_guid: value.component_guid,
            component_guid_offset,
            occurrence_guid: value.occurrence_guid,
            occurrence_guid_offset,
            occurrence_ordinal,
            transform: transform.map(|frame| frame.value),
            transform_offset: transform.map(|frame| frame.offset),
            owner_entity: value.owner_entity,
            owner_entity_offset,
            attributed,
            leading_flag,
            path_discriminator: value.path_discriminator,
            owner_type_guid: value.owner_type_guid,
            role,
            current_pose: value.current_pose,
            operation_pose: value.operation_pose,
            instance_name: value.instance_name,
            source_record_index: value.fixed_source_record_index,
        }
    }
}

impl TryFrom<DesignComponentOccurrenceWire> for DesignComponentOccurrence {
    type Error = String;
    fn try_from(value: DesignComponentOccurrenceWire) -> Result<Self, Self::Error> {
        if value.owner_type_guid.as_ref().is_some_and(|guid| {
            !guid
                .as_str()
                .eq_ignore_ascii_case(OCCURRENCE_OWNER_TYPE_GUID)
        }) {
            return Err("owner_type_guid disagrees with the occurrence owner type".into());
        }
        let transform = Located::from_wire(value.transform, value.transform_offset, "transform")?;
        let placement = match (value.occurrence_ordinal, transform) {
            (1, None) => DesignComponentOccurrencePlacement::Base,
            (ordinal, None) => DesignComponentOccurrencePlacement::Identity {
                ordinal: NonZeroU32::new(ordinal).ok_or("occurrence_ordinal must be nonzero")?,
            },
            (ordinal, Some(transform)) => DesignComponentOccurrencePlacement::Explicit {
                ordinal: NonZeroU32::new(ordinal).ok_or("occurrence_ordinal must be nonzero")?,
                transform: transform.value,
            },
        };
        let draft = DesignComponentOccurrenceDraft {
            id: value.id,
            class_tag: value.class_tag.try_into()?,
            record_index: value.record_index,
            byte_offset: value.byte_offset,
            component_record_index: value.component_record_index,
            component_guid: value.component_guid,
            occurrence_guid: value.occurrence_guid,
            placement,
            owner_entity: value.owner_entity,
        };
        if let Some(attributed) = value.attributed {
            if value.leading_flag.is_some() {
                return Err("an occurrence frame is either attributed or leading-flag".into());
            }
            if value.path_discriminator.is_some() {
                return Err("an attributed frame stores its discriminator in attributed".into());
            }
            if value.role.is_some() {
                return Err("only a typed fixed frame stores a role".into());
            }
            if value.source_record_index.is_some() {
                return Err("an attributed frame stores its source reference in attributed".into());
            }
            if attributed.source_record_index == Some(0) {
                return Err("an attributed frame's source reference names a nonzero record".into());
            }
            let mut record = Self::try_new_attributed(
                draft,
                DesignAttributedOccurrenceFrame {
                    attributes: attributed.attributes,
                    property_names: attributed.property_names,
                    persistent_key: attributed.persistent_key,
                    property_map_record_index: attributed.property_map_record_index,
                    guid_marker: attributed.guid_marker,
                    source_transform: attributed.source_transform,
                    ordinal_prefix: attributed.ordinal_prefix,
                    ordinal_prefix_bytes: attributed.ordinal_prefix_bytes,
                    path_discriminator: attributed.path_discriminator,
                    key_record_index: attributed.key_record_index,
                    key_segment_index: attributed.key_segment_index,
                    source_record_index: attributed.source_record_index,
                    component_guid_offset: value.component_guid_offset,
                    occurrence_guid_offset: value.occurrence_guid_offset,
                    transform_offset: value.transform_offset,
                    owner_entity_offset: value.owner_entity_offset,
                },
            )?;
            record.owner_type_guid = value.owner_type_guid;
            record.current_pose = value.current_pose;
            record.operation_pose = value.operation_pose;
            if let Some(name) = value.instance_name {
                record = record.with_instance_name(name)?;
            }
            return Ok(record);
        }
        let mut record = if let Some(frame) = value.leading_flag {
            if value.owner_type_guid.is_some() {
                return Err("a leading-flag frame stores no owner type".into());
            }
            if value.role.is_some() {
                return Err("only a typed fixed frame stores a role".into());
            }
            Self::try_new_leading_flag(draft, frame)?
        } else if value.component_guid_offset.checked_sub(value.byte_offset)
            == Some(cadmpeg_core::decode::u64_from_index(
                crate::layout::local_component_occurrence_typed_prefix::CARRIER_GUID + 4,
            ))
        {
            let name_bytes = value.instance_name.as_deref().map_or(0, |name| {
                cadmpeg_core::decode::u64_from_index(name.encode_utf16().count() * 2)
            });
            let separated = value
                .owner_entity_offset
                .checked_sub(value.byte_offset)
                .and_then(|offset| offset.checked_sub(name_bytes))
                == Some(Self::typed_owner_offset(
                    &draft.placement,
                    true,
                    value.role.as_deref(),
                ));
            Self::try_new_typed(draft, separated, value.role.clone())?
        } else if value.component_guid_offset.checked_sub(value.byte_offset)
            == Some(cadmpeg_core::decode::u64_from_index(
                crate::layout::local_component_occurrence_empty_attributes_prefix::CARRIER_GUID + 4,
            ))
        {
            if value.role.is_some() {
                return Err("only a typed fixed frame stores a role".into());
            }
            Self::try_new(draft)?.with_empty_attributes()?
        } else {
            if value.role.is_some() {
                return Err("only a typed fixed frame stores a role".into());
            }
            Self::try_new(draft)?
        };
        if let Some(source) = value.source_record_index {
            record = record.with_source_record(source)?;
        }
        if let Some(name) = value.instance_name {
            record = record.with_instance_name(name)?;
        }
        if record.has_unresolved_identity_ordinal() {
            return Err("occurrence_ordinal must be 1 when transform is absent".into());
        }
        if value.component_guid_offset != record.component_guid_offset() {
            return Err("component_guid_offset disagrees with byte_offset".into());
        }
        if value.occurrence_guid_offset != record.occurrence_guid_offset() {
            return Err("occurrence_guid_offset disagrees with byte_offset".into());
        }
        if value.transform_offset != record.transform().map(|transform| transform.offset) {
            return Err("transform_offset disagrees with byte_offset".into());
        }
        if value.owner_entity_offset != record.owner_entity_offset() {
            return Err("owner_entity_offset disagrees with byte_offset".into());
        }
        record.path_discriminator = value.path_discriminator;
        if value.owner_type_guid.is_some() {
            record.owner_type_guid = value.owner_type_guid;
        }
        record.current_pose = value.current_pose;
        record.operation_pose = value.operation_pose;
        Ok(record)
    }
}

/// Legacy component copy/paste construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignCopyPasteComponentOperation {
    /// Scope-owned relation record.
    pub(crate) relation_record_index: u32,
    /// Existing source occurrence carrier.
    pub(crate) source_occurrence_record_index: u32,
    /// Newly copied occurrence carrier.
    pub(crate) copied_occurrence_record_index: u32,
    /// Reusable component definition shared by source and copy.
    pub(crate) component_guid: DesignRelaxedGuidText,
    /// Existing source occurrence identity.
    pub(crate) source_occurrence_guid: DesignOccurrenceKey,
    /// Newly copied occurrence identity.
    pub(crate) copied_occurrence_guid: DesignOccurrenceKey,
    /// Source placement embedded by the scope.
    pub(crate) source_transform: SketchPlacementMatrix,
    /// Byte offset of the source placement.
    pub(crate) source_transform_offset: u64,
    /// Copied placement embedded by both scope and occurrence carrier.
    pub(crate) copied_transform: SketchPlacementMatrix,
    /// Byte offset of the scope-local copied placement.
    pub(crate) copied_transform_offset: u64,
}

#[cfg(test)]
mod tests;

mod identity_rewrite;
