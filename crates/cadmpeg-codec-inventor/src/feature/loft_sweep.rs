// SPDX-License-Identifier: Apache-2.0
//! Loft section references and sweep controls.

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;

use super::{
    parse_property, PmDcFeatureProperty, PmDcFeaturePropertyKind, PmDcFeaturePropertyPayload,
    PmDcFeatureReferenceFamily, PmDcKernelEntityLink,
};
use crate::pmdc::{reference_list, type_id_string, PmDcReference};

pub(crate) mod controls;
pub(super) mod projection;
pub(crate) mod slots;
pub(crate) mod sweep;

pub(crate) fn retained_control_losses(
    nodes: super::node::Nodes<'_>,
    refused_surface_lofts: &std::collections::HashSet<String>,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    use slots::Family;

    let mut sweeps = 0_usize;
    let mut lofts = 0_usize;
    let mut surface_lofts = 0_usize;
    for (node, kind) in nodes.native() {
        if kind == Family::Sweep.native_name() {
            sweeps += 1;
        } else if kind == Family::SolidLoft.native_name() {
            lofts += 1;
        } else if kind == Family::SurfaceLoft.native_name()
            && !refused_surface_lofts.contains(&node.record)
        {
            surface_lofts += 1;
        }
    }
    let mut losses = Vec::new();
    losses.extend(crate::loss::InventorLossCode::FeatureSweepControlsUnresolved.counted(sweeps, |sweeps| format!(
            "Retained {sweeps} native Inventor sweep feature(s): the operands, controls, or complete per-feature result topology do not close the neutral sweep construction."
        )));
    losses.extend(crate::loss::InventorLossCode::FeatureLoftControlsUnresolved.counted(lofts, |lofts| format!(
            "Construction operands remain native for {lofts} Inventor loft feature(s): the section conditions, operands, controls, or complete per-feature result topology do not close the neutral loft construction."
        )));
    losses.extend(crate::loss::InventorLossCode::FeatureSurfaceLoftSectionsNative.counted(surface_lofts, |surface_lofts| format!(
            "Retained {surface_lofts} native Inventor surface loft feature(s): the section selections do not close the neutral loft construction."
        )));
    losses
}

#[derive(Clone)]
pub(crate) enum ResolvedSelection {
    Profile(super::maps::ProfileRead),
    Path(super::operation::PathRead),
}

pub(crate) fn native_path_losses<'a>(
    operations: impl IntoIterator<Item = &'a super::operation::Operation>,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    use super::operation::{Operation, PathRead};

    let (mut native_paths, mut wire_paths) = (0_usize, 0_usize);
    for operation in operations {
        match operation {
            Operation::Sweep {
                path: PathRead::Native(_),
                ..
            } => native_paths += 1,
            Operation::Sweep {
                path: PathRead::Wire { .. },
                ..
            } => wire_paths += 1,
            _ => {}
        }
    }
    let mut losses = Vec::new();
    losses.extend(crate::loss::InventorLossCode::FeatureSweepPathNative.counted(native_paths, |native_paths| format!(
            "Retained {native_paths} native Inventor sweep path(s): the selected wire requires a complete directed sketch curve or input body edge join (DE-06)."
        )));
    losses.extend(crate::loss::InventorLossCode::FeatureSweepPathWireAssumed.counted(wire_paths, |wire_paths| format!(
            "Retained {wire_paths} Inventor sweep path(s) as stored straight wire edges with their end points and midpoints: the chain order and travel direction run from the stored first edge, and the tangents are the chord directions (DE-06)."
        )));
    losses
}

