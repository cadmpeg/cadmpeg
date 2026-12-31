//! The patch of a spatial sketch's records.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::design_read::spatial_sketches::SpatialSketchGeometryDefinition;
use crate::design_read::DesignRead;
use crate::resolved_features::markers::marker_spatial_coordinate_offset;
use crate::resolved_features::markers::spatial_relation_marker_coordinates;
use crate::resolved_features::markers::spatial_vertex_offsets;
use crate::resolved_features::scalars::FeatureObjects;
use crate::resolved_features::SPATIAL_VERTEX_PREFIX;
use crate::sole::sole;
use crate::stored::IR_TO_NATIVE;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::SpatialSketchId;
use cadmpeg_ir::math::Point3;
use std::collections::HashMap;

/// A generated object or parameter name: 1 to 128 UTF-16 code units behind
/// a u8 count.
pub(super) const GENERATED_NAME: cadmpeg_lower::capacity::TextCapacity =
    cadmpeg_lower::capacity::TextCapacity::new(
        "generated object name",
        cadmpeg_lower::capacity::TextUnit::Utf16CodeUnit,
        128,
    );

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

pub(super) fn patch_spatial_sketch(
    read: &DesignRead,
    id: &SpatialSketchId,
    native: &mut crate::native::SldprtNative,
) -> Result<(), cadmpeg_core::CodecError> {
    let mut writes = Vec::new();
    stage_spatial_sketch(read, id, native, &mut writes)?;
    for (lane, offset, coordinates) in writes {
        let payload = &mut native.feature_input_lanes[lane].native_payload;
        write_coordinates(payload, offset, coordinates)?;
    }
    Ok(())
}

fn write_coordinates(
    payload: &mut [u8],
    offset: usize,
    coordinates: [f64; 3],
) -> Result<(), CodecError> {
    let slot = cadmpeg_core::bytes::slot_mut(payload, offset, 24).map_err(|error| match error {
        cadmpeg_core::bytes::RangeError::Truncated => {
            CodecError::Malformed("spatial sketch coordinate field exceeds lane payload".into())
        }
        _ => CodecError::Malformed("spatial sketch coordinate offset overflow".into()),
    })?;
    for (chunk, value) in slot.chunks_exact_mut(8).zip(coordinates) {
        chunk.copy_from_slice(&value.to_le_bytes());
    }
    Ok(())
}

fn stage_spatial_sketch(
    read: &DesignRead,
    id: &SpatialSketchId,
    native: &crate::native::SldprtNative,
    writes: &mut Vec<(usize, usize, [f64; 3])>,
) -> Result<(), CodecError> {
    let sketch = read
        .spatial_sketches
        .iter()
        .find(|sketch| sketch.id == *id)
        .ok_or_else(|| {
            CodecError::malformed(format_args!("SLDPRT spatial sketch {id} is missing"))
        })?;
    let owners = read
        .nodes
        .iter()
        .filter(|node| node.spatial_sketch() == Some(&sketch.id));
    let Some(owner) = sole(owners) else {
        return Err(cadmpeg_core::CodecError::malformed(format_args!(
            "SLDPRT spatial sketch {} requires one owning feature",
            sketch.id.as_str()
        )));
    };
    let native_ref = owner.native_ref.as_str();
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
    let entities = read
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
            SpatialSketchGeometryDefinition::Line { .. }
            | SpatialSketchGeometryDefinition::Arc(_)
            | SpatialSketchGeometryDefinition::Nurbs(_)
            | SpatialSketchGeometryDefinition::UnreadSpline => None,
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
                Some((lane_index, coordinate_offset))
            })
            .collect::<Vec<_>>();
        let [(lane_index, coordinate_offset)] = candidates.as_slice() else {
            return Err(cadmpeg_core::CodecError::NotImplemented(format!(
                "SLDPRT spatial sketch point {} does not resolve to one native marker",
                entity.id()
            )));
        };
        if let Some(offset) = *coordinate_offset {
            let payload = &native.feature_input_lanes[*lane_index].native_payload;
            if payload.get(offset..).is_none_or(|tail| tail.len() < 24) {
                return Err(CodecError::malformed(
                    "SLDPRT spatial point marker coordinates lie outside its feature-input lane",
                ));
            }
            writes.push((
                *lane_index,
                offset,
                spatial_point_native_coordinates(position)?,
            ));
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
    // An arc and a spline keep their stored records.
    let arcs = entities.iter().filter(|entity| {
        matches!(
            *entity.geometry.definition(),
            SpatialSketchGeometryDefinition::Arc(_)
                | SpatialSketchGeometryDefinition::Nurbs(_)
                | SpatialSketchGeometryDefinition::UnreadSpline
        )
    });
    if line_entities
        .len()
        .checked_add(point_entities.len())
        .and_then(|count| count.checked_add(arcs.count()))
        .is_none_or(|total| entities.len() != total)
    {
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
    let mut candidates = Vec::new();
    for (lane_index, lane) in native.feature_input_lanes.iter().enumerate() {
        if sketch.native_ref.as_deref().is_some_and(|id| id != lane.id) {
            continue;
        }
        let Some(span) = FeatureObjects::new(&native.feature_histories, lane).span(record) else {
            continue;
        };
        let object_start = span.start;
        let offsets = spatial_vertex_offsets(&lane.native_payload[span]);
        if native_line_entities
            .len()
            .checked_mul(2)
            .is_none_or(|expected| offsets.len() != expected)
        {
            continue;
        }
        let absolute = offsets
            .into_iter()
            .map(|offset| {
                object_start.checked_add(offset).ok_or_else(|| {
                    CodecError::Malformed("spatial sketch vertex offset overflow".into())
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        candidates.push((lane_index, absolute));
    }
    let [(lane_index, offsets)] = candidates.as_slice() else {
        return Err(cadmpeg_core::CodecError::NotImplemented(format!(
            "SLDPRT spatial sketch {} does not resolve to one feature object with two vertices per line",
            sketch.id.as_str()
        )));
    };
    let payload = &native.feature_input_lanes[*lane_index].native_payload;
    for (entity, offsets) in native_line_entities.iter().zip(offsets.chunks_exact(2)) {
        let SpatialSketchGeometryDefinition::Line { start, end } = *entity.geometry.definition()
        else {
            return Err(cadmpeg_core::CodecError::NotImplemented(format!(
                "SLDPRT spatial sketch {} supports retained line geometry only",
                sketch.id.as_str()
            )));
        };
        for (&offset, point) in offsets.iter().zip([start.get(), end.get()]) {
            let at = spatial_vertex_coordinate_offset(payload, offset)?;
            writes.push((*lane_index, at, spatial_point_native_coordinates(point)?));
        }
    }

    Ok(())
}

fn spatial_vertex_coordinate_offset(payload: &[u8], offset: usize) -> Result<usize, CodecError> {
    let end = offset.checked_add(69).ok_or_else(|| {
        cadmpeg_core::CodecError::Malformed(
            "SLDPRT spatial vertex record offset overflows address space".into(),
        )
    })?;
    let bytes = payload.get(offset..end).ok_or_else(|| {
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
    offset.checked_add(45).ok_or_else(|| {
        cadmpeg_core::CodecError::Malformed(
            "SLDPRT spatial vertex coordinate offset overflows address space".into(),
        )
    })
}

fn spatial_point_native_coordinates(point: Point3) -> Result<[f64; 3], cadmpeg_core::CodecError> {
    let native = [point.x, point.y, point.z].map(|value| value * IR_TO_NATIVE);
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
