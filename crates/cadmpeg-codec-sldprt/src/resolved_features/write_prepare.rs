//! Sketch write preparation and write-back validation.

use super::bindings::bind_scalar_operands;
use super::hashes::{constraint_hash, sketch_hash};
use super::markers::{
    admit_sketch_input_entities, marker_spatial_coordinate_offset, reference_cells,
    relation_bindings, spatial_relation_marker_coordinates, spatial_sketches,
    spatial_vertex_offsets,
};
use super::names::{class_declarations, object_names};
use super::scalars::{feature_object_name, named_scalars, FeatureObjectNames, FeatureObjectStarts};
use super::sketch_write::{
    patch_line_profiles, same_sketch_point, sketch_brep, sketch_geometry_differs,
};
use super::transforms::{locus_entity, sketch_entity_locus_points};
use super::typed_relations::{sketch_entity_contains_point, symmetric_loci_match_axis};
use super::write_generate::{
    append_generated_object_name, append_generated_sketch_markers, dimension_parameter,
    generated_locus_is_point, is_driven_dimension,
};
use super::{SKETCH_MARKER, SKETCH_POINT_TOLERANCE, SPATIAL_VERTEX_PREFIX};
use crate::records::{FeatureInputLane, SketchRelationKind};
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength, PositiveReal};

const EPS_SPATIAL_SKETCH_WRITE_MM: f64 = 1.0e-9;
use cadmpeg_ir::sketches::{
    SketchConstraint, SketchConstraintDefinitionInput, SketchCoordinateAxis, SketchEntity,
    SketchEntityId, SketchGeometry, SketchGeometryDefinition, SketchId, SketchLocus,
    SpatialSketchGeometryDefinition, SpatialSketchId,
};
use cadmpeg_ir::source_fidelity::CodecDigests;
use cadmpeg_ir::units::FinitePoint2;
use std::collections::{HashMap, HashSet};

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
/// `digests`. Absent digest: sync lanes from the neutral side. `cut` receives
/// an `export:value.unwritable` entry for each generated name cut to
/// [`GENERATED_NAME`].
pub(crate) fn prepare_sketches_for_write(
    ir: &cadmpeg_ir::CadIr,
    digests: &CodecDigests,
    native: &mut Option<crate::native::SldprtNative>,
    edits: &crate::history::write::edits::SourceEdits<'_>,
    cut: &mut Vec<String>,
    source: Option<&crate::container::ContainerScan<'_>>,
) -> Result<Vec<cadmpeg_ir::report::loss::LossNote>, cadmpeg_core::CodecError> {
    let hash_ctx = edits.ctx();

    let (baseline_neutral, baseline_native) = sketch_baselines(digests);
    let baseline_constraints =
        crate::codec_digests::baseline(digests, "sldprt_neutral_sketch_constraint_local_sha256");
    let current_neutral = sketch_hash(hash_ctx, ir)?;
    if baseline_neutral.is_none() && baseline_native.is_none() {
        if !holds_sketches(ir) {
            return Ok(Vec::new());
        }
        validate_source_less_constraints(ir)?;
        let native = native.get_or_insert_with(crate::native::SldprtNative::default);
        let generated = source_less_lanes(ir, native, cut, hash_ctx)?;
        native.feature_input_lanes.extend(generated);
        return Ok(Vec::new());
    }
    let neutral_changed = baseline_neutral.is_none_or(|hash| hash != current_neutral);
    if !neutral_changed
        && !native
            .as_ref()
            .map(|native| {
                if sketch_geometry_differs(ir, native, hash_ctx)? {
                    return Ok::<bool, cadmpeg_core::CodecError>(true);
                }
                if ir.model.spatial_sketches.is_empty()
                    && ir.model.spatial_sketch_entities.is_empty()
                {
                    return Ok(false);
                }
                Ok(!spatial_sketches_match(ir, native)?)
            })
            .transpose()?
            .unwrap_or(false)
    {
        return Ok(Vec::new());
    }
    let current_constraints = constraint_hash(hash_ctx, ir)?;
    if baseline_constraints.is_none_or(|hash| hash != current_constraints) {
        return Err(cadmpeg_core::CodecError::NotImplemented(
            "SLDPRT native sketch relation editing is not implemented".into(),
        ));
    }
    let retained = native.as_mut().ok_or_else(|| {
        cadmpeg_core::CodecError::NotImplemented(
            "SLDPRT sketch write-back requires retained feature-input lanes".into(),
        )
    })?;
    let before = retained
        .feature_input_lanes
        .iter()
        .map(|lane| (lane.id.clone(), lane.native_payload.clone()))
        .collect::<HashMap<_, _>>();
    patch_spatial_sketches(ir, retained)?;
    patch_line_profiles(ir, retained, hash_ctx, source)?;
    let overwritten = retained
        .feature_input_lanes
        .iter()
        .filter(|lane| {
            before
                .get(&lane.id)
                .is_some_and(|payload| payload != &lane.native_payload)
        })
        .map(|lane| lane.id.as_str());
    Ok(cadmpeg_ir::codec::write::edit_dropped(
        cadmpeg_ir::schema::EntityKind::Sketch,
        "SLDPRT",
        "writes these native sketch lanes from their neutral counterparts",
        overwritten,
    )
    .into_iter()
    .collect())
}

/// The source's neutral and native sketch digests, where the decoder recorded
/// them.
fn sketch_baselines(digests: &CodecDigests) -> (Option<&str>, Option<&str>) {
    (
        crate::codec_digests::baseline(digests, "sldprt_neutral_sketch_local_sha256"),
        crate::codec_digests::baseline(digests, "sldprt_native_sketch_sha256"),
    )
}

fn holds_sketches(ir: &cadmpeg_ir::CadIr) -> bool {
    !(ir.model.sketches.is_empty()
        && ir.model.sketch_entities.is_empty()
        && ir.model.sketch_constraints.is_empty()
        && ir.model.spatial_sketches.is_empty()
        && ir.model.spatial_sketch_entities.is_empty())
}

/// The parameters of driven (reference) dimensions that a write generating
/// the sketch lanes leaves out of their features' records: it writes a
/// dimension only as a driving scalar and a parameter only as an editable
/// dimension of its feature, so a driven parameter would read back as an
/// editable one. A parameter is driven where the design states it `Driven`
/// (D11) or a dimension that states it is driven binds it.
pub(crate) fn omitted_driven_parameters<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    digests: &CodecDigests,
) -> HashSet<&'a cadmpeg_ir::features::ParameterId> {
    if sketch_baselines(digests) != (None, None) {
        return HashSet::new();
    }
    ir.design
        .parameters
        .iter()
        .filter(|parameter| {
            matches!(
                parameter.definition,
                cadmpeg_ir::design::parameter::ParameterDefinition::Driven
            )
        })
        .map(|parameter| &parameter.id)
        .chain(
            ir.model
                .sketch_constraints
                .iter()
                .filter(|constraint| constraint.driving == Some(false))
                .filter_map(|constraint| dimension_parameter(constraint.definition.kind())),
        )
        .collect()
}

