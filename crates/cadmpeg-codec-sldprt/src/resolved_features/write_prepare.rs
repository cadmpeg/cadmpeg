//! The patch of a spatial sketch's records.

use super::markers::{
    marker_spatial_coordinate_offset, spatial_relation_marker_coordinates, spatial_vertex_offsets,
};
use super::scalars::{feature_object_name, FeatureObjectNames, FeatureObjectStarts};
use super::SPATIAL_VERTEX_PREFIX;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::Model;
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::sketches::{SpatialSketchGeometryDefinition, SpatialSketchId};
use std::collections::HashMap;

/// A generated object or parameter name: 1 to 128 UTF-16 code units behind
/// a u8 count.
pub(crate) const GENERATED_NAME: cadmpeg_ir::codec::write::capacity::TextCapacity =
    cadmpeg_ir::codec::write::capacity::TextCapacity::new(
        "generated object name",
        cadmpeg_ir::codec::write::capacity::TextUnit::Utf16CodeUnit,
        128,
    );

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

/// Writes the entities of the spatial sketch `id` of `model` to the records
/// of `native` that hold them.
pub(crate) fn patch_spatial_sketch(
    model: &Model,
    id: &SpatialSketchId,
    native: &mut crate::native::SldprtNative,
) -> Result<(), cadmpeg_core::CodecError> {
    let sketch = model
        .spatial_sketches
        .iter()
        .find(|sketch| sketch.id == *id)
        .ok_or_else(|| {
            CodecError::malformed(format_args!("SLDPRT spatial sketch {id} is missing"))
        })?;
    let owners = model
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
    let entities = model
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
            SpatialSketchGeometryDefinition::Point { position } => Some((entity, position.get())),
            _ => None,
        })
        .collect::<Vec<_>>();
    let marker_offsets = first_marker_offsets_by_id(
        native
            .feature_input_lanes
            .iter()
            .map(|lane| lane.sketch_entities.as_slice()),
    );
    for (entity, position) in &point_entities {
        let position = *position;
        let native_ref = entity.native_ref.as_deref().ok_or_else(|| {
            cadmpeg_core::CodecError::NotImplemented(format!(
                "SLDPRT spatial sketch point {} requires a retained native marker",
                entity.id()
            ))
        })?;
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
        return Ok(());
    }
    let object_starts = native
        .feature_input_lanes
        .iter()
        .map(|lane| {
            FeatureObjectStarts::new(
                &native.feature_histories,
                &FeatureObjectNames::new(&lane.names),
            )
        })
        .collect::<Vec<_>>();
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
        let SpatialSketchGeometryDefinition::Line { start, end } = *entity.geometry.definition()
        else {
            return Err(cadmpeg_core::CodecError::NotImplemented(format!(
                "SLDPRT spatial sketch {} supports retained line geometry only",
                sketch.id.as_str()
            )));
        };
        patch_spatial_vertex(payload, offsets[0], start.get())?;
        patch_spatial_vertex(payload, offsets[1], end.get())?;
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
