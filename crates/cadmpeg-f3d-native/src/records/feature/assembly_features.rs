// SPDX-License-Identifier: Apache-2.0
//! Component insert, derived instance, occurrence and copy-paste component features.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::bytes::{PLAIN_LOCAL_REFERENCE_LEN, TYPED_LOCAL_REFERENCE_LEN};
use crate::layout::local_component_occurrence_empty_attributes_prefix as empty_prefix;
use crate::layout::local_component_occurrence_empty_attributes_sourced_prefix as empty_sourced_prefix;
use crate::layout::local_component_occurrence_leading_flag_body as leading_body;
use crate::layout::local_component_occurrence_leading_flag_prefix as leading_prefix;
use crate::layout::local_component_occurrence_prefix as fixed_prefix;
use crate::layout::local_component_occurrence_sourced_prefix as sourced_prefix;
use crate::records::identity::Located;
use crate::records::mesh::{DesignGuidText, DesignOccurrenceKey, DesignRelaxedGuidText};
use crate::records::references::DesignClassTag;
use crate::records::sketch_placement::{placements_agree, SketchPlacementMatrix};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_ir::ids::OccurrenceId;
use serde::{Deserialize, Serialize};
use std::num::{NonZeroU32, NonZeroU64};

pub const OCCURRENCE_PLACEMENT_TYPE_GUID: &str = "CE2913AA-CFE0-4F04-9102-24424ED3BCFA";
pub const DERIVED_INSTANCE_RELATION_TYPE_GUID: &str = "2D6E13A1-BBEF-4FB3-9277-00D99F634136";
pub fn legacy_identity_insert_class(class_tag: &str) -> bool {
    !matches!(class_tag, "296" | "410" | "414" | "426" | "434")
}

pub const TYPED_COMPONENT_INSERT_FRAME_LENGTH: u64 = 584;

