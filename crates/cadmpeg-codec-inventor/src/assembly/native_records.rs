// SPDX-License-Identifier: Apache-2.0
//! The native records of the occurrences, instances, constraints, placements,
//! design views, and groundings of an assembly.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use super::constraints::GeometryCopy;
use crate::native::{
    AssemblyConstraintGeometryRecord, AssemblyConstraintHolderRecord, AssemblyConstraintRecord,
    AssemblyConstraintSideRecord, AssemblyGroundingRecord, AssemblyOccurrenceRecord,
    AssemblyPlacementRecordWire, ComponentInstanceRecord, DesignViewRepresentationRecord,
    DesignViewVisibilityOffRecord,
};

impl AssemblyOccurrenceRecord {
    pub(crate) fn from_occurrence(
        ctx: &DecodeContext<'_>,
        occurrence: &super::AssemblyOccurrence,
    ) -> Result<Self, CodecError> {
        ctx.charge_entities(1, "admit Inventor native assembly occurrence")?;
        let id = format!(
            "inventor:assembly:occurrence#{}-{}",
            occurrence.segment_token, occurrence.record_ordinal
        );
        let segment_token = occurrence.segment_token.clone();
        Ok(Self {
            id,
            segment_token,
            record_ordinal: occurrence.record_ordinal,
            header_value: occurrence.header_value,
            header_id: occurrence.header_id,
            next_reference: occurrence.next_reference,
            flags: occurrence.flags,
            owner_reference: occurrence.owner_reference,
            node_index: occurrence.node_index,
            state: occurrence.state,
            ordinal_key: occurrence.ordinal_key,
            related_references: occurrence.related_references.clone(),
            child_reference: occurrence.child_reference,
            occurrence_id: occurrence.occurrence_id,
        })
    }
}

impl ComponentInstanceRecord {
    pub(crate) fn from_instance(
        ctx: &DecodeContext<'_>,
        instance: &super::ComponentInstance,
    ) -> Result<Self, CodecError> {
        ctx.charge_entities(1, "admit Inventor native component instance")?;
        Ok(Self {
            id: format!(
                "inventor:assembly:component-instance#{}-{}",
                instance.segment_token, instance.record_ordinal
            ),
            segment_token: instance.segment_token.clone(),
            record_ordinal: instance.record_ordinal,
            header_id: instance.header_id,
            component_reference: instance.component_reference,
            reference_index: instance.reference_index,
            transform: instance.transform,
            occurrence_id: instance.occurrence_id,
            occurrence_key: instance.occurrence_key,
            instance_number: instance.instance_number,
        })
    }
}

impl AssemblyConstraintRecord {
    pub(crate) fn from_node(
        ctx: &DecodeContext<'_>,
        node: &super::constraints::ConstraintNode<'_>,
    ) -> Result<Self, CodecError> {
        ctx.charge_entities(1, "admit Inventor native assembly constraint")?;
        Ok(Self {
            id: format!(
                "inventor:assembly:constraint#{}-{}",
                node.segment_token, node.record_ordinal
            ),
            segment_token: node.segment_token.clone(),
            record_ordinal: node.record_ordinal,
            type_id: cadmpeg_core::text::lower_hex(&node.type_id),
            header_value: node.header_value,
            header_id: node.header_id,
            label_reference: node.label_reference,
            flags: node.flags,
            owner_reference: node.owner_reference,
            index: node.index,
            invariant: node.invariant,
            group_reference: node.group_reference,
            kind: node.kind,
            sides: node.sides.iter().map(Self::from_side).collect(),
            holders: node.holders.iter().map(Self::from_holder).collect(),
            status: node.status,
            number: node.number,
            bits: node.bits,
            suppressed: node.suppressed(),
            suffix_len: cadmpeg_core::decode::u64_from_index(node.suffix.window().len()),
            suffix_sha256: cadmpeg_ir::hash::sha256_hex(node.suffix.window()),
        })
    }

    fn from_side(side: &super::constraints::ConstraintSide<'_>) -> AssemblyConstraintSideRecord {
        AssemblyConstraintSideRecord {
            type_id: cadmpeg_core::text::lower_hex(&side.type_id),
            header_value: side.header_value,
            header_id: side.header_id,
            occurrence_reference: side.occurrence_reference,
            occurrence_ordinal: side.occurrence_ordinal,
            copy_reference: side.copy_reference,
            copy_ordinal: side.copy_ordinal,
            copy_type_id: cadmpeg_core::text::lower_hex(&side.copy_type_id),
            copy_payload_len: cadmpeg_core::decode::u64_from_index(
                side.copy_payload.window().len(),
            ),
            copy_payload_sha256: cadmpeg_ir::hash::sha256_hex(side.copy_payload.window()),
            path: side.path.clone(),
            geometry: Self::from_geometry(&side.geometry),
            suffix_len: cadmpeg_core::decode::u64_from_index(side.suffix.window().len()),
            suffix_sha256: cadmpeg_ir::hash::sha256_hex(side.suffix.window()),
        }
    }

    fn from_holder(holder: &super::constraints::ParameterHolder) -> AssemblyConstraintHolderRecord {
        AssemblyConstraintHolderRecord {
            role: holder.role,
            name: holder.parameter.name.clone(),
            nominal: holder.parameter.nominal,
            value: holder.parameter.value,
            unit_reference: holder.parameter.unit_reference,
            formula_reference: holder.parameter.formula_reference,
        }
    }