pub(super) const SECTION_LIST_TYPE: [u8; 16] = [
    0x50, 0x9e, 0x2f, 0x31, 0xd1, 0x11, 0x03, 0x44, 0x00, 0x08, 0x81, 0xba, 0x32, 0xa3, 0xdc, 0x09,
];
pub(crate) const SECTION_TYPE: [u8; 16] = [
    0xe8, 0x50, 0x31, 0x4b, 0xd1, 0x11, 0xd6, 0x41, 0x00, 0x08, 0x80, 0xba, 0x32, 0xa3, 0xdc, 0x09,
];
pub(super) const FACE_LOOP_PARTICIPANT_TYPE: [u8; 16] = [
    0x7c, 0xa8, 0x82, 0xb3, 0xf4, 0x45, 0xb9, 0xff, 0xfe, 0x4a, 0x74, 0x86, 0x10, 0x48, 0x13, 0xa4,
];
pub(super) const FACE_LOOP_GROUP_TYPE: [u8; 16] = [
    0xb5, 0x70, 0x49, 0xda, 0xcb, 0x41, 0xe6, 0x9b, 0xd6, 0x69, 0xc1, 0xab, 0x1e, 0xc8, 0x9a, 0xf8,
];
pub(super) const FACE_LOOP_ALT_GROUP_TYPE: [u8; 16] = [
    0x53, 0x20, 0x79, 0xee, 0xd4, 0x4e, 0x16, 0xb5, 0x0a, 0xf2, 0x19, 0xa3, 0x54, 0x16, 0x35, 0x4f,
];
pub(crate) const SECTION_CONDITION_TYPE: [u8; 16] = [
    0x6c, 0x1c, 0x6c, 0x3c, 0x9a, 0x43, 0xe3, 0x94, 0x73, 0x18, 0xe2, 0xbb, 0xd0, 0xc3, 0x9f, 0xf8,
];
pub(crate) const LOFT_MODE_TYPE: [u8; 16] = [
    0x02, 0xe2, 0xe3, 0xe0, 0xd1, 0x11, 0x48, 0x09, 0x00, 0x08, 0x4e, 0xba, 0x32, 0xa3, 0xdc, 0x09,
];
pub(super) const SWEEP_MODE_TYPE: [u8; 16] = [
    0xb7, 0x84, 0x9c, 0xa2, 0x6d, 0x48, 0x11, 0xe3, 0x8b, 0x95, 0xb3, 0xa0, 0x60, 0x51, 0xb4, 0x40,
];
pub(super) const SWEEP_ORIENTATION_TYPE: [u8; 16] = [
    0xed, 0x2e, 0xf0, 0x31, 0x90, 0x4b, 0x9b, 0x04, 0xd7, 0x99, 0x18, 0xb9, 0x1f, 0x16, 0x19, 0xc8,
];
pub(super) const SWEEP_SCALING_TYPE: [u8; 16] = [
    0xe2, 0x11, 0xb0, 0x5c, 0x3e, 0x46, 0x58, 0x3e, 0x92, 0x8a, 0x0c, 0xbf, 0x3a, 0x08, 0x58, 0x34,
];
pub(crate) const POINT_MAP_TYPE: [u8; 16] = [
    0xf0, 0xfc, 0xb1, 0x04, 0xd6, 0x11, 0xef, 0x62, 0xd3, 0x97, 0x3a, 0xad, 0x7f, 0x7b, 0xbf, 0x66,
];
pub(crate) const MAPPED_POINT_TYPE: [u8; 16] = [
    0xc0, 0x8e, 0xf7, 0xcd, 0xd6, 0x11, 0x68, 0x89, 0xbe, 0xf1, 0x47, 0xad, 0x7f, 0x45, 0x82, 0x82,
];

pub(super) fn parse_sections(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    parse_property(source, version, "loft section list", |cursor| {
        Ok(PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::LoftSections,
            items: reference_list(cursor, 2, "loft section list")?,
        })
    })
}

