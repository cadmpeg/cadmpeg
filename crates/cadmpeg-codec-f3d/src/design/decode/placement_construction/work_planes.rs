// SPDX-License-Identifier: Apache-2.0
//! Bind solved placement geometry to construction-plane scopes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::take_at;
use std::collections::HashMap;

use crate::loss::named_records::NamedRecords;
use cadmpeg_core::collections::insert_consistent;
use cadmpeg_f3d_native::bytes::property_block::PropertyBlock;
use cadmpeg_f3d_native::ids::{document_prefix, native_stream};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut, DesignWorkPlaneTransform,
};
use cadmpeg_f3d_native::records::placement_construction::DesignPlacementConstruction;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::FiniteReal;

pub(crate) const OFFSET_REF_TYPE: u32 = 2;
pub(crate) const ANGLE_REF_TYPE: u32 = 3;
pub(crate) const LINE_ANGLE_REF_TYPE: u32 = 4;
pub(crate) const TANGENT_REF_TYPE: u32 = 11;
pub(crate) const THREE_POINT_REF_TYPE: u32 = 12;
pub(crate) const PATH_REF_TYPE: u32 = 13;

pub(crate) fn has_operand(
    scope: &DesignParameterScope,
    placements: &[DesignPlacementConstruction],
) -> bool {
    placements
        .iter()
        .any(|placement| super::references(scope, placement))
}

pub(crate) fn unique_placement<'a>(
    scope: &DesignParameterScope,
    placements: &'a [DesignPlacementConstruction],
) -> Option<&'a DesignPlacementConstruction> {
    (scope.kind() == DesignFeatureKind::WorkPlane)
        .then(|| super::sole_referenced(scope, placements))
        .flatten()
}

/// Placement `refType` of a `WorkPlane` whose sketches with a scope placement
/// frame measure their coordinates from the foot of the perpendicular from the
/// design origin to the plane instead of from the plane entity's origin.
const FOOT_ORIGIN_REF_TYPE: u32 = 5;

/// The ids of the sketch placements whose coordinates are measured from the
/// foot of the perpendicular from the design origin to the sketch plane: a
/// scope placement whose matrix equals the matrix of a `WorkPlane` placement of
/// its document of the foot-origin `refType`, and a 329-byte explicit scope
/// placement whose origin is the origin of a `WorkPlane` placement of its
/// document with a parallel normal. A member-run head stores the sketch's own
/// frame, so it is never in the set.
pub(crate) fn foot_origin_placements(
    sketches: &[cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement],
    scopes: &[DesignParameterScope],
    placements: &[DesignPlacementConstruction],
) -> std::collections::BTreeSet<String> {
    use cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrameForm;
    const EPS_FRAME_MATCH: f64 = 1.0e-9;
    let frames: Vec<(&str, u32, [[f64; 4]; 4])> = scopes
        .iter()
        .filter_map(|scope| {
            let placement = unique_placement(scope, placements)?;
            Some((
                document_prefix(native_stream(&scope.id)?),
                placement.fields.ref_type.value,
                super::checked_solved_frame(placement)?.value.rows(),
            ))
        })
        .collect();
    let close = |a: f64, b: f64| (a - b).abs() <= EPS_FRAME_MATCH;
    sketches
        .iter()
        .filter(|sketch| !sketch.member_run_head())
        .filter(|sketch| {
            let matrix = sketch.transform();
            let document = native_stream(&sketch.id).map(document_prefix);
            let scope_explicit =
                matches!(sketch.frame.form(), DesignSketchFrameForm::ScopeExplicit(_));
            frames.iter().any(|(prefix, ref_type, frame)| {
                let equal = frame
                    .iter()
                    .flatten()
                    .zip(matrix.iter().flatten())
                    .all(|(a, b)| close(*a, *b));
                let anchored = (0..3).all(|row| close(frame[row][3], matrix[row][3]))
                    && ((0..3).all(|row| close(frame[row][2], matrix[row][2]))
                        || (0..3).all(|row| close(frame[row][2], -matrix[row][2])));
                document == Some(*prefix)
                    && ((*ref_type == FOOT_ORIGIN_REF_TYPE && equal)
                        || (scope_explicit && anchored))
            })
        })
        .map(|sketch| sketch.id.clone())
        .collect()
}