/// The driven (reference) dimensions a write omits: a write that generates
/// the sketch lanes writes each dimension as a driving scalar, so it writes
/// no driven one.
pub(crate) fn omitted_driven_dimensions(ir: &cadmpeg_ir::CadIr, digests: &CodecDigests) -> usize {
    if sketch_baselines(digests) != (None, None) || !holds_sketches(ir) {
        return 0;
    }
    ir.model
        .sketch_constraints
        .iter()
        .filter(|constraint| is_driven_dimension(ir, constraint))
        .count()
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
                            .is_some_and(|native| {
                                Point3::distance(native, position) <= EPS_SPATIAL_SKETCH_WRITE_MM
                            })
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
            if coordinate_offset.is_some()
                && !spatial_relation_marker_coordinates(
                    &native.feature_input_lanes[*lane_index].native_payload,
                    *offset,
                )
                .is_some_and(|current| {
                    Point3::distance(current, position) <= EPS_SPATIAL_SKETCH_WRITE_MM
                })
            {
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

    if !spatial_sketches_match(ir, native)? {
        return Err(cadmpeg_core::CodecError::NotImplemented(
            "SLDPRT spatial sketch edit has no complete native lane encoding".into(),
        ));
    }
    Ok(())
}

fn spatial_sketches_match(
    ir: &cadmpeg_ir::CadIr,
    native: &crate::native::SldprtNative,
) -> Result<bool, cadmpeg_core::CodecError> {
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
    let sketches_by_id = projected_sketches
        .iter()
        .map(|sketch| (&sketch.id, sketch))
        .collect::<HashMap<_, _>>();
    let entities_by_id = projected_entities
        .iter()
        .map(|entity| (entity.id(), entity))
        .collect::<HashMap<_, _>>();
    Ok(ir.model.spatial_sketches.len() == projected_sketches.len()
        && ir.model.spatial_sketches.iter().all(|desired| {
            sketches_by_id
                .get(&desired.id)
                .is_some_and(|current| *current == desired)
        })
        && ir.model.spatial_sketch_entities.len() == projected_entities.len()
        && ir.model.spatial_sketch_entities.iter().all(|desired| {
            let Some(current) = entities_by_id.get(desired.id()) else {
                return false;
            };
            let geometry_matches =
                match (desired.geometry.definition(), current.geometry.definition()) {
                    (
                        SpatialSketchGeometryDefinition::Point { position: a },
                        SpatialSketchGeometryDefinition::Point { position: b },
                    ) => Point3::distance(a.get(), b.get()) <= EPS_SPATIAL_SKETCH_WRITE_MM,
                    (
                        SpatialSketchGeometryDefinition::Line { start: a, end: b },
                        SpatialSketchGeometryDefinition::Line { start: c, end: d },
                    ) => {
                        Point3::distance(a.get(), c.get()) <= EPS_SPATIAL_SKETCH_WRITE_MM
                            && Point3::distance(b.get(), d.get()) <= EPS_SPATIAL_SKETCH_WRITE_MM
                    }
                    _ => desired.geometry == current.geometry,
                };
            geometry_matches
                && desired.id() == current.id()
                && desired.sketch == current.sketch
                && desired.construction == current.construction
                && desired.native_ref == current.native_ref
                && desired.geometry_ref == current.geometry_ref
                && desired.endpoint_refs == current.endpoint_refs
        }))
}

pub(crate) fn patch_spatial_marker_point(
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

pub(crate) fn patch_spatial_vertex(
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

fn validate_source_less_constraints(
    ir: &cadmpeg_ir::CadIr,
) -> Result<(), cadmpeg_core::CodecError> {
    for constraint in &ir.model.sketch_constraints {
        // The generated sketch omits a driven dimension, so its value and
        // parameter decide nothing written.
        if is_driven_dimension(ir, constraint) {
            continue;
        }
        let SketchConstraintDefinitionInput::CoincidentLoci { loci } = constraint.definition.kind()
        else {
            validate_generated_marker_constraint(ir, constraint)?;
            continue;
        };
        if loci.len() < 2 {
            return Err(cadmpeg_core::CodecError::malformed(format_args!(
                "sketch constraint {} requires at least two loci",
                constraint.id.as_str()
            )));
        }
        let mut expected = None;
        for locus in loci {
            let point = constraint_locus_point(ir, constraint, locus)?;
            if expected.is_some_and(|expected| !same_sketch_point(expected, point)) {
                return Err(cadmpeg_core::CodecError::malformed(format_args!(
                    "source-less SLDPRT sketch constraint {} has noncoincident locus coordinates",
                    constraint.id.as_str()
                )));
            }
            expected = Some(point);
        }
    }
    Ok(())
}

/// The name of a constraint input the synthesized writer does not emit.
fn constraint_input_kind(input: &SketchConstraintDefinitionInput) -> &'static str {
    use SketchConstraintDefinitionInput as Def;
    match input {
        Def::Disabled { .. } => "disabled",
        Def::Coincident { .. } => "coincident",
        Def::Polygon { .. } => "polygon",
        Def::SplineGroup { .. } => "spline-group",
        Def::RectangularPattern { .. } => "rectangular-pattern",
        Def::CircularPattern { .. } => "circular-pattern",
        Def::TextFrame { .. } => "text-frame",
        Def::TextPath { .. } => "text-path",
        Def::CoincidentLoci { .. } => "coincident-loci",
        Def::SameCoordinate { .. } => "same-coordinate",
        Def::PointOnObject { .. } => "point-on-object",
        Def::Midpoint { .. } => "midpoint",
        Def::PointCoordinateValues { .. } => "point-coordinate-values",
        Def::MidpointCoordinate { .. } => "midpoint-coordinate",
        Def::Offset { .. } => "offset",
        Def::ProjectedCopy { .. } => "projected-copy",
        Def::AtIntersection { .. } => "at-intersection",
        Def::Concentric { .. } => "concentric",
        Def::Coradial { .. } => "coradial",
        Def::Collinear { .. } => "collinear",
        Def::Symmetric { .. } => "symmetric",
        Def::PointSymmetric { .. } => "point-symmetric",
        Def::Horizontal { .. } => "horizontal",
        Def::Vertical { .. } => "vertical",
        Def::Parallel { .. } => "parallel",
        Def::Perpendicular { .. } => "perpendicular",
        Def::Tangent { .. } => "tangent",
        Def::TangentLoci { .. } => "tangent-loci",
        Def::Curvature { .. } => "curvature",
        Def::Equal { .. } => "equal",
        Def::Fixed { .. } => "fixed",
        Def::ArcAngle { .. } => "arc-angle",
        Def::EllipseAngle { .. } => "ellipse-angle",
        Def::Distance { .. } => "distance",
        Def::DistanceLoci { .. } => "distance-loci",
        Def::DistanceLociValue { .. } => "distance-loci-value",
        Def::PolarDistance { .. } => "polar-distance",
        Def::AngleDifference { .. } => "angle-difference",
        Def::ScalarEquality { .. } => "scalar-equality",
        Def::EqualDistance { .. } => "equal-distance",
        Def::HorizontalDistance { .. } => "horizontal-distance",
        Def::VerticalDistance { .. } => "vertical-distance",
        Def::RepeatedDistance { .. } => "repeated-distance",
        Def::RepeatedLength { .. } => "repeated-length",
        Def::ParallelLineSetDistance { .. } => "parallel-line-set-distance",
        Def::Angle { .. } => "angle",
        Def::AngleToAxis { .. } => "angle-to-axis",
        Def::Radius { .. } => "radius",
        Def::RepeatedRadius { .. } => "repeated-radius",
        Def::Diameter { .. } => "diameter",
        Def::RepeatedDiameter { .. } => "repeated-diameter",
        Def::SnellsLaw { .. } => "snells-law",
        Def::Weight { .. } => "weight",
        Def::InternalAlignment { .. } => "internal-alignment",
        Def::Group { .. } => "group",
        Def::Text { .. } => "text",
        Def::Native { .. } => "native",
    }
}

fn validate_generated_marker_constraint(
    ir: &cadmpeg_ir::CadIr,
    constraint: &SketchConstraint,
) -> Result<(), cadmpeg_core::CodecError> {
    if !ir.model.features.iter().any(|feature| {
        matches!(
            feature.evaluation.definition(),
            FeatureDefinition::Operation(FeatureOperation::Sketch {
                sketch: cadmpeg_ir::features::SketchFeatureBinding::Planar(Some(sketch)),
            }) if sketch == &constraint.sketch
        )
    }) {
        return Err(cadmpeg_core::CodecError::NotImplemented(format!(
            "source-less SLDPRT marker relation {} requires an owning sketch feature",
            constraint.id.as_str()
        )));
    }
    match constraint.definition.kind() {
        SketchConstraintDefinitionInput::SameCoordinate { relation } => {
            let first = relation.first();
            let second = relation.second();
            let axis = relation.axis();
            let first_point = constraint_locus_point(ir, constraint, first)?;
            let second_point = constraint_locus_point(ir, constraint, second)?;
            let delta = match axis {
                SketchCoordinateAxis::U => (first_point.u - second_point.u).abs(),
                SketchCoordinateAxis::V => (first_point.v - second_point.v).abs(),
            };
            if constraint.active != Some(false) && delta > SKETCH_POINT_TOLERANCE {
                return Err(cadmpeg_core::CodecError::malformed(format_args!(
                    "source-less SLDPRT sketch constraint {} is not satisfied by its locus coordinates",
                    constraint.id.as_str()
                )));
            }
            return Ok(());
        }
        SketchConstraintDefinitionInput::Midpoint { point, entity } => {
            let point = constraint_locus_point(ir, constraint, point)?;
            let entity = sketch_constraint_entity(ir, constraint, entity)?;
            let (start, end) = sketch_line(&entity.geometry).ok_or_else(|| {
                cadmpeg_core::CodecError::NotImplemented(format!(
                    "source-less SLDPRT midpoint constraint {} requires a line entity",
                    constraint.id.as_str()
                ))
            })?;
            if !same_point2(
                point,
                Point2::new((start.u + end.u) * 0.5, (start.v + end.v) * 0.5),
            ) {
                return Err(cadmpeg_core::CodecError::malformed(format_args!(
                    "source-less SLDPRT sketch constraint {} is not satisfied by its midpoint coordinates",
                    constraint.id.as_str()
                )));
            }
            return Ok(());
        }
        SketchConstraintDefinitionInput::AtIntersection {
            point,
            first,
            second,
        } => {
            if first == second {
                return Err(cadmpeg_core::CodecError::malformed(format_args!(
                    "source-less SLDPRT at-intersection constraint {} repeats one entity",
                    constraint.id.as_str()
                )));
            }
            let point = constraint_locus_point(ir, constraint, point)?;
            for entity in [first, second] {
                let entity = sketch_constraint_entity(ir, constraint, entity)?;
                if !sketch_entity_contains_point(entity, point) {
                    return Err(cadmpeg_core::CodecError::malformed(format_args!(
                        "source-less SLDPRT at-intersection constraint {} is not satisfied by its entity geometry",
                        constraint.id.as_str()
                    )));
                }
            }
            return Ok(());
        }
        SketchConstraintDefinitionInput::Symmetric {
            first,
            second,
            axis,
        } => {
            if first == second {
                return Err(cadmpeg_core::CodecError::malformed(format_args!(
                    "source-less SLDPRT symmetric constraint {} repeats one locus",
                    constraint.id.as_str()
                )));
            }
            let first = constraint_locus_point(ir, constraint, first)?;
            let second = constraint_locus_point(ir, constraint, second)?;
            let axis = sketch_constraint_entity(ir, constraint, axis)?;
            let Some(solved) = symmetric_loci_match_axis(first, second, axis) else {
                return Err(cadmpeg_core::CodecError::malformed(format_args!(
                    "source-less SLDPRT symmetric constraint {} requires a nondegenerate line axis",
                    constraint.id.as_str()
                )));
            };
            if !solved {
                return Err(cadmpeg_core::CodecError::malformed(format_args!(
                    "source-less SLDPRT symmetric constraint {} is not satisfied by its locus coordinates",
                    constraint.id.as_str()
                )));
            }
            return Ok(());
        }
        _ => {}
    }
    if let Some((dimension, parameter_id)) =
        DimensionDefinition::from_definition(constraint.definition.kind())
    {
        let parameter = ir
            .model
            .parameters
            .iter()
            .find(|parameter| parameter.id == *parameter_id)
            .ok_or_else(|| {
                cadmpeg_core::CodecError::malformed(format_args!(
                    "source-less SLDPRT dimension {} references missing parameter {}",
                    constraint.id.as_str(),
                    parameter_id.as_str()
                ))
            })?;
        let Some(expected) = dimension.magnitude(parameter.value.as_ref()) else {
            return Err(cadmpeg_core::CodecError::malformed(format_args!(
                "source-less SLDPRT dimension parameter {} has no compatible evaluated value",
                parameter.id.as_str()
            )));
        };
        if parameter.display != dimension.display() {
            return Err(cadmpeg_core::CodecError::malformed(format_args!(
                "source-less SLDPRT dimension parameter {} has incompatible display semantics",
                parameter.id.as_str()
            )));
        }
        let owner = ir.model.features.iter().find(|feature| {
            matches!(
                feature.evaluation.definition(),
                FeatureDefinition::Operation(FeatureOperation::Sketch { sketch: cadmpeg_ir::features::SketchFeatureBinding::Planar(Some(sketch)), .. })
                    if sketch == &constraint.sketch
            )
        });
        if owner.is_none_or(|owner| parameter.owner.as_ref() != Some(&owner.id)) {
            return Err(cadmpeg_core::CodecError::malformed(format_args!(
                "source-less SLDPRT dimension parameter {} is not owned by its sketch feature",
                parameter.id.as_str()
            )));
        }
        if constraint.active != Some(false) {
            validate_solved_dimension(ir, constraint, &dimension, expected)?;
        }
        return Ok(());
    }
    if let Some((kind, first, second)) = binary_marker_relation(constraint.definition.kind()) {
        let first = sketch_constraint_entity(ir, constraint, first)?;
        let second = sketch_constraint_entity(ir, constraint, second)?;
        validate_solved_binary_relation(constraint, kind, first, second)?;
        return Ok(());
    }
    let (entity_id, axis) = match constraint.definition.kind() {
        SketchConstraintDefinitionInput::Horizontal { entity } => {
            (entity, Some(SketchCoordinateAxis::U))
        }
        SketchConstraintDefinitionInput::Vertical { entity } => {
            (entity, Some(SketchCoordinateAxis::V))
        }
        SketchConstraintDefinitionInput::Fixed { entity } => (entity, None),
        SketchConstraintDefinitionInput::ArcAngle { entity, angle } => {
            if arc_angle_relation_kind(angle.get()).is_none() {
                return Err(cadmpeg_core::CodecError::NotImplemented(format!(
                    "source-less SLDPRT arc-angle constraint {} is not 90, 180, or 270 degrees",
                    constraint.id.as_str()
                )));
            }
            (entity, None)
        }
        SketchConstraintDefinitionInput::EllipseAngle { entity, angle } => {
            if ellipse_angle_relation_kind(angle.get()).is_none() {
                return Err(cadmpeg_core::CodecError::NotImplemented(format!(
                    "source-less SLDPRT ellipse-angle constraint {} is not 90, 180, or 270 degrees",
                    constraint.id.as_str()
                )));
            }
            (entity, None)
        }
        SketchConstraintDefinitionInput::Native { native_kind, .. } => {
            return Err(cadmpeg_core::CodecError::NotImplemented(format!(
                "source-less SLDPRT sketch constraint {} keeps native relation {}, which the synthesized writer cannot emit",
                constraint.id.as_str(),
                native_kind.as_str()
            )));
        }
        other => {
            return Err(cadmpeg_core::CodecError::NotImplemented(format!(
                "source-less SLDPRT sketch constraint {} is {}; source-less SLDPRT sketch constraints support solved endpoint coincidences and horizontal, vertical, or fixed marker relations",
                constraint.id.as_str(),
                constraint_input_kind(other)
            )));
        }
    };
    let entity = ir
        .model
        .sketch_entities
        .iter()
        .find(|entity| entity.id() == entity_id && entity.sketch == constraint.sketch)
        .ok_or_else(|| {
            cadmpeg_core::CodecError::malformed(format_args!(
                "sketch constraint {} references entity {} outside sketch {}",
                constraint.id.as_str(),
                entity_id.as_str(),
                constraint.sketch.as_str()
            ))
        })?;
    if matches!(
        constraint.definition.kind(),
        SketchConstraintDefinitionInput::ArcAngle { .. }
    ) && !matches!(
        entity.geometry.definition(),
        SketchGeometryDefinition::Arc { .. }
    ) {
        return Err(cadmpeg_core::CodecError::malformed(format_args!(
            "sketch constraint {} applies an arc-angle relation to a non-arc entity",
            constraint.id.as_str()
        )));
    }
    if matches!(
        constraint.definition.kind(),
        SketchConstraintDefinitionInput::EllipseAngle { .. }
    ) && !matches!(
        entity.geometry.definition(),
        SketchGeometryDefinition::Ellipse { .. }
    ) {
        return Err(cadmpeg_core::CodecError::malformed(format_args!(
            "sketch constraint {} applies an ellipse-angle relation to a non-ellipse entity",
            constraint.id.as_str()
        )));
    }
    let Some(axis) = axis else {
        return Ok(());
    };
    let SketchGeometryDefinition::Line { start, end } = *entity.geometry.definition() else {
        return Err(cadmpeg_core::CodecError::malformed(format_args!(
            "sketch constraint {} applies an axis relation to a non-line entity",
            constraint.id.as_str()
        )));
    };
    let delta = match axis {
        SketchCoordinateAxis::U => (end.v - start.v).abs(),
        SketchCoordinateAxis::V => (end.u - start.u).abs(),
    };
    if constraint.active != Some(false) && delta > SKETCH_POINT_TOLERANCE {
        return Err(cadmpeg_core::CodecError::malformed(format_args!(
            "source-less SLDPRT sketch constraint {} is not satisfied by its line coordinates",
            constraint.id.as_str()
        )));
    }
    Ok(())
}

/// A sketch constraint definition narrowed to the dimension forms, which are exactly the
/// forms carrying a driving parameter.
enum DimensionDefinition<'a> {
    Distance {
        entities: &'a [SketchEntityId],
    },
    DistanceLoci {
        first: &'a SketchLocus,
        second: &'a SketchLocus,
    },
    HorizontalDistance {
        first: &'a SketchLocus,
        second: &'a SketchLocus,
    },
    VerticalDistance {
        first: &'a SketchLocus,
        second: &'a SketchLocus,
    },
    Angle {
        first: &'a SketchEntityId,
        second: &'a SketchEntityId,
    },
    Radius {
        entity: &'a SketchEntityId,
    },
    Diameter {
        entity: &'a SketchEntityId,
    },
}

impl<'a> DimensionDefinition<'a> {
    /// The dimension form of a constraint definition, with its driving parameter.
    fn from_definition(
        definition: &'a SketchConstraintDefinitionInput,
    ) -> Option<(Self, &'a cadmpeg_ir::features::ParameterId)> {
        Some(match definition {
            SketchConstraintDefinitionInput::Distance {
                entities,
                parameter,
            } => (
                Self::Distance {
                    entities: entities.as_slice(),
                },
                parameter,
            ),
            SketchConstraintDefinitionInput::DistanceLoci {
                first,
                second,
                parameter,
            } => (Self::DistanceLoci { first, second }, parameter),
            SketchConstraintDefinitionInput::HorizontalDistance {
                first,
                second,
                parameter,
            } => (Self::HorizontalDistance { first, second }, parameter),
            SketchConstraintDefinitionInput::VerticalDistance {
                first,
                second,
                parameter,
            } => (Self::VerticalDistance { first, second }, parameter),
            SketchConstraintDefinitionInput::Angle {
                first,
                second,
                parameter,
            } => (Self::Angle { first, second }, parameter),
            SketchConstraintDefinitionInput::Radius { entity, parameter } => {
                (Self::Radius { entity }, parameter)
            }
            SketchConstraintDefinitionInput::Diameter { entity, parameter } => {
                (Self::Diameter { entity }, parameter)
            }
            _ => return None,
        })
    }

    /// The display semantics a driving parameter must carry for this form.
    fn display(&self) -> Option<cadmpeg_ir::features::parameters::DimensionDisplay> {
        match self {
            Self::Radius { .. } => Some(cadmpeg_ir::features::parameters::DimensionDisplay::Radius),
            Self::Diameter { .. } => {
                Some(cadmpeg_ir::features::parameters::DimensionDisplay::Diameter)
            }
            _ => None,
        }
    }

    /// The evaluated magnitude this form measures, when the parameter carries a compatible value.
    fn magnitude(
        &self,
        value: Option<&cadmpeg_ir::features::parameters::ParameterValue>,
    ) -> Option<f64> {
        match (self, value) {
            (
                Self::Angle { .. },
                Some(cadmpeg_ir::features::parameters::ParameterValue::Angle(angle)),
            ) => Some(angle.get()),
            (Self::Angle { .. }, _) => None,
            (_, Some(cadmpeg_ir::features::parameters::ParameterValue::Length(length))) => {
                Some(length.get())
            }
            (_, _) => None,
        }
    }
}

fn validate_solved_dimension(
    ir: &cadmpeg_ir::CadIr,
    constraint: &SketchConstraint,
    dimension: &DimensionDefinition<'_>,
    expected: f64,
) -> Result<(), cadmpeg_core::CodecError> {
    let mut measured = match dimension {
        DimensionDefinition::DistanceLoci { first, second } => match (first, second) {
            (SketchLocus::Entity(first), SketchLocus::Entity(second))
                if !generated_locus_is_point(ir, first)
                    && !generated_locus_is_point(ir, second) =>
            {
                line_line_dimension(
                    constraint,
                    sketch_constraint_entity(ir, constraint, first)?,
                    sketch_constraint_entity(ir, constraint, second)?,
                )?
            }
            (SketchLocus::Entity(line), point) if !generated_locus_is_point(ir, line) => {
                point_line_dimension(
                    constraint_locus_point(ir, constraint, point)?,
                    sketch_constraint_entity(ir, constraint, line)?,
                    constraint,
                )?
            }
            (point, SketchLocus::Entity(line)) if !generated_locus_is_point(ir, line) => {
                point_line_dimension(
                    constraint_locus_point(ir, constraint, point)?,
                    sketch_constraint_entity(ir, constraint, line)?,
                    constraint,
                )?
            }
            _ => {
                let first = constraint_locus_point(ir, constraint, first)?;
                let second = constraint_locus_point(ir, constraint, second)?;
                vector2_length([second.u - first.u, second.v - first.v])
            }
        },
        DimensionDefinition::Distance { entities } => {
            let [first, second] = entities else {
                return Err(cadmpeg_core::CodecError::NotImplemented(format!(
                    "source-less SLDPRT distance dimension {} requires exactly two lines",
                    constraint.id.as_str()
                )));
            };
            line_line_dimension(
                constraint,
                sketch_constraint_entity(ir, constraint, first)?,
                sketch_constraint_entity(ir, constraint, second)?,
            )?
        }
        DimensionDefinition::HorizontalDistance { first, second } => {
            let first = constraint_locus_point(ir, constraint, first)?;
            let second = constraint_locus_point(ir, constraint, second)?;
            (second.u - first.u).abs()
        }
        DimensionDefinition::VerticalDistance { first, second } => {
            let first = constraint_locus_point(ir, constraint, first)?;
            let second = constraint_locus_point(ir, constraint, second)?;
            (second.v - first.v).abs()
        }
        DimensionDefinition::Angle { first, second } => {
            let first = sketch_constraint_entity(ir, constraint, first)?;
            let second = sketch_constraint_entity(ir, constraint, second)?;
            let (first_start, first_end) = sketch_line(&first.geometry).ok_or_else(|| {
                cadmpeg_core::CodecError::NotImplemented(format!(
                    "source-less SLDPRT angular dimension {} requires two lines",
                    constraint.id.as_str()
                ))
            })?;
            let (second_start, second_end) = sketch_line(&second.geometry).ok_or_else(|| {
                cadmpeg_core::CodecError::NotImplemented(format!(
                    "source-less SLDPRT angular dimension {} requires two lines",
                    constraint.id.as_str()
                ))
            })?;
            super::relation_records::line_line_angle(
                [[first_start.u, first_start.v], [first_end.u, first_end.v]],
                [
                    [second_start.u, second_start.v],
                    [second_end.u, second_end.v],
                ],
            )
            .ok_or_else(|| {
                cadmpeg_core::CodecError::malformed(format_args!(
                    "source-less SLDPRT angular dimension {} has a degenerate line",
                    constraint.id.as_str()
                ))
            })?
        }
        DimensionDefinition::Radius { entity } | DimensionDefinition::Diameter { entity } => {
            let entity = sketch_constraint_entity(ir, constraint, entity)?;
            let radius = match entity.geometry.definition() {
                SketchGeometryDefinition::Circle { radius, .. }
                | SketchGeometryDefinition::Arc { radius, .. } => radius.get(),
                _ => {
                    return Err(cadmpeg_core::CodecError::NotImplemented(format!(
                        "source-less SLDPRT radial dimension {} requires circular geometry",
                        constraint.id.as_str()
                    )));
                }
            };
            if matches!(dimension, DimensionDefinition::Diameter { .. }) {
                radius * 2.0
            } else {
                radius
            }
        }
    };
    if matches!(dimension, DimensionDefinition::Angle { .. }) {
        let supplement = std::f64::consts::PI - measured;
        if (supplement - expected).abs() < (measured - expected).abs() {
            measured = supplement;
        }
    }
    let tolerance = SKETCH_POINT_TOLERANCE * (1.0 + measured.abs().max(expected.abs()));
    if !measured.is_finite() || (measured - expected).abs() > tolerance {
        return Err(cadmpeg_core::CodecError::malformed(format_args!(
            "source-less SLDPRT dimension {} value {} is not satisfied by measured geometry {}",
            constraint.id.as_str(),
            expected,
            measured
        )));
    }
    Ok(())
}

fn point_line_dimension(
    point: Point2,
    line: &SketchEntity,
    constraint: &SketchConstraint,
) -> Result<f64, cadmpeg_core::CodecError> {
    let (start, end) = sketch_line(&line.geometry).ok_or_else(|| {
        cadmpeg_core::CodecError::NotImplemented(format!(
            "source-less SLDPRT point-line dimension {} requires a line",
            constraint.id.as_str()
        ))
    })?;
    let direction = [end.u - start.u, end.v - start.v];
    let length = vector2_length(direction);
    if length <= SKETCH_POINT_TOLERANCE {
        return Err(cadmpeg_core::CodecError::malformed(format_args!(
            "source-less SLDPRT point-line dimension {} has a degenerate line",
            constraint.id.as_str()
        )));
    }
    Ok(cross2([point.u - start.u, point.v - start.v], direction).abs() / length)
}

fn line_line_dimension(
    constraint: &SketchConstraint,
    first: &SketchEntity,
    second: &SketchEntity,
) -> Result<f64, cadmpeg_core::CodecError> {
    let (first_start, first_end) = sketch_line(&first.geometry).ok_or_else(|| {
        cadmpeg_core::CodecError::NotImplemented(format!(
            "source-less SLDPRT line-line dimension {} requires two lines",
            constraint.id.as_str()
        ))
    })?;
    let (second_start, second_end) = sketch_line(&second.geometry).ok_or_else(|| {
        cadmpeg_core::CodecError::NotImplemented(format!(
            "source-less SLDPRT line-line dimension {} requires two lines",
            constraint.id.as_str()
        ))
    })?;
    let first_direction = [first_end.u - first_start.u, first_end.v - first_start.v];
    let second_direction = [second_end.u - second_start.u, second_end.v - second_start.v];
    let first_length = vector2_length(first_direction);
    let second_length = vector2_length(second_direction);
    if first_length <= SKETCH_POINT_TOLERANCE || second_length <= SKETCH_POINT_TOLERANCE {
        return Err(cadmpeg_core::CodecError::malformed(format_args!(
            "source-less SLDPRT line-line dimension {} has a degenerate line",
            constraint.id.as_str()
        )));
    }
    if cross2(first_direction, second_direction).abs()
        > SKETCH_POINT_TOLERANCE * first_length * second_length
    {
        return Err(cadmpeg_core::CodecError::malformed(format_args!(
            "source-less SLDPRT line-line dimension {} requires parallel solved lines",
            constraint.id.as_str()
        )));
    }
    Ok(cross2(
        [
            second_start.u - first_start.u,
            second_start.v - first_start.v,
        ],
        first_direction,
    )
    .abs()
        / first_length)
}

fn constraint_locus_point(
    ir: &cadmpeg_ir::CadIr,
    constraint: &SketchConstraint,
    locus: &SketchLocus,
) -> Result<Point2, cadmpeg_core::CodecError> {
    let entity = sketch_constraint_entity(ir, constraint, locus_entity(locus))?;
    sketch_entity_locus_points(entity)
        .into_iter()
        .flatten()
        .find_map(|(point, role)| role.matches(locus).then_some(point))
        .ok_or_else(|| {
            cadmpeg_core::CodecError::malformed(format_args!(
                "sketch constraint {} references unavailable locus {:?}",
                constraint.id.as_str(),
                locus
            ))
        })
}

/// The binary sketch relations generated marker writing emits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GeneratedBinaryKind {
    Parallel,
    Perpendicular,
    Equal,
    Collinear,
    Concentric,
    Coradial,
    Tangent,
}