pub(super) fn parse_section(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    parse_property(source, version, "loft section", |cursor| {
        let entity_link = cursor.reference("loft section entity link")?;
        let value = cursor.u8("loft section value")?;
        let condition = cursor.reference("loft section condition")?;
        let parameters = [
            cursor.reference("loft section first parameter")?,
            cursor.reference("loft section second parameter")?,
        ];
        let map_value = cursor.u32("loft section map value")?;
        let marker = cursor.u32("loft section map marker")?;
        let count = cursor.u32("loft section map count")?;
        if map_value != 0 || marker != 0x3000_0007 || count != 0 {
            return Err(CodecError::malformed(
                "Inventor loft section requires an empty type-7 map",
            ));
        }
        let source_value = cursor.u32("loft section source value")?;
        let option = cursor.reference("loft section option")?;
        Ok(PmDcFeaturePropertyKind::LoftSection {
            entity_link,
            value,
            condition,
            parameters,
            map_value,
            source_value,
            option,
        })
    })
}

pub(super) fn parse_face_loop_participant(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    parse_property(source, version, "loft face-loop participant", |cursor| {
        let face_item = cursor.reference("loft face-loop participant face item")?;
        let edge_items = reference_list(cursor, 2, "loft face-loop participant edge items")?;
        let group = cursor.reference("loft face-loop participant group")?;
        let value = cursor.u32("loft face-loop participant value")?;
        if face_item.index() == 0 || edge_items.references().is_empty() || group.index() == 0 {
            return Err(CodecError::malformed(
                "Inventor loft face-loop participant has an empty link",
            ));
        }
        Ok(PmDcFeaturePropertyKind::LoftFaceLoopParticipant {
            face_item,
            edge_items,
            group,
            value,
        })
    })
}

pub(super) fn parse_face_loop_group(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    let (header, state, items, owner) = crate::pmdc::parse_state_record(
        source,
        version,
        "loft face-loop group state",
        "loft face-loop group",
        |cursor, header, state| {
            Ok((
                header,
                state,
                reference_list(cursor, 2, "loft face-loop group items")?,
                cursor.reference("loft face-loop group owner")?,
            ))
        },
    )?;
    if state != -1 || items.references().is_empty() || owner.index() == 0 {
        return Err(CodecError::malformed(
            "Inventor loft face-loop group has an invalid state or empty link",
        ));
    }
    Ok(super::property(
        version,
        header,
        PmDcFeaturePropertyKind::LoftFaceLoopGroup {
            state,
            items,
            owner,
        },
    ))
}

pub(super) fn parse_point_map(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    parse_property(source, version, "loft mapped-point list", |cursor| {
        let items = reference_list(cursor, 2, "loft mapped-point list")?;
        Ok(PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::MappedPoints,
            items,
        })
    })
}

pub(super) fn parse_mapped_point(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    parse_property(source, version, "loft mapped point", |cursor| {
        let curve = cursor.reference("loft mapped-point curve")?;
        let endpoint = cursor.f64("loft mapped-point endpoint")?;
        Ok(PmDcFeaturePropertyKind::MappedPoint { curve, endpoint })
    })
}