pub(crate) fn solved_frame(
    scope: &DesignParameterScope,
    placements: &[DesignPlacementConstruction],
) -> Option<DesignWorkPlaneTransform> {
    let frame = super::checked_solved_frame(unique_placement(scope, placements)?)?;
    let (matrix, offset) = (frame.value, frame.offset);
    Some(DesignWorkPlaneTransform {
        work_plane_transform: matrix,
        work_plane_transform_offset: offset,
        reference: None,
        work_plane_construction: None,
        input_selections: None,
        work_plane_entity: None,
        work_plane_component_transform: None,
    })
}

fn same_frame(bound: &DesignWorkPlaneTransform, frame: &DesignWorkPlaneTransform) -> bool {
    &DesignWorkPlaneTransform {
        work_plane_construction: None,
        ..bound.clone()
    } == frame
}

pub(crate) fn bind(
    scopes: &mut [DesignParameterScope],
    placements: &[DesignPlacementConstruction],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let mut losses = Vec::new();
    for scope in scopes {
        if scope.kind() != DesignFeatureKind::WorkPlane {
            continue;
        }
        if has_operand(scope, placements) {
            let frame = solved_frame(scope, placements);
            if let Some(placement) = unique_placement(scope, placements)
                .filter(|placement| frame.is_some() && super::has_inferred_axis(placement))
            {
                losses.push(crate::loss::F3dLossCode::WorkPlaneInferredAxisAssumed.note(format!(
                    "WorkPlane {} takes its frame from the stored matrix or identity marker of placement {}, whose isInferredXAxis byte is {} and isInferredZAxis byte is {}.",
                    scope.id,
                    placement.id,
                    placement.fields.inferred_x_axis.value,
                    placement.fields.inferred_z_axis.value
                )));
            }
            let mut withheld = false;
            if let DesignScopePayloadMut::WorkPlane(slot) = scope.payload_mut() {
                let bound = slot
                    .as_mut()
                    .filter(|bound| bound.work_plane_construction.is_some());
                let carried = bound.is_some();
                let construction = bound
                    .filter(|bound| frame.as_ref().is_some_and(|frame| same_frame(bound, frame)))
                    .and_then(|bound| bound.work_plane_construction.take());
                withheld = carried && construction.is_none();
                *slot = frame.map(|frame| DesignWorkPlaneTransform {
                    work_plane_construction: construction,
                    ..frame
                });
            }
            if withheld {
                losses.push(crate::loss::F3dLossCode::WorkPlaneThreePointUnchecked.note(format!(
                    "WorkPlane {} withholds the three-point construction of its placement because the frame it was bound with is not the solved frame of that placement.",
                    scope.id
                )));
            }
        }
        if scope.work_plane_frame().is_none() {
            losses.push(crate::loss::F3dLossCode::WorkPlaneFrameUnbound.note(format!(
                "WorkPlane {} retains its native definition because no unique checked solved frame binds its operands.",
                scope.id
            )));
        }
    }
    losses
}

pub(crate) fn class_pair_inferred_axis_losses(
    scopes: &[DesignParameterScope],
    placements: &[DesignPlacementConstruction],
    inferred_axes: &HashMap<String, (u64, [u8; 2])>,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    scopes
        .iter()
        .filter(|scope| !has_operand(scope, placements))
        .filter_map(|scope| {
            let frame = scope.work_plane_frame()?;
            let &(offset, [inferred_x_axis, inferred_z_axis]) = inferred_axes.get(&scope.id)?;
            (frame.work_plane_transform_offset == offset).then(|| {
                crate::loss::F3dLossCode::WorkPlaneInferredAxisAssumed.note(format!(
                    "WorkPlane {} takes its frame from the class-pair placement matrix at offset {offset}, whose isInferredXAxis byte is {inferred_x_axis} and isInferredZAxis byte is {inferred_z_axis}.",
                    scope.id
                ))
            })
        })
        .collect()
}