    fn from_geometry(
        geometry: &super::constraints::GeometryCopy,
    ) -> AssemblyConstraintGeometryRecord {
        match geometry {
            GeometryCopy::Plane { origin, u, v } => AssemblyConstraintGeometryRecord::Plane {
                origin: *origin,
                u: *u,
                v: *v,
            },
            GeometryCopy::Line { point, direction } => AssemblyConstraintGeometryRecord::Line {
                point: *point,
                direction: *direction,
            },
            GeometryCopy::Direction { direction } => AssemblyConstraintGeometryRecord::Direction {
                direction: *direction,
            },
            GeometryCopy::Point { point } => {
                AssemblyConstraintGeometryRecord::Point { point: *point }
            }
            GeometryCopy::Circle {
                centre,
                normal,
                major,
                radius,
            } => AssemblyConstraintGeometryRecord::Circle {
                centre: *centre,
                normal: *normal,
                major: *major,
                radius: *radius,
            },
            GeometryCopy::Cylinder {
                radius,
                point,
                axis,
            } => AssemblyConstraintGeometryRecord::Cylinder {
                radius: *radius,
                point: *point,
                axis: *axis,
            },
            GeometryCopy::Frame {
                origin,
                x_axis,
                y_axis,
                z_axis,
            } => AssemblyConstraintGeometryRecord::Frame {
                origin: *origin,
                x_axis: *x_axis,
                y_axis: *y_axis,
                z_axis: *z_axis,
            },
            GeometryCopy::Unread => AssemblyConstraintGeometryRecord::Unread,
        }
    }
}

impl AssemblyPlacementRecordWire {
    pub(crate) fn from_placement(placement: &super::AssemblyPlacement<'_>) -> Self {
        Self {
            id: format!(
                "inventor:assembly:placement#{}-{}",
                placement.segment_token, placement.record_ordinal
            ),
            segment_token: placement.segment_token.clone(),
            record_ordinal: placement.record_ordinal,
            header_id: placement.header_id,
            owner_reference: placement.owner_reference,
            attribute_reference: placement.attribute_reference,
            state: placement.state,
            transform_prefix: placement.transform_prefix,
            transform: placement.transform,
            branch: placement.branch,
            graphics_state: placement.graphics_state,
            occurrence_id: placement.occurrence_id,
            graphics_index: placement.graphics_index,
            object_reference: placement.object_reference,
            suffix_len: cadmpeg_core::decode::u64_from_index(placement.suffix.window().len()),
            suffix_sha256: cadmpeg_ir::hash::sha256_hex(placement.suffix.window()),
        }
    }
}

impl DesignViewRepresentationRecord {
    pub(crate) fn from_representation(
        ctx: &DecodeContext<'_>,
        representation: &super::DesignViewRepresentation<'_>,
    ) -> Result<Self, CodecError> {
        ctx.charge_entities(1, "admit Inventor design-view representation")?;
        Ok(Self {
            id: format!(
                "inventor:design-view:representation#{}-{}",
                representation.segment_token, representation.record_ordinal
            ),
            segment_token: representation.segment_token.clone(),
            record_ordinal: representation.record_ordinal,
            name: representation.name.clone(),
            member_references: representation.member_references.clone(),
            suffix_len: cadmpeg_core::decode::u64_from_index(representation.suffix.window().len()),
            suffix_sha256: cadmpeg_ir::hash::digest::Sha256Digest::digest(
                representation.suffix.window(),
            ),
        })
    }
}

impl DesignViewVisibilityOffRecord {
    pub(crate) fn from_state(
        ctx: &DecodeContext<'_>,
        state: &super::DesignViewVisibilityOff<'_>,
    ) -> Result<Self, CodecError> {
        ctx.charge_entities(1, "admit Inventor design-view visibility state")?;
        Ok(Self {
            id: format!(
                "inventor:design-view:visibility#{}-{}",
                state.segment_token, state.record_ordinal
            ),
            segment_token: state.segment_token.clone(),
            record_ordinal: state.record_ordinal,
            occurrence_path: state.occurrence_path.clone(),
            value: state.value,
            path_tail_len: cadmpeg_core::decode::u64_from_index(state.path_tail.window().len()),
            path_tail_sha256: cadmpeg_ir::hash::digest::Sha256Digest::digest(
                state.path_tail.window(),
            ),
            suffix_len: cadmpeg_core::decode::u64_from_index(state.suffix.window().len()),
            suffix_sha256: cadmpeg_ir::hash::digest::Sha256Digest::digest(state.suffix.window()),
        })
    }
}

impl AssemblyGroundingRecord {
    pub(crate) fn from_grounding(
        ctx: &DecodeContext<'_>,
        grounding: &super::OccurrenceGrounding<'_>,
    ) -> Result<Self, CodecError> {
        ctx.charge_entities(1, "admit Inventor assembly grounding")?;
        Ok(Self {
            id: format!(
                "inventor:assembly:grounding#{}-{}",
                grounding.segment_token, grounding.record_ordinal
            ),
            segment_token: grounding.segment_token.clone(),
            record_ordinal: grounding.record_ordinal,
            placement_key: grounding.placement_key,
            header_value: grounding.header_value,
            header_id: grounding.header_id,
            next_reference: grounding.next_reference,
            flags: grounding.flags,
            suffix_len: cadmpeg_core::decode::u64_from_index(grounding.suffix.window().len()),
            suffix_sha256: cadmpeg_ir::hash::digest::Sha256Digest::digest(
                grounding.suffix.window(),
            ),
        })
    }
}