const TYPED_INSERT_SCOPE_TAIL: u64 = 196;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InsertPrologueHead {
    TenZero,
    Marked,
    MarkedShifted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InsertPrologueForm {
    pub head: InsertPrologueHead,
    pub typed: bool,
    pub matrix: bool,
}

impl InsertPrologueForm {
    const fn new(head: InsertPrologueHead, typed: bool, matrix: bool) -> Self {
        Self {
            head,
            typed,
            matrix,
        }
    }

    pub fn length(self) -> u64 {
        use crate::layout::component_insert_identity_scope_272_prefix as fourteen_byte_head_identity;
        use crate::layout::component_insert_identity_scope_276_prefix as shifted_identity;
        use crate::layout::component_insert_identity_scope_shifted_prefix as ten_zero_identity;
        use crate::layout::component_insert_matrix_scope_400_prefix as fourteen_byte_head_matrix;
        use crate::layout::component_insert_matrix_scope_404_prefix as shifted_matrix;
        use crate::layout::component_insert_scope_283_262_385 as ten_zero_matrix;
        use InsertPrologueHead::{Marked, MarkedShifted, TenZero};
        const TYPED_EXTRA: usize = TYPED_LOCAL_REFERENCE_LEN - PLAIN_LOCAL_REFERENCE_LEN;
        const TYPED_TEN_ZERO_IDENTITY: u64 = u64_from_index(ten_zero_identity::LEN + TYPED_EXTRA);
        const TYPED_TEN_ZERO_MATRIX: u64 =
            u64_from_index(ten_zero_matrix::ZERO_AFTER_NULL_GUID + TYPED_EXTRA);
        const TYPED_MARKED_IDENTITY: u64 =
            u64_from_index(fourteen_byte_head_identity::LEN + TYPED_EXTRA);
        const TYPED_MARKED_MATRIX: u64 =
            u64_from_index(fourteen_byte_head_matrix::LEN + TYPED_EXTRA);
        const TYPED_SHIFTED_IDENTITY: u64 = u64_from_index(shifted_identity::LEN + TYPED_EXTRA);
        const TYPED_SHIFTED_MATRIX: u64 = u64_from_index(shifted_matrix::LEN + TYPED_EXTRA);
        match (self.typed, self.head, self.matrix) {
            (false, TenZero, false) => u64_from_index(ten_zero_identity::LEN),
            (false, TenZero, true) => u64_from_index(ten_zero_matrix::ZERO_AFTER_NULL_GUID),
            (false, Marked, false) => u64_from_index(fourteen_byte_head_identity::LEN),
            (false, Marked, true) => u64_from_index(fourteen_byte_head_matrix::LEN),
            (false, MarkedShifted, false) => u64_from_index(shifted_identity::LEN),
            (false, MarkedShifted, true) => u64_from_index(shifted_matrix::LEN),
            (true, TenZero, false) => TYPED_TEN_ZERO_IDENTITY,
            (true, TenZero, true) => TYPED_TEN_ZERO_MATRIX,
            (true, Marked, false) => TYPED_MARKED_IDENTITY,
            (true, Marked, true) => TYPED_MARKED_MATRIX,
            (true, MarkedShifted, false) => TYPED_SHIFTED_IDENTITY,
            (true, MarkedShifted, true) => TYPED_SHIFTED_MATRIX,
        }
    }
}

pub const MARKED_HEAD_SHIFT: usize =
    crate::layout::component_insert_identity_scope_compact::OCCURRENCE_IDENTITY
        - crate::layout::component_insert_identity_scope_shifted_prefix::OCCURRENCE_IDENTITY;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InsertTailForm {
    pub frame_length: u64,
    pub tail: u64,
    pub prologue: InsertPrologueForm,
    pub read_as: u64,
    pub transform: Option<usize>,
}

impl InsertTailForm {
    pub fn admits(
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

pub const INSERT_TAIL_FORMS: [InsertTailForm; 7] = {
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
            Some({
                const TRANSFORM: usize = typed_matrix::TRANSFORM + MARKED_HEAD_SHIFT;
                TRANSFORM
            }),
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

pub fn component_insert_tail_form(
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
    const PREFIX_AFTER_GUID: u64 =
        u64_from_index(ten_zero_matrix::REFERENCE_COUNT - ten_zero_matrix::ZERO_AFTER_NULL_GUID);
    scope
        .reference_count_offset()
        .checked_sub(scope.byte_offset())?
        .checked_sub(PREFIX_AFTER_GUID)
}

/// Whether the prologue of a `Component Insert` scope can store its insertion
/// matrix at the stream offset `transform`, or no matrix for `None`.
pub fn component_insert_prologue_places(
    scope: &super::scope::DesignParameterScope,
    transform: Option<u64>,
) -> bool {
    use crate::layout::component_insert_matrix_scope_404_prefix as shifted_matrix;
    use InsertPrologueHead::{Marked, MarkedShifted, TenZero};
    const FROM_TRANSFORM: u64 = u64_from_index(shifted_matrix::LEN - shifted_matrix::TRANSFORM);
    let Some(length) = component_insert_prologue_length(scope) else {
        return false;
    };
    let known = [TenZero, Marked, MarkedShifted].into_iter().any(|head| {
        [false, true].into_iter().any(|typed| {
            InsertPrologueForm::new(head, typed, transform.is_some()).length() == length
        })
    });
    known
        && transform.is_none_or(|transform| {
            transform.checked_add(FROM_TRANSFORM) == scope.byte_offset().checked_add(length)
        })
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DesignComponentInsertScope {
    pub construction: Option<DesignComponentInsertConstruction>,
    pub unresolved_placement: Option<DesignComponentInsertPlacement>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignComponentInsertPlacement {
    pub occurrence_identity: u64,
    pub matrix: Option<Located<SketchPlacementMatrix>>,
    /// Carrier record that the scope's exact relation record names.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_placement_carrier_record_index"
    )]
    pub carrier_record_index: Option<u32>,
    /// Source occurrence key of the carrier and the offset of its string
    /// payload. Absent when the carrier was not found or gives no key.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_placement_occurrence_key"
    )]
    pub occurrence_key: Option<Located<DesignRelaxedGuidText>>,
}

cadmpeg_core::named_optional_field!(
    deserialize_placement_carrier_record_index,
    u32,
    "carrier_record_index"
);
cadmpeg_core::named_optional_field!(
    deserialize_placement_occurrence_key,
    Located<DesignRelaxedGuidText>,
    "occurrence_key"
);

impl DesignComponentInsertPlacement {
    pub fn transform(&self) -> &SketchPlacementMatrix {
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
#[derive(Debug, PartialEq, Deserialize, Clone)]
#[serde(try_from = "DesignComponentInsertConstructionWire")]
pub struct DesignComponentInsertConstruction {
    /// Scope-owned relation record.
    pub relation_record_index: u32,
    /// Grouped occurrence carrier named by the relation record.
    pub carrier_record_index: u32,
    /// Eight-byte occurrence identity carried by the scope prologue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurrence_identity: Option<u64>,
    /// Occurrence role joining the carrier to the external-reference table.
    /// A role can be a GUID, a GUID with a URN suffix, or a version URN.
    pub neutron_role: String,
    /// Byte offset of the occurrence-role string payload.
    pub neutron_role_offset: u64,
    /// Source occurrence key of the carrier and the offset of its string
    /// payload.
    pub occurrence_key: Option<Located<DesignRelaxedGuidText>>,
    /// Whether an attributed carrier of the 400-byte matrix scope stores another
    /// pose than the scope: the occurrence moved after the insertion.
    pub carrier_moved: bool,
    /// Whether the occurrence key yields to an equal key of another record. The
    /// key of an attributed carrier that is read with a 272-, 276-, 400- or
    /// 404-byte frame does not yield.
    pub key_yields: bool,
    /// Explicit scope-local placement and its optional repeated carrier location.
    /// Absence is the encoded identity form.
    pub placement: Option<DesignComponentInsertMatrix>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DesignComponentInsertMatrix {
    pub scope: Located<SketchPlacementMatrix>,
    pub carrier_offset: Option<u64>,
}

impl DesignComponentInsertConstruction {
    #[must_use]
    pub fn transform(&self) -> &SketchPlacementMatrix {
        self.placement
            .as_ref()
            .map_or(&SketchPlacementMatrix::IDENTITY, |matrix| {
                &matrix.scope.value
            })
    }

    #[must_use]
    pub fn transform_offset(&self) -> Option<u64> {
        self.placement.as_ref().map(|matrix| matrix.scope.offset)
    }

    #[must_use]
    pub fn carrier_transform_offset(&self) -> Option<u64> {
        self.placement
            .as_ref()
            .and_then(|matrix| matrix.carrier_offset)
    }
}

crate::wire_forms::wire_forms! {
    /// External occurrence and placement joined through a `Component Insert` scope.
    #[derive(Debug, Clone, PartialEq, Deserialize)]
    struct DesignComponentInsertConstructionWire;
    #[derive(Serialize)]
    struct DesignComponentInsertConstructionWireRef<'a>;
    {
        /// Scope-owned relation record.
        relation_record_index: u32,
        /// Grouped occurrence carrier named by the relation record.
        carrier_record_index: u32,
        /// Eight-byte occurrence identity carried by the scope prologue.
        #[serde(default, deserialize_with = "deserialize_occurrence_identity", skip_serializing_if = "Option::is_none")]
        occurrence_identity: Option<u64>,
        /// Occurrence-role GUID joining the carrier to the external-reference table.
        /// The role also accepts a GUID prefix followed by an underscore and URN, beyond relaxed GUID text.
        neutron_role: String => &'a str,
        /// Byte offset of the occurrence-role string payload.
        neutron_role_offset: u64,
        /// Source occurrence key of the carrier.
        #[serde(default, deserialize_with = "deserialize_occurrence_key", skip_serializing_if = "Option::is_none")]
        occurrence_key: Option<DesignRelaxedGuidText> => Option<&'a DesignRelaxedGuidText>,
        /// Byte offset of the source occurrence key's string payload.
        #[serde(default, deserialize_with = "deserialize_occurrence_key_offset", skip_serializing_if = "Option::is_none")]
        occurrence_key_offset: Option<u64>,
        /// Whether an attributed carrier of the 400-byte matrix scope stores another
        /// pose than the scope.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        carrier_moved: bool,
        /// Whether the occurrence key yields to an equal key of another record.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        key_yields: bool,
        /// Row-major local occurrence transform in centimetres.
        transform: SketchPlacementMatrix,
        /// Byte offset of the first scope-local transform scalar. `None` is the
        /// stored identity form, which has no scalar block.
        #[serde(default, deserialize_with = "deserialize_transform_offset", skip_serializing_if = "Option::is_none")]
        transform_offset: Option<u64>,
        /// Byte offset of the equal transform's first scalar in the grouped
        /// carrier; absent when the carrier stores no scalar block.
        #[serde(default, deserialize_with = "deserialize_carrier_transform_offset", skip_serializing_if = "Option::is_none")]
        carrier_transform_offset: Option<u64>,
    }
}

impl Serialize for DesignComponentInsertConstruction {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        DesignComponentInsertConstructionWireRef {
            relation_record_index: self.relation_record_index,
            carrier_record_index: self.carrier_record_index,
            occurrence_identity: self.occurrence_identity,
            neutron_role: &self.neutron_role,
            neutron_role_offset: self.neutron_role_offset,
            occurrence_key: self.occurrence_key.as_ref().map(|key| &key.value),
            occurrence_key_offset: self.occurrence_key.as_ref().map(|key| key.offset),
            carrier_moved: self.carrier_moved,
            key_yields: self.key_yields,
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
        let placement = wire
            .transform
            .stored_at(wire.transform_offset)?
            .map(|scope| DesignComponentInsertMatrix {
                scope,
                carrier_offset: wire.carrier_transform_offset,
            });
        if placement.is_none() && wire.carrier_transform_offset.is_some() {
            return Err("carrier_transform_offset requires transform_offset".into());
        }
        let occurrence_key = match (wire.occurrence_key, wire.occurrence_key_offset) {
            (Some(value), Some(offset)) => Some(Located { value, offset }),
            (None, None) => None,
            _ => return Err("occurrence_key and occurrence_key_offset occur together".into()),
        };
        if wire.carrier_moved && (placement.is_none() || wire.carrier_transform_offset.is_some()) {
            return Err("carrier_moved requires a transform that only the scope stores".into());
        }
        if wire.key_yields && occurrence_key.is_none() {
            return Err("key_yields requires occurrence_key".into());
        }
        Ok(Self {
            relation_record_index: wire.relation_record_index,
            carrier_record_index: wire.carrier_record_index,
            occurrence_identity: wire.occurrence_identity,
            neutron_role: wire.neutron_role,
            neutron_role_offset: wire.neutron_role_offset,
            occurrence_key,
            carrier_moved: wire.carrier_moved,
            key_yields: wire.key_yields,
            placement,
        })
    }
}

/// The projected occurrences that a scope places, in stored order, each once.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignPlacedOccurrences {
    pub occurrences: Vec<OccurrenceId>,
    /// Records of the placed sources that join no projected occurrence.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unjoined: Vec<u64>,
    /// The occurrence whose mirror image a step of a component-mirror item
    /// places. A step that copies a component inside a mirrored one has none.
    #[serde(
        default,
        deserialize_with = "deserialize_mirror_seed",
        skip_serializing_if = "Option::is_none"
    )]
    pub mirror_seed: Option<OccurrenceId>,
}

cadmpeg_core::named_optional_field!(deserialize_mirror_seed, OccurrenceId, "mirror_seed");

impl DesignPlacedOccurrences {
    pub fn joined(occurrence: OccurrenceId) -> Self {
        Self {
            occurrences: vec![occurrence],
            ..Self::default()
        }
    }

    pub fn complete(&self) -> bool {
        !self.occurrences.is_empty() && self.unjoined.is_empty()
    }
}

/// Local component occurrence joined through a `DerivedInstance` scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignDerivedInstanceConstruction {
    /// Scope prologue record referenced by the fixed field at scope offset 22.
    pub reference: DesignDerivedInstanceReference,
    pub placements: Vec<DesignDerivedInstanceSourcePlacement>,
    pub auxiliary_pairs: Vec<DesignDerivedInstanceAuxiliaryPair>,
    pub repeated_references: Vec<DesignDerivedInstanceReference>,
    pub primary_reference: DesignDerivedInstanceReference,
    pub context_placement: DesignDerivedInstancePlacement,
    pub trailer_guid: DesignRelaxedGuidText,
    pub sources: Vec<DesignDerivedInstanceSource>,
    /// What the step copies, where the prologue reference names a
    /// component-mirror item.
    #[serde(
        default,
        deserialize_with = "deserialize_component_mirror",
        skip_serializing_if = "Option::is_none"
    )]
    pub component_mirror: Option<DesignComponentMirrorStep>,
}