const WORK_PLANE_FEATURE_NAME_TYPE_GUID: &str = "8D424E29-DE23-4B1F-A3AD-84C52A497D1A";
const WORK_PLANE_FEATURE_NAME_BASE_TYPE_GUID: &str = "1E5F6CE7-7544-4DE1-8C7B-6BACF6DC8E40";
const WORK_PLANE_FEATURE_NAME_VERSION: u32 = 1;
const PLANE_ENTITY_VERSION_WITHOUT_ID: u32 = 0;

/// Whether `registrations` lists the record `entity` only under the type and
/// one of the versions of a constructed plane entity.
pub(crate) fn is_plane_entity(
    registrations: &crate::design::decode::operands::work_constructions::Registrations<'_>,
    entity: u32,
) -> bool {
    crate::design::decode::operands::work_constructions::registered_only_as(
        registrations,
        entity,
        WORK_PLANE_FEATURE_NAME_TYPE_GUID,
        &[
            PLANE_ENTITY_VERSION_WITHOUT_ID,
            WORK_PLANE_FEATURE_NAME_VERSION,
        ],
    )
}

/// The plane entity of `scope` among the `entities` that reference it: the
/// record directly before the scope, or else the only one.
fn entity_of_scope(scope: u32, entities: &[u32]) -> Option<u32> {
    let before = scope.checked_sub(1);
    entities
        .iter()
        .copied()
        .find(|entity| Some(*entity) == before)
        .or(match entities {
            [entity] => Some(*entity),
            _ => None,
        })
}

enum ScopeReference {
    Scope(u32),
    Null,
}

enum PlaneBody {
    Scope {
        scope_record_index: u32,
        display_name: Option<String>,
        frame: Option<SketchPlacementMatrix>,
    },
    NullScope {
        display_name: Option<String>,
    },
}

fn take_scope_reference(bytes: &[u8], cursor: &mut usize) -> Option<ScopeReference> {
    cadmpeg_core::decode::View::u32_le_at(bytes, *cursor)?;
    let zeros = cursor.checked_add(4)?;
    *cursor = zeros.checked_add(5)?;
    if bytes.get(zeros..*cursor) != Some(&[0; 5]) {
        return None;
    }
    match cadmpeg_f3d_native::bytes::take_reference(bytes, cursor)? {
        cadmpeg_f3d_native::bytes::Reference::Local { target, .. } if target != 0 => {
            Some(ScopeReference::Scope(u32::try_from(target).ok()?))
        }
        cadmpeg_f3d_native::bytes::Reference::Null => Some(ScopeReference::Null),
        _ => None,
    }
}

/// The frame of a plane entity whose origin, u direction, and v direction stand
/// at `offsets` from `body_start`.
fn entity_frame(
    framed_bytes: &[u8],
    body_start: usize,
    offsets: [usize; 3],
) -> Option<SketchPlacementMatrix> {
    let vector = |offset: usize| {
        let values = cadmpeg_f3d_native::bytes::finite_reals_at::<3>(
            framed_bytes,
            body_start.checked_add(offset)?,
        )?;
        Some(Vector3::from(values.map(FiniteReal::get)))
    };
    let [origin, u, v] = offsets.map(vector);
    let (origin, u, v) = (origin?, u?, v?);
    let normal = u.cross(v);
    SketchPlacementMatrix::try_from([
        [u.x, v.x, normal.x, origin.x],
        [u.y, v.y, normal.y, origin.y],
        [u.z, v.z, normal.z, origin.z],
        [0.0, 0.0, 0.0, 1.0],
    ])
    .ok()
}

fn constructed_plane_scope(framed_bytes: &[u8], entity_id: u64, version: u32) -> Option<PlaneBody> {
    use crate::layout::constructed_plane_entity_prefix as prefix;
    use crate::layout::constructed_plane_entity_without_id as body;
    match version {
        PLANE_ENTITY_VERSION_WITHOUT_ID => {
            let body_start = PropertyBlock::read(framed_bytes, prefix::PROPERTY_PRESENCE)?.end();
            if framed_bytes.get(body_start.checked_add(body::ZERO_BYTE)?) != Some(&0) {
                return None;
            }
            let mut cursor = body_start.checked_add(body::ORDINAL)?;
            match take_scope_reference(framed_bytes, &mut cursor)? {
                ScopeReference::Scope(scope_record_index) => Some(PlaneBody::Scope {
                    scope_record_index,
                    display_name: None,
                    frame: entity_frame(
                        framed_bytes,
                        body_start,
                        [body::ORIGIN, body::U_DIRECTION, body::V_DIRECTION],
                    ),
                }),
                ScopeReference::Null => Some(PlaneBody::NullScope { display_name: None }),
            }
        }
        WORK_PLANE_FEATURE_NAME_VERSION => {
            parse_constructed_plane_display_name(framed_bytes, entity_id)
        }
        _ => None,
    }
}