impl GeneratedBinaryKind {
    /// The sketch relation this kind names.
    pub(super) fn relation(self) -> SketchRelationKind {
        match self {
            Self::Parallel => SketchRelationKind::Parallel,
            Self::Perpendicular => SketchRelationKind::Perpendicular,
            Self::Equal => SketchRelationKind::Equal,
            Self::Collinear => SketchRelationKind::Collinear,
            Self::Concentric => SketchRelationKind::Concentric,
            Self::Coradial => SketchRelationKind::Coradial,
            Self::Tangent => SketchRelationKind::Tangent,
        }
    }
}

pub(super) fn binary_marker_relation(
    definition: &SketchConstraintDefinitionInput,
) -> Option<(GeneratedBinaryKind, &SketchEntityId, &SketchEntityId)> {
    Some(match definition {
        SketchConstraintDefinitionInput::Parallel { first, second } => {
            (GeneratedBinaryKind::Parallel, first, second)
        }
        SketchConstraintDefinitionInput::Perpendicular { first, second } => {
            (GeneratedBinaryKind::Perpendicular, first, second)
        }
        SketchConstraintDefinitionInput::Equal { first, second } => {
            (GeneratedBinaryKind::Equal, first, second)
        }
        SketchConstraintDefinitionInput::Collinear { first, second } => {
            (GeneratedBinaryKind::Collinear, first, second)
        }
        SketchConstraintDefinitionInput::Concentric { first, second } => {
            (GeneratedBinaryKind::Concentric, first, second)
        }
        SketchConstraintDefinitionInput::Coradial { first, second } => {
            (GeneratedBinaryKind::Coradial, first, second)
        }
        SketchConstraintDefinitionInput::Tangent { first, second } => {
            (GeneratedBinaryKind::Tangent, first, second)
        }
        _ => return None,
    })
}