cadmpeg_core::named_optional_field!(
    deserialize_component_mirror,
    DesignComponentMirrorStep,
    "component_mirror"
);
cadmpeg_core::named_optional_field!(
    deserialize_component_mirror_plane,
    DesignComponentMirrorPlane,
    "plane"
);
cadmpeg_core::named_optional_field!(deserialize_plane_identity, u64, "identity");

/// One step of a component-mirror item: the component occurrence that the
/// step copies, and the mirror plane of the item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignComponentMirrorStep {
    /// The keys of the copied occurrence and the occurrences that contain it,
    /// outermost first. Empty where the step names no such path.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub seed_path: Vec<DesignOccurrenceKey>,
    #[serde(
        default,
        deserialize_with = "deserialize_component_mirror_plane",
        skip_serializing_if = "Option::is_none"
    )]
    pub plane: Option<DesignComponentMirrorPlane>,
}

/// The plane of a component-mirror item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignComponentMirrorPlane {
    /// The record that selects the plane.
    pub selection_record_index: u32,
    /// Entity identity of the selected plane.
    #[serde(
        default,
        deserialize_with = "deserialize_plane_identity",
        skip_serializing_if = "Option::is_none"
    )]
    pub identity: Option<u64>,
    /// The frame whose third column is the plane normal, in centimetres.
    pub placement: SketchPlacementMatrix,
}

impl DesignDerivedInstanceConstruction {
    pub fn places_no_source(&self) -> bool {
        self.placements.is_empty()
    }