fn parse_constructed_plane_display_name(framed_bytes: &[u8], entity_id: u64) -> Option<PlaneBody> {
    use crate::layout::constructed_plane_entity_body as body;
    use crate::layout::constructed_plane_entity_prefix as prefix;

    let body_start = PropertyBlock::read(framed_bytes, prefix::PROPERTY_PRESENCE)?.end();
    let (entity_id_str, mut cursor) = cadmpeg_f3d_native::bytes::lp_utf16_bounded(
        framed_bytes,
        body_start.checked_add(body::ENTITY_ID_CODE_UNIT_COUNT)?,
        1..=64,
    )?;
    let parsed_id =
        cadmpeg_f3d_native::records::identity::DesignEntityId::try_from(entity_id_str).ok()?;
    if parsed_id.suffix() != entity_id {
        return None;
    }
    match cadmpeg_f3d_native::bytes::take_reference(framed_bytes, &mut cursor)? {
        cadmpeg_f3d_native::bytes::Reference::Local { target, .. } if target != 0 => {}
        _ => return None,
    }
    let scope_ref = take_scope_reference(framed_bytes, &mut cursor)?;
    if take_at(framed_bytes, &mut cursor, 2)? != [0x00, 0x01] {
        return None;
    }
    let (raw_name, _) = cadmpeg_f3d_native::bytes::lp_utf16_bounded(framed_bytes, cursor, 0..=256)?;
    let display_name = (!raw_name.trim().is_empty() && !raw_name.chars().any(char::is_control))
        .then_some(raw_name);
    Some(match scope_ref {
        ScopeReference::Scope(scope_record_index) => PlaneBody::Scope {
            scope_record_index,
            display_name,
            frame: entity_frame(
                framed_bytes,
                body_start,
                [body::ORIGIN, body::U_DIRECTION, body::V_DIRECTION],
            ),
        },
        ScopeReference::Null => PlaneBody::NullScope { display_name },
    })
}

struct ConstructedPlaneEntity {
    entry_name: String,
    entity_id: u64,
    version: u32,
    scope_record_index: u32,
    display_name: Option<String>,
    frame: Option<SketchPlacementMatrix>,
}

#[derive(Default)]
struct OriginSplit {
    not_origin: NamedRecords,
    unknown: NamedRecords,
}

impl OriginSplit {
    fn push(&mut self, class: crate::design::decode::meta::OriginClassification, record: &str) {
        use crate::design::decode::meta::{OriginClassification, OriginEntity};
        match class {
            OriginClassification::Origin(OriginEntity::Plane(_)) => {}
            OriginClassification::NotOrigin => self.not_origin.push(record),
            OriginClassification::Unknown | OriginClassification::Origin(OriginEntity::Axis(_)) => {
                self.unknown.push(record);
            }
        }
    }
}

#[derive(Default)]
struct UnreadPlanes {
    refused_type: OriginSplit,
    unreadable_body: OriginSplit,
    unscoped_named: NamedRecords,
}

impl UnreadPlanes {
    fn into_losses(self) -> Vec<cadmpeg_ir::report::loss::LossNote> {
        let mut losses = Vec::new();
        for (records, message) in [
            (
                self.refused_type.not_origin,
                "constructed plane(s) have a type registration that the decoder does not read; the display names of their work planes are not known.",
            ),
            (
                self.refused_type.unknown,
                "plane record(s) (origin status unknown) have a type registration that the decoder does not read; their display names are not known.",
            ),
            (
                self.unreadable_body.not_origin,
                "constructed plane(s) have a known type registration but their body does not read; the display names of their work planes are not known.",
            ),
            (
                self.unreadable_body.unknown,
                "plane record(s) (origin status unknown) have a known type registration but their body does not read; their display names are not known.",
            ),
            (
                self.unscoped_named,
                "plane record(s) name no WorkPlane feature scope; their stored display name(s) are not bound.",
            ),
        ] {
            losses.extend(
                crate::loss::F3dLossCode::WorkPlaneDisplayNameUndecoded
                    .note_records_if_any(&records, message),
            );
        }
        losses
    }
}