fn sketch_constraint_entity<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    constraint: &SketchConstraint,
    entity: &SketchEntityId,
) -> Result<&'a SketchEntity, cadmpeg_core::CodecError> {
    ir.model
        .sketch_entities
        .iter()
        .find(|candidate| candidate.id() == entity && candidate.sketch == constraint.sketch)
        .ok_or_else(|| {
            cadmpeg_core::CodecError::malformed(format_args!(
                "sketch constraint {} references entity {} outside sketch {}",
                constraint.id.as_str(),
                entity.as_str(),
                constraint.sketch.as_str()
            ))
        })
}

fn validate_solved_binary_relation(
    constraint: &SketchConstraint,
    kind: GeneratedBinaryKind,
    first: &SketchEntity,
    second: &SketchEntity,
) -> Result<(), cadmpeg_core::CodecError> {
    use GeneratedBinaryKind::{
        Collinear, Concentric, Coradial, Equal, Parallel, Perpendicular, Tangent,
    };
    let solved = match kind {
        Parallel | Perpendicular | Collinear => {
            let (first_start, first_end) = sketch_line(&first.geometry).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed(format_args!(
                    "sketch constraint {} requires two line entities",
                    constraint.id.as_str()
                ))
            })?;
            let (second_start, second_end) = sketch_line(&second.geometry).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed(format_args!(
                    "sketch constraint {} requires two line entities",
                    constraint.id.as_str()
                ))
            })?;
            let first_direction = [first_end.u - first_start.u, first_end.v - first_start.v];
            let second_direction = [second_end.u - second_start.u, second_end.v - second_start.v];
            let scale = vector2_length(first_direction) * vector2_length(second_direction);
            if scale <= SKETCH_POINT_TOLERANCE {
                false
            } else if kind == Perpendicular {
                (first_direction[0] * second_direction[0]
                    + first_direction[1] * second_direction[1])
                    .abs()
                    <= SKETCH_POINT_TOLERANCE * scale
            } else {
                let directions_parallel = cross2(first_direction, second_direction).abs()
                    <= SKETCH_POINT_TOLERANCE * scale;
                kind == Parallel && directions_parallel
                    || kind == Collinear
                        && directions_parallel
                        && cross2(
                            [
                                second_start.u - first_start.u,
                                second_start.v - first_start.v,
                            ],
                            first_direction,
                        )
                        .abs()
                            <= SKETCH_POINT_TOLERANCE
                                * vector2_length(first_direction)
                                * (1.0
                                    + vector2_length([
                                        second_start.u - first_start.u,
                                        second_start.v - first_start.v,
                                    ]))
            }
        }
        Concentric => match (
            sketch_center(&first.geometry),
            sketch_center(&second.geometry),
        ) {
            (Some(first), Some(second)) => same_point2(first, second),
            _ => {
                return Err(cadmpeg_core::CodecError::malformed(format_args!(
                    "sketch constraint {} requires two centered entities",
                    constraint.id.as_str()
                )));
            }
        },
        Coradial => match (
            circular_center_radius(first.geometry.definition()),
            circular_center_radius(second.geometry.definition()),
        ) {
            (Some((first_center, first_radius)), Some((second_center, second_radius))) => {
                same_point2(first_center, second_center)
                    && (first_radius - second_radius).abs()
                        <= SKETCH_POINT_TOLERANCE
                            * (1.0 + first_radius.abs().max(second_radius.abs()))
            }
            _ => {
                return Err(cadmpeg_core::CodecError::malformed(format_args!(
                    "sketch constraint {} requires two circular entities",
                    constraint.id.as_str()
                )));
            }
        },
        Equal => equal_sketch_size(&first.geometry, &second.geometry).ok_or_else(|| {
            cadmpeg_core::CodecError::NotImplemented(format!(
                "source-less SLDPRT equal constraint {} uses unsupported entity families",
                constraint.id.as_str()
            ))
        })?,
        Tangent => solved_tangent(&first.geometry, &second.geometry).ok_or_else(|| {
            cadmpeg_core::CodecError::NotImplemented(format!(
                "source-less SLDPRT tangent constraint {} uses unsupported entity families",
                constraint.id.as_str()
            ))
        })?,
    };
    if !solved {
        return Err(cadmpeg_core::CodecError::malformed(format_args!(
            "source-less SLDPRT sketch constraint {} is not satisfied by its entity geometry",
            constraint.id.as_str()
        )));
    }
    Ok(())
}

