//! Sketch write preparation and write-back validation.

use super::hashes::{constraint_hash, lane_hash, sketch_hash};
use super::markers::{
    marker_spatial_coordinate_offset, spatial_relation_marker_coordinates, spatial_sketches,
    spatial_vertex_offsets,
};
use super::scalars::{feature_object_name, FeatureObjectNames, FeatureObjectStarts};
use super::sketch_write::patch_line_profiles;
use super::SPATIAL_VERTEX_PREFIX;
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::sketches::SpatialSketchGeometryDefinition;
use cadmpeg_ir::source_fidelity::CodecDigests;
use std::collections::HashMap;

/// A generated object or parameter name: 1 to 128 UTF-16 code units behind
/// a u8 count.
pub(crate) const GENERATED_NAME: cadmpeg_ir::codec::write::capacity::TextCapacity =
    cadmpeg_ir::codec::write::capacity::TextCapacity::new(
        "generated object name",
        cadmpeg_ir::codec::write::capacity::TextUnit::Utf16CodeUnit,
        128,
    );

/// Reject unsupported neutral sketch edits before native lane replay.
///
/// Bitwise comparison against the codec digests the decode recorded in
/// `digests`. Absent digest: sketches are not written.
pub(crate) fn prepare_sketches_for_write(
    ir: &cadmpeg_ir::CadIr,
    digests: &CodecDigests,
    native: &mut Option<crate::native::SldprtNative>,
    edits: &crate::history::write::edits::SourceEdits<'_>,
    source: Option<&crate::container::ContainerScan<'_>>,
) -> Result<(), cadmpeg_core::CodecError> {
    let hash_ctx = edits.ctx();

    let baseline_neutral =
        crate::codec_digests::baseline(digests, "sldprt_neutral_sketch_local_sha256");
    let baseline_native = crate::codec_digests::baseline(digests, "sldprt_native_sketch_sha256");
    let baseline_constraints =
        crate::codec_digests::baseline(digests, "sldprt_neutral_sketch_constraint_local_sha256");
    let current_neutral = sketch_hash(hash_ctx, ir)?;
    let current_native = native
        .as_ref()
        .map(|native| lane_hash(hash_ctx, &native.feature_input_lanes))
        .transpose()?;
    if baseline_neutral.is_none() && baseline_native.is_none() {
        if ir.model.sketches.is_empty()
            && ir.model.sketch_entities.is_empty()
            && ir.model.sketch_constraints.is_empty()
            && ir.model.spatial_sketches.is_empty()
            && ir.model.spatial_sketch_entities.is_empty()
        {
            return Ok(());
        }
        return Err(cadmpeg_core::CodecError::NotImplemented(
            "the decode sidecar holds no digest of the SLDPRT sketches".into(),
        ));
    }
    let neutral_changed = baseline_neutral.is_none_or(|hash| hash != current_neutral);
    if !neutral_changed {
        return Ok(());
    }
    let current_constraints = constraint_hash(hash_ctx, ir)?;
    if baseline_constraints.is_none_or(|hash| hash != current_constraints) {
        return Err(cadmpeg_core::CodecError::NotImplemented(
            "SLDPRT native sketch relation editing is not implemented".into(),
        ));
    }
    let native_changed = !edits.native_unedited()
        && match (&current_native, baseline_native) {
            (Some(current), Some(baseline)) => current != baseline,
            (Some(_), None) | (None, Some(_)) => true,
            (None, None) => false,
        };
    if native_changed {
        return Err(cadmpeg_core::CodecError::Malformed(
            "conflicting neutral and native SLDPRT sketch edits".into(),
        ));
    }
    let retained = native.as_mut().ok_or_else(|| {
        cadmpeg_core::CodecError::NotImplemented(
            "SLDPRT sketch write-back requires retained feature-input lanes".into(),
        )
    })?;
    patch_spatial_sketches(ir, retained)?;
    patch_line_profiles(ir, retained, hash_ctx, source)
}

/// Each marker id's first offset in every lane holding it, in lane order.
fn first_marker_offsets_by_id<'a>(
    lanes: impl IntoIterator<Item = &'a [crate::records::SketchInputEntity]>,
) -> HashMap<String, Vec<(usize, u64)>> {
    let mut by_id = HashMap::<String, Vec<(usize, u64)>>::new();
    for (lane_index, markers) in lanes.into_iter().enumerate() {
        for marker in markers {
            let position = (lane_index, marker.offset());
            match by_id.get_mut(marker.id()) {
                Some(positions) => {
                    if positions.last().is_none_or(|&(last, _)| last != lane_index) {
                        positions.push(position);
                    }
                }
                None => {
                    by_id.insert(marker.id().to_owned(), vec![position]);
                }
            }
        }
    }
    by_id
}