fn decode_constructed_plane_entities(
    scan: &crate::container::ContainerScan,
    types: &[cadmpeg_f3d_native::records::entity_header::SegmentType],
    unread: &mut UnreadPlanes,
) -> Result<Vec<ConstructedPlaneEntity>, cadmpeg_core::CodecError> {
    use crate::design::decode::meta::{
        metadata_for_bulk_stream, scan_typed_primary_frames, OriginClassification, OriginEntity,
        OriginSummaryIndex,
    };
    use cadmpeg_f3d_native::records::entity_header::DESIGN_MODULE_GEOMETRY;

    let mut out = Vec::new();
    let origin_summary = std::cell::OnceCell::new();

    for entry in scan.entries.iter().filter(|entry| {
        scan.is_design_stream(entry, cadmpeg_core::container::ContainerRole::Bulkstream)
    }) {
        let bytes = scan.entry_bytes(&entry.name)?;
        let Some(meta) = metadata_for_bulk_stream(scan, &entry.name)? else {
            continue;
        };
        let scope = cadmpeg_f3d_native::ids::native_scope(&entry.name);
        let typed = scan_typed_primary_frames(
            scan,
            &entry.name,
            &meta,
            WORK_PLANE_FEATURE_NAME_TYPE_GUID,
            "work-plane",
        )?;
        for (entity, _) in typed.refused {
            let class = origin_summary
                .get_or_init(|| OriginSummaryIndex::new(types))
                .classify(&scope, entity);
            unread
                .refused_type
                .push(class, &format!("record {entity} of {}", entry.name));
        }
        for frame in typed.frames {
            let class = origin_summary
                .get_or_init(|| OriginSummaryIndex::new(types))
                .classify(&scope, frame.entity_id);
            if matches!(class, OriginClassification::Origin(OriginEntity::Plane(_))) {
                continue;
            }
            if frame.design_type.module != DESIGN_MODULE_GEOMETRY
                || !frame
                    .design_type
                    .has_base(WORK_PLANE_FEATURE_NAME_BASE_TYPE_GUID)
                || !matches!(
                    frame.design_type.version,
                    PLANE_ENTITY_VERSION_WITHOUT_ID | WORK_PLANE_FEATURE_NAME_VERSION
                )
            {
                unread.refused_type.push(
                    class,
                    &format!("record {} of {}", frame.entity_id, entry.name),
                );
                continue;
            }

            let Some(framed_bytes) = bytes.get(frame.start..frame.end) else {
                continue;
            };
            let version = frame.design_type.version;
            match constructed_plane_scope(framed_bytes, frame.entity_id, version) {
                Some(PlaneBody::Scope {
                    scope_record_index,
                    display_name,
                    frame: plane_frame,
                }) => {
                    out.push(ConstructedPlaneEntity {
                        entry_name: entry.name.clone(),
                        entity_id: frame.entity_id,
                        version,
                        scope_record_index,
                        display_name,
                        frame: plane_frame,
                    });
                }
                Some(PlaneBody::NullScope {
                    display_name: Some(_),
                }) => {
                    unread
                        .unscoped_named
                        .push(&format!("record {} of {}", frame.entity_id, entry.name));
                }
                Some(PlaneBody::NullScope { display_name: None }) => {}
                None => {
                    unread.unreadable_body.push(
                        class,
                        &format!("record {} of {}", frame.entity_id, entry.name),
                    );
                }
            }
        }
    }

    Ok(out)
}

/// The name that one plane entity states, where it states one.
type StatedName = Option<String>;

/// The display name of each plane scope, or `None` for a scope whose entities
/// state different names.
fn feature_names(
    entities: &[ConstructedPlaneEntity],
) -> std::collections::BTreeMap<(String, u32), Option<StatedName>> {
    let mut out = std::collections::BTreeMap::new();
    for entity in entities
        .iter()
        .filter(|entity| entity.version == WORK_PLANE_FEATURE_NAME_VERSION)
    {
        insert_consistent(
            &mut out,
            (entity.entry_name.clone(), entity.scope_record_index),
            entity.display_name.clone(),
        );
    }
    out
}