fn solved_tangent(first: &SketchGeometry, second: &SketchGeometry) -> Option<bool> {
    match (first.definition(), second.definition()) {
        (SketchGeometryDefinition::Line { start, end }, circular)
        | (circular, SketchGeometryDefinition::Line { start, end }) => {
            let (center, radius) = circular_center_radius(circular)?;
            let direction = [end.u - start.u, end.v - start.v];
            let length = vector2_length(direction);
            if length <= SKETCH_POINT_TOLERANCE {
                return Some(false);
            }
            let distance =
                cross2([center.u - start.u, center.v - start.v], direction).abs() / length;
            Some((distance - radius).abs() <= SKETCH_POINT_TOLERANCE * (1.0 + radius.abs()))
        }
        (first, second) => {
            let (first_center, first_radius) = circular_center_radius(first)?;
            let (second_center, second_radius) = circular_center_radius(second)?;
            let distance = vector2_length([
                second_center.u - first_center.u,
                second_center.v - first_center.v,
            ]);
            let external = first_radius + second_radius;
            let internal = (first_radius - second_radius).abs();
            let tolerance = SKETCH_POINT_TOLERANCE * (1.0 + distance.max(external).max(internal));
            Some(
                (distance - external).abs() <= tolerance
                    || (distance - internal).abs() <= tolerance,
            )
        }
    }
}

fn circular_center_radius<D, M>(
    geometry: &SketchGeometryDefinition<
        FinitePoint2,
        PositiveLength,
        FiniteReal,
        PositiveReal,
        D,
        M,
    >,
) -> Option<(Point2, f64)> {
    match geometry {
        SketchGeometryDefinition::Circle { center, radius }
        | SketchGeometryDefinition::Arc { center, radius, .. } => {
            Some((center.get(), radius.get()))
        }
        _ => None,
    }
}

fn sketch_line(geometry: &SketchGeometry) -> Option<(Point2, Point2)> {
    match geometry.definition() {
        SketchGeometryDefinition::Line { start, end } => Some((start.get(), end.get())),
        _ => None,
    }
}

fn sketch_center(geometry: &SketchGeometry) -> Option<Point2> {
    match geometry.definition() {
        SketchGeometryDefinition::Circle { center, .. }
        | SketchGeometryDefinition::Arc { center, .. }
        | SketchGeometryDefinition::Ellipse { center, .. } => Some(center.get()),
        _ => None,
    }
}

fn equal_sketch_size(first: &SketchGeometry, second: &SketchGeometry) -> Option<bool> {
    let close = |left: f64, right: f64| {
        (left - right).abs() <= SKETCH_POINT_TOLERANCE * (1.0 + left.abs().max(right.abs()))
    };
    Some(match (first.definition(), second.definition()) {
        (
            SketchGeometryDefinition::Line {
                start: first_start,
                end: first_end,
            },
            SketchGeometryDefinition::Line {
                start: second_start,
                end: second_end,
            },
        ) => close(
            vector2_length([first_end.u - first_start.u, first_end.v - first_start.v]),
            vector2_length([second_end.u - second_start.u, second_end.v - second_start.v]),
        ),
        (
            SketchGeometryDefinition::Circle { radius: first, .. }
            | SketchGeometryDefinition::Arc { radius: first, .. },
            SketchGeometryDefinition::Circle { radius: second, .. }
            | SketchGeometryDefinition::Arc { radius: second, .. },
        ) => close(first.get(), second.get()),
        (
            SketchGeometryDefinition::Ellipse {
                radii: first_radii, ..
            },
            SketchGeometryDefinition::Ellipse {
                radii: second_radii,
                ..
            },
        ) => {
            close(first_radii.major().get(), second_radii.major().get())
                && close(first_radii.minor().get(), second_radii.minor().get())
        }
        _ => return None,
    })
}

fn vector2_length(vector: [f64; 2]) -> f64 {
    vector[0].hypot(vector[1])
}

fn cross2(first: [f64; 2], second: [f64; 2]) -> f64 {
    first[0] * second[1] - first[1] * second[0]
}

pub(super) fn same_point2(first: Point2, second: Point2) -> bool {
    (first.u - second.u).abs() <= SKETCH_POINT_TOLERANCE
        && (first.v - second.v).abs() <= SKETCH_POINT_TOLERANCE
}

pub(super) fn arc_angle_relation_kind(angle: f64) -> Option<SketchRelationKind> {
    const TOLERANCE: f64 = 1.0e-9;
    [
        (std::f64::consts::FRAC_PI_2, SketchRelationKind::ArcAngle90),
        (std::f64::consts::PI, SketchRelationKind::ArcAngle180),
        (
            3.0 * std::f64::consts::FRAC_PI_2,
            SketchRelationKind::ArcAngle270,
        ),
    ]
    .into_iter()
    .find_map(|(expected, kind)| ((angle - expected).abs() <= TOLERANCE).then_some(kind))
}

pub(super) fn ellipse_angle_relation_kind(angle: f64) -> Option<SketchRelationKind> {
    const TOLERANCE: f64 = 1.0e-9;
    [
        (
            std::f64::consts::FRAC_PI_2,
            SketchRelationKind::EllipseAngle90,
        ),
        (std::f64::consts::PI, SketchRelationKind::EllipseAngle180),
        (
            3.0 * std::f64::consts::FRAC_PI_2,
            SketchRelationKind::EllipseAngle270,
        ),
    ]
    .into_iter()
    .find_map(|(expected, kind)| ((angle - expected).abs() <= TOLERANCE).then_some(kind))
}

pub(crate) fn unique_planar_sketch_owner<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    sketch: &SketchId,
) -> Result<&'a cadmpeg_ir::features::Feature, cadmpeg_core::CodecError> {
    unique_sketch_owner(ir, sketch.as_str(), |feature| {
        matches!(
            feature.evaluation.definition(),
            FeatureDefinition::Operation(FeatureOperation::Sketch {
                sketch: cadmpeg_ir::features::SketchFeatureBinding::Planar(Some(candidate)),
            }) if candidate == sketch
        )
    })
}

fn unique_spatial_sketch_owner<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    sketch: &SpatialSketchId,
) -> Result<&'a cadmpeg_ir::features::Feature, cadmpeg_core::CodecError> {
    unique_sketch_owner(ir, sketch.as_str(), |feature| {
        matches!(
            feature.evaluation.definition(),
            FeatureDefinition::Operation(FeatureOperation::SpatialSketch {
                sketch: Some(candidate),
            }) if candidate == sketch
        )
    })
}

fn unique_sketch_owner<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    sketch: &str,
    owns: impl Fn(&cadmpeg_ir::features::Feature) -> bool,
) -> Result<&'a cadmpeg_ir::features::Feature, cadmpeg_core::CodecError> {
    let mut owners = ir.model.features.iter().filter(|feature| owns(feature));
    let owner = owners.next().ok_or_else(|| {
        cadmpeg_core::CodecError::malformed(format_args!(
            "source-less SLDPRT sketch {sketch} has no owning feature"
        ))
    })?;
    if owners.next().is_some() {
        return Err(cadmpeg_core::CodecError::malformed(format_args!(
            "source-less SLDPRT sketch {sketch} has multiple owning features"
        )));
    }
    Ok(owner)
}

pub(crate) fn generated_sketch_owner_record<'a>(
    native: &'a crate::native::SldprtNative,
    owner: &cadmpeg_ir::features::Feature,
    sketch: &str,
) -> Result<&'a crate::records::Feature, cadmpeg_core::CodecError> {
    let owner_record_id = owner
        .native_ref
        .clone()
        .unwrap_or_else(|| crate::history::write::features::generated_feature_record_id(&owner.id));
    native
        .feature_histories
        .iter()
        .flat_map(|history| &history.features)
        .find(|feature| feature.id == owner_record_id)
        .ok_or_else(|| {
            cadmpeg_core::CodecError::malformed(format_args!(
                "source-less SLDPRT sketch {sketch} has no native feature record"
            ))
        })
}