    pub fn placement_for(&self, target: u64) -> Option<DesignDerivedInstancePlacement> {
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
            .all(|placement| placements_agree(placement.value(), first.value()))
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
pub struct DesignDerivedInstanceSource {
    pub reference: DesignDerivedInstanceReference,
    #[serde(
        default,
        deserialize_with = "deserialize_derived_source_relation",
        skip_serializing_if = "Option::is_none"
    )]
    pub relation: Option<DesignDerivedInstanceRelation>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignDerivedInstanceSourcePlacement {
    pub reference: DesignDerivedInstanceReference,
    pub placement: DesignDerivedInstancePlacement,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignDerivedInstanceAuxiliaryPair {
    pub auxiliary: DesignDerivedInstanceReference,
    pub relation: DesignDerivedInstanceReference,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignDerivedInstanceRelation {
    pub carrier_reference: DesignDerivedInstanceReference,
    pub middle_reference: DesignDerivedInstanceReference,
    pub scope_reference: DesignDerivedInstanceReference,
    #[serde(
        default,
        deserialize_with = "deserialize_derived_relation_carrier",
        skip_serializing_if = "Option::is_none"
    )]
    pub carrier: Option<DesignDerivedInstanceCarrier>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignDerivedInstanceCarrier {
    pub component_record_index: u64,
    pub component_guid: DesignRelaxedGuidText,
    pub occurrence_guid: DesignOccurrenceKey,
    pub transform: SketchPlacementMatrix,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DesignDerivedInstancePlacement {
    Identity {
        flag_offset: u64,
    },
    Matrix {
        value: [[cadmpeg_ir::scalar::FiniteReal; 4]; 4],
        offset: u64,
    },
}

impl DesignDerivedInstancePlacement {
    pub fn value(&self) -> [[f64; 4]; 4] {
        match self {
            Self::Identity { .. } => SketchPlacementMatrix::IDENTITY.into(),
            Self::Matrix { value, .. } => {
                value.map(|row| row.map(cadmpeg_ir::scalar::FiniteReal::get))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignDerivedInstanceReference {
    pub target: u64,
    #[serde(
        default,
        deserialize_with = "deserialize_derived_reference_type_guid",
        skip_serializing_if = "Option::is_none"
    )]
    pub type_guid: Option<DesignGuidText>,
}

impl DesignDerivedInstanceReference {
    pub fn plain(target: u64) -> Self {
        Self {
            target,
            type_guid: None,
        }
    }

    pub fn matches_type(&self, expected: &str) -> bool {
        self.type_guid
            .as_ref()
            .is_none_or(|guid| guid.as_str().eq_ignore_ascii_case(expected))
    }
}

const BASE_OWNER_OFFSET: u64 = 219;
const PLACED_OWNER_OFFSET: u64 = 347;
const MATRIX_BYTES: u64 = 128;
/// Bytes that the reference to a source record adds to a fixed frame.
pub const SOURCE_REFERENCE_SHIFT: usize =
    sourced_prefix::COMPONENT_REFERENCE_REPEAT - fixed_prefix::COMPONENT_REFERENCE_REPEAT;
/// Bytes of the reference to a source record.
pub const SOURCE_REFERENCE_BYTES: usize =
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
#[derive(Debug, PartialEq, Deserialize, Clone)]
#[serde(try_from = "DesignComponentOccurrenceWire")]
pub struct DesignComponentOccurrence {
    /// Stable native record identity.
    pub id: String,
    /// Indexed-record class carrying this occurrence.
    pub class_tag: DesignClassTag,
    /// Indexed carrier record.
    pub record_index: u32,
    /// Byte offset of the indexed header.
    byte_offset: u64,
    /// Referenced component-definition record.
    pub component_record_index: u64,
    /// Carrier GUID.
    pub component_guid: DesignRelaxedGuidText,
    /// Stable placed-occurrence identity: a GUID or a decimal key.
    pub occurrence_guid: DesignOccurrenceKey,
    /// Base occurrence or a placed occurrence with its ordinal and matrix.
    placement: DesignComponentOccurrencePlacement,
    /// Root entity of the component naming space that contains this occurrence.
    pub owner_entity: u64,
    /// The carrier frame form.
    frame: DesignComponentOccurrenceFrame,
    pub path_discriminator: Option<NonZeroU32>,
    pub owner_type_guid: Option<DesignRelaxedGuidText>,
    /// The current world pose from a component-path carrier.
    pub current_pose: Option<crate::records::xref::XrefCurrentPose>,
    /// The definition-local pose retained from a direct operation table.
    pub operation_pose: Option<crate::records::xref::XrefOperationPose>,
    /// Local component-path records that name this occurrence and its component
    /// but have an unread pose.
    pub unread_pose_records: Vec<u64>,
    /// The nonempty instance name the frame stores before its owner.
    instance_name: Option<String>,
    /// The source record that a fixed untyped frame references.
    fixed_source_record_index: Option<NonZeroU64>,
    component_guid_offset: u64,
    occurrence_guid_offset: u64,
    owner_entity_offset: u64,
}

pub const OCCURRENCE_OWNER_TYPE_GUID: &str = "904F885E-D859-4755-A7EF-6EBED8732FAD";
pub const OCCURRENCE_SOURCE_TYPE_GUID: &str = "8ACBA2E5-5A4C-4438-8351-276DE96E6982";

#[derive(Debug, Clone, PartialEq)]
pub enum DesignComponentOccurrenceFrame {
    /// The 229-byte identity frame or the 357-byte matrix frame.
    Fixed,
    EmptyAttributes,
    FixedTyped {
        separated: bool,
        role: Option<String>,
    },
    Attributed(Box<DesignAttributedOccurrenceFrame>),
    LeadingFlag(DesignLeadingFlagOccurrenceFrame),
}

/// Source frame and references of a leading-flag occurrence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignLeadingFlagOccurrenceFrame {
    /// The little-endian u16 before the occurrence ordinal.
    pub ordinal_prefix: u16,
    /// Marked same-segment record reference after the occurrence GUID.
    pub record_reference: u64,
    /// Source placement when it differs from the closing local placement.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source_placement"
    )]
    pub source_placement: Option<DesignOccurrenceSourcePlacement>,
}

cadmpeg_core::named_optional_field!(
    deserialize_source_placement,
    DesignOccurrenceSourcePlacement,
    "source_placement"
);

/// The saved source frame before the occurrence metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignOccurrenceSourcePlacement {
    /// An absent matrix is the source identity flag.
    pub transform: Option<SketchPlacementMatrix>,
}

/// The members of an attributed occurrence frame that the fixed frames do not
/// have, and its field offsets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignAttributedOccurrenceFrame {
    /// The counted attribute run, in record order.
    pub attributes: Vec<DesignOccurrenceAttribute>,
    /// Ordered property names in the optional object prelude.
    pub property_names: Vec<String>,
    /// Persistent object key in that prelude.
    pub persistent_key: Option<String>,
    /// Record that maps the prelude's property names to GUIDs.
    pub property_map_record_index: Option<u64>,
    /// Source identity flag between the ordinal and carrier GUID.
    pub guid_marker: Option<u8>,
    pub source_transform: Option<SketchPlacementMatrix>,
    /// The ordinal prefix, widened to u16 for a one-byte prefix.
    pub ordinal_prefix: u16,
    /// Stored width of the ordinal prefix: 1 or 2 bytes.
    pub ordinal_prefix_bytes: u8,
    pub path_discriminator: u32,
    /// Cross-segment identity target after the occurrence key; zero for null.
    pub key_record_index: u64,
    /// Segment ID of the identity target; zero with a null target.
    pub key_segment_index: u32,
    /// Local reference to the source design record, when the frame stores one.
    pub source_record_index: Option<u64>,
    /// Byte offset of the carrier GUID payload.
    pub component_guid_offset: u64,
    /// Byte offset of the occurrence key payload.
    pub occurrence_guid_offset: u64,
    /// Byte offset of the matrix, when the frame stores one.
    pub transform_offset: Option<u64>,
    /// Byte offset of the owner-entity value.
    pub owner_entity_offset: u64,
}