/// Give each `WorkPlane` frame the constructed plane entity that references its
/// scope, and the frame of that entity where it differs.
fn bind_plane_entities(
    entities: &[ConstructedPlaneEntity],
    scopes: &mut [DesignParameterScope],
    types: &[cadmpeg_f3d_native::records::entity_header::SegmentType],
) {
    let mut by_stream = std::collections::BTreeMap::<&str, Vec<&ConstructedPlaneEntity>>::new();
    for entity in entities {
        by_stream
            .entry(&entity.entry_name)
            .or_default()
            .push(entity);
    }
    for (entry_name, entities) in by_stream {
        let registrations =
            crate::design::decode::operands::work_constructions::stream_registrations(
                types, entry_name,
            );
        let mut by_scope = std::collections::BTreeMap::<u32, Vec<u32>>::new();
        for entity in &entities {
            let Ok(record) = u32::try_from(entity.entity_id) else {
                continue;
            };
            if is_plane_entity(&registrations, record) {
                by_scope
                    .entry(entity.scope_record_index)
                    .or_default()
                    .push(record);
            }
        }
        for scope in scopes.iter_mut().filter(|scope| {
            native_stream(&scope.id).is_some_and(|stream| {
                cadmpeg_f3d_native::ids::native_scope_matches(stream, entry_name)
            })
        }) {
            let entity = by_scope
                .get(&scope.record_index)
                .and_then(|entities| entity_of_scope(scope.record_index, entities));
            if let Some(frame) = scope.work_plane_frame_mut() {
                frame.work_plane_entity = entity;
                frame.work_plane_component_transform = entity
                    .and_then(|record| {
                        entities
                            .iter()
                            .find(|candidate| candidate.entity_id == u64::from(record))
                    })
                    .and_then(|candidate| candidate.frame)
                    .filter(|own| !own.agrees_with(frame.work_plane_transform));
            }
        }
    }
}

pub(crate) fn bind_constructed_planes(
    scan: &crate::container::ContainerScan,
    scopes: &mut [DesignParameterScope],
    types: &[cadmpeg_f3d_native::records::entity_header::SegmentType],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let mut unread = UnreadPlanes::default();
    let entities = match decode_constructed_plane_entities(scan, types, &mut unread) {
        Ok(entities) => entities,
        Err(error) => {
            return vec![
                crate::loss::F3dLossCode::WorkPlaneDisplayNameUndecoded.note(format!(
                    "constructed plane display names were not decoded: {error}"
                )),
            ];
        }
    };
    bind_plane_entities(&entities, scopes, types);
    let decoded = feature_names(&entities);
    let mut losses = unread.into_losses();
    for scope in scopes {
        if scope.kind() != DesignFeatureKind::WorkPlane {
            continue;
        }
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let mut matched: Option<&Option<StatedName>> = None;
        for ((entry_name, feature_rec), candidate) in &decoded {
            if *feature_rec == scope.record_index
                && cadmpeg_f3d_native::ids::native_scope_matches(stream, entry_name)
            {
                matched = Some(candidate);
                break;
            }
        }
        match matched {
            Some(None) => {
                scope.display_name = None;
                losses.push(
                    crate::loss::F3dLossCode::WorkPlaneDisplayNameAmbiguous.note(format!(
                        "WorkPlane {} receives conflicting constructed-plane display names.",
                        scope.id
                    )),
                );
            }
            Some(Some(Some(name))) => {
                if let Some(label) = scope.label.as_ref() {
                    if label.value != *name {
                        scope.display_name = None;
                        losses.push(
                            crate::loss::F3dLossCode::WorkPlaneDisplayNameAmbiguous.note(format!(
                                "WorkPlane {} label {:?} disagrees with constructed-plane display name {:?}.",
                                scope.id, label.value, name
                            )),
                        );
                        continue;
                    }
                }
                scope.display_name = Some(name.clone());
            }
            Some(Some(None)) | None => {}
        }
    }
    losses
}

#[cfg(test)]
mod tests;