pub(crate) fn generated_sketch_owner_id(
    owner: &crate::records::Feature,
    sketch: &str,
) -> Result<u32, cadmpeg_core::CodecError> {
    owner.source_value().ok_or_else(|| {
        cadmpeg_core::CodecError::malformed(format_args!(
            "source-less SLDPRT sketch {sketch} has no numeric feature source id"
        ))
    })
}

fn source_less_lanes(
    ir: &cadmpeg_ir::CadIr,
    native: &crate::native::SldprtNative,
    cut: &mut Vec<String>,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
) -> Result<Vec<FeatureInputLane>, cadmpeg_core::CodecError> {
    let mut objects = Vec::<(String, u64, Vec<u8>)>::new();
    for sketch in &ir.model.sketches {
        let configuration = sketch.configuration.clone().unwrap_or_else(|| "0".into());
        let owner = unique_planar_sketch_owner(ir, &sketch.id)?;
        let owner_record = generated_sketch_owner_record(native, owner, sketch.id.as_str())?;
        let object_id = generated_sketch_owner_id(owner_record, sketch.id.as_str())?;
        let mut payload = Vec::new();
        append_generated_object_name(
            &mut payload,
            if owner_record.name.is_empty() {
                sketch.name.as_deref().unwrap_or(sketch.id.as_str())
            } else {
                owner_record.name.as_str()
            },
            object_id,
            sketch.id.as_str(),
            cut,
        )?;
        append_generated_sketch_markers(ir, sketch, &mut payload, cut)?;
        payload.extend(generated_profile_stream(ir, sketch)?);
        objects.push((configuration, owner.ordinal, payload));
    }
    for sketch in &ir.model.spatial_sketches {
        let configuration = sketch.configuration.clone().unwrap_or_else(|| "0".into());
        let owner = unique_spatial_sketch_owner(ir, &sketch.id)?;
        let owner_record = generated_sketch_owner_record(native, owner, sketch.id.as_str())?;
        let object_id = generated_sketch_owner_id(owner_record, sketch.id.as_str())?;
        let mut payload = Vec::new();
        append_generated_object_name(
            &mut payload,
            if owner_record.name.is_empty() {
                sketch.name.as_deref().unwrap_or(sketch.id.as_str())
            } else {
                owner_record.name.as_str()
            },
            object_id,
            sketch.id.as_str(),
            cut,
        )?;
        let entities = ir
            .model
            .spatial_sketch_entities
            .iter()
            .filter(|entity| entity.sketch == sketch.id)
            .collect::<Vec<_>>();
        if entities.is_empty() {
            return Err(cadmpeg_core::CodecError::NotImplemented(format!(
                "source-less SLDPRT spatial sketch {} requires at least one line",
                sketch.id.as_str()
            )));
        }
        for entity in entities {
            match *entity.geometry.definition() {
                SpatialSketchGeometryDefinition::Point { position } => {
                    append_spatial_point_marker(&mut payload, position.get(), object_id)?;
                }
                SpatialSketchGeometryDefinition::Line { start, end } => {
                    append_spatial_vertex(&mut payload, start.get());
                    append_spatial_vertex(&mut payload, end.get());
                }
                _ => {
                    return Err(cadmpeg_core::CodecError::NotImplemented(format!(
                        "source-less SLDPRT spatial sketch {} supports point and line geometry only",
                        sketch.id.as_str()
                    )));
                }
            }
        }
        objects.push((configuration, owner.ordinal, payload));
    }
    let mut lanes = assemble_source_less_lanes(objects);
    for lane in &mut lanes {
        lane.classes = class_declarations(&lane.native_payload, &lane.id)?;
        lane.names = object_names(ctx, &lane.native_payload, &lane.id)?;
        lane.scalars = named_scalars(&lane.native_payload, &lane.id, &lane.names)?;
        lane.relation_bindings = relation_bindings(&lane.id, &lane.classes, &lane.scalars, &[])?;
        lane.references = reference_cells(&lane.scalars, &lane.classes)?;
        lane.sketch_entities = admit_sketch_input_entities(&lane.native_payload, &lane.id)?;
    }
    bind_scalar_operands(
        ctx,
        &native.feature_histories,
        &mut lanes,
        ir.tolerances.linear,
    )?;
    Ok(lanes)
}

/// The nested Parasolid stream of a generated sketch's profile body: the
/// sheet body of its profile curves, described by the sketch's name, in
/// schema `SCH_SW_33103_11000` (§3).
pub(crate) fn generated_profile_stream(
    ir: &cadmpeg_ir::CadIr,
    sketch: &cadmpeg_ir::sketches::Sketch,
) -> Result<Vec<u8>, cadmpeg_core::CodecError> {
    let sketch_ir = sketch_brep(ir, sketch)?;
    let linear_resolution =
        cadmpeg_parasolid::precision::written_linear_resolution(ir.tolerances.linear)
            .unwrap_or(cadmpeg_parasolid::precision::DEFAULT_LINEAR_RESOLUTION);
    // The generated body's records are named for the sketch, which the
    // history writer's retry leaves out (§3.2).
    let body =
        crate::writer::brep_body(&sketch_ir, 0.001, linear_resolution, false).map_err(|error| {
            match error {
                cadmpeg_core::CodecError::ResourceLimit(_) => error,
                other => cadmpeg_core::CodecError::NotImplemented(format!(
                    "source-less SLDPRT sketch {} cannot be encoded ({other})",
                    sketch.id.as_str()
                )),
            }
        })?;
    crate::writer::parasolid_stream_named(
        &body,
        "SCH_SW_33103_11000",
        sketch.name.as_deref().unwrap_or(sketch.id.as_str()),
    )
}

fn assemble_source_less_lanes(mut objects: Vec<(String, u64, Vec<u8>)>) -> Vec<FeatureInputLane> {
    objects.sort_by(|left, right| (&left.0, left.1).cmp(&(&right.0, right.1)));
    let mut lanes = Vec::new();
    for (configuration, _, payload) in objects {
        source_less_lane(&mut lanes, &configuration)
            .native_payload
            .extend(payload);
    }
    lanes
}

fn source_less_lane<'a>(
    lanes: &'a mut Vec<FeatureInputLane>,
    configuration: &str,
) -> &'a mut FeatureInputLane {
    if let Some(position) = lanes
        .iter()
        .position(|lane| lane.configuration.as_deref() == Some(configuration))
    {
        return &mut lanes[position];
    }
    let index = lanes.len();
    lanes.push(FeatureInputLane {
        id: format!("Contents/Config-{configuration}-ResolvedFeatures"),
        configuration: Some(configuration.into()),
        native_payload: Vec::new().into(),
        classes: Vec::new(),
        names: Vec::new(),
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    });
    &mut lanes[index]
}

fn append_spatial_vertex(payload: &mut Vec<u8>, point: Point3) {
    let start = payload.len();
    payload.resize(start + 69, 0);
    payload[start..start + SPATIAL_VERTEX_PREFIX.len()].copy_from_slice(SPATIAL_VERTEX_PREFIX);
    payload[start + 43..start + 45].copy_from_slice(&[0x0e, 0x00]);
    payload[start + 45..start + 53].copy_from_slice(&point.x.to_le_bytes());
    payload[start + 53..start + 61].copy_from_slice(&point.y.to_le_bytes());
    payload[start + 61..start + 69].copy_from_slice(&point.z.to_le_bytes());
}