pub(crate) fn valid_references<'a, 'b>(
    property: &PmDcFeatureProperty,
    type_at: impl Fn(u32) -> Option<&'a str>,
    link_at: impl Fn(u32) -> Option<&'b PmDcKernelEntityLink>,
) -> bool {
    let type_id = property.identity.type_id.as_str();
    let kind_matches_type = if type_id == type_id_string(SECTION_TYPE) {
        matches!(property.kind, PmDcFeaturePropertyKind::LoftSection { .. })
    } else if type_id == type_id_string(SECTION_LIST_TYPE) {
        matches!(
            property.kind,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::LoftSections,
                ..
            }
        )
    } else if type_id == type_id_string(FACE_LOOP_PARTICIPANT_TYPE) {
        matches!(
            property.kind,
            PmDcFeaturePropertyKind::LoftFaceLoopParticipant { .. }
        )
    } else if type_id == type_id_string(FACE_LOOP_GROUP_TYPE) {
        matches!(
            property.kind,
            PmDcFeaturePropertyKind::LoftFaceLoopGroup { .. }
        )
    } else if [
        SECTION_CONDITION_TYPE,
        LOFT_MODE_TYPE,
        SWEEP_MODE_TYPE,
        SWEEP_ORIENTATION_TYPE,
        SWEEP_SCALING_TYPE,
    ]
    .into_iter()
    .any(|control| type_id == type_id_string(control))
    {
        matches!(
            property.kind,
            PmDcFeaturePropertyKind::Enumeration {
                family: super::PmDcFeatureEnumFamily::Auxiliary,
                ..
            }
        )
    } else {
        true
    };
    let entity_link_type = type_id_string(super::KERNEL_ENTITY_LINK_TYPE);
    let body_type = type_id_string(crate::kernel::KERNEL_RECORD_TYPE_ID);
    let condition_type = type_id_string(SECTION_CONDITION_TYPE);
    let parameter_type = type_id_string(crate::design::PARAMETER_FULL_TYPE);
    let boolean_type = type_id_string(super::BOOLEAN_TYPE);
    let section_type = type_id_string(SECTION_TYPE);
    if !kind_matches_type {
        return false;
    }
    let referenced_type = |reference: PmDcReference| reference.record_ordinal().and_then(&type_at);
    match &property.kind {
        PmDcFeaturePropertyKind::LoftSection {
            entity_link,
            condition,
            parameters,
            map_value,
            option,
            ..
        } => {
            *map_value == 0
                && property.identity.type_id.as_str() == type_id_string(SECTION_TYPE)
                && referenced_type(*entity_link) == Some(entity_link_type.as_str())
                && entity_link
                    .record_ordinal()
                    .and_then(link_at)
                    .is_some_and(|link| {
                        link.identity.segment_token == property.identity.segment_token
                            && Some(link.identity.record_ordinal) == entity_link.record_ordinal()
                            && link.identity.type_id.as_str() == entity_link_type
                            && link.selection_source == property.header.source_index
                            && referenced_type(link.body) == Some(body_type.as_str())
                    })
                && referenced_type(*condition) == Some(condition_type.as_str())
                && parameters
                    .iter()
                    .all(|reference| referenced_type(*reference) == Some(parameter_type.as_str()))
                && (option.index() == 0 || referenced_type(*option) == Some(boolean_type.as_str()))
        }
        PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::LoftSections,
            items,
        } => {
            property.identity.type_id.as_str() == type_id_string(SECTION_LIST_TYPE)
                && items
                    .references()
                    .iter()
                    .all(|reference| referenced_type(*reference) == Some(section_type.as_str()))
        }
        PmDcFeaturePropertyKind::LoftFaceLoopParticipant {
            face_item,
            edge_items,
            group,
            value,
        } => {
            let face_item_type = type_id_string(super::FACE_ITEM_TYPE);
            let edge_item_type = type_id_string(super::EDGE_ITEM_TYPE);
            let group_type = type_id_string(FACE_LOOP_GROUP_TYPE);
            let alt_group_type = type_id_string(FACE_LOOP_ALT_GROUP_TYPE);
            let group_matches = match *value {
                1 => referenced_type(*group) == Some(group_type.as_str()),
                0 => referenced_type(*group) == Some(alt_group_type.as_str()),
                _ => false,
            };
            property.identity.type_id.as_str() == type_id_string(FACE_LOOP_PARTICIPANT_TYPE)
                && group_matches
                && referenced_type(*face_item) == Some(face_item_type.as_str())
                && !edge_items.references().is_empty()
                && edge_items
                    .references()
                    .iter()
                    .all(|reference| referenced_type(*reference) == Some(edge_item_type.as_str()))
        }
        PmDcFeaturePropertyKind::LoftFaceLoopGroup {
            state,
            items,
            owner,
        } => {
            let participant_type = type_id_string(FACE_LOOP_PARTICIPANT_TYPE);
            property.identity.type_id.as_str() == type_id_string(FACE_LOOP_GROUP_TYPE)
                && *state == -1
                && !items.references().is_empty()
                && referenced_type(*owner) == Some(participant_type.as_str())
        }
        _ => true,
    }
}

#[cfg(test)]
mod tests;