/// One named attribute of an attributed occurrence frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignOccurrenceAttribute {
    /// LP-ASCII attribute name.
    pub name: String,
    /// The attribute value.
    pub value: DesignOccurrenceAttributeValue,
}

/// The value of an occurrence attribute, by its stored type.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(rename_all = "snake_case", tag = "type", content = "value")]
pub enum DesignOccurrenceAttributeValue {
    /// `IntrinsicMetaTypebool`: one byte, `0` or `1`.
    Bool(bool),
    /// `IntrinsicMetaTypeHString`: an LP-ASCII string.
    Text(String),
    /// `IntrinsicMetaTypeIString`: an LP-UTF16 string.
    InternedText(String),
    /// `IntrinsicMetaTypeuint64`: an unsigned integer.
    Unsigned(u64),
    /// `IntrinsicMetaTypedouble`: a finite real number.
    Real(cadmpeg_ir::scalar::FiniteReal),
    /// A reference, a number that is not finite, or a string outside printable
    /// ASCII. The value stays in the source record.
    Unread,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DesignComponentOccurrenceDraft {
    pub id: String,
    pub class_tag: DesignClassTag,
    pub record_index: u32,
    pub byte_offset: u64,
    pub component_record_index: u64,
    pub component_guid: DesignRelaxedGuidText,
    pub occurrence_guid: DesignOccurrenceKey,
    pub placement: DesignComponentOccurrencePlacement,
    pub owner_entity: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DesignComponentOccurrencePlacement {
    Base,
    Identity {
        ordinal: NonZeroU32,
    },
    Explicit {
        ordinal: NonZeroU32,
        transform: SketchPlacementMatrix,
    },
}

impl DesignComponentOccurrence {
    pub fn try_new(draft: DesignComponentOccurrenceDraft) -> Result<Self, String> {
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
        let mut record = Self {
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
            unread_pose_records: Vec::new(),
            instance_name: None,
            fixed_source_record_index: None,
            component_guid_offset: 0,
            occurrence_guid_offset: 0,
            owner_entity_offset: 0,
        };
        record
            .refresh_offsets()
            .ok_or("component occurrence offsets overflow byte_offset")?;
        Ok(record)
    }

    /// Whether another frame places the same component at the same pose under
    /// the same owner.
    pub fn states_as(&self, other: &Self) -> bool {
        self.component_record_index == other.component_record_index
            && self.owner_entity == other.owner_entity
            && self.occurrence_ordinal() == other.occurrence_ordinal()
            && self.stands_at(other.pose())
    }

    /// Whether this occurrence stands at `placement`.
    pub fn stands_at(&self, placement: SketchPlacementMatrix) -> bool {
        self.pose().agrees_with(placement)
    }

    /// The placement of this occurrence: the identity when it stores no matrix.
    pub fn pose(&self) -> SketchPlacementMatrix {
        self.transform()
            .map_or(SketchPlacementMatrix::IDENTITY, |frame| frame.value)
    }

    pub fn is_class_256_first_matrix(&self) -> bool {
        self.class_tag.as_str() == "256"
            && matches!(
                self.placement,
                DesignComponentOccurrencePlacement::Explicit { ordinal, .. } if ordinal.get() == 1
            )
    }

    pub fn with_empty_attributes(mut self) -> Result<Self, String> {
        self.owner_entity_offset()
            .checked_add(Self::empty_attributes_shift())
            .ok_or("component occurrence offsets overflow byte_offset")?;
        self.frame = DesignComponentOccurrenceFrame::EmptyAttributes;
        self.refresh_offsets()
            .ok_or("component occurrence offsets overflow byte_offset")?;
        Ok(self)
    }

    /// Give a fixed untyped frame the source record that it references. The
    /// reference moves the matrix and the owner entity.
    pub fn with_source_record(mut self, source: NonZeroU64) -> Result<Self, String> {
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
        self.refresh_offsets()
            .ok_or("component occurrence offsets overflow byte_offset")?;
        Ok(self)
    }

    /// Whether this is a fixed untyped frame with a source reference.
    pub fn has_fixed_source_record(&self) -> bool {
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
    pub fn with_instance_name(mut self, name: String) -> Result<Self, String> {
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
        self.refresh_offsets()
            .ok_or("component occurrence offsets overflow byte_offset")?;
        Ok(self)
    }

    fn short_key_bytes(&self) -> u64 {
        let units = self.occurrence_guid.as_str().encode_utf16().count();
        GUID_KEY_UNITS
            .checked_sub(units)
            .and_then(|shorter| shorter.checked_mul(2))
            .map_or(0, cadmpeg_core::decode::u64_from_index)
    }

    pub fn instance_name(&self) -> Option<&str> {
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
        const SHIFT: u64 = cadmpeg_core::decode::u64_from_index(
            crate::layout::local_component_occurrence_empty_attributes_prefix::LEN
                - crate::layout::local_component_occurrence_prefix::LEN,
        );
        SHIFT
    }

    pub fn try_new_typed(
        draft: DesignComponentOccurrenceDraft,
        separated: bool,
        role: Option<String>,
    ) -> Result<Self, String> {
        if role.as_deref().is_some_and(str::is_empty) {
            return Err("a typed occurrence states a non-empty role or none".into());
        }
        let last_offset = Self::typed_owner_offset(&draft.placement, separated, role.as_deref())
            .ok_or("component occurrence offsets overflow byte_offset")?;
        draft
            .byte_offset
            .checked_add(last_offset)
            .ok_or("component occurrence offsets overflow byte_offset")?;
        let mut record = Self::try_new(draft)?;
        record.frame = DesignComponentOccurrenceFrame::FixedTyped { separated, role };
        record.owner_type_guid = Some(OCCURRENCE_OWNER_TYPE_GUID.to_owned().try_into()?);
        record
            .refresh_offsets()
            .ok_or("component occurrence offsets overflow byte_offset")?;
        Ok(record)
    }

    fn typed_owner_offset(
        placement: &DesignComponentOccurrencePlacement,
        separated: bool,
        role: Option<&str>,
    ) -> Option<u64> {
        use crate::layout::{
            local_component_occurrence_typed_compact_prefix as compact,
            local_component_occurrence_typed_identity_tail as identity,
            local_component_occurrence_typed_matrix_tail as matrix,
            local_component_occurrence_typed_prefix as typed,
        };
        const SEPARATED_EXPLICIT: usize = typed::LEN + matrix::OWNER_REFERENCE + 1;
        const COMPACT_EXPLICIT: usize = compact::LEN + matrix::OWNER_REFERENCE + 1;
        const SEPARATED_PLAIN: usize = typed::LEN + identity::OWNER_REFERENCE + 1;
        const COMPACT_PLAIN: usize = compact::LEN + identity::OWNER_REFERENCE + 1;
        let role_bytes = match role {
            Some(role) => role.encode_utf16().count().checked_mul(2)?,
            None => 0,
        };
        let base = match placement {
            DesignComponentOccurrencePlacement::Explicit { .. } if separated => SEPARATED_EXPLICIT,
            DesignComponentOccurrencePlacement::Explicit { .. } => COMPACT_EXPLICIT,
            _ if separated => SEPARATED_PLAIN,
            _ => COMPACT_PLAIN,
        };
        Some(cadmpeg_core::decode::u64_from_index(
            role_bytes.checked_add(base)?,
        ))
    }

    pub fn try_new_attributed(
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
        record
            .refresh_offsets()
            .ok_or("component occurrence offsets overflow byte_offset")?;
        Ok(record)
    }

    pub fn try_new_leading_flag(
        draft: DesignComponentOccurrenceDraft,
        frame: DesignLeadingFlagOccurrenceFrame,
    ) -> Result<Self, String> {
        Self::leading_flag_owner_offset(&draft.placement, &frame)
            .and_then(|offset| draft.byte_offset.checked_add(offset))
            .ok_or("component occurrence offsets overflow byte_offset")?;
        let mut record = Self::try_new(draft)?;
        record.frame = DesignComponentOccurrenceFrame::LeadingFlag(frame);
        record
            .refresh_offsets()
            .ok_or("component occurrence offsets overflow byte_offset")?;
        Ok(record)
    }

    fn leading_flag_matrix_bytes(placement: &DesignComponentOccurrencePlacement) -> u64 {
        match placement {
            DesignComponentOccurrencePlacement::Explicit { .. } => MATRIX_BYTES,
            DesignComponentOccurrencePlacement::Base
            | DesignComponentOccurrencePlacement::Identity { .. } => 0,
        }
    }

    fn leading_flag_body_offset(
        placement: &DesignComponentOccurrencePlacement,
        frame: &DesignLeadingFlagOccurrenceFrame,
    ) -> Option<u64> {
        const PREFIX_LEN: u64 = cadmpeg_core::decode::u64_from_index(leading_prefix::LEN);
        let tail = frame.source_placement.as_ref().map_or_else(
            || Self::leading_flag_matrix_bytes(placement),
            |source| {
                if source.transform.is_some() {
                    MATRIX_BYTES
                } else {
                    0
                }
            },
        );
        PREFIX_LEN.checked_add(tail)
    }

    fn leading_flag_owner_offset(
        placement: &DesignComponentOccurrencePlacement,
        frame: &DesignLeadingFlagOccurrenceFrame,
    ) -> Option<u64> {
        const BODY_AND_OWNER: u64 = cadmpeg_core::decode::u64_from_index(
            leading_body::LEN
                + crate::layout::local_component_occurrence_identity_tail::OWNER_ENTITY,
        );
        Self::leading_flag_body_offset(placement, frame)?
            .checked_add(BODY_AND_OWNER)?
            .checked_add(Self::leading_flag_matrix_bytes(placement))
    }

    #[must_use]
    pub fn source_record_index(&self) -> Option<u64> {
        match &self.frame {
            DesignComponentOccurrenceFrame::Attributed(frame) => frame.source_record_index,
            _ => self.fixed_source_record_index.map(NonZeroU64::get),
        }
    }

    pub fn needs_object_pose_proof(&self) -> bool {
        matches!(&self.frame, DesignComponentOccurrenceFrame::Attributed(frame) if !frame.property_names.is_empty() && frame.guid_marker.is_none())
    }

    pub fn lacks_attribute_run(&self) -> bool {
        const UNMARKED_CARRIER_GUID: u64 = cadmpeg_core::decode::u64_from_index(
            crate::layout::local_component_occurrence_unmarked_prefix::CARRIER_GUID + 4,
        );
        matches!(&self.frame, DesignComponentOccurrenceFrame::Attributed(frame)
        if frame.component_guid_offset.checked_sub(self.byte_offset)
            == Some(UNMARKED_CARRIER_GUID))
    }

    pub fn grounded_to_parent(&self) -> Option<bool> {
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

    pub fn has_one_byte_ordinal_prefix_one(&self) -> bool {
        matches!(&self.frame, DesignComponentOccurrenceFrame::Attributed(frame) if frame.ordinal_prefix_bytes == 1 && frame.ordinal_prefix == 1)
    }

    pub fn has_marked_object_prelude(&self) -> bool {
        matches!(&self.frame, DesignComponentOccurrenceFrame::Attributed(frame) if !frame.property_names.is_empty() && frame.guid_marker.is_some())
    }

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

    pub fn is_leading_flag(&self) -> bool {
        self.leading_flag_frame().is_some()
    }

    fn leading_flag_frame(&self) -> Option<&DesignLeadingFlagOccurrenceFrame> {
        match &self.frame {
            DesignComponentOccurrenceFrame::LeadingFlag(frame) => Some(frame),
            DesignComponentOccurrenceFrame::Fixed
            | DesignComponentOccurrenceFrame::EmptyAttributes
            | DesignComponentOccurrenceFrame::FixedTyped { .. }
            | DesignComponentOccurrenceFrame::Attributed(_) => None,
        }
    }

    pub fn typed_role(&self) -> Option<&str> {
        match &self.frame {
            DesignComponentOccurrenceFrame::FixedTyped { role, .. } => role.as_deref(),
            _ => None,
        }
    }

    pub fn byte_offset(&self) -> u64 {
        self.byte_offset
    }

    fn compute_guid_offsets(&self) -> Option<(u64, u64)> {
        use cadmpeg_core::decode::u64_from_index;
        const EMPTY_CARRIER_GUID: u64 = u64_from_index(
            crate::layout::local_component_occurrence_empty_attributes_prefix::CARRIER_GUID + 4,
        );
        const EMPTY_OCCURRENCE_GUID: u64 = u64_from_index(
            crate::layout::local_component_occurrence_empty_attributes_prefix::OCCURRENCE_GUID + 4,
        );
        const TYPED_CARRIER_GUID: u64 = u64_from_index(
            crate::layout::local_component_occurrence_typed_prefix::CARRIER_GUID + 4,
        );
        const TYPED_OCCURRENCE_GUID: u64 = u64_from_index(
            crate::layout::local_component_occurrence_typed_prefix::OCCURRENCE_GUID + 4,
        );
        const LEADING_CARRIER_GUID: u64 = u64_from_index(leading_body::CARRIER_GUID + 4);
        const LEADING_OCCURRENCE_GUID: u64 = u64_from_index(leading_body::OCCURRENCE_GUID + 4);
        let (base, component, occurrence) = match &self.frame {
            DesignComponentOccurrenceFrame::Fixed => (self.byte_offset, 48, 124),
            DesignComponentOccurrenceFrame::EmptyAttributes => {
                (self.byte_offset, EMPTY_CARRIER_GUID, EMPTY_OCCURRENCE_GUID)
            }
            DesignComponentOccurrenceFrame::FixedTyped { .. } => {
                (self.byte_offset, TYPED_CARRIER_GUID, TYPED_OCCURRENCE_GUID)
            }
            DesignComponentOccurrenceFrame::Attributed(frame) => {
                return Some((frame.component_guid_offset, frame.occurrence_guid_offset));
            }
            DesignComponentOccurrenceFrame::LeadingFlag(frame) => (
                Self::leading_flag_body_offset(&self.placement, frame)
                    .and_then(|off| self.byte_offset.checked_add(off))?,
                LEADING_CARRIER_GUID,
                LEADING_OCCURRENCE_GUID,
            ),
        };
        Some((base.checked_add(component)?, base.checked_add(occurrence)?))
    }

    fn compute_owner_entity_offset(&self) -> Option<u64> {
        match &self.frame {
            DesignComponentOccurrenceFrame::Fixed
            | DesignComponentOccurrenceFrame::EmptyAttributes => {
                let shift = if matches!(self.frame, DesignComponentOccurrenceFrame::EmptyAttributes)
                {
                    Self::empty_attributes_shift()
                } else {
                    0
                };
                let placement_offset = match self.placement {
                    DesignComponentOccurrencePlacement::Base
                    | DesignComponentOccurrencePlacement::Identity { .. } => BASE_OWNER_OFFSET,
                    DesignComponentOccurrencePlacement::Explicit { .. } => PLACED_OWNER_OFFSET,
                };
                self.byte_offset
                    .checked_add(shift)?
                    .checked_add(placement_offset)?
                    .checked_add(self.instance_name_bytes()?)?
                    .checked_add(self.source_reference_shift())?
                    .checked_sub(self.short_key_bytes())
            }
            DesignComponentOccurrenceFrame::FixedTyped { separated, role } => {
                Self::typed_owner_offset(&self.placement, *separated, role.as_deref())
                    .and_then(|off| self.byte_offset.checked_add(off))?
                    .checked_add(self.instance_name_bytes()?)
            }
            DesignComponentOccurrenceFrame::Attributed(frame) => Some(frame.owner_entity_offset),
            DesignComponentOccurrenceFrame::LeadingFlag(frame) => {
                Self::leading_flag_owner_offset(&self.placement, frame)
                    .and_then(|off| self.byte_offset.checked_add(off))
            }
        }
    }

    fn refresh_offsets(&mut self) -> Option<()> {
        let (component_guid_offset, occurrence_guid_offset) = self.compute_guid_offsets()?;
        let owner_entity_offset = self.compute_owner_entity_offset()?;
        self.component_guid_offset = component_guid_offset;
        self.occurrence_guid_offset = occurrence_guid_offset;
        self.owner_entity_offset = owner_entity_offset;
        Some(())
    }

    pub fn component_guid_offset(&self) -> u64 {
        self.component_guid_offset
    }

    fn occurrence_guid_offset(&self) -> u64 {
        self.occurrence_guid_offset
    }

    fn owner_entity_offset(&self) -> u64 {
        self.owner_entity_offset
    }

    pub fn placement(&self) -> &DesignComponentOccurrencePlacement {
        &self.placement
    }

    #[must_use]
    pub fn occurrence_ordinal(&self) -> u32 {
        match self.placement {
            DesignComponentOccurrencePlacement::Base => 1,
            DesignComponentOccurrencePlacement::Identity { ordinal } => ordinal.get(),
            DesignComponentOccurrencePlacement::Explicit { ordinal, .. } => ordinal.get(),
        }
    }

    #[must_use]
    pub fn transform(&self) -> Option<Located<SketchPlacementMatrix>> {
        match self.placement {
            DesignComponentOccurrencePlacement::Base
            | DesignComponentOccurrencePlacement::Identity { .. } => None,
            DesignComponentOccurrencePlacement::Explicit { transform, .. } => {
                let offset = match &self.frame {
                    DesignComponentOccurrenceFrame::Attributed(frame) => frame
                        .transform_offset
                        .or_else(|| self.byte_offset.checked_add(209))?,
                    DesignComponentOccurrenceFrame::Fixed => self
                        .byte_offset
                        .checked_add(209)?
                        .checked_add(self.source_reference_shift())?
                        .checked_sub(self.short_key_bytes())?,
                    DesignComponentOccurrenceFrame::EmptyAttributes => self
                        .byte_offset
                        .checked_add(cadmpeg_core::decode::u64_from_index(
                            crate::layout::local_component_occurrence_empty_attributes_prefix::LEN,
                        ))?
                        .checked_add(self.source_reference_shift())?
                        .checked_sub(self.short_key_bytes())?,
                    DesignComponentOccurrenceFrame::FixedTyped { separated, .. } => self
                        .byte_offset
                        .checked_add(cadmpeg_core::decode::u64_from_index(if *separated {
                            crate::layout::local_component_occurrence_typed_prefix::LEN
                        } else {
                            crate::layout::local_component_occurrence_typed_compact_prefix::LEN
                        }))?,
                    DesignComponentOccurrenceFrame::LeadingFlag(frame) => {
                        let rel = if frame.source_placement.is_some() {
                            Self::leading_flag_body_offset(&self.placement, frame)?.checked_add(
                                cadmpeg_core::decode::u64_from_index(leading_body::LEN),
                            )?
                        } else {
                            cadmpeg_core::decode::u64_from_index(leading_prefix::LEN)
                        };
                        self.byte_offset.checked_add(rel)?
                    }
                };
                Some(Located {
                    value: transform,
                    offset,
                })
            }
        }
    }
}

crate::wire_forms::wire_forms! {
    #[derive(Deserialize)]
    struct DesignComponentOccurrenceWire;
    #[derive(Serialize)]
    struct DesignComponentOccurrenceWireRef<'a>;
    {
        /// Stable native record identity.
        id: String => &'a str,
        /// Indexed-record class carrying this occurrence.
        class_tag: String => &'a str,
        /// Indexed carrier record.
        record_index: u32,
        /// Byte offset of the indexed header.
        byte_offset: u64,
        /// Referenced component-definition record.
        component_record_index: u64,
        /// Carrier GUID at frame offset 44.
        component_guid: DesignRelaxedGuidText => &'a DesignRelaxedGuidText,
        /// Byte offset of the component GUID payload.
        component_guid_offset: u64,
        /// Stable placed-occurrence identity: a GUID or a decimal key.
        occurrence_guid: DesignOccurrenceKey => &'a DesignOccurrenceKey,
        /// Byte offset of the occurrence GUID payload.
        occurrence_guid_offset: u64,
        /// One-based occurrence ordinal within the component definition.
        occurrence_ordinal: u32,
        /// Explicit local-to-model placement for placed occurrences.
        #[serde(default, deserialize_with = "deserialize_transform", skip_serializing_if = "Option::is_none")]
        transform: Option<SketchPlacementMatrix>,
        /// Byte offset of the explicit placement.
        #[serde(default, deserialize_with = "deserialize_transform_offset", skip_serializing_if = "Option::is_none")]
        transform_offset: Option<u64>,
        /// Root entity of the component naming space that contains this occurrence.
        owner_entity: u64,
        /// Byte offset of the owner-entity value.
        owner_entity_offset: u64,
        /// Members of an attributed frame; absent for the fixed frames.
        #[serde(default, deserialize_with = "deserialize_attributed_frame", skip_serializing_if = "Option::is_none")]
        attributed: Option<DesignAttributedOccurrenceWire>,
        /// Members of a leading-flag frame; absent for the other frames.
        #[serde(default, deserialize_with = "deserialize_leading_flag_frame", skip_serializing_if = "Option::is_none")]
        leading_flag: Option<DesignLeadingFlagOccurrenceFrame> => Option<&'a DesignLeadingFlagOccurrenceFrame>,
        #[serde(default, deserialize_with = "deserialize_fixed_path_discriminator", skip_serializing_if = "Option::is_none")]
        path_discriminator: Option<NonZeroU32>,
        #[serde(default, deserialize_with = "deserialize_occurrence_owner_type_guid", skip_serializing_if = "Option::is_none")]
        owner_type_guid: Option<DesignRelaxedGuidText> => Option<&'a DesignRelaxedGuidText>,
        /// Non-empty role string of a typed frame.
        #[serde(default, deserialize_with = "deserialize_occurrence_role", skip_serializing_if = "Option::is_none")]
        role: Option<String> => Option<&'a str>,
        #[serde(default, deserialize_with = "deserialize_occurrence_current_pose", skip_serializing_if = "Option::is_none")]
        current_pose: Option<crate::records::xref::XrefCurrentPose> => Option<&'a crate::records::xref::XrefCurrentPose>,
        #[serde(default, deserialize_with = "deserialize_occurrence_operation_pose", skip_serializing_if = "Option::is_none")]
        operation_pose: Option<crate::records::xref::XrefOperationPose> => Option<&'a crate::records::xref::XrefOperationPose>,
        #[serde(default, skip_serializing_if = "<[u64]>::is_empty")]
        unread_pose_records: Vec<u64> => &'a [u64],
        #[serde(default, deserialize_with = "deserialize_occurrence_instance_name", skip_serializing_if = "Option::is_none")]
        instance_name: Option<String> => Option<&'a str>,
        /// Source record of a fixed untyped frame; an attributed frame states its
        /// own in `attributed`.
        #[serde(default, deserialize_with = "deserialize_fixed_source_record_index", skip_serializing_if = "Option::is_none")]
        source_record_index: Option<NonZeroU64>,
    }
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
        let transform = self.transform();
        DesignComponentOccurrenceWireRef {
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
            unread_pose_records: &self.unread_pose_records,
            instance_name: self.instance_name.as_deref(),
            source_record_index: self.fixed_source_record_index,
        }
        .serialize(serializer)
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
            record.unread_pose_records = value.unread_pose_records;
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
            == Some({
                const TYPED_CARRIER_GUID: u64 = cadmpeg_core::decode::u64_from_index(
                    crate::layout::local_component_occurrence_typed_prefix::CARRIER_GUID + 4,
                );
                TYPED_CARRIER_GUID
            })
        {
            let name_bytes = match value.instance_name.as_deref() {
                Some(name) => cadmpeg_core::decode::u64_from_index(
                    name.encode_utf16()
                        .count()
                        .checked_mul(2)
                        .ok_or("instance name length overflows")?,
                ),
                None => 0,
            };
            let separated = value
                .owner_entity_offset
                .checked_sub(value.byte_offset)
                .and_then(|offset| offset.checked_sub(name_bytes))
                == Self::typed_owner_offset(&draft.placement, true, value.role.as_deref());
            Self::try_new_typed(draft, separated, value.role.clone())?
        } else if value.component_guid_offset.checked_sub(value.byte_offset)
            == Some({
                const EMPTY_CARRIER_GUID: u64 = cadmpeg_core::decode::u64_from_index(
                    crate::layout::local_component_occurrence_empty_attributes_prefix::CARRIER_GUID
                        + 4,
                );
                EMPTY_CARRIER_GUID
            })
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
        record.unread_pose_records = value.unread_pose_records;
        Ok(record)
    }
}

/// Legacy component copy/paste construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignCopyPasteComponentOperation {
    /// Scope-owned relation record.
    pub relation_record_index: u32,
    /// Existing source occurrence carrier.
    pub source_occurrence_record_index: u32,
    /// Newly copied occurrence carrier.
    pub copied_occurrence_record_index: u32,
    /// Reusable component definition shared by source and copy.
    pub component_guid: DesignRelaxedGuidText,
    /// Existing source occurrence identity.
    pub source_occurrence_guid: DesignOccurrenceKey,
    /// Newly copied occurrence identity.
    pub copied_occurrence_guid: DesignOccurrenceKey,
    /// Source placement embedded by the scope.
    pub source_transform: SketchPlacementMatrix,
    /// Byte offset of the source placement. Absent when a flag states the identity.
    pub source_transform_offset: Option<u64>,
    /// Copied placement embedded by both scope and occurrence carrier.
    pub copied_transform: SketchPlacementMatrix,
    /// Byte offset of the scope-local copied placement. Absent when a flag states
    /// the identity.
    pub copied_transform_offset: Option<u64>,
}

#[cfg(test)]
mod tests;