fn patch_spatial_sketches(
    ir: &cadmpeg_ir::CadIr,
    native: &mut crate::native::SldprtNative,
) -> Result<(), cadmpeg_core::CodecError> {
    let mut lane_object_starts = None;
    let mut marker_offsets = None;
    for sketch in &ir.model.spatial_sketches {
        let owners = ir
            .model
            .features
            .iter()
            .filter(|feature| {
                matches!(
                    feature.evaluation.definition(),
                    FeatureDefinition::Operation(FeatureOperation::SpatialSketch {
                        sketch: Some(candidate),
                    }) if candidate == &sketch.id
                )
            })
            .collect::<Vec<_>>();
        let [owner] = owners.as_slice() else {
            return Err(cadmpeg_core::CodecError::malformed(format_args!(
                "SLDPRT spatial sketch {} requires one owning feature",
                sketch.id.as_str()
            )));
        };
        let native_ref = owner.native_ref.as_deref().ok_or_else(|| {
            cadmpeg_core::CodecError::NotImplemented(format!(
                "SLDPRT spatial sketch {} requires a retained feature object",
                sketch.id.as_str()
            ))
        })?;
        let record = native
            .feature_histories
            .iter()
            .flat_map(|history| &history.features)
            .find(|record| record.id == native_ref)
            .ok_or_else(|| {
                cadmpeg_core::CodecError::malformed(format_args!(
                    "SLDPRT spatial sketch {} references missing feature object {native_ref}",
                    sketch.id.as_str()
                ))
            })?;
        let entities = ir
            .model
            .spatial_sketch_entities
            .iter()
            .filter(|entity| entity.sketch == sketch.id)
            .collect::<Vec<_>>();
        if entities.is_empty() {
            return Err(cadmpeg_core::CodecError::NotImplemented(format!(
                "SLDPRT spatial sketch {} requires at least one retained line",
                sketch.id.as_str()
            )));
        }
        let point_entities = entities
            .iter()
            .copied()
            .filter_map(|entity| match *entity.geometry.definition() {
                SpatialSketchGeometryDefinition::Point { position } => {
                    Some((entity, position.get()))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        for (entity, position) in &point_entities {
            let position = *position;
            let native_ref = entity.native_ref.as_deref().ok_or_else(|| {
                cadmpeg_core::CodecError::NotImplemented(format!(
                    "SLDPRT spatial sketch point {} requires a retained native marker",
                    entity.id()
                ))
            })?;
            let marker_offsets = marker_offsets.get_or_insert_with(|| {
                first_marker_offsets_by_id(
                    native
                        .feature_input_lanes
                        .iter()
                        .map(|lane| lane.sketch_entities.as_slice()),
                )
            });
            let candidates = marker_offsets
                .get(native_ref)
                .into_iter()
                .flatten()
                .filter_map(|&(lane_index, offset)| {
                    let lane = native.feature_input_lanes.get(lane_index)?;
                    let offset = usize::try_from(offset).ok()?;
                    let coordinate_offset =
                        marker_spatial_coordinate_offset(&lane.native_payload, offset);
                    if coordinate_offset.is_none()
                        && !spatial_relation_marker_coordinates(&lane.native_payload, offset)
                            .is_some_and(|native| native == position)
                    {
                        return None;
                    }
                    Some((lane_index, offset, coordinate_offset))
                })
                .collect::<Vec<_>>();
            let [(lane_index, offset, coordinate_offset)] = candidates.as_slice() else {
                return Err(cadmpeg_core::CodecError::NotImplemented(format!(
                    "SLDPRT spatial sketch point {} does not resolve to one native marker",
                    entity.id()
                )));
            };
            if coordinate_offset.is_some() {
                patch_spatial_marker_point(
                    &mut native.feature_input_lanes[*lane_index].native_payload,
                    *offset,
                    position,
                )?;
            }
        }
        let line_entities = entities
            .iter()
            .copied()
            .filter(|entity| {
                matches!(
                    *entity.geometry.definition(),
                    SpatialSketchGeometryDefinition::Line { .. }
                )
            })
            .collect::<Vec<_>>();
        if entities.len() != line_entities.len() + point_entities.len() {
            return Err(cadmpeg_core::CodecError::NotImplemented(format!(
                "SLDPRT spatial sketch {} supports retained point and line geometry only",
                sketch.id.as_str()
            )));
        }
        let native_line_entities = line_entities
            .iter()
            .copied()
            .filter(|entity| entity.endpoint_refs.is_empty())
            .collect::<Vec<_>>();
        if native_line_entities.is_empty() {
            continue;
        }
        let object_starts = lane_object_starts.get_or_insert_with(|| {
            native
                .feature_input_lanes
                .iter()
                .map(|lane| {
                    FeatureObjectStarts::new(
                        &native.feature_histories,
                        &FeatureObjectNames::new(&lane.names),
                    )
                })
                .collect::<Vec<_>>()
        });
        let candidates = native
            .feature_input_lanes
            .iter()
            .zip(object_starts.iter())
            .enumerate()
            .filter(|(_, (lane, _))| sketch.native_ref.as_deref().is_none_or(|id| id == lane.id))
            .filter_map(|(lane_index, (lane, starts))| {
                let name = feature_object_name(record, lane)?;
                let object_start = usize::try_from(name.offset).ok()?;
                let object_end = starts.end(name.offset, lane.native_payload.len());
                let object = lane.native_payload.get(object_start..object_end)?;
                let offsets = spatial_vertex_offsets(object);
                if native_line_entities
                    .len()
                    .checked_mul(2)
                    .is_none_or(|expected| offsets.len() != expected)
                {
                    return None;
                }
                Some((
                    lane_index,
                    offsets
                        .into_iter()
                        .map(|offset| object_start + offset)
                        .collect::<Vec<_>>(),
                ))
            })
            .collect::<Vec<_>>();
        let [(lane_index, offsets)] = candidates.as_slice() else {
            return Err(cadmpeg_core::CodecError::NotImplemented(format!(
                "SLDPRT spatial sketch {} does not resolve to one feature object with two vertices per line",
                sketch.id.as_str()
            )));
        };
        let payload = &mut native.feature_input_lanes[*lane_index].native_payload;
        for (entity, offsets) in native_line_entities.iter().zip(offsets.chunks_exact(2)) {
            let SpatialSketchGeometryDefinition::Line { start, end } =
                *entity.geometry.definition()
            else {
                return Err(cadmpeg_core::CodecError::NotImplemented(format!(
                    "SLDPRT spatial sketch {} supports retained line geometry only",
                    sketch.id.as_str()
                )));
            };
            patch_spatial_vertex(payload, offsets[0], start.get())?;
            patch_spatial_vertex(payload, offsets[1], end.get())?;
        }
    }

    let mut features = crate::history::project::project_features(&native.feature_histories)?;
    let (projected_sketches, mut projected_entities) = spatial_sketches(
        &mut features,
        &native.feature_histories,
        &native.feature_input_lanes,
    );
    let mut projected_constraints = Vec::new();
    super::relation_geometry::project_spatial_relation_bindings(
        &mut projected_constraints,
        &mut projected_entities,
        &projected_sketches,
        &features,
        &ir.model.parameters,
        &native.feature_input_lanes,
    );
    if ir.model.spatial_sketches != projected_sketches
        || ir.model.spatial_sketch_entities != projected_entities
    {
        return Err(cadmpeg_core::CodecError::NotImplemented(
            "SLDPRT spatial sketch edit has no complete native lane encoding".into(),
        ));
    }
    Ok(())
}

fn patch_spatial_marker_point(
    payload: &mut [u8],
    offset: usize,
    point: Point3,
) -> Result<(), cadmpeg_core::CodecError> {
    let native = spatial_point_native_coordinates(point)?;
    let coordinate_offset = marker_spatial_coordinate_offset(payload, offset).ok_or_else(|| {
        cadmpeg_core::CodecError::Malformed(
            "SLDPRT spatial point marker changed native storage shape".into(),
        )
    })?;
    let coordinates = payload
        .get_mut(coordinate_offset..coordinate_offset + 24)
        .ok_or_else(|| {
            cadmpeg_core::CodecError::Malformed(
                "SLDPRT spatial point marker coordinates lie outside its feature-input lane".into(),
            )
        })?;
    coordinates[0..8].copy_from_slice(&native[0].to_le_bytes());
    coordinates[8..16].copy_from_slice(&native[1].to_le_bytes());
    coordinates[16..24].copy_from_slice(&native[2].to_le_bytes());
    Ok(())
}

fn patch_spatial_vertex(
    payload: &mut [u8],
    offset: usize,
    point: Point3,
) -> Result<(), cadmpeg_core::CodecError> {
    let bytes = payload.get_mut(offset..offset + 69).ok_or_else(|| {
        cadmpeg_core::CodecError::Malformed(
            "SLDPRT spatial vertex record lies outside its feature-input lane".into(),
        )
    })?;
    if bytes.get(..SPATIAL_VERTEX_PREFIX.len()) != Some(SPATIAL_VERTEX_PREFIX)
        || bytes.get(43..45) != Some(&[0x0e, 0x00])
    {
        return Err(cadmpeg_core::CodecError::Malformed(
            "SLDPRT spatial vertex record changed shape".into(),
        ));
    }
    bytes[45..53].copy_from_slice(&point.x.to_le_bytes());
    bytes[53..61].copy_from_slice(&point.y.to_le_bytes());
    bytes[61..69].copy_from_slice(&point.z.to_le_bytes());
    Ok(())
}

fn spatial_point_native_coordinates(point: Point3) -> Result<[f64; 3], cadmpeg_core::CodecError> {
    let native = [point.x * 0.001, point.y * 0.001, point.z * 0.001];
    if native
        .iter()
        .any(|value| *value != 0.0 && !value.is_normal())
    {
        return Err(cadmpeg_core::CodecError::Malformed(
            "SLDPRT spatial point coordinates must be zero or normal finite native f64 values"
                .into(),
        ));
    }
    Ok(native)
}

#[cfg(test)]
mod write_prepare_tests;