fn append_spatial_point_marker(
    payload: &mut Vec<u8>,
    point: Point3,
    object_id: u32,
) -> Result<(), cadmpeg_core::CodecError> {
    let native = spatial_point_native_coordinates(point)?;
    payload.extend_from_slice(&object_id.to_le_bytes());
    let start = payload.len();
    payload.resize(start + 90, 0);
    payload[start..start + SKETCH_MARKER.len()].copy_from_slice(SKETCH_MARKER);
    payload[start + 5..start + 13].fill(0xff);
    payload[start + 13..start + 17].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
    payload[start + 23..start + 27].copy_from_slice(&[0x04, 0x00, 0x02, 0x00]);
    payload[start + 27..start + 29].copy_from_slice(&1u16.to_le_bytes());
    payload[start + 48..start + 56].copy_from_slice(&1.0f64.to_le_bytes());
    payload[start + 64..start + 66].copy_from_slice(&[0x0e, 0x00]);
    payload[start + 66..start + 74].copy_from_slice(&native[0].to_le_bytes());
    payload[start + 74..start + 82].copy_from_slice(&native[1].to_le_bytes());
    payload[start + 82..start + 90].copy_from_slice(&native[2].to_le_bytes());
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
mod source_less_lane_tests {
    use std::collections::BTreeMap;

    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    use cadmpeg_ir::sketches::{
        Sketch, SketchConstraint, SketchConstraintDefinitionInput, SketchConstraintId,
        SketchEntity, SketchEntityId, SketchGeometry, SketchGeometryDefinition, SketchId,
        SketchLocus,
    };

    use super::super::selections::coordinate_marker_local_links;
    use super::super::selections::marker_local_links;
    use super::super::write_generate::append_coordinate_marker;
    use super::super::write_generate::append_coordinate_marker_link;
    use super::super::write_generate::append_generated_sketch_markers;
    use super::super::write_generate::append_reference_marker;
    use super::super::write_generate::generated_marker_relations;
    use super::super::write_generate::GeneratedMarkerRelation;
    use super::{assemble_source_less_lanes, validate_source_less_constraints};
    use cadmpeg_ir::sketches::SketchCoordinateAxis;
    use cadmpeg_ir::source_fidelity::CodecDigests;

    fn generated_sketch() -> Sketch {
        Sketch {
            id: SketchId::mint("synthetic:test:id#sketch").unwrap(),
            name: Some("Sketch".into()),
            configuration: None,
            visible: None,
            placement: cadmpeg_ir::sketches::SketchPlacement::try_resolved(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
            profiles: cadmpeg_ir::sketches::SketchProfiles::default(),
            native_ref: None,
        }
    }

    fn generated_entity(id: &str, geometry: SketchGeometry) -> SketchEntity {
        SketchEntity::new(
            SketchEntityId::mint(id).unwrap(),
            SketchId::mint("synthetic:test:id#sketch").unwrap(),
            geometry,
        )
    }

    fn add_sketch_owner(ir: &mut cadmpeg_ir::CadIr, sketch: &Sketch) {
        ir.model.features.push(cadmpeg_ir::features::Feature {
            product_definition: None,
            id: cadmpeg_ir::features::FeatureId::mint("synthetic:test:id#sketch-feature")
                .expect("identity grammar"),
            ordinal: 0,
            name: Some("Sketch".into()),
            suppressed: Some(false),
            dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
            source_properties: BTreeMap::default(),
            source_tag: None,
            source_text: None,
            source_content: cadmpeg_ir::features::FeatureContent::default(),
            evaluation: cadmpeg_ir::features::evaluation::FeatureEvaluation::from_definition(
                cadmpeg_ir::features::FeatureDefinition::Operation(
                    cadmpeg_ir::features::FeatureOperation::Sketch {
                        sketch: cadmpeg_ir::features::SketchFeatureBinding::Planar(Some(
                            sketch.id.clone(),
                        )),
                    },
                ),
            ),
            native_ref: None,
        });
    }

    #[test]
    fn objects_follow_feature_ordinals_within_each_configuration() {
        let lanes = assemble_source_less_lanes(vec![
            ("1".into(), 2, vec![2]),
            ("0".into(), 9, vec![9]),
            ("1".into(), 1, vec![1]),
        ]);

        assert_eq!(lanes.len(), 2);
        assert_eq!(lanes[0].configuration.as_deref(), Some("0"));
        assert_eq!(lanes[0].native_payload, [9]);
        assert_eq!(lanes[1].configuration.as_deref(), Some("1"));
        assert_eq!(lanes[1].native_payload, [1, 2]);
    }

    #[test]
    fn non_endpoint_coincidences_form_pairwise_native_relations() {
        let point = SketchLocus::Entity(SketchEntityId::mint("synthetic:test:id#point").unwrap());
        let center = SketchLocus::Center(SketchEntityId::mint("synthetic:test:id#circle").unwrap());
        let endpoint = SketchLocus::Start(SketchEntityId::mint("synthetic:test:id#line").unwrap());
        let definition = SketchConstraintDefinitionInput::CoincidentLoci {
            loci: vec![point.clone(), center.clone(), endpoint.clone()],
        };

        let relations = generated_marker_relations(&definition);

        assert_eq!(relations.len(), 2);
        assert!(matches!(
            relations[0],
            GeneratedMarkerRelation::Loci(
                crate::records::SketchRelationKind::Coincident,
                first,
                second,
            ) if first == &point && second == &center
        ));
        assert!(matches!(
            relations[1],
            GeneratedMarkerRelation::Loci(
                crate::records::SketchRelationKind::Coincident,
                first,
                second,
            ) if first == &point && second == &endpoint
        ));
    }

    #[test]
    fn endpoint_only_coincidences_remain_topology_derived() {
        let definition = SketchConstraintDefinitionInput::CoincidentLoci {
            loci: vec![
                SketchLocus::End(SketchEntityId::mint("synthetic:test:id#first").unwrap()),
                SketchLocus::Start(SketchEntityId::mint("synthetic:test:id#second").unwrap()),
            ],
        };

        assert!(generated_marker_relations(&definition).is_empty());
    }

    #[test]
    fn generated_coincident_relation_uses_parseable_local_links() {
        let mut payload = Vec::new();
        append_coordinate_marker(
            &mut payload,
            crate::records::SketchInputKind::Point,
            [0.0, 0.0],
            1,
        );
        append_coordinate_marker(
            &mut payload,
            crate::records::SketchInputKind::Point,
            [0.0, 0.0],
            2,
        );
        append_reference_marker(
            &mut payload,
            crate::records::SketchRelationKind::Coincident,
            [1, 2],
            3,
        );

        assert_eq!(marker_local_links(&payload, 284), Some(([1, 2], 0)));
    }

    #[test]
    fn generated_coordinate_marker_carries_two_reverse_relations() {
        let mut payload = Vec::new();
        append_coordinate_marker(
            &mut payload,
            crate::records::SketchInputKind::Point,
            [0.0, 0.0],
            1,
        );

        append_coordinate_marker_link(&mut payload, 1, 2).expect("required invariant");
        append_coordinate_marker_link(&mut payload, 1, 3).expect("required invariant");

        assert_eq!(
            coordinate_marker_local_links(&payload, 0),
            Some((vec![2, 3], 0x8386))
        );
        assert!(append_coordinate_marker_link(&mut payload, 1, 4)
            .expect_err("expected error")
            .to_string()
            .contains("exceeds two reverse relations"));
    }

    #[test]
    fn ternary_relations_retain_their_reverse_owner() {
        let point = SketchLocus::Entity(SketchEntityId::mint("synthetic:test:id#point").unwrap());
        let first = SketchEntityId::mint("synthetic:test:id#first").unwrap();
        let second = SketchEntityId::mint("synthetic:test:id#second").unwrap();
        let axis = SketchEntityId::mint("synthetic:test:id#axis").unwrap();

        let at_intersection_definition = SketchConstraintDefinitionInput::AtIntersection {
            point: point.clone(),
            first: first.clone(),
            second: second.clone(),
        };
        let at_intersection = generated_marker_relations(&at_intersection_definition);
        assert!(matches!(
            at_intersection.as_slice(),
            [GeneratedMarkerRelation::AtIntersection(owner, left, right)]
                if *owner == &point && *left == &first && *right == &second
        ));

        let symmetric_definition = SketchConstraintDefinitionInput::Symmetric {
            first: point.clone(),
            second: SketchLocus::Center(second.clone()),
            axis: axis.clone(),
        };
        let symmetric = generated_marker_relations(&symmetric_definition);
        assert!(matches!(
            symmetric.as_slice(),
            [GeneratedMarkerRelation::Symmetric(left, _, owner)]
                if *left == &point && *owner == &axis
        ));
    }

    #[test]
    fn inactive_axis_relation_retains_structure_without_requiring_solved_geometry() {
        let sketch = generated_sketch();
        let mut ir = cadmpeg_ir::CadIr::empty();
        add_sketch_owner(&mut ir, &sketch);
        ir.model.sketch_entities = vec![
            generated_entity(
                "synthetic:test:id#first",
                SketchGeometry::try_from(SketchGeometryDefinition::Point {
                    position: Point2::new(0.0, 0.0),
                })
                .unwrap(),
            ),
            generated_entity(
                "synthetic:test:id#second",
                SketchGeometry::try_from(SketchGeometryDefinition::Point {
                    position: Point2::new(1.0, 1.0),
                })
                .unwrap(),
            ),
        ];
        ir.model.sketch_constraints.push(SketchConstraint {
            id: SketchConstraintId::mint("synthetic:test:id#horizontal").unwrap(),
            sketch: sketch.id,
            definition: cadmpeg_ir::sketches::SketchConstraintDefinition::try_from(
                SketchConstraintDefinitionInput::SameCoordinate {
                    relation: cadmpeg_ir::sketches::SketchSameCoordinate::try_new(
                        SketchLocus::Entity(
                            SketchEntityId::mint("synthetic:test:id#first").unwrap(),
                        ),
                        SketchLocus::Entity(
                            SketchEntityId::mint("synthetic:test:id#second").unwrap(),
                        ),
                        SketchCoordinateAxis::V,
                    )
                    .unwrap(),
                },
            )
            .unwrap(),
            name: None,
            driving: None,
            active: Some(false),
            virtual_space: None,
            visible: None,
            orientation: None,
            label_distance: None,
            label_position: None,
            metadata: None,
            native_ref: None,
        });

        validate_source_less_constraints(&ir).expect("inactive relation remains representable");
        ir.model.sketch_constraints[0].active = None;
        assert!(validate_source_less_constraints(&ir)
            .expect_err("active relation must be solved")
            .to_string()
            .contains("not satisfied"));
    }

    #[test]
    fn generated_at_intersection_carries_point_reverse_incidence() {
        let sketch = generated_sketch();
        let mut ir = cadmpeg_ir::CadIr::empty();
        add_sketch_owner(&mut ir, &sketch);
        ir.model.sketch_entities = vec![
            generated_entity(
                "synthetic:test:id#point",
                SketchGeometry::try_from(SketchGeometryDefinition::Point {
                    position: Point2::new(0.0, 0.0),
                })
                .unwrap(),
            ),
            generated_entity(
                "synthetic:test:id#horizontal",
                SketchGeometry::try_from(SketchGeometryDefinition::Line {
                    start: Point2::new(-1.0, 0.0),
                    end: Point2::new(1.0, 0.0),
                })
                .unwrap(),
            ),
            generated_entity(
                "synthetic:test:id#vertical",
                SketchGeometry::try_from(SketchGeometryDefinition::Line {
                    start: Point2::new(0.0, -1.0),
                    end: Point2::new(0.0, 1.0),
                })
                .unwrap(),
            ),
        ];
        ir.model.sketch_constraints.push(SketchConstraint {
            id: SketchConstraintId::mint("synthetic:test:id#intersection").unwrap(),
            sketch: sketch.id.clone(),
            definition: cadmpeg_ir::sketches::SketchConstraintDefinition::try_from(
                SketchConstraintDefinitionInput::AtIntersection {
                    point: SketchLocus::Entity(
                        SketchEntityId::mint("synthetic:test:id#point").unwrap(),
                    ),
                    first: SketchEntityId::mint("synthetic:test:id#horizontal").unwrap(),
                    second: SketchEntityId::mint("synthetic:test:id#vertical").unwrap(),
                },
            )
            .unwrap(),
            name: None,
            driving: None,
            active: None,
            virtual_space: None,
            visible: None,
            orientation: None,
            label_distance: None,
            label_position: None,
            metadata: None,
            native_ref: None,
        });
        let mut payload = Vec::new();

        validate_source_less_constraints(&ir).expect("required invariant");
        append_generated_sketch_markers(&ir, &sketch, &mut payload, &mut Vec::new())
            .expect("required invariant");

        assert_eq!(
            coordinate_marker_local_links(&payload, 0),
            Some((vec![6], 0x8386))
        );
        assert_eq!(marker_local_links(&payload, 710), Some(([2, 4], 0)));
    }

    /// A driven (reference) dimension is never written as a driving scalar:
    /// the generated sketch omits it and the export charges it, whether the
    /// constraint states it or the design states its parameter `Driven` (D11).
    #[test]
    fn a_generated_sketch_omits_a_driven_dimension() {
        let sketch = generated_sketch();
        let mut ir = cadmpeg_ir::CadIr::empty();
        add_sketch_owner(&mut ir, &sketch);
        let point = |id: &str, u: f64| {
            generated_entity(
                id,
                SketchGeometry::try_from(SketchGeometryDefinition::Point {
                    position: Point2::new(u, 0.0),
                })
                .unwrap(),
            )
        };
        ir.model.sketch_entities = vec![
            point("synthetic:test:id#first", -1.0),
            point("synthetic:test:id#second", 1.0),
        ];
        let parameter = cadmpeg_ir::features::ParameterId::mint("synthetic:test:id#width").unwrap();
        ir.model
            .parameters
            .push(cadmpeg_ir::features::parameters::DesignParameter {
                product_definition: None,
                id: parameter.clone(),
                owner: None,
                ordinal: 0,
                name: "D1".to_owned(),
                expression: "2 mm".to_owned(),
                display: None,
                value: Some(cadmpeg_ir::features::parameters::ParameterValue::Length(
                    cadmpeg_ir::scalar::Length::new(2.0).unwrap(),
                )),
                dependencies: cadmpeg_ir::features::selections::DistinctMembers::default(),
                properties: BTreeMap::new(),
                pmi: None,
                native_ref: None,
            });
        ir.model.sketch_constraints.push(SketchConstraint {
            id: SketchConstraintId::mint("synthetic:test:id#width-dimension").unwrap(),
            sketch: sketch.id.clone(),
            definition: cadmpeg_ir::sketches::SketchConstraintDefinition::try_from(
                SketchConstraintDefinitionInput::DistanceLoci {
                    first: SketchLocus::Entity(
                        SketchEntityId::mint("synthetic:test:id#first").unwrap(),
                    ),
                    second: SketchLocus::Entity(
                        SketchEntityId::mint("synthetic:test:id#second").unwrap(),
                    ),
                    parameter: parameter.clone(),
                },
            )
            .unwrap(),
            name: None,
            driving: None,
            active: None,
            virtual_space: None,
            visible: None,
            orientation: None,
            label_distance: None,
            label_position: None,
            metadata: None,
            native_ref: None,
        });
        let writes_scalar = |ir: &cadmpeg_ir::CadIr| {
            let mut payload = Vec::new();
            append_generated_sketch_markers(ir, &sketch, &mut payload, &mut Vec::new())
                .expect("required invariant");
            payload
                .windows(b"sgPntPntDist".len())
                .any(|window| window == b"sgPntPntDist")
        };
        assert!(writes_scalar(&ir));
        assert_eq!(
            super::omitted_driven_dimensions(&ir, &CodecDigests::new()),
            0
        );
        assert!(super::omitted_driven_parameters(&ir, &CodecDigests::new()).is_empty());

        ir.model.sketch_constraints[0].driving = Some(false);
        assert!(!writes_scalar(&ir));
        assert_eq!(
            super::omitted_driven_dimensions(&ir, &CodecDigests::new()),
            1
        );
        assert_eq!(
            super::omitted_driven_parameters(&ir, &CodecDigests::new()),
            std::collections::HashSet::from([&parameter])
        );

        ir.model.sketch_constraints[0].driving = None;
        ir.design
            .parameters
            .push(cadmpeg_ir::design::parameter::DesignParameter {
                id: parameter,
                scope: cadmpeg_ir::ids::ProductDefinitionId::mint("synthetic:test:id#part")
                    .unwrap(),
                owner: None,
                position: None,
                name: Some(cadmpeg_core::nonblank_literal!("D1")),
                kind: cadmpeg_ir::design::units::ValueKind::Quantity(
                    cadmpeg_ir::design::units::Quantity::LENGTH,
                ),
                unit: None,
                definition: cadmpeg_ir::design::parameter::ParameterDefinition::Driven,
                value: None,
                display: None,
                tolerance: None,
                decimals: None,
                comment: None,
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
                native_ref: None,
            });
        assert!(!writes_scalar(&ir));
        assert_eq!(
            super::omitted_driven_dimensions(&ir, &CodecDigests::new()),
            1
        );

        // A `Driven` parameter that no dimension binds stays out of its
        // feature's record too.
        ir.model.sketch_constraints.clear();
        assert_eq!(
            super::omitted_driven_parameters(&ir, &CodecDigests::new()),
            std::collections::HashSet::from([&ir.design.parameters[0].id])
        );
    }

    #[test]
    fn generated_symmetry_carries_axis_reverse_incidence() {
        let sketch = generated_sketch();
        let mut ir = cadmpeg_ir::CadIr::empty();
        add_sketch_owner(&mut ir, &sketch);
        ir.model.sketch_entities = vec![
            generated_entity(
                "synthetic:test:id#first",
                SketchGeometry::try_from(SketchGeometryDefinition::Point {
                    position: Point2::new(-1.0, 0.0),
                })
                .unwrap(),
            ),
            generated_entity(
                "synthetic:test:id#second",
                SketchGeometry::try_from(SketchGeometryDefinition::Point {
                    position: Point2::new(1.0, 0.0),
                })
                .unwrap(),
            ),
            generated_entity(
                "synthetic:test:id#axis",
                SketchGeometry::try_from(SketchGeometryDefinition::Line {
                    start: Point2::new(0.0, -1.0),
                    end: Point2::new(0.0, 1.0),
                })
                .unwrap(),
            ),
        ];
        ir.model.sketch_constraints.push(SketchConstraint {
            id: SketchConstraintId::mint("synthetic:test:id#symmetric").unwrap(),
            sketch: sketch.id.clone(),
            definition: cadmpeg_ir::sketches::SketchConstraintDefinition::try_from(
                SketchConstraintDefinitionInput::Symmetric {
                    first: SketchLocus::Entity(
                        SketchEntityId::mint("synthetic:test:id#first").unwrap(),
                    ),
                    second: SketchLocus::Entity(
                        SketchEntityId::mint("synthetic:test:id#second").unwrap(),
                    ),
                    axis: SketchEntityId::mint("synthetic:test:id#axis").unwrap(),
                },
            )
            .unwrap(),
            name: None,
            driving: None,
            active: None,
            virtual_space: None,
            visible: None,
            orientation: None,
            label_distance: None,
            label_position: None,
            metadata: None,
            native_ref: None,
        });
        let mut payload = Vec::new();

        validate_source_less_constraints(&ir).expect("required invariant");
        append_generated_sketch_markers(&ir, &sketch, &mut payload, &mut Vec::new())
            .expect("required invariant");

        assert_eq!(
            coordinate_marker_local_links(&payload, 284),
            Some((vec![5], 0x8386))
        );
        assert_eq!(marker_local_links(&payload, 568), Some(([1, 2], 0)));

        ir.model.sketch_constraints[0].definition =
            cadmpeg_ir::sketches::SketchConstraintDefinition::try_from(
                SketchConstraintDefinitionInput::Symmetric {
                    first: SketchLocus::Entity(
                        SketchEntityId::mint("synthetic:test:id#first").unwrap(),
                    ),
                    second: SketchLocus::Entity(
                        SketchEntityId::mint("synthetic:test:id#first").unwrap(),
                    ),
                    axis: SketchEntityId::mint("synthetic:test:id#axis").unwrap(),
                },
            )
            .unwrap();
        assert!(validate_source_less_constraints(&ir)
            .expect_err("expected error")
            .to_string()
            .contains("repeats one locus"));
    }

    const SMALL_VALID_ANGLE: f64 = 1.0e-8;
    const SHORT_ANGULAR_LINE: f64 = 1.0e-5;
    #[test]
    fn numerical_seventh_source_less_angles_admit_short_and_shallow_lines() {
        for (length, angle) in [
            (SHORT_ANGULAR_LINE, std::f64::consts::FRAC_PI_2),
            (1.0, SMALL_VALID_ANGLE),
        ] {
            let sketch = generated_sketch();
            let mut ir = cadmpeg_ir::CadIr::empty();
            let line = |x, y| {
                SketchGeometry::try_from(SketchGeometryDefinition::Line {
                    start: Point2::new(0.0, 0.0),
                    end: Point2::new(x, y),
                })
                .unwrap()
            };
            let first = generated_entity("synthetic:test:id#first", line(length, 0.0));
            let second = generated_entity(
                "synthetic:test:id#second",
                line(length * angle.cos(), length * angle.sin()),
            );
            let first_id = first.id().clone();
            let second_id = second.id().clone();
            ir.model.sketch_entities = vec![first, second];
            let constraint = SketchConstraint {
                id: SketchConstraintId::mint("synthetic:test:id#angle").unwrap(),
                sketch: sketch.id,
                definition: cadmpeg_ir::sketches::SketchConstraintDefinition::try_from(
                    SketchConstraintDefinitionInput::Angle {
                        first: first_id.clone(),
                        second: second_id.clone(),
                        parameter: cadmpeg_ir::features::ParameterId::mint(
                            "synthetic:test:id#angle-value",
                        )
                        .unwrap(),
                    },
                )
                .unwrap(),
                name: None,
                driving: None,
                active: None,
                virtual_space: None,
                visible: None,
                orientation: None,
                label_distance: None,
                label_position: None,
                metadata: None,
                native_ref: None,
            };
            let dimension = super::DimensionDefinition::Angle {
                first: &first_id,
                second: &second_id,
            };
            super::validate_solved_dimension(&ir, &constraint, &dimension, angle).unwrap();
            assert!(
                super::validate_solved_dimension(&ir, &constraint, &dimension, angle + 0.1)
                    .is_err()
            );
        }
    }

    #[test]
    fn an_overlong_generated_object_name_is_cut() {
        let mut payload = Vec::new();
        let mut cut = Vec::new();
        super::append_generated_object_name(
            &mut payload,
            &"s".repeat(140),
            7,
            "test:sketch#a",
            &mut cut,
        )
        .unwrap();
        assert_eq!(
            cut,
            [
                "test:sketch#a generated object name: 140 UTF-16 code units cut to 128; \
              the field holds 128"
            ]
        );
        assert!(payload.windows(2).any(|window| window == [128, b's']));
    }
}

#[cfg(test)]
mod write_prepare_tests;
