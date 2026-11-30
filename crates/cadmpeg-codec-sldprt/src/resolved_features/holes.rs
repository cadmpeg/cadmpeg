//! Hole construction, bore topology and hole axis projection.

use super::compact_reference_planes::{CompactReferencePlaneIndex, PlaneBinding, SourceRoute};
use super::curves::{lane_sketch_plane_frames, SketchPlaneFrame, SketchPlaneUAxisSource};
use super::grid::{quantize, GridCoordinate};
use super::helix::fit_helix_polyline;
use super::reference_geometry::{explicit_reference_plane_frame, reference_plane_frame_key};
use super::relation_loci::same_dimension_length;
use super::scalars::{feature_object_name, FeatureObjectNames, FeatureObjectStarts};
use super::transforms::{
    component_sketch_marker_transform, feature_sketch_marker_transform, MarkerTransform,
};
use super::{is_class_token, CLASS_MARKER};
use crate::classification::{classify, FeatureClass};
use crate::parasolid::control_vertices::control_vertices;
use crate::records::operand_tag::NativeOperandTag;
use crate::records::{
    FeatureInputLane, FeatureInputOperandKind, FeatureInputRelationFamily, FeatureInputScalarRole,
    SketchInputKind,
};
use cadmpeg_core::convert::f64_from_i64;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::extents::LinearTermination;
use cadmpeg_ir::features::geometry::{FeatureDirection3, FinitePoint3};
use cadmpeg_ir::features::holes::{HoleBottom, HoleKind, HolePlacement};
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::sketches::{
    Sketch, SketchEntity, SketchEntityId, SketchGeometry, SketchGeometryDefinition, SketchId,
    SpatialSketch, SpatialSketchEntity, SpatialSketchGeometryDefinition,
};
use cadmpeg_ir::topology::{Coedge, Edge, Face, Loop, Point, Sense, Vertex};
use std::collections::{HashMap, HashSet};

const EPS_HOLE_POSITION: f64 = 1.0e-8;
const EPS_HOLE_GEOMETRY: f64 = 1.0e-9;
const EPS_HOLE_DEGENERATE_NORMAL: f64 = 1.0e-10;
const EPS_HOLE_EXACT_GEOMETRY: f64 = 1.0e-12;

use crate::records::FeatureSource;
use crate::records::ObjectId;

/// Resolve helix placement from the unique referenced construction controls.
/// The fit requires a residual small relative to the resulting radius.
pub(crate) fn project_helix_axes(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    model_features: &mut [cadmpeg_ir::features::Feature],
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) -> Result<(), cadmpeg_core::CodecError> {
    let records = crate::records::HistoryFeatures::new(histories);
    let mut lane_objects = None;
    for model_feature in model_features {
        let FeatureDefinition::Operation(FeatureOperation::HelixNativeAxis {
            axial_rise,
            revolutions,
            start_angle,
            clockwise,
            ..
        }) = model_feature.evaluation.definition()
        else {
            continue;
        };
        let Some(native_ref) = model_feature.native_ref.as_deref() else {
            continue;
        };
        let Some(record) = records.get(native_ref) else {
            continue;
        };
        let lane_objects = lane_objects.get_or_insert_with(|| {
            lanes
                .iter()
                .map(|lane| {
                    let names = FeatureObjectNames::new(&lane.names);
                    let starts = FeatureObjectStarts::new(histories, &names);
                    (names, starts)
                })
                .collect::<Vec<_>>()
        });
        let mut meshes = Vec::new();
        for (lane, (names, starts)) in lanes.iter().zip(lane_objects.iter()) {
            let Some(name) = names.of(record) else {
                continue;
            };
            let start = usize::try_from(name.offset).ok();
            let end = starts.end(name.offset, lane.native_payload.len());
            let Some(object) = start.and_then(|start| lane.native_payload.get(start..end)) else {
                continue;
            };
            for stream in crate::parasolid::extract_streams_with_offsets(object, ctx)?.streams {
                if let Some(points) = control_vertices(ctx, &stream.payload, &stream.header)? {
                    meshes.push(points);
                }
            }
        }
        let [points] = meshes.as_slice() else {
            continue;
        };
        let Some((axis_origin, mut axis_direction, radius, fitted_rise)) =
            fit_helix_polyline(ctx, points, *revolutions, *clockwise)?
        else {
            continue;
        };
        if fitted_rise * axial_rise.get() < 0.0 {
            axis_direction = Vector3::new(-axis_direction.x, -axis_direction.y, -axis_direction.z);
        }
        let Some(last_point) = points.last() else {
            continue;
        };
        let signed_rise = Vector3::new(
            last_point.x - points[0].x,
            last_point.y - points[0].y,
            last_point.z - points[0].z,
        )
        .dot(axis_direction);
        let Ok(pitch) = cadmpeg_ir::scalar::NonZeroLength::try_from(
            Length::new(signed_rise / revolutions.get()).ok_or_else(|| {
                cadmpeg_core::CodecError::Malformed(
                    "SolidWorks projected length must be finite".into(),
                )
            })?,
        ) else {
            continue;
        };
        model_feature
            .evaluation
            .set_definition(FeatureDefinition::Operation(FeatureOperation::Helix {
                axis_origin: FinitePoint3::new(axis_origin).ok_or_else(|| {
                    cadmpeg_core::CodecError::Malformed(
                        "SolidWorks helix origin must be finite".into(),
                    )
                })?,
                axis_direction: FeatureDirection3::new(axis_direction).ok_or_else(|| {
                    cadmpeg_core::CodecError::Malformed(
                        "SolidWorks helix direction must have finite nonzero norm".into(),
                    )
                })?,
                radius: cadmpeg_ir::scalar::PositiveLength::new(radius).ok_or_else(|| {
                    cadmpeg_core::CodecError::Malformed(
                        "SolidWorks projected length must be finite".into(),
                    )
                })?,
                shape: cadmpeg_ir::features::sweeps::HelixShape::Cylindrical { pitch },
                revolutions: *revolutions,
                start_angle: *start_angle,
                clockwise: *clockwise,
                segment_turns: None,
                construction_style: None,
            }));
    }

    Ok(())
}

fn hole_position_sketch_source(
    feature: &crate::records::Feature,
    lane: &FeatureInputLane,
) -> Option<u32> {
    if classify(feature) != Some(FeatureClass::Hole) {
        return None;
    }
    let name = feature_object_name(feature, lane)?;
    // Legacy keyword records may omit the XML source id while the serialized
    // object name still carries the stable object id used by the input lane.
    let source = feature
        .source_value()
        .or_else(|| name.object_id.and_then(ObjectId::value))?;
    let offset = usize::try_from(name.offset)
        .ok()?
        .checked_add(6 + name.value.encode_utf16().count().checked_mul(2)?)?;
    if lane.native_payload.get(offset..offset + 8)
        != Some(&[0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x40])
        || lane.native_payload.get(offset + 8..offset + 12) != Some(&source.to_le_bytes())
        || lane.native_payload.get(offset + 12..offset + 16) != Some(&[0x00; 4])
    {
        return None;
    }
    let body_start = offset + 16;
    let body_end = offset + 144;
    let body = lane.native_payload.get(body_start..body_end)?;
    let sources = body.windows(12).filter_map(|bytes| {
        (bytes[..2] == [0x00, 0xc0]
            && (bytes[6..12] == [0; 6] || bytes[6..12] == [0, 0, 0, 0, 0xff, 0xfe]))
        .then(|| View::u32_le_at(bytes, 2))
        .flatten()
        .filter(|source| *source != 0 && *source != u32::MAX)
    });

    let children = lane.names.iter().filter_map(|child| {
        let child_offset = usize::try_from(child.offset).ok()?;
        if !(body_start..body_end).contains(&child_offset) {
            return None;
        }
        let child_source = child.object_id.and_then(ObjectId::value)?;
        let trailer =
            child_offset.checked_add(6 + child.value.encode_utf16().count().checked_mul(2)?)?;
        if trailer.checked_add(12)? > body_end {
            return None;
        }
        (lane.native_payload.get(trailer..trailer + 8)
            == Some(&[0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x40])
            && lane.native_payload.get(trailer + 8..trailer + 12)
                == Some(&child_source.to_le_bytes()))
        .then_some(child_source)
    });
    let mut sources = sources.chain(children);
    let source = sources.next()?;
    if sources.any(|candidate| candidate != source) {
        return None;
    }
    Some(source)
}

pub(crate) fn enrich_history_hole_constructions(
    histories: &mut [crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) -> Result<(), CodecError> {
    for history in histories {
        let mut additions = Vec::new();
        for (feature_index, feature) in history.features.iter().enumerate() {
            if classify(feature) != Some(FeatureClass::Hole)
                || feature.properties.contains_key("DissectableChildren")
            {
                continue;
            }
            let profile = if let Some(profile) =
                hole_profile_from_position_source(feature, history, lanes)?
            {
                Some(profile)
            } else {
                hole_profile_from_child_order(feature, history)?
            };
            let Some((profile, rank)) = profile else {
                continue;
            };
            additions.push((feature_index, hole_profile_source(profile), rank));
        }
        let claimed_profiles = claimed_hole_profiles(&history.features);
        let mut profile_claim_ranks = HashMap::<String, (u8, usize)>::new();
        for (_, profile, rank) in &additions {
            let entry = profile_claim_ranks.entry(profile.clone()).or_insert((0, 0));
            match rank.cmp(&entry.0) {
                std::cmp::Ordering::Greater => *entry = (*rank, 1),
                std::cmp::Ordering::Equal => entry.1 += 1,
                std::cmp::Ordering::Less => {}
            }
        }
        additions.retain(|(_, profile, rank)| {
            !claimed_profiles.contains(profile.as_str())
                && profile_claim_ranks.get(profile) == Some(&(*rank, 1))
        });
        for (feature_index, profile_source, _) in additions {
            history.features[feature_index].properties.insert(
                cadmpeg_core::nonblank_literal!("DissectableChildren"),
                profile_source,
            );
        }
        let claimed_profiles = claimed_hole_profiles(&history.features);
        let mut interval_additions = Vec::new();
        for (feature_index, feature) in history.features.iter().enumerate() {
            if classify(feature) != Some(FeatureClass::Hole)
                || feature.properties.contains_key("DissectableChildren")
            {
                continue;
            }
            let Some(source) = feature.source_value() else {
                continue;
            };
            let Some(upper) = history
                .features
                .iter()
                .filter(|candidate| classify(candidate) == Some(FeatureClass::Hole))
                .filter_map(crate::records::Feature::source_value)
                .filter(|candidate| *candidate > source)
                .min()
            else {
                continue;
            };
            let mut first = None;
            let mut ambiguous = false;
            for candidate in &history.features {
                let source_text = candidate.source_id.map(String::from);
                let identity = source_text.as_deref().unwrap_or(&candidate.id);
                if claimed_profiles.contains(identity)
                    || !candidate
                        .source_value()
                        .is_some_and(|candidate| source < candidate && candidate < upper)
                    || classify(candidate) != Some(FeatureClass::Sketch)
                    || !crate::history::project::solid::is_hole_profile_construction(candidate)?
                {
                    continue;
                }
                if first.is_some() {
                    ambiguous = true;
                    break;
                }
                first = Some(candidate);
            }
            let Some(profile) = first else {
                continue;
            };
            if ambiguous {
                continue;
            }
            interval_additions.push((feature_index, hole_profile_source(profile)));
        }
        let mut interval_claim_counts = HashMap::<String, usize>::new();
        for (_, profile) in &interval_additions {
            *interval_claim_counts.entry(profile.clone()).or_insert(0) += 1;
        }
        for (feature_index, profile_source) in interval_additions {
            if interval_claim_counts.get(&profile_source) != Some(&1) {
                continue;
            }
            history.features[feature_index].properties.insert(
                cadmpeg_core::nonblank_literal!("DissectableChildren"),
                profile_source,
            );
        }
    }
    Ok(())
}

fn hole_profile_source(profile: &crate::records::Feature) -> String {
    match profile.source_id {
        Some(FeatureSource::Reserved) => "-1".to_owned(),
        Some(FeatureSource::Id(source)) => source.value().to_string(),
        None => profile.id.clone(),
    }
}

fn claimed_hole_profiles(features: &[crate::records::Feature]) -> HashSet<&str> {
    let mut claims = HashSet::new();
    for feature in features {
        let Some(children) = feature.properties.get("DissectableChildren") else {
            continue;
        };
        for child in children
            .split(',')
            .map(str::trim)
            .filter(|child| !child.is_empty())
        {
            claims.insert(child);
        }
    }
    claims
}

fn hole_profile_from_position_source<'a>(
    feature: &crate::records::Feature,
    history: &'a crate::records::FeatureHistory,
    lanes: &[FeatureInputLane],
) -> Result<Option<(&'a crate::records::Feature, u8)>, CodecError> {
    let mut sources = lanes
        .iter()
        .filter_map(|lane| hole_position_sketch_source(feature, lane));
    let Some(source) = sources.next() else {
        return Ok(None);
    };
    if sources.any(|candidate| candidate != source) {
        return Ok(None);
    }
    let unique_position = || {
        let mut positions = history.features.iter().filter(|candidate| {
            (candidate.source_value() == Some(source) || candidate.ordinal == source)
                && classify(candidate) == Some(FeatureClass::Sketch)
        });
        let position = positions.next()?;
        positions.next().is_none().then_some(position)
    };
    let serialized_successor =
        || -> Result<Option<(&'a crate::records::Feature, u8)>, CodecError> {
            let Some(position) = unique_position() else {
                return Ok(None);
            };
            let mut profile: Option<&crate::records::Feature> = None;
            for lane in lanes {
                if hole_position_sketch_source(feature, lane) != Some(source) {
                    continue;
                }
                let names = FeatureObjectNames::new(&lane.names);
                let Some(position_offset) = names.of(position).map(|name| name.offset) else {
                    return Ok(None);
                };
                let mut minimum = None;
                let mut successor = None;
                let mut ambiguous = false;
                for candidate in &history.features {
                    let Some(offset) = names.of(candidate).map(|name| name.offset) else {
                        continue;
                    };
                    if offset <= position_offset {
                        continue;
                    }
                    if minimum.is_none_or(|minimum| offset < minimum) {
                        minimum = Some(offset);
                        successor = Some(candidate);
                        ambiguous = false;
                    } else if minimum == Some(offset) {
                        ambiguous = true;
                    }
                }
                let Some(successor) = successor else {
                    return Ok(None);
                };
                if ambiguous
                    || classify(successor) != Some(FeatureClass::Sketch)
                    || !crate::history::project::solid::is_hole_profile_construction(successor)?
                {
                    return Ok(None);
                }
                if profile.is_some_and(|profile| profile.id != successor.id) {
                    return Ok(None);
                }
                if profile.is_none() {
                    profile = Some(successor);
                }
            }
            Ok(profile.map(|profile| (profile, 4)))
        };
    if let Some(profile) = serialized_successor()? {
        return Ok(Some(profile));
    }
    let adjacent_sources = [source.checked_sub(1), source.checked_add(1)];
    let mut first = None;
    let mut ambiguous = false;
    for candidate in &history.features {
        if !candidate
            .source_value()
            .is_some_and(|source| adjacent_sources.contains(&Some(source)))
            || classify(candidate) != Some(FeatureClass::Sketch)
            || !crate::history::project::solid::is_hole_profile_construction(candidate)?
        {
            continue;
        }
        if first.is_some() {
            ambiguous = true;
            break;
        }
        first = Some(candidate);
    }
    if let Some(profile) = first {
        if !ambiguous {
            return Ok(Some((profile, 3)));
        }
    }
    let Some(hole_source) = feature.source_value() else {
        return Ok(None);
    };
    let (lower, upper) = if hole_source < source {
        (hole_source, source)
    } else {
        (source, hole_source)
    };
    let mut bounded = None;
    for candidate in &history.features {
        if !candidate
            .source_value()
            .is_some_and(|source| lower < source && source < upper)
            || classify(candidate) != Some(FeatureClass::Sketch)
            || !crate::history::project::solid::is_hole_profile_construction(candidate)?
        {
            continue;
        }
        if bounded.is_some() {
            return Ok(None);
        }
        bounded = Some(candidate);
    }
    if let Some(profile) = bounded {
        return Ok(Some((profile, 2)));
    }
    let Some(position) = unique_position() else {
        return Ok(None);
    };
    let adjacent_ordinals = [
        position.ordinal.checked_sub(1),
        position.ordinal.checked_add(1),
    ];
    let mut first = None;
    for candidate in &history.features {
        if !adjacent_ordinals.contains(&Some(candidate.ordinal))
            || candidate.id == position.id
            || classify(candidate) != Some(FeatureClass::Sketch)
            || !crate::history::project::solid::is_hole_profile_construction(candidate)?
        {
            continue;
        }
        if first.is_some() {
            return Ok(None);
        }
        first = Some(candidate);
    }
    Ok(first.map(|profile| (profile, 1)))
}

fn hole_profile_from_child_order<'a>(
    feature: &crate::records::Feature,
    history: &'a crate::records::FeatureHistory,
) -> Result<Option<(&'a crate::records::Feature, u8)>, CodecError> {
    let (Some(first_ordinal), Some(second_ordinal)) = (
        feature.ordinal.checked_add(1),
        feature.ordinal.checked_add(2),
    ) else {
        return Ok(None);
    };
    let ordinals = [first_ordinal, second_ordinal];
    let unique_child = |ordinal| {
        let mut children = history
            .features
            .iter()
            .filter(|child| child.ordinal == ordinal);
        let child = children.next()?;
        children.next().is_none().then_some(child)
    };
    let (Some(first_child), Some(second_child)) =
        (unique_child(ordinals[0]), unique_child(ordinals[1]))
    else {
        return Ok(None);
    };
    let children = [first_child, second_child];
    if children
        .iter()
        .any(|child| classify(child) != Some(FeatureClass::Sketch))
    {
        return Ok(None);
    }
    let mut first = None;
    for child in children {
        if !crate::history::project::solid::is_hole_profile_construction(child)? {
            continue;
        }
        if first.is_some() {
            return Ok(None);
        }
        first = Some(child);
    }
    Ok(first.map(|profile| (profile, 1)))
}

pub(crate) fn enrich_history_cosmetic_thread_diameters(
    histories: &mut [crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) -> Result<(), CodecError> {
    for history in histories {
        let mut features_by_id = HashMap::new();
        let mut features_by_source = HashMap::new();
        for feature in &history.features {
            features_by_id.entry(feature.id.as_str()).or_insert(feature);
            if let Some(source) = feature.source_id {
                features_by_source.insert(source, feature);
            }
        }
        let mut candidates = HashMap::<String, Option<f64>>::new();
        for lane in lanes {
            for selection in &lane.surface_selections {
                let Some(thread) = features_by_id.get(selection.feature_ref.as_str()) else {
                    continue;
                };
                if classify(thread) != Some(FeatureClass::CosmeticThread) {
                    continue;
                }
                let mut diameter = None;
                let mut ambiguous = false;
                for producer in selection
                    .producer_feature_refs
                    .iter()
                    .chain(selection.terminal_feature_ref.iter())
                {
                    let Some(producer) = features_by_id.get(producer.as_str()).copied() else {
                        continue;
                    };
                    let Some(value) = crate::history::project::solid::threaded_hole_major_diameter(
                        producer,
                        &features_by_source,
                        &history.features,
                    )?
                    else {
                        continue;
                    };
                    if let Some(existing) = diameter {
                        if f64::to_bits(existing) != value.to_bits() {
                            ambiguous = true;
                            break;
                        }
                    } else {
                        diameter = Some(value);
                    }
                }
                if ambiguous {
                    continue;
                }
                let Some(diameter) = diameter else {
                    continue;
                };
                if let Some(candidate) = candidates.get_mut(&thread.id) {
                    if candidate.is_some_and(|value| value.to_bits() != diameter.to_bits()) {
                        *candidate = None;
                    }
                } else {
                    let identity = thread.id.clone();
                    candidates.insert(identity, Some(diameter));
                }
            }
        }
        for feature in &mut history.features {
            if feature.parameters.contains_key("D2") {
                continue;
            }
            let Some(Some(diameter)) = candidates.get(&feature.id) else {
                continue;
            };
            let Some(diameter) = cadmpeg_ir::scalar::Length::new(*diameter) else {
                continue;
            };
            let value = format!(
                "<MOD-DIAM>{}",
                crate::history::literals::LengthLiteral(diameter)
            );
            feature
                .parameters
                .insert(cadmpeg_core::nonblank_literal!("D2"), value);
        }
    }
    Ok(())
}

pub(crate) fn enrich_history_cosmetic_thread_diameters_without_hole_constructions(
    histories: &mut [crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    mut observed: impl FnMut(&str, &str),
) -> Result<(), CodecError> {
    let mut projection = histories.to_vec();
    enrich_history_hole_constructions(&mut projection, lanes)?;
    enrich_history_cosmetic_thread_diameters(&mut projection, lanes)?;
    let mut fallback_parameters = HashMap::new();
    for feature in projection.iter().flat_map(|history| &history.features) {
        let Some(diameter) = feature.parameters.get("D2") else {
            continue;
        };
        fallback_parameters
            .entry(feature.id.as_str())
            .or_insert(diameter);
    }
    for feature in histories
        .iter_mut()
        .flat_map(|history| &mut history.features)
    {
        if feature.parameters.contains_key("D2") {
            continue;
        }
        let Some(diameter) = fallback_parameters.get(feature.id.as_str()) else {
            continue;
        };
        let value = String::clone(diameter);
        observed(&feature.id, "D2");
        feature
            .parameters
            .insert(cadmpeg_core::nonblank_literal!("D2"), value);
    }
    Ok(())
}

#[derive(Clone)]
struct ProfiledHoleConstruction {
    diameter: cadmpeg_ir::scalar::PositiveLength,
    extent: LinearTermination,
    kind: HoleKind,
    bottom: Option<HoleBottom>,
    taper_angle: Option<cadmpeg_ir::scalar::InteriorAngle>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProfileEvidence {
    Dimensions,
    AxialTopology,
}

const DISPLAY_DIMENSION_TOLERANCE_MM: f64 = 1.0e-5;
const GENERATED_PROFILE_TERMINAL_OVERRUN_MM: [f64; 4] = [0.0, 0.000_025, 0.000_05, 0.001];

fn profiled_hole_construction(
    profile: &crate::records::Feature,
    sketch: &SketchId,
    entities: &[SketchEntity],
) -> Result<Option<ProfiledHoleConstruction>, CodecError> {
    profiled_hole_construction_with_evidence(profile, sketch, entities, ProfileEvidence::Dimensions)
}

#[derive(Clone, Copy)]
struct DimensionOnlyHole {
    diameter: cadmpeg_ir::scalar::PositiveLength,
    depth: cadmpeg_ir::scalar::NonZeroLength,
    drill_point_angle: Option<cadmpeg_ir::scalar::InteriorAngle>,
}

impl DimensionOnlyHole {
    fn into_construction(self) -> ProfiledHoleConstruction {
        let (kind, bottom) = match self.drill_point_angle {
            Some(angle) => (
                HoleKind::SimpleDrilled {
                    drill_point_angle: angle,
                },
                HoleBottom::Angled {
                    included_angle: angle,
                    depth_to_tip: false,
                },
            ),
            None => (HoleKind::Simple, HoleBottom::Flat),
        };
        ProfiledHoleConstruction {
            diameter: self.diameter,
            extent: LinearTermination::Blind { length: self.depth },
            kind,
            bottom: Some(bottom),
            taper_angle: None,
        }
    }
}

fn profiled_hole_construction_with_evidence(
    profile: &crate::records::Feature,
    sketch: &SketchId,
    entities: &[SketchEntity],
    evidence: ProfileEvidence,
) -> Result<Option<ProfiledHoleConstruction>, CodecError> {
    let has_source_dimensions = profile
        .content
        .iter()
        .any(|content| matches!(content, crate::records::FeatureContent::Dimension(_)));
    let mut diameters = Vec::new();
    let mut angles = Vec::new();
    let mut lengths = Vec::new();
    let mut flat_bottom = false;
    let mut add_expression = |value: &str| {
        if let Some(value) = crate::history::literals::strip_diameter_modifier(value)
            .and_then(crate::history::literals::parse_dimension_length_mm)
            .and_then(|value| cadmpeg_ir::scalar::PositiveLength::try_from(value).ok())
        {
            diameters.push(value);
        }
        if let Some(angle) = crate::history::literals::parse_bounded_angle_rad(value) {
            angles.push(angle);
        }
        flat_bottom |= crate::history::literals::parse_angle_rad(value).is_some_and(|angle| {
            (angle.get() - std::f64::consts::PI).abs() <= EPS_HOLE_EXACT_GEOMETRY
        });
        if crate::history::literals::strip_diameter_modifier(value).is_none()
            && crate::history::literals::parse_bounded_angle_rad(value).is_none()
        {
            if let Some(length) = crate::history::literals::parse_dimension_length_mm(value)
                .and_then(|value| cadmpeg_ir::scalar::PositiveLength::try_from(value).ok())
            {
                lengths.push(length);
            }
        }
    };
    if has_source_dimensions {
        for content in &profile.content {
            let crate::records::FeatureContent::Dimension(name) = content else {
                continue;
            };
            if let Some(value) = profile.parameters.get(name.as_str()) {
                add_expression(value);
            }
        }
    } else {
        for value in profile.parameters.values() {
            add_expression(value);
        }
    }
    diameters.sort_unstable_by(|left, right| left.get().total_cmp(&right.get()));
    diameters.dedup_by(|left, right| (left.get() - right.get()).abs() <= EPS_HOLE_GEOMETRY);
    angles.sort_unstable_by(|left, right| left.get().total_cmp(&right.get()));
    angles.dedup_by(|left, right| (left.get() - right.get()).abs() <= EPS_HOLE_EXACT_GEOMETRY);
    lengths.sort_unstable_by(|left, right| left.get().total_cmp(&right.get()));
    lengths.dedup_by(|left, right| (left.get() - right.get()).abs() <= EPS_HOLE_GEOMETRY);
    let dimension_only = if crate::history::project::solid::is_hole_profile_construction(profile)? {
        match (diameters.as_slice(), lengths.as_slice(), angles.as_slice()) {
            ([diameter], [depth], []) => Some(DimensionOnlyHole {
                diameter: *diameter,
                depth: cadmpeg_ir::scalar::NonZeroLength::from(*depth),
                drill_point_angle: None,
            }),
            ([diameter], [depth], [drill_point_angle]) => Some(DimensionOnlyHole {
                diameter: *diameter,
                depth: cadmpeg_ir::scalar::NonZeroLength::from(*depth),
                drill_point_angle: Some(*drill_point_angle),
            }),
            _ => None,
        }
    } else {
        None
    };
    if evidence == ProfileEvidence::Dimensions {
        if let Some(construction) = dimension_only {
            return Ok(Some(construction.into_construction()));
        }
    }
    let mut lines = Vec::new();
    let mut points = Vec::new();
    for entity in entities {
        if entity.sketch != *sketch || entity.construction {
            continue;
        }
        match *entity.geometry.definition() {
            SketchGeometryDefinition::Line { start, end } => {
                lines.push((start, end));
            }
            SketchGeometryDefinition::Point { position } => {
                points.push(position);
            }
            _ => {}
        }
    }
    // Direct geometry tests outside translation search have a fixed set of trials.
    let same_point = |left: Point2, right: Point2| {
        (left.u - right.u).abs() <= DISPLAY_DIMENSION_TOLERANCE_MM
            && (left.v - right.v).abs() <= DISPLAY_DIMENSION_TOLERANCE_MM
    };
    let has_line = |first: Point2, second: Point2| {
        lines.iter().any(|(start, end)| {
            (same_point(start.get(), first) && same_point(end.get(), second))
                || (same_point(start.get(), second) && same_point(end.get(), first))
        })
    };
    let has_point_pair = |first: Point2, second: Point2| {
        points.iter().any(|point| same_point(point.get(), first))
            && points.iter().any(|point| same_point(point.get(), second))
    };
    let profile_translation =
        |edges: &[(Point2, Point2)], minimum_lines: usize| -> Option<Point2> {
            for actual in lines
                .iter()
                .flat_map(|(first, second)| [*first, *second])
                .chain(points.iter().copied())
            {
                for expected in edges.iter().flat_map(|(first, second)| [*first, *second]) {
                    let translation = Point2::new(actual.u - expected.u, actual.v - expected.v);
                    let translated = edges.iter().map(|(first, second)| {
                        (
                            Point2::new(first.u + translation.u, first.v + translation.v),
                            Point2::new(second.u + translation.u, second.v + translation.v),
                        )
                    });
                    if translated
                        .clone()
                        .filter(|(first, second)| has_line(*first, *second))
                        .count()
                        >= minimum_lines
                        && translated.clone().all(|(first, second)| {
                            has_line(first, second) || has_point_pair(first, second)
                        })
                    {
                        return Some(translation);
                    }
                }
            }
            None
        };
    if let Some(construction) = dimension_only {
        let length = construction.depth;
        let radius = construction.diameter.get() / 2.0;
        for swap in [false, true] {
            for axial_sign in [-1.0, 1.0] {
                for radial_sign in [-1.0, 1.0] {
                    let point = |axial: f64, radial: f64| {
                        let axial = axial * axial_sign;
                        let radial = radial * radial_sign;
                        if swap {
                            Point2::new(radial, axial)
                        } else {
                            Point2::new(axial, radial)
                        }
                    };
                    let axis_entry = point(0.0, 0.0);
                    let wall_entry = point(0.0, radius);
                    let wall_end = point(-length.get(), radius);
                    let axis_end = point(-length.get(), 0.0);
                    let edges = [
                        (axis_entry, wall_entry),
                        (wall_entry, wall_end),
                        (wall_end, axis_end),
                        (axis_end, axis_entry),
                    ];
                    if profile_translation(&edges, 2).is_some() {
                        return Ok(Some(construction.into_construction()));
                    }
                }
            }
        }
        return Ok(None);
    }
    if let ([diameter, recess_diameter, entry_diameter], [recess_depth, depth], [entry_angle]) =
        (diameters.as_slice(), lengths.as_slice(), angles.as_slice())
    {
        let bore_diameter = *diameter;
        let admitted_recess_diameter = *recess_diameter;
        let admitted_entry_diameter = *entry_diameter;
        let admitted_recess_depth = *recess_depth;
        let admitted_entry_angle = *entry_angle;
        let diameter = diameter.get();
        let recess_diameter = recess_diameter.get();
        let entry_diameter = entry_diameter.get();
        let recess_depth = recess_depth.get();
        let depth = depth.get();
        let entry_angle = entry_angle.get();
        let bore_radius = diameter / 2.0;
        let recess_radius = recess_diameter / 2.0;
        let entry_radius = entry_diameter / 2.0;
        let setback = (entry_radius - recess_radius) / (entry_angle / 2.0).tan();
        if !setback.is_finite()
            || setback <= 0.0
            || recess_depth <= setback
            || depth <= recess_depth
        {
            return Ok(None);
        }
        for swap in [false, true] {
            for axial_sign in [-1.0, 1.0] {
                for radial_sign in [-1.0, 1.0] {
                    let point = |axial: f64, radial: f64| {
                        let axial = axial * axial_sign;
                        let radial = radial * radial_sign;
                        if swap {
                            Point2::new(radial, axial)
                        } else {
                            Point2::new(axial, radial)
                        }
                    };
                    let entry = point(0.0, entry_radius);
                    let recess_start = point(-setback, recess_radius);
                    let recess_end = point(-recess_depth, recess_radius);
                    let bore_start = point(-recess_depth, bore_radius);
                    for terminal_overrun in GENERATED_PROFILE_TERMINAL_OVERRUN_MM {
                        let bore_end = point(-depth - terminal_overrun, bore_radius);
                        let edges = [
                            (entry, recess_start),
                            (recess_start, recess_end),
                            (recess_end, bore_start),
                            (bore_start, bore_end),
                        ];
                        if profile_translation(&edges, 2).is_some() {
                            let Ok(diameters) =
                                cadmpeg_ir::features::holes::CounterdrillDiameters::new(
                                    admitted_recess_diameter,
                                    Some(admitted_entry_diameter),
                                )
                            else {
                                return Ok(None);
                            };
                            return Ok(Some(ProfiledHoleConstruction {
                                diameter: bore_diameter,
                                extent: LinearTermination::ThroughAll {},
                                kind: HoleKind::Counterdrill {
                                    diameters,
                                    depth: admitted_recess_depth,
                                    angle: admitted_entry_angle,
                                },
                                bottom: None,
                                taper_angle: None,
                            }));
                        }
                    }
                }
            }
        }
        return Ok(None);
    }
    let [diameter, entry_diameter] = diameters.as_slice() else {
        return Ok(None);
    };
    if diameter >= entry_diameter {
        return Ok(None);
    }
    let bore_radius = diameter.get() / 2.0;
    let entry_radius = entry_diameter.get() / 2.0;
    for swap in [false, true] {
        for axial_sign in [-1.0, 1.0] {
            for radial_sign in [-1.0, 1.0] {
                let point = |axial: f64, radial: f64| {
                    let axial = axial * axial_sign;
                    let radial = radial * radial_sign;
                    if swap {
                        Point2::new(radial, axial)
                    } else {
                        Point2::new(axial, radial)
                    }
                };
                if let ([depth], []) = (lengths.as_slice(), angles.as_slice()) {
                    for (entry_radius, terminal_radius) in
                        [(bore_radius, entry_radius), (entry_radius, bore_radius)]
                    {
                        let axis_entry = point(0.0, 0.0);
                        let wall_entry = point(0.0, entry_radius);
                        let wall_end = point(-depth.get(), terminal_radius);
                        let axis_end = point(-depth.get(), 0.0);
                        let edges = [
                            (axis_entry, wall_entry),
                            (wall_entry, wall_end),
                            (wall_end, axis_end),
                            (axis_end, axis_entry),
                        ];
                        let materialized_edges = edges
                            .iter()
                            .filter(|(first, second)| has_line(*first, *second))
                            .count();
                        if materialized_edges < 2
                            || edges.iter().any(|(first, second)| {
                                !has_line(*first, *second) && !has_point_pair(*first, *second)
                            })
                        {
                            continue;
                        }
                        let half_angle =
                            ((terminal_radius - entry_radius).abs() / depth.get()).atan();
                        if !half_angle.is_finite() || half_angle <= 0.0 {
                            continue;
                        }
                        let Some(diameter) =
                            cadmpeg_ir::scalar::PositiveLength::new(entry_radius * 2.0)
                        else {
                            return Ok(None);
                        };
                        let Some(taper_angle) =
                            cadmpeg_ir::scalar::InteriorAngle::new(half_angle * 2.0)
                        else {
                            return Ok(None);
                        };
                        return Ok(Some(ProfiledHoleConstruction {
                            diameter,
                            extent: LinearTermination::Blind {
                                length: cadmpeg_ir::scalar::NonZeroLength::from(*depth),
                            },
                            kind: HoleKind::Simple,
                            bottom: Some(HoleBottom::Flat),
                            taper_angle: Some(taper_angle),
                        }));
                    }
                }
                if let [entry_depth, depth] = lengths.as_slice() {
                    let entry = point(0.0, entry_radius);
                    let entry_corner = point(-entry_depth.get(), entry_radius);
                    let bore_corner = point(-entry_depth.get(), bore_radius);
                    let terminal_overruns = if angles.is_empty() && !flat_bottom {
                        &GENERATED_PROFILE_TERMINAL_OVERRUN_MM[..]
                    } else {
                        &GENERATED_PROFILE_TERMINAL_OVERRUN_MM[..1]
                    };
                    for terminal_overrun in terminal_overruns {
                        let bore_end = point(-depth.get() - terminal_overrun, bore_radius);
                        let edges = [
                            (entry, entry_corner),
                            (entry_corner, bore_corner),
                            (bore_corner, bore_end),
                        ];
                        let Some(translation) = profile_translation(&edges, 2) else {
                            continue;
                        };
                        let (kind, extent) = match angles.as_slice() {
                            [] => {
                                let extent = if flat_bottom {
                                    LinearTermination::Blind {
                                        length: cadmpeg_ir::scalar::NonZeroLength::from(*depth),
                                    }
                                } else {
                                    LinearTermination::ThroughAll {}
                                };
                                (
                                    HoleKind::Counterbore {
                                        diameter: *entry_diameter,
                                        depth: *entry_depth,
                                    },
                                    extent,
                                )
                            }
                            [drill_point_angle] => {
                                let drill_length =
                                    bore_radius / (drill_point_angle.get() / 2.0).tan();
                                let translated = |point: Point2| {
                                    Point2::new(point.u + translation.u, point.v + translation.v)
                                };
                                if !drill_length.is_finite()
                                    || !has_line(
                                        translated(bore_end),
                                        translated(point(-depth.get() - drill_length, 0.0)),
                                    )
                                {
                                    continue;
                                }
                                (
                                    HoleKind::CounterboreDrilled {
                                        diameter: *entry_diameter,
                                        depth: *entry_depth,
                                        drill_point_angle: *drill_point_angle,
                                    },
                                    LinearTermination::Blind {
                                        length: cadmpeg_ir::scalar::NonZeroLength::from(*depth),
                                    },
                                )
                            }
                            _ => continue,
                        };
                        return Ok(Some(ProfiledHoleConstruction {
                            diameter: *diameter,
                            extent,
                            kind,
                            bottom: (angles.is_empty() && flat_bottom).then_some(HoleBottom::Flat),
                            taper_angle: None,
                        }));
                    }
                }
                let [depth] = lengths.as_slice() else {
                    continue;
                };
                if let [sink_angle] = angles.as_slice() {
                    let setback = (entry_radius - bore_radius) / (sink_angle.get() / 2.0).tan();
                    if !setback.is_finite() {
                        continue;
                    }
                    let entry = point(0.0, entry_radius);
                    let bore_start = point(-setback, bore_radius);
                    let mirrored_bore_start = point(-setback, -bore_radius);
                    let mut profile_matches = false;
                    'overruns: for overrun in GENERATED_PROFILE_TERMINAL_OVERRUN_MM {
                        for (wall_start, wall_radius) in [
                            (bore_start, bore_radius),
                            (mirrored_bore_start, -bore_radius),
                        ] {
                            let edges = [
                                (entry, bore_start),
                                (wall_start, point(-depth.get() - overrun, wall_radius)),
                            ];
                            if profile_translation(&edges, 2).is_some() {
                                profile_matches = true;
                                break 'overruns;
                            }
                        }
                    }
                    if profile_matches {
                        return Ok(Some(ProfiledHoleConstruction {
                            diameter: *diameter,
                            extent: LinearTermination::ThroughAll {},
                            kind: HoleKind::Countersink {
                                diameter: *entry_diameter,
                                angle: *sink_angle,
                            },
                            bottom: None,
                            taper_angle: None,
                        }));
                    }
                    continue;
                }
                let [first_angle, second_angle] = angles.as_slice() else {
                    continue;
                };
                for (sink_angle, drill_point_angle) in
                    [(*first_angle, *second_angle), (*second_angle, *first_angle)]
                {
                    let setback = (entry_radius - bore_radius) / (sink_angle.get() / 2.0).tan();
                    let drill_length = bore_radius / (drill_point_angle.get() / 2.0).tan();
                    if !setback.is_finite() || !drill_length.is_finite() {
                        continue;
                    }
                    let entry = point(0.0, entry_radius);
                    let bore_start = point(-setback, bore_radius);
                    let bore_end = point(-depth.get(), bore_radius);
                    let tip = point(-depth.get() - drill_length, 0.0);
                    let edges = [(entry, bore_start), (bore_start, bore_end), (bore_end, tip)];
                    if profile_translation(&edges, 2).is_some() {
                        return Ok(Some(ProfiledHoleConstruction {
                            diameter: *diameter,
                            extent: LinearTermination::Blind {
                                length: cadmpeg_ir::scalar::NonZeroLength::from(*depth),
                            },
                            kind: HoleKind::Countersink {
                                diameter: *entry_diameter,
                                angle: sink_angle,
                            },
                            bottom: Some(HoleBottom::Angled {
                                included_angle: drill_point_angle,
                                depth_to_tip: false,
                            }),
                            taper_angle: None,
                        }));
                    }
                }
            }
        }
    }
    Ok(None)
}

pub(crate) fn project_profiled_hole_constructions(
    ctx: &DecodeContext<'_>,
    features: &mut [cadmpeg_ir::features::Feature],
    entities: &[SketchEntity],
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) -> Result<(), CodecError> {
    let mut enriched_histories = histories.to_vec();
    crate::history::configuration::enrich_history_parameters_semantic(
        &mut enriched_histories,
        lanes,
    );
    let mut ownership_histories = enriched_histories.clone();
    enrich_history_hole_constructions(&mut ownership_histories, lanes)?;
    let histories = enriched_histories.as_slice();
    let incomplete =
        |diameter: &Option<cadmpeg_ir::scalar::PositiveLength>,
         extent: &Option<LinearTermination>,
         construction: &cadmpeg_ir::features::holes::HoleConstruction| {
            diameter.is_none()
                || extent
                    .as_ref()
                    .is_none_or(|extent| matches!(extent, LinearTermination::Unresolved {}))
                || matches!(construction, cadmpeg_ir::features::holes::HoleConstruction::Form { kind, .. } if kind.is_unresolved())
        };
    let mut complete_native_holes = HashSet::new();
    let mut model_sketches = HashMap::new();
    for feature in features.iter() {
        let Some(native) = feature.native_ref.as_deref() else {
            continue;
        };
        match feature.evaluation.definition() {
            FeatureDefinition::Operation(FeatureOperation::Hole { shape, extent, .. })
                if !incomplete(&shape.diameter(), extent, shape.construction()) =>
            {
                complete_native_holes.insert(native);
            }
            FeatureDefinition::Operation(FeatureOperation::Sketch {
                sketch: cadmpeg_ir::features::SketchFeatureBinding::Planar(Some(sketch)),
            }) => {
                let native = native.to_owned();
                let sketch = sketch.clone();
                model_sketches.insert(native, sketch);
            }
            _ => {}
        }
    }
    let mut native_histories = HashMap::new();
    for (history_index, history) in histories.iter().enumerate() {
        for feature in &history.features {
            native_histories
                .entry(feature.id.as_str())
                .or_insert((history_index, feature));
        }
    }
    let position_sketches = HolePositionSketches::new(histories, lanes);
    let mut unowned_incomplete_holes = ctx.alloc_filled(
        histories.len(),
        Vec::<(&str, u32)>::new(),
        "SLDPRT unowned incomplete-hole histories",
    )?;
    for feature in features.iter() {
        let FeatureDefinition::Operation(FeatureOperation::Hole { shape, extent, .. }) =
            feature.evaluation.definition()
        else {
            continue;
        };
        if !incomplete(&shape.diameter(), extent, shape.construction()) {
            continue;
        }
        let Some(native) = feature.native_ref.as_deref() else {
            continue;
        };
        let Some(&(history_index, native_feature)) = native_histories.get(native) else {
            continue;
        };
        if !native_feature
            .properties
            .contains_key("DissectableChildren")
        {
            unowned_incomplete_holes[history_index]
                .push((native_feature.id.as_str(), native_feature.ordinal));
        }
    }
    let mut fallback_constructions = HashMap::new();
    for ((history, ownership_history), holes) in histories
        .iter()
        .zip(&ownership_histories)
        .zip(&mut unowned_incomplete_holes)
    {
        let mut claimed_profiles = HashSet::new();
        for feature in &history.features {
            if let Some(children) = feature.properties.get("DissectableChildren") {
                collect_claimed_hole_profiles(history, children, &mut claimed_profiles);
            }
        }
        for feature in &ownership_history.features {
            if complete_native_holes.contains(feature.id.as_str()) {
                if let Some(children) = feature.properties.get("DissectableChildren") {
                    collect_claimed_hole_profiles(history, children, &mut claimed_profiles);
                }
            }
        }
        let mut profiles = Vec::new();
        for (index, profile) in history.features.iter().enumerate() {
            if claimed_profiles.contains(profile.id.as_str()) {
                continue;
            }
            let Some(sketch) = model_sketches.get(profile.id.as_str()) else {
                continue;
            };
            let Some(construction) = profiled_hole_construction_with_evidence(
                profile,
                sketch,
                entities,
                ProfileEvidence::AxialTopology,
            )?
            else {
                continue;
            };
            profiles.push((profile.ordinal, index, construction));
        }
        holes
            .sort_unstable_by(|left, right| left.1.cmp(&right.1).then_with(|| left.0.cmp(right.0)));
        // The input index preserves history order for equal ordinals.
        profiles.sort_unstable_by(
            |(left_ordinal, left_index, _), (right_ordinal, right_index, _)| {
                (*left_ordinal, *left_index).cmp(&(*right_ordinal, *right_index))
            },
        );
        if holes.len() != profiles.len() {
            continue;
        }
        for ((hole, _), (_, _, construction)) in holes.iter().zip(profiles) {
            fallback_constructions.insert(*hole, construction);
        }
    }
    for feature in features.iter_mut() {
        let FeatureDefinition::Operation(FeatureOperation::Hole { shape, extent, .. }) =
            feature.evaluation.definition()
        else {
            continue;
        };
        if !incomplete(&shape.diameter(), extent, shape.construction()) {
            continue;
        }
        let Some(native_id) = feature.native_ref.as_deref() else {
            continue;
        };
        let Some(&(history_index, native)) = native_histories.get(native_id) else {
            continue;
        };
        let history = &histories[history_index];
        let position = position_sketches
            .of(native)
            .map(|feature| feature.id.as_str());
        let mut direct = None;
        if let Some(children) = native.properties.get("DissectableChildren") {
            for source in children.split(',') {
                let mut profiles = history.features.iter().filter(|candidate| {
                    FeatureSource::try_from(source.trim())
                        .is_ok_and(|source| candidate.source_id == Some(source))
                        || candidate.id == source.trim()
                });
                let Some(profile) = profiles.next() else {
                    continue;
                };
                if profiles.next().is_some() || position == Some(profile.id.as_str()) {
                    continue;
                }
                let Some(sketch) = model_sketches.get(&profile.id) else {
                    continue;
                };
                if let Some(construction) = profiled_hole_construction(profile, sketch, entities)? {
                    if direct.is_some() {
                        direct = None;
                        break;
                    }
                    direct = Some(construction);
                }
            }
        }
        let construction =
            if direct.is_some() || native.properties.contains_key("DissectableChildren") {
                direct
            } else {
                fallback_constructions
                    .get(&native.id.as_str())
                    .map(|source| ProfiledHoleConstruction {
                        extent: source.extent.clone(),
                        ..*source
                    })
            };
        let Some(construction) = construction else {
            continue;
        };
        let mut edit_result = Ok(());
        feature.evaluation.edit(|definition, _| {
            let FeatureDefinition::Operation(FeatureOperation::Hole {
                shape,
                extent,
                bottom,
                taper_angle,
                ..
            }) = definition
            else {
                return;
            };
            edit_result =
                shape.try_set_form_and_diameter(construction.kind, Some(construction.diameter));
            if edit_result.is_ok() {
                *extent = Some(construction.extent);
                *bottom = construction.bottom;
                *taper_angle = construction.taper_angle;
            }
        });
        edit_result.map_err(CodecError::malformed)?;
    }
    Ok(())
}

fn collect_claimed_hole_profiles<'a>(
    history: &'a crate::records::FeatureHistory,
    children: &str,
    profiles: &mut HashSet<&'a str>,
) {
    for child in children
        .split(',')
        .map(str::trim)
        .filter(|child| !child.is_empty())
    {
        let mut candidates = history.features.iter().filter(|candidate| {
            FeatureSource::try_from(child).is_ok_and(|child| candidate.source_id == Some(child))
                || candidate.id == child
        });
        let Some(profile) = candidates.next() else {
            continue;
        };
        if candidates.next().is_some() || profiles.contains(profile.id.as_str()) {
            continue;
        }
        profiles.insert(profile.id.as_str());
    }
}

pub(crate) fn project_hole_position_sketches(
    features: &mut [cadmpeg_ir::features::Feature],
    sketches: &[Sketch],
    sketch_entities: &[SketchEntity],
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) -> Result<(), CodecError> {
    const NATIVE_TO_IR: f64 = 1000.0;
    const QUANTUM: f64 = EPS_HOLE_POSITION;
    let native_features = crate::records::HistoryFeatures::new(histories);
    let marker_transforms = sketches
        .iter()
        .filter_map(|sketch| {
            feature_sketch_marker_transform(sketch, QUANTUM, features)
                .map(|transform| (sketch.id.clone(), transform))
        })
        .collect::<HashMap<_, _>>();
    let position_sketches = HolePositionSketches::new(histories, lanes);
    let mut model_sketch_features = HashMap::new();
    for feature in features.iter() {
        let FeatureDefinition::Operation(FeatureOperation::Sketch {
            sketch: cadmpeg_ir::features::SketchFeatureBinding::Planar(Some(sketch)),
        }) = feature.evaluation.definition()
        else {
            continue;
        };
        let Some(native) = &feature.native_ref else {
            continue;
        };
        let native_key = native.to_owned();
        let feature_id = feature.id.clone();
        let sketch_id = sketch.clone();
        model_sketch_features.insert(native_key, (feature_id, sketch_id));
    }
    for feature in features.iter_mut() {
        let mut projection = None;
        let mut position_sketch = None;
        'feature_edit: {
            if feature.suppressed == Some(true) {
                break 'feature_edit;
            }
            let FeatureDefinition::Operation(FeatureOperation::Hole { placements, .. }) =
                feature.evaluation.definition()
            else {
                break 'feature_edit;
            };
            let Some(native) = feature
                .native_ref
                .as_deref()
                .and_then(|native| native_features.get(native))
            else {
                break 'feature_edit;
            };
            let position_feature = match position_sketches.of(native) {
                Some(position) => Some(position),
                None => direct_hole_position_feature(
                    native,
                    histories,
                    |id| model_sketch_features.get(id).map(|(_, sketch)| sketch),
                    sketch_entities,
                )?,
            };
            let Some(position_feature) = position_feature else {
                break 'feature_edit;
            };
            let Some((position_dependency, sketch_id)) =
                model_sketch_features.get(position_feature.id.as_str())
            else {
                break 'feature_edit;
            };
            position_sketch = Some(position_dependency);
            if placements.is_some() {
                break 'feature_edit;
            }
            let Some(sketch) = sketches.iter().find(|sketch| sketch.id == *sketch_id) else {
                break 'feature_edit;
            };
            let Some((origin, normal, u_axis)) = sketch.resolved_placement() else {
                break 'feature_edit;
            };
            let matching_lanes = lanes
                .iter()
                .filter(|lane| lane.configuration == sketch.configuration);
            let mut authored_markers = Vec::new();
            for lane in matching_lanes.clone() {
                for marker in &lane.sketch_entities {
                    if marker.feature_ref.as_deref() == Some(position_feature.id.as_str())
                        && marker.object_index().is_some()
                        && marker.coordinates_m.is_some()
                        && matches!(
                            marker.kind(),
                            SketchInputKind::Point | SketchInputKind::ConstrainedPoint
                        )
                    {
                        authored_markers.push(marker);
                    }
                }
            }
            let mut unindexed_marker_coordinates = HashMap::new();
            let paired_marker_coordinates = if authored_markers.is_empty() {
                // Direct projection requires a complete alternate object roster.
                // An isolated pair among other coordinates can describe a
                // construction curve or dimension handle instead of a hole locus.
                let mut paired_marker_coordinates = HashMap::new();
                let mut complete_alternate_encoding = true;
                let mut unindexed_locus: Option<(&crate::records::SketchInputEntity, [f64; 2])> =
                    None;
                let mut complete_unindexed_encoding = true;
                for lane in matching_lanes {
                    let position_markers = lane.sketch_entities.iter().filter(|marker| {
                        marker.feature_ref.as_deref() == Some(position_feature.id.as_str())
                            && marker.coordinates_m.is_some()
                    });
                    let indexed_markers = position_markers
                        .clone()
                        .filter(|marker| marker.object_index().is_some())
                        .count();
                    let paired = paired_object_locus_markers(lane, position_feature.id.as_str());
                    complete_alternate_encoding &= paired.clone().count() == indexed_markers;
                    for (marker, coordinates) in paired {
                        paired_marker_coordinates.insert(marker.id(), coordinates);
                        authored_markers.push(marker);
                    }
                    if indexed_markers == 0
                        && position_markers.clone().all(|marker| {
                            matches!(
                                marker.kind(),
                                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
                            )
                        })
                    {
                        let mut loci = position_markers.filter_map(|marker| {
                            let [u, v] = marker.coordinates_m?.get();
                            (u != 0.0 || v != 0.0).then_some((marker, [u, v]))
                        });
                        if let Some((locus, coordinates)) = loci.next() {
                            if loci.next().is_some()
                                || unindexed_locus
                                    .is_some_and(|(_, previous)| previous != coordinates)
                            {
                                complete_unindexed_encoding = false;
                            } else {
                                unindexed_locus = Some((locus, coordinates));
                            }
                        } else {
                            complete_unindexed_encoding = false;
                        }
                    } else {
                        complete_unindexed_encoding = false;
                    }
                }
                // Legacy position sketches omit object indexes from their point
                // records. Accept one locus only when every matching lane has a
                // point-only coordinate roster with exactly one non-origin point;
                // zero points are relation anchors and do not identify a hole.
                if complete_unindexed_encoding {
                    if let Some((marker, coordinates)) = unindexed_locus {
                        unindexed_marker_coordinates.insert(marker.id(), coordinates);
                        authored_markers.push(marker);
                        HashMap::new()
                    } else if complete_alternate_encoding {
                        paired_marker_coordinates
                    } else {
                        authored_markers.clear();
                        HashMap::new()
                    }
                } else if complete_alternate_encoding {
                    paired_marker_coordinates
                } else {
                    authored_markers.clear();
                    HashMap::new()
                }
            } else {
                HashMap::new()
            };
            if authored_markers.is_empty() {
                break 'feature_edit;
            }
            let marker_transform = marker_transforms.get(&sketch.id).copied();
            let v_axis = normal.cross(u_axis.get());
            let mut resolved = Vec::new();
            for marker in &authored_markers {
                let mut positions = sketch_entities.iter().filter_map(|entity| {
                    let SketchGeometryDefinition::Point { position } =
                        *entity.geometry.definition()
                    else {
                        return None;
                    };
                    (entity.sketch == *sketch_id
                        && entity.native_ref.as_deref() == Some(marker.id()))
                    .then_some(position.get())
                });
                let entity = positions.next();
                if positions.next().is_some() {
                    resolved.clear();
                    break;
                }
                let position = match entity {
                    Some(position) => position,
                    None => {
                        let Some(&[u, v]) = paired_marker_coordinates
                            .get(marker.id())
                            .or_else(|| unindexed_marker_coordinates.get(marker.id()))
                        else {
                            resolved.clear();
                            break;
                        };
                        let Some(transform) = marker_transform else {
                            resolved.clear();
                            break;
                        };
                        let native =
                            quantize(Point2::new(u * NATIVE_TO_IR, v * NATIVE_TO_IR), QUANTUM);
                        let Some((u, v)) = transform.apply(native) else {
                            resolved.clear();
                            break;
                        };
                        let (Some(u), Some(v)) = (f64_from_i64(u), f64_from_i64(v)) else {
                            resolved.clear();
                            break;
                        };
                        Point2::new(u * QUANTUM, v * QUANTUM)
                    }
                };
                let (Some(origin), Some(axis)) = (
                    FinitePoint3::new(Point3::new(
                        origin.x + position.u * u_axis.x + position.v * v_axis.x,
                        origin.y + position.u * u_axis.y + position.v * v_axis.y,
                        origin.z + position.u * u_axis.z + position.v * v_axis.z,
                    )),
                    FeatureDirection3::new(normal.get()),
                ) else {
                    resolved.clear();
                    break;
                };
                resolved.push(HolePlacement::Axis { origin, axis });
            }
            if resolved.len() == authored_markers.len() {
                projection = Some(resolved);
            }
        }
        if let Some(resolved) = projection {
            feature.evaluation.edit(|definition, _| {
                if let FeatureDefinition::Operation(FeatureOperation::Hole { placements, .. }) =
                    definition
                {
                    *placements = Some(resolved);
                }
            });
        }
        if let Some(dependency) = position_sketch {
            feature.dependencies.insert(dependency.clone());
        }
    }
    Ok(())
}

fn paired_object_locus_markers<'a>(
    lane: &'a FeatureInputLane,
    feature: &'a str,
) -> impl Iterator<Item = (&'a crate::records::SketchInputEntity, [f64; 2])> + Clone + 'a {
    // Object-locus layouts emit an indexed coordinate handle followed by an
    // unindexed zero point. The adjacent anchor distinguishes object loci from
    // the dimension and display handles in the same feature object.
    lane.sketch_entities
        .iter()
        .zip(lane.sketch_entities.iter().skip(1))
        .filter_map(move |(object, anchor)| {
            let coordinates = object.coordinates_m?.get();
            (object.feature_ref.as_deref() == Some(feature)
                && anchor.feature_ref.as_deref() == Some(feature)
                && object.object_index().is_some()
                && anchor.object_index().is_none()
                && anchor.kind() == SketchInputKind::Point
                && anchor
                    .coordinates_m
                    .is_some_and(|coordinates| coordinates == [0.0, 0.0]))
            .then_some((object, coordinates))
        })
}

/// The sketch each hole position source names, indexed once for every hole a
/// pass places.
///
/// A sketch names the source it records, or else the object id of its name in
/// each lane. A source is ambiguous when two sketches name it.
pub(super) struct HolePositionSketches<'a> {
    lanes: &'a [FeatureInputLane],
    by_source: HashMap<u32, Option<&'a crate::records::Feature>>,
}

impl<'a> HolePositionSketches<'a> {
    pub(super) fn new(
        histories: &'a [crate::records::FeatureHistory],
        lanes: &'a [FeatureInputLane],
    ) -> Self {
        let lane_names = lanes
            .iter()
            .map(|lane| FeatureObjectNames::new(&lane.names))
            .collect::<Vec<_>>();
        let mut by_source = HashMap::new();
        let mut sources = Vec::new();
        for candidate in histories.iter().flat_map(|history| &history.features) {
            if classify(candidate) != Some(FeatureClass::Sketch) {
                continue;
            }
            sources.clear();
            if let Some(source) = candidate.source_value() {
                sources.push(source);
            } else {
                for names in &lane_names {
                    let Some(source) = names
                        .of(candidate)
                        .and_then(|name| name.object_id.and_then(ObjectId::value))
                    else {
                        continue;
                    };
                    if !sources.contains(&source) {
                        sources.push(source);
                    }
                }
            }
            for &source in &sources {
                by_source
                    .entry(source)
                    .and_modify(|sketch| *sketch = None)
                    .or_insert(Some(candidate));
            }
        }
        Self { lanes, by_source }
    }

    /// The one sketch named by the position source every lane agrees on for
    /// `hole`.
    pub(super) fn of(&self, hole: &crate::records::Feature) -> Option<&'a crate::records::Feature> {
        let mut source = None;
        for lane in self.lanes {
            let Some(candidate) = hole_position_sketch_source(hole, lane) else {
                continue;
            };
            if source.is_some_and(|source| source != candidate) {
                return None;
            }
            source = Some(candidate);
        }
        self.named(source?)
    }

    /// The one sketch that names `source`.
    pub(super) fn named(&self, source: u32) -> Option<&'a crate::records::Feature> {
        self.by_source.get(&source).copied().flatten()
    }
}

/// Whether a hole has a configuration-local position source in the supplied
/// lanes. A lane without this carrier inherits the document hole placements;
/// a lane with one must retain unresolved placement state when projection
/// cannot establish its authored loci.
pub(crate) fn hole_position_carrier_present(
    feature: &cadmpeg_ir::features::Feature,
    native_features: &crate::records::HistoryFeatures<'_>,
    lanes: &[FeatureInputLane],
) -> bool {
    let Some(native_ref) = feature.native_ref.as_deref() else {
        return false;
    };
    let Some(native) = native_features.get(native_ref) else {
        return false;
    };
    lanes
        .iter()
        .any(|lane| hole_position_sketch_source(native, lane).is_some())
}

pub(crate) fn project_spatial_hole_position_sketches(
    features: &mut [cadmpeg_ir::features::Feature],
    spatial_sketches: &[SpatialSketch],
    spatial_entities: &[SpatialSketchEntity],
    surfaces: &[Surface],
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) {
    let native_features = crate::records::HistoryFeatures::new(histories);
    let position_sketches = HolePositionSketches::new(histories, lanes);
    for index in 0..features.len() {
        let feature = &features[index];
        if feature.suppressed == Some(true) {
            continue;
        }
        let FeatureDefinition::Operation(FeatureOperation::Hole {
            placements, shape, ..
        }) = feature.evaluation.definition()
        else {
            continue;
        };
        let Some(diameter) = shape.diameter() else {
            continue;
        };
        if placements.is_some() {
            continue;
        }
        let diameter = diameter.get();
        let Some(native) = feature
            .native_ref
            .as_deref()
            .and_then(|native| native_features.get(native))
        else {
            continue;
        };
        let Some(position_feature) = position_sketches.of(native) else {
            continue;
        };
        let Some(sketch_id) = features
            .iter()
            .filter_map(|candidate| {
                let FeatureDefinition::Operation(FeatureOperation::SpatialSketch {
                    sketch: Some(sketch),
                }) = candidate.evaluation.definition()
                else {
                    return None;
                };
                (candidate.native_ref.as_deref() == Some(position_feature.id.as_str()))
                    .then_some(sketch)
            })
            .next_back()
        else {
            continue;
        };
        let Some(sketch) = spatial_sketches
            .iter()
            .find(|sketch| sketch.id == *sketch_id)
        else {
            continue;
        };
        let mut authored_markers = Vec::new();
        for lane in lanes
            .iter()
            .filter(|lane| lane.configuration == sketch.configuration)
        {
            for marker in &lane.sketch_entities {
                if marker.feature_ref.as_deref() == Some(position_feature.id.as_str())
                    && marker.object_index().is_some()
                {
                    authored_markers.push(marker);
                }
            }
        }
        let radius = diameter * 0.5;
        let radius_tolerance = (radius.abs() * EPS_HOLE_GEOMETRY).max(EPS_HOLE_GEOMETRY);
        let axis_tolerance_squared = EPS_HOLE_EXACT_GEOMETRY;
        let mut resolved = Vec::new();
        let mut ambiguous = false;
        for marker in &authored_markers {
            let mut points = spatial_entities.iter().filter_map(|entity| {
                (entity.sketch == *sketch_id && entity.native_ref.as_deref() == Some(marker.id()))
                    .then_some(&entity.geometry)
                    .and_then(|geometry| match geometry.definition() {
                        SpatialSketchGeometryDefinition::Point { position } => Some(position.get()),
                        _ => None,
                    })
            });
            let Some(point) = points.next() else {
                continue;
            };
            if points.next().is_some() {
                ambiguous = true;
                break;
            }
            let mut axes = Vec::new();
            for surface in surfaces {
                let candidate_axis = match &surface.geometry {
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) => {
                        let origin = cylinder_surface.origin().get();
                        let axis = FeatureDirection3::from(*cylinder_surface.frame().axis());
                        let candidate = cylinder_surface.radius().get();
                        ((candidate - radius).abs() <= radius_tolerance
                            && point_axis_distance_squared(point, origin, axis.get())
                                <= axis_tolerance_squared)
                            .then_some((origin, axis))
                    }
                    _ => None,
                };
                if let Some(candidate_axis) = candidate_axis {
                    axes.push(candidate_axis);
                }
            }
            if axes.is_empty() {
                let mut support_axes = Vec::new();
                for surface in surfaces {
                    if let Some(axis) = cylindrical_support_normal(surface, point) {
                        support_axes.push(canonical_axis(axis));
                    }
                }
                support_axes.sort_unstable_by(|left, right| {
                    [left.x.to_bits(), left.y.to_bits(), left.z.to_bits()].cmp(&[
                        right.x.to_bits(),
                        right.y.to_bits(),
                        right.z.to_bits(),
                    ])
                });
                support_axes.dedup_by(|left, right| left.dot(*right) >= 1.0 - EPS_HOLE_GEOMETRY);
                if let [axis] = support_axes.as_slice() {
                    let Some(axis) = FeatureDirection3::new(*axis) else {
                        continue;
                    };
                    axes.push((point, axis));
                }
            }
            let Some(axes) = carrier_placements(axes) else {
                continue;
            };
            let [placement] = axes.as_slice() else {
                ambiguous = true;
                break;
            };
            resolved.push(placement.clone());
        }
        if resolved.is_empty() && !ambiguous {
            let mut points = Vec::new();
            for entity in spatial_entities {
                if entity.sketch == *sketch_id {
                    if let SpatialSketchGeometryDefinition::Point { position } =
                        entity.geometry.definition()
                    {
                        points.push(position.get());
                    }
                }
            }
            if let Some(inferred) = coplanar_spatial_position_placements(&points) {
                resolved = inferred;
            }
        }
        let placement_key = |placement: &HolePlacement| match placement {
            HolePlacement::Axis { origin, axis } => [
                origin.x.to_bits(),
                origin.y.to_bits(),
                origin.z.to_bits(),
                axis.x.to_bits(),
                axis.y.to_bits(),
                axis.z.to_bits(),
            ],
            HolePlacement::Directed { .. } => [0; 6],
        };
        resolved.sort_unstable_by_key(|left| placement_key(left));
        resolved.dedup();
        if !ambiguous && !resolved.is_empty() {
            features[index].evaluation.edit(|definition, _| {
                if let FeatureDefinition::Operation(FeatureOperation::Hole { placements, .. }) =
                    definition
                {
                    *placements = Some(resolved);
                }
            });
        }
    }
}

fn coplanar_spatial_position_placements(points: &[Point3]) -> Option<Vec<HolePlacement>> {
    let mut sorted_points = Vec::new();
    sorted_points.extend_from_slice(points);
    let mut points = sorted_points;
    points.sort_unstable_by(|left, right| {
        [left.x.to_bits(), left.y.to_bits(), left.z.to_bits()].cmp(&[
            right.x.to_bits(),
            right.y.to_bits(),
            right.z.to_bits(),
        ])
    });
    points.dedup();
    if points.len() < 3 || points.iter().any(|point| !point.is_finite()) {
        return None;
    }
    let displacement = |point: Point3| {
        Vector3::new(
            point.x - points[0].x,
            point.y - points[0].y,
            point.z - points[0].z,
        )
    };
    let extent = points
        .iter()
        .skip(1)
        .map(|point| displacement(*point).norm())
        .fold(1.0_f64, f64::max);
    let first = points
        .iter()
        .skip(1)
        .map(|point| displacement(*point))
        .max_by(|left, right| left.norm().total_cmp(&right.norm()))?;
    let candidate = points
        .iter()
        .skip(1)
        .map(|point| first.cross(displacement(*point)))
        .max_by(|left, right| left.norm().total_cmp(&right.norm()))?;
    let norm = candidate.norm();
    if norm <= extent * extent * EPS_HOLE_DEGENERATE_NORMAL {
        return None;
    }
    let normal = Vector3::new(candidate.x / norm, candidate.y / norm, candidate.z / norm);
    if points.iter().any(|point| {
        Vector3::new(
            point.x - points[0].x,
            point.y - points[0].y,
            point.z - points[0].z,
        )
        .dot(normal)
        .abs()
            > extent * EPS_HOLE_POSITION
    }) {
        return None;
    }
    let axis = canonical_axis(normal);
    let axis = Vector3::new(
        if axis.x.abs() <= EPS_HOLE_EXACT_GEOMETRY {
            0.0
        } else {
            axis.x
        },
        if axis.y.abs() <= EPS_HOLE_EXACT_GEOMETRY {
            0.0
        } else {
            axis.y
        },
        if axis.z.abs() <= EPS_HOLE_EXACT_GEOMETRY {
            0.0
        } else {
            axis.z
        },
    );
    let mut placements = Vec::new();
    for origin in points {
        let origin = FinitePoint3::new(origin)?;
        let axis = FeatureDirection3::new(axis)?;
        placements.push(HolePlacement::Axis { origin, axis });
    }
    Some(placements)
}

/// Resolve hole axes from persistent identities of faces generated by the
/// operation. Each configuration lane must identify the same cylindrical
/// axes; local identities that name planar or secondary-diameter faces do not
/// participate.
pub(crate) fn project_generated_hole_axes(
    features: &mut [cadmpeg_ir::features::Feature],
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    face_identities: &[(cadmpeg_ir::ids::FaceId, crate::brep::PersistentFaceIdentity)],
    faces: &[Face],
    surfaces: &[Surface],
) {
    const AXIS_QUANTUM: f64 = EPS_HOLE_POSITION;
    let quantize = |value: f64| GridCoordinate::new(value, AXIS_QUANTUM);
    let native_features = crate::records::HistoryFeatures::new(histories);
    let mut faces_by_id = HashMap::new();
    for face in faces {
        let key = face.id.as_str();
        faces_by_id.insert(key, face);
    }
    let mut surfaces_by_id = HashMap::new();
    for surface in surfaces {
        let key = surface.id.as_str();
        surfaces_by_id.insert(key, surface);
    }

    for feature in features {
        let solution = (|| -> Option<Vec<HolePlacement>> {
            let FeatureDefinition::Operation(FeatureOperation::Hole {
                placements, shape, ..
            }) = feature.evaluation.definition()
            else {
                return None;
            };
            let diameter = shape.diameter()?;
            let diameter = diameter.get();

            if placements.is_some() {
                return None;
            }
            let source = feature
                .native_ref
                .as_deref()
                .and_then(|native| native_features.get(native))
                .and_then(|native| native.source_id)
                .and_then(FeatureSource::id)?;
            let radius = diameter * 0.5;
            let radius_tolerance = (radius.abs() * EPS_HOLE_GEOMETRY).max(EPS_HOLE_GEOMETRY);
            let mut lane_solutions = Vec::new();
            for lane in lanes {
                let local_identities = &lane.generated_surface_identities;
                let mut local_ids = HashSet::new();
                for identity in local_identities
                    .iter()
                    .filter(|identity| identity.feature_source_id == source)
                {
                    local_ids.insert(identity.local_identity);
                }
                if local_ids.is_empty() {
                    continue;
                }
                let mut axes = HashMap::<[GridCoordinate; 6], HolePlacement>::new();
                for (face, identity) in face_identities {
                    if identity.feature_source_id != source
                        || !local_ids.contains(&identity.local_id)
                    {
                        continue;
                    }
                    let Some(surface) = faces_by_id
                        .get(face.as_str())
                        .and_then(|face| surfaces_by_id.get(face.surface.as_str()))
                    else {
                        continue;
                    };
                    let Some(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) =
                        surface.geometry.solved()
                    else {
                        continue;
                    };
                    let origin = cylinder_surface.origin().get();
                    let candidate_radius = cylinder_surface.radius().get();
                    if (candidate_radius - radius).abs() > radius_tolerance {
                        continue;
                    }
                    let axis = canonical_direction(FeatureDirection3::from(
                        *cylinder_surface.frame().axis(),
                    ));
                    let station = Vector3::new(origin.x, origin.y, origin.z).dot(axis.get());
                    let closest = Point3::new(
                        origin.x - station * axis.x,
                        origin.y - station * axis.y,
                        origin.z - station * axis.z,
                    );
                    let Some(closest) = FinitePoint3::new(closest) else {
                        axes.clear();
                        break;
                    };
                    let key = [
                        quantize(closest.x),
                        quantize(closest.y),
                        quantize(closest.z),
                        quantize(axis.x),
                        quantize(axis.y),
                        quantize(axis.z),
                    ];
                    axes.entry(key).or_insert(HolePlacement::Axis {
                        origin: closest,
                        axis,
                    });
                }
                if axes.is_empty() {
                    continue;
                }
                let mut solution = axes.into_iter().collect::<Vec<_>>();
                solution.sort_unstable_by_key(|(left, _)| *left);
                let placements = solution
                    .into_iter()
                    .map(|(_, placement)| placement)
                    .collect::<Vec<_>>();
                let input_index = lane_solutions.len();
                lane_solutions.push((input_index, placements));
            }
            let placement_key = |placement: &HolePlacement| match placement {
                HolePlacement::Axis { origin, axis } => [
                    quantize(origin.x),
                    quantize(origin.y),
                    quantize(origin.z),
                    quantize(axis.x),
                    quantize(axis.y),
                    quantize(axis.z),
                ],
                HolePlacement::Directed { .. } => [GridCoordinate::Cell(0); 6],
            };
            lane_solutions.sort_unstable_by(|(left_index, left), (right_index, right)| {
                left.iter()
                    .map(placement_key)
                    .cmp(right.iter().map(placement_key))
                    .then_with(|| left_index.cmp(right_index))
            });
            lane_solutions.dedup_by(|left, right| left.1 == right.1);
            if lane_solutions.len() == 1 {
                return lane_solutions.pop().map(|(_, placements)| placements);
            }
            None
        })();
        if let Some(solution) = solution {
            feature.evaluation.edit(|definition, _| {
                if let FeatureDefinition::Operation(FeatureOperation::Hole { placements, .. }) =
                    definition
                {
                    *placements = Some(solution);
                }
            });
        }
    }
}

/// Resolve placements from exact dimensional topology matches.
/// Counterbores require identical primary and counterbore axis sets. Flat
/// blind holes require a finite cylinder span equal to the declared depth.
/// Drilled holes additionally require a coaxial cone with the declared angle.
/// Ownership must be unique, or exact seed placements must partition the
/// remaining carrier set without a shared or unowned direction.
pub(crate) fn project_hole_topology_axes(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    features: &mut [cadmpeg_ir::features::Feature],
    topology: &HoleTopology<'_>,
) -> Result<(), cadmpeg_core::CodecError> {
    let mut diameter_counts = HashMap::<u64, usize>::new();
    let mut unresolved = Vec::new();
    for (index, feature) in features.iter().enumerate() {
        if feature.suppressed == Some(true) {
            continue;
        }
        let FeatureDefinition::Operation(FeatureOperation::Hole {
            placements, shape, ..
        }) = feature.evaluation.definition()
        else {
            continue;
        };
        let Some(diameter) = shape.diameter() else {
            continue;
        };
        let key = diameter.get().to_bits();
        *diameter_counts.entry(key).or_default() += 1;
        if placements.is_none() {
            unresolved.push((index, diameter));
        }
    }

    for (unresolved_index, diameter) in unresolved {
        let diameter = diameter.get();

        let Some(candidates) = counterbore_topology_candidates(
            features[unresolved_index].evaluation.definition(),
            topology,
        ) else {
            continue;
        };
        if diameter_counts.get(&diameter.to_bits()) == Some(&1) {
            set_hole_placements(&mut features[unresolved_index], candidates);
            continue;
        }

        let mut siblings = Vec::new();
        for (index, feature) in features.iter().enumerate() {
            if feature.suppressed == Some(true)
                || !same_hole_construction(
                    features[unresolved_index].evaluation.definition(),
                    feature.evaluation.definition(),
                )
            {
                continue;
            }
            if let FeatureDefinition::Operation(FeatureOperation::Hole { placements, .. }) =
                feature.evaluation.definition()
            {
                siblings.push((index, placements));
            }
        }
        if siblings.len() < 2
            || siblings
                .iter()
                .filter(|(_, placements)| placements.is_none())
                .count()
                != 1
        {
            continue;
        }

        let mut candidate_keys = HashSet::new();
        for key in candidates.iter().filter_map(hole_axis_key) {
            candidate_keys.insert(key);
        }
        if candidate_keys.len() != candidates.len() {
            continue;
        }

        let mut claimed = HashSet::new();
        let mut complete = true;
        for (_, placements) in siblings
            .iter()
            .filter(|(index, _)| *index != unresolved_index)
        {
            let Some(placements) = placements.as_deref() else {
                complete = false;
                break;
            };
            for placement in placements {
                let Some(key) = hole_axis_key(placement) else {
                    complete = false;
                    break;
                };
                if !candidate_keys.contains(&key) || claimed.contains(&key) {
                    complete = false;
                    break;
                }
                claimed.insert(key);
            }
            if !complete {
                break;
            }
        }
        if !complete || claimed.is_empty() {
            continue;
        }

        let mut residual = Vec::new();
        for placement in candidates {
            if hole_axis_key(&placement).is_some_and(|key| !claimed.contains(&key)) {
                residual.push(placement);
            }
        }
        if residual.is_empty() {
            continue;
        }
        set_hole_placements(&mut features[unresolved_index], residual);
    }

    let cylinders = cylindrical_bore_face_spans(topology);
    project_flat_blind_topology_axes(features, &cylinders);
    project_drilled_hole_topology_axes(ctx, features, &cylinders, topology)?;
    Ok(())
}

fn project_flat_blind_topology_axes(
    features: &mut [cadmpeg_ir::features::Feature],
    cylinders: &[BoreFaceSpan],
) {
    let candidates = features
        .iter()
        .enumerate()
        .filter(|(_, feature)| feature.suppressed != Some(true))
        .filter_map(|(index, feature)| match feature.evaluation.definition() {
            FeatureDefinition::Operation(FeatureOperation::Hole {
                placements: ref hole_placements,
                shape,
                extent: Some(LinearTermination::Blind { length }),
                bottom: Some(HoleBottom::Flat),
                ..
            }) => match (shape.construction(), &shape.diameter()) {
                (
                    cadmpeg_ir::features::holes::HoleConstruction::Form {
                        kind: HoleKind::Simple,
                        ..
                    },
                    Some(diameter),
                ) if hole_placements.is_none() && length.get() > 0.0 => {
                    let diameter = diameter.get();
                    let length = length.get();

                    Some((index, diameter, length))
                }
                _ => None,
            },
            _ => None,
        });
    let mut unresolved = Vec::new();
    for candidate in candidates {
        unresolved.push(candidate);
    }

    for (index, diameter, length) in unresolved {
        if !hole_construction_is_unique(features, index) {
            continue;
        }
        let radius = diameter * 0.5;
        let radius_tolerance = (radius.abs() * EPS_HOLE_GEOMETRY).max(EPS_HOLE_GEOMETRY);
        let length_tolerance = (length.abs() * EPS_HOLE_GEOMETRY).max(EPS_HOLE_POSITION);
        let Some(placements) = carrier_placements(cylinders.iter().filter_map(
            |BoreFaceSpan(origin, axis, candidate_radius, candidate_span, _)| {
                ((candidate_radius - radius).abs() <= radius_tolerance
                    && (candidate_span - length).abs() <= length_tolerance)
                    .then_some((*origin, *axis))
            },
        )) else {
            continue;
        };
        set_hole_placements(&mut features[index], placements);
    }
}

fn project_drilled_hole_topology_axes(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    features: &mut [cadmpeg_ir::features::Feature],
    cylinders: &[BoreFaceSpan],
    topology: &HoleTopology<'_>,
) -> Result<(), cadmpeg_core::CodecError> {
    expand_seeded_drilled_hole_topology_axes(ctx, features, cylinders, topology)?;
    let candidates = features
        .iter()
        .enumerate()
        .filter(|(_, feature)| feature.suppressed != Some(true))
        .filter_map(|(index, feature)| match feature.evaluation.definition() {
            FeatureDefinition::Operation(FeatureOperation::Hole {
                placements: ref hole_placements,
                shape,
                extent: Some(LinearTermination::Blind { length }),
                bottom:
                    Some(HoleBottom::Angled {
                        included_angle: bottom_angle,
                        depth_to_tip: false,
                    }),
                ..
            }) => match (shape.construction(), &shape.diameter()) {
                (
                    cadmpeg_ir::features::holes::HoleConstruction::Form {
                        kind: HoleKind::SimpleDrilled { drill_point_angle },
                        ..
                    },
                    Some(diameter),
                ) if hole_placements.is_none()
                    && length.get() > 0.0
                    && (bottom_angle.get() - drill_point_angle.get()).abs()
                        <= EPS_HOLE_GEOMETRY =>
                {
                    let drill_point_angle = drill_point_angle.get();
                    let diameter = diameter.get();
                    let length = length.get();

                    Some((index, diameter, length, drill_point_angle))
                }
                _ => None,
            },
            _ => None,
        });
    let mut unresolved = Vec::new();
    for candidate in candidates {
        unresolved.push(candidate);
    }

    for (index, diameter, length, drill_point_angle) in unresolved {
        if !hole_construction_is_unique(features, index) {
            continue;
        }
        let Some(placements) = drilled_hole_topology_candidates(
            diameter,
            length,
            drill_point_angle,
            cylinders,
            topology.surfaces,
        ) else {
            continue;
        };
        set_hole_placements(&mut features[index], placements);
    }
    Ok(())
}

fn drilled_hole_topology_candidates(
    diameter: f64,
    length: f64,
    drill_point_angle: f64,
    cylinders: &[BoreFaceSpan],
    surfaces: &[Surface],
) -> Option<Vec<HolePlacement>> {
    let radius = diameter * 0.5;
    let radius_tolerance = (radius.abs() * EPS_HOLE_GEOMETRY).max(EPS_HOLE_GEOMETRY);
    let length_tolerance = (length.abs() * EPS_HOLE_GEOMETRY).max(EPS_HOLE_POSITION);
    let mut cone_keys = HashSet::new();
    for surface in surfaces {
        let key = match surface.geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone_surface))
                if {
                    let candidate_radius = cone_surface.radius().get();
                    let ratio = cone_surface.ratio().get();
                    let half_angle = cone_surface.half_angle().get();
                    (candidate_radius - radius).abs() <= radius_tolerance
                        && (ratio - 1.0).abs() <= EPS_HOLE_GEOMETRY
                        && (half_angle - drill_point_angle * 0.5).abs() <= EPS_HOLE_GEOMETRY
                } =>
            {
                hole_axis_key(&HolePlacement::Axis {
                    origin: cone_surface.origin(),
                    axis: FeatureDirection3::from(*cone_surface.frame().axis()),
                })
            }
            _ => None,
        };
        if let Some(key) = key {
            cone_keys.insert(key);
        }
    }
    if cone_keys.is_empty() {
        return None;
    }
    let placements = carrier_placements(cylinders.iter().filter_map(
        |BoreFaceSpan(origin, axis, candidate_radius, candidate_span, _)| {
            ((candidate_radius - radius).abs() <= radius_tolerance
                && (candidate_span - length).abs() <= length_tolerance)
                .then_some((*origin, *axis))
        },
    ))?;
    let mut matched = Vec::new();
    for placement in placements {
        if hole_axis_key(&placement).is_some_and(|key| cone_keys.contains(&key)) {
            matched.push(placement);
        }
    }
    (!matched.is_empty()).then_some(matched)
}

fn expand_seeded_drilled_hole_topology_axes(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    features: &mut [cadmpeg_ir::features::Feature],
    cylinders: &[BoreFaceSpan],
    topology: &HoleTopology<'_>,
) -> Result<(), cadmpeg_core::CodecError> {
    let mut visited = HashSet::new();
    for index in 0..features.len() {
        if visited.contains(&index) || features[index].suppressed == Some(true) {
            continue;
        }
        let FeatureDefinition::Operation(FeatureOperation::Hole {
            placements,
            shape,
            extent: Some(LinearTermination::Blind { length }),
            bottom:
                Some(HoleBottom::Angled {
                    included_angle: bottom_angle,
                    depth_to_tip: false,
                }),
            ..
        }) = features[index].evaluation.definition()
        else {
            continue;
        };
        let cadmpeg_ir::features::holes::HoleConstruction::Form {
            kind: HoleKind::SimpleDrilled { drill_point_angle },
            ..
        } = shape.construction()
        else {
            continue;
        };
        let Some(diameter) = &shape.diameter() else {
            continue;
        };
        let drill_point_angle = drill_point_angle.get();
        let diameter = diameter.get();
        let length = length.get();
        let bottom_angle = bottom_angle.get();

        let Some(placements) = placements.as_deref() else {
            continue;
        };
        if placements.is_empty()
            || length <= 0.0
            || (bottom_angle - drill_point_angle).abs() > EPS_HOLE_GEOMETRY
        {
            continue;
        }
        let mut siblings = Vec::new();
        for (sibling, feature) in features.iter().enumerate() {
            if feature.suppressed == Some(true)
                || !same_hole_construction(
                    features[index].evaluation.definition(),
                    feature.evaluation.definition(),
                )
            {
                continue;
            }
            siblings.push(sibling);
        }
        for &sibling in &siblings {
            visited.insert(sibling);
        }
        if siblings.len() < 2
            || siblings.iter().any(|&sibling| {
                matches!(
                    features[sibling].evaluation.definition(),
                    FeatureDefinition::Operation(FeatureOperation::Hole { placements, .. }) if placements.is_none()
                )
            })
        {
            continue;
        }
        let primary = drilled_hole_topology_candidates(
            diameter,
            length,
            drill_point_angle,
            cylinders,
            topology.surfaces,
        );
        let primary = primary.and_then(|candidates| {
            unclaimed_seeded_hole_candidates(features, &siblings, diameter, candidates)
        });
        let candidates = match primary {
            Some(candidates) => Some(candidates),
            None => seeded_drilled_bore_candidates(features, &siblings, diameter, topology),
        };
        let Some(candidates) = candidates else {
            continue;
        };
        partition_seeded_hole_axes(ctx, features, &siblings, &candidates)?;
    }
    Ok(())
}

fn seeded_drilled_bore_candidates(
    features: &[cadmpeg_ir::features::Feature],
    siblings: &[usize],
    diameter: f64,
    topology: &HoleTopology<'_>,
) -> Option<Vec<HolePlacement>> {
    let candidates = bore_carrier_placements(diameter * 0.5, topology)?;
    unclaimed_seeded_hole_candidates(features, siblings, diameter, candidates)
}

fn unclaimed_seeded_hole_candidates(
    features: &[cadmpeg_ir::features::Feature],
    siblings: &[usize],
    diameter: f64,
    candidates: Vec<HolePlacement>,
) -> Option<Vec<HolePlacement>> {
    let mut claimed = HashSet::new();
    for (index, feature) in features.iter().enumerate() {
        if feature.suppressed == Some(true) || siblings.contains(&index) {
            continue;
        }
        let FeatureDefinition::Operation(FeatureOperation::Hole {
            shape, placements, ..
        }) = feature.evaluation.definition()
        else {
            continue;
        };
        if shape
            .diameter()
            .is_none_or(|candidate| candidate.get().to_bits() != diameter.to_bits())
        {
            continue;
        }
        let placements = placements.as_deref()?;
        for placement in placements {
            let key = hole_axis_key(placement)?;
            claimed.insert(key);
        }
    }
    let mut available = Vec::new();
    for placement in candidates {
        if hole_axis_key(&placement).is_some_and(|key| !claimed.contains(&key)) {
            available.push(placement);
        }
    }
    (!available.is_empty()).then_some(available)
}

fn partition_seeded_hole_axes(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    features: &mut [cadmpeg_ir::features::Feature],
    siblings: &[usize],
    candidates: &[HolePlacement],
) -> Result<(), cadmpeg_core::CodecError> {
    let mut candidate_keys = HashSet::new();
    for key in candidates.iter().filter_map(hole_axis_key) {
        candidate_keys.insert(key);
    }
    if candidate_keys.len() != candidates.len() {
        return Ok(());
    }
    let mut seed_directions: Vec<Vector3> = Vec::new();
    for &sibling in siblings {
        let FeatureDefinition::Operation(FeatureOperation::Hole {
            placements: Some(placements),
            ..
        }) = features[sibling].evaluation.definition()
        else {
            return Ok(());
        };
        let mut axes = placements.iter().filter_map(|placement| match placement {
            HolePlacement::Axis { axis, .. } => Some(canonical_axis(axis.get())),
            HolePlacement::Directed { .. } => None,
        });
        let Some(direction) = axes.next() else {
            return Ok(());
        };
        if axes.any(|axis| axis.dot(direction) < 1.0 - EPS_HOLE_GEOMETRY)
            || placements.iter().any(|placement| {
                hole_axis_key(placement).is_none_or(|key| !candidate_keys.contains(&key))
            })
            || seed_directions
                .iter()
                .any(|candidate| candidate.dot(direction) >= 1.0 - EPS_HOLE_GEOMETRY)
        {
            return Ok(());
        }
        seed_directions.push(direction);
    }

    let mut partitions = ctx.alloc_filled(
        siblings.len(),
        Vec::<HolePlacement>::new(),
        "SLDPRT seeded hole-axis partitions",
    )?;
    for placement in candidates {
        let HolePlacement::Axis { axis, .. } = placement else {
            return Ok(());
        };
        let direction = canonical_axis(axis.get());
        let mut matches = seed_directions
            .iter()
            .enumerate()
            .filter(|(_, seed)| seed.dot(direction) >= 1.0 - EPS_HOLE_GEOMETRY)
            .map(|(index, _)| index);
        let (Some(partition), None) = (matches.next(), matches.next()) else {
            return Ok(());
        };
        partitions[partition].push(placement.clone());
    }
    if partitions.iter().any(Vec::is_empty) {
        return Ok(());
    }
    for (&sibling, partition) in siblings.iter().zip(partitions) {
        set_hole_placements(&mut features[sibling], partition);
    }
    Ok(())
}

fn set_hole_placements(feature: &mut cadmpeg_ir::features::Feature, value: Vec<HolePlacement>) {
    feature.evaluation.edit(|definition, _| {
        if let FeatureDefinition::Operation(FeatureOperation::Hole { placements, .. }) = definition
        {
            *placements = Some(value);
        }
    });
}

fn hole_construction_is_unique(features: &[cadmpeg_ir::features::Feature], index: usize) -> bool {
    features
        .iter()
        .filter(|feature| feature.suppressed != Some(true))
        .filter(|feature| {
            same_hole_construction(
                features[index].evaluation.definition(),
                feature.evaluation.definition(),
            )
        })
        .count()
        == 1
}

fn counterbore_topology_candidates(
    definition: &FeatureDefinition,
    topology: &HoleTopology<'_>,
) -> Option<Vec<HolePlacement>> {
    let FeatureDefinition::Operation(FeatureOperation::Hole { shape, .. }) = definition else {
        return None;
    };
    let Some(diameter) = &shape.diameter() else {
        return None;
    };
    let cadmpeg_ir::features::holes::HoleConstruction::Form {
        kind:
            HoleKind::Counterbore {
                diameter: counterbore_diameter,
                ..
            }
            | HoleKind::CounterboreDrilled {
                diameter: counterbore_diameter,
                ..
            },
        ..
    } = shape.construction()
    else {
        return None;
    };
    let diameter = diameter.get();
    let counterbore_diameter = counterbore_diameter.get();

    let primary = cylindrical_surface_placements(diameter * 0.5, topology.surfaces)?;
    let counterbores =
        cylindrical_surface_placements(counterbore_diameter * 0.5, topology.surfaces)?;
    let mut primary_keys = HashSet::new();
    for key in primary.iter().filter_map(hole_axis_key) {
        primary_keys.insert(key);
    }
    let mut counterbore_keys = HashSet::new();
    for key in counterbores.iter().filter_map(hole_axis_key) {
        counterbore_keys.insert(key);
    }
    (primary_keys.len() == primary.len()
        && counterbore_keys.len() == counterbores.len()
        && primary_keys == counterbore_keys)
        .then_some(primary)
}

fn same_hole_construction(left: &FeatureDefinition, right: &FeatureDefinition) -> bool {
    let FeatureDefinition::Operation(FeatureOperation::Hole {
        shape,
        extent: left_extent,
        bottom: left_bottom,
        taper_angle: left_taper_angle,
        allow_multi_profile_faces: left_allow_multi_profile_faces,
        ..
    }) = left
    else {
        return false;
    };
    let left_construction = shape.construction();
    let left_exit_kind = shape.exit_kind();
    let left_diameter = shape.diameter();
    let FeatureDefinition::Operation(FeatureOperation::Hole {
        shape,
        extent: right_extent,
        bottom: right_bottom,
        taper_angle: right_taper_angle,
        allow_multi_profile_faces: right_allow_multi_profile_faces,
        ..
    }) = right
    else {
        return false;
    };
    let right_construction = shape.construction();
    let right_exit_kind = shape.exit_kind();
    let right_diameter = shape.diameter();
    left_construction == right_construction
        && left_exit_kind == right_exit_kind
        && left_diameter == right_diameter
        && left_extent == right_extent
        && left_bottom == right_bottom
        && left_taper_angle == right_taper_angle
        && left_allow_multi_profile_faces == right_allow_multi_profile_faces
}

fn hole_axis_key(placement: &HolePlacement) -> Option<[GridCoordinate; 6]> {
    const AXIS_QUANTUM: f64 = EPS_HOLE_POSITION;
    let quantize = |value: f64| GridCoordinate::new(value, AXIS_QUANTUM);
    let HolePlacement::Axis { origin, axis } = placement else {
        return None;
    };
    let axis = canonical_axis(axis.get());
    let station = Vector3::new(origin.x, origin.y, origin.z).dot(axis);
    let closest = Point3::new(
        origin.x - station * axis.x,
        origin.y - station * axis.y,
        origin.z - station * axis.z,
    );
    if !closest.is_finite() || !axis.is_finite() {
        return None;
    }
    Some([
        quantize(closest.x),
        quantize(closest.y),
        quantize(closest.z),
        quantize(axis.x),
        quantize(axis.y),
        quantize(axis.z),
    ])
}

fn cylindrical_support_normal(surface: &Surface, point: Point3) -> Option<Vector3> {
    let Some(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) = surface.geometry.solved() else {
        return None;
    };
    let origin = cylinder_surface.origin().get();
    let axis = *cylinder_surface.frame().axis().as_raw();
    let radius = cylinder_surface.radius().get();
    let delta = Vector3::new(point.x - origin.x, point.y - origin.y, point.z - origin.z);
    let along = delta.dot(axis);
    let radial = Vector3::new(
        delta.x - along * axis.x,
        delta.y - along * axis.y,
        delta.z - along * axis.z,
    );
    let radial_length = radial.norm();
    let tolerance = (radius * EPS_HOLE_GEOMETRY).max(EPS_HOLE_GEOMETRY);
    ((radial_length - radius).abs() <= tolerance).then(|| {
        Vector3::new(
            radial.x / radial_length,
            radial.y / radial_length,
            radial.z / radial_length,
        )
    })
}

fn point_axis_distance_squared(point: Point3, origin: Point3, axis: Vector3) -> f64 {
    let delta = Vector3::new(point.x - origin.x, point.y - origin.y, point.z - origin.z);
    let along = delta.x * axis.x + delta.y * axis.y + delta.z * axis.z;
    let across = Vector3::new(
        delta.x - along * axis.x,
        delta.y - along * axis.y,
        delta.z - along * axis.z,
    );
    across.x * across.x + across.y * across.y + across.z * across.z
}

pub(crate) struct HoleTopology<'a> {
    pub(crate) surfaces: &'a [Surface],
    pub(crate) faces: &'a [Face],
    pub(crate) loops: &'a [Loop],
    pub(crate) coedges: &'a [Coedge],
    pub(crate) edges: &'a [Edge],
    pub(crate) vertices: &'a [Vertex],
    pub(crate) points: &'a [Point],
}

fn direct_hole_position_feature<'a, 's>(
    hole: &crate::records::Feature,
    histories: &'a [crate::records::FeatureHistory],
    sketch_for: impl Fn(&str) -> Option<&'s SketchId>,
    sketch_entities: &[SketchEntity],
) -> Result<Option<&'a crate::records::Feature>, CodecError> {
    let mut history = None;
    for candidate in histories {
        if candidate
            .features
            .iter()
            .any(|feature| feature.id == hole.id)
        {
            history = Some(candidate);
            break;
        }
    }
    let Some(history) = history else {
        return Ok(None);
    };
    let mut direct_sketches: [Option<&crate::records::Feature>; 2] = [None, None];
    if let Some(children) = hole.properties.get("DissectableChildren") {
        for source in children
            .split(',')
            .map(str::trim)
            .filter(|source| !source.is_empty())
        {
            let mut matches = history.features.iter().filter(|candidate| {
                FeatureSource::try_from(source)
                    .is_ok_and(|source| candidate.source_id == Some(source))
                    || candidate.id == source
            });
            let Some(child) = matches.next() else {
                continue;
            };
            if matches.next().is_some() || classify(child) != Some(FeatureClass::Sketch) {
                continue;
            }
            if direct_sketches
                .iter()
                .flatten()
                .any(|previous| previous.id == child.id)
            {
                continue;
            }
            if direct_sketches[0].is_none() {
                direct_sketches[0] = Some(child);
            } else if direct_sketches[1].is_none() {
                direct_sketches[1] = Some(child);
            } else {
                return Ok(None);
            }
        }
    }
    let is_axial_profile = |child: &crate::records::Feature| -> Result<bool, CodecError> {
        let Some(sketch) = sketch_for(&child.id) else {
            return Ok(false);
        };
        Ok(profiled_hole_construction_with_evidence(
            child,
            sketch,
            sketch_entities,
            ProfileEvidence::AxialTopology,
        )?
        .is_some())
    };
    let adjacent_position = || -> Result<Option<(&'a crate::records::Feature, &'a crate::records::Feature)>, CodecError> {
        let (Some(position_ordinal), Some(profile_ordinal)) = (hole.ordinal.checked_add(1), hole.ordinal.checked_add(2)) else { return Ok(None); };
        let unique_at = |ordinal| {
            let mut candidates = history.features.iter().filter(|candidate| {
                candidate.ordinal == ordinal && classify(candidate) == Some(FeatureClass::Sketch)
                    && sketch_for(&candidate.id).is_some()
            });
            let candidate = candidates.next()?;
            candidates.next().is_none().then_some(candidate)
        };
        let (Some(position), Some(profile)) = (unique_at(position_ordinal), unique_at(profile_ordinal)) else { return Ok(None); };
        if !is_axial_profile(position)? && is_axial_profile(profile)? { Ok(Some((position, profile))) } else { Ok(None) }
    };
    Ok(match direct_sketches {
        [Some(first), Some(second)] => {
            match (is_axial_profile(first)?, is_axial_profile(second)?) {
                (true, false) => Some(second),
                (false, true) => Some(first),
                _ => None,
            }
        }
        [Some(profile), None] => adjacent_position()?
            .filter(|(_, adjacent_profile)| adjacent_profile.id == profile.id)
            .map(|(position, _)| position),
        [None, None] => adjacent_position()?.map(|(position, _)| position),
        _ => None,
    })
}

#[cfg(test)]
pub(crate) fn project_hole_axes(
    ctx: &DecodeContext<'_>,
    model_features: &mut [cadmpeg_ir::features::Feature],
    sketch_entities: &[SketchEntity],
    topology: &HoleTopology<'_>,
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) -> Result<(), CodecError> {
    project_hole_axes_with_cache(
        ctx,
        model_features,
        sketch_entities,
        topology,
        histories,
        super::lane_cache::CachedLanes {
            lanes,
            context: super::lane_cache::CachedLaneContext::default(),
        },
    )
}

pub(crate) fn project_hole_axes_with_cache(
    ctx: &DecodeContext<'_>,
    model_features: &mut [cadmpeg_ir::features::Feature],
    sketch_entities: &[SketchEntity],
    topology: &HoleTopology<'_>,
    histories: &[crate::records::FeatureHistory],
    input_lanes: super::lane_cache::CachedLanes<'_, '_, '_>,
) -> Result<(), CodecError> {
    let lanes = input_lanes.lanes;
    let cache = input_lanes.context.cache;
    let shared_plane_frames = input_lanes.context.plane_frames;
    let has_unresolved_diameter_hole = model_features.iter().any(|feature| {
        feature.suppressed != Some(true)
            && matches!(
                feature.evaluation.definition(),
                FeatureDefinition::Operation(FeatureOperation::Hole {
                    placements: None,
                    shape,
                    ..
                }) if shape.diameter().is_some()
            )
    });
    if !has_unresolved_diameter_hole {
        return Ok(());
    }
    let surfaces = topology.surfaces;
    let native_features = crate::records::HistoryFeatures::new(histories);
    let mut model_sketches = HashMap::new();
    for feature in model_features.iter() {
        let FeatureDefinition::Operation(FeatureOperation::Sketch {
            sketch: cadmpeg_ir::features::SketchFeatureBinding::Planar(Some(sketch)),
        }) = feature.evaluation.definition()
        else {
            continue;
        };
        let Some(native) = &feature.native_ref else {
            continue;
        };
        let native = native.to_owned();
        let sketch = sketch.clone();
        model_sketches.insert(native, sketch);
    }
    let position_sketches = HolePositionSketches::new(histories, lanes);
    let mut hole_positions = HashMap::new();
    for hole in native_features.iter() {
        if classify(hole) != Some(FeatureClass::Hole) {
            continue;
        }
        let position = match position_sketches.of(hole) {
            Some(position) => Some(position),
            None => direct_hole_position_feature(
                hole,
                histories,
                |id| model_sketches.get(id),
                sketch_entities,
            )?,
        };
        let Some(position) = position else {
            continue;
        };
        hole_positions.insert(hole.id.as_str(), position);
    }
    let mut position_features = HashSet::new();
    for position in hole_positions.values() {
        position_features.insert(position.id.as_str());
    }
    let mut owned_feature_ranges = HashMap::new();
    let mut feature_frames = HashMap::new();
    if !position_features.is_empty() {
        for lane in lanes {
            let cached = cache.and_then(|cache| cache.get(lane));
            let ranges = if let Some(cached) = cached {
                cached.feature_ranges()
            } else {
                owned_feature_ranges
                    .entry(lane.id.as_str())
                    .or_insert_with(|| feature_object_byte_ranges(histories, lane))
            };
            let owned_plane_frames;
            let plane_frames = if let Some(frames) =
                shared_plane_frames.and_then(|map| map.get(&std::ptr::from_ref(lane).addr()))
            {
                frames
            } else {
                owned_plane_frames = lane_sketch_plane_frames(model_features, histories, lane);
                &owned_plane_frames
            };
            let owned_plane_index;
            let plane_index = if let Some(cached) = cached {
                cached.plane_index()
            } else {
                owned_plane_index = CompactReferencePlaneIndex::new(&lane.native_payload);
                &owned_plane_index
            };
            for feature in native_features.iter() {
                if !position_features.contains(feature.id.as_str()) {
                    continue;
                }
                let Some(&range) = ranges.get(feature.id.as_str()) else {
                    continue;
                };
                let (context_start, start, end) = range;
                let Some(frame) = feature_input_sketch_frame_with_cache(
                    cached,
                    &lane.native_payload,
                    plane_frames,
                    plane_index,
                    context_start,
                    start,
                    end,
                ) else {
                    continue;
                };
                let key = (lane.id.as_str(), feature.id.as_str());
                feature_frames.insert(key, frame);
            }
        }
    }
    let mut hole_diameter_counts = HashMap::<u64, usize>::new();
    for feature in model_features.iter() {
        if feature.suppressed == Some(true) {
            continue;
        }
        let FeatureDefinition::Operation(FeatureOperation::Hole { shape, .. }) =
            feature.evaluation.definition()
        else {
            continue;
        };
        let Some(diameter) = shape.diameter() else {
            continue;
        };
        let key = diameter.get().to_bits();
        *hole_diameter_counts.entry(key).or_default() += 1;
    }

    for feature in model_features {
        if feature.suppressed == Some(true) {
            continue;
        }
        let FeatureDefinition::Operation(FeatureOperation::Hole {
            placements, shape, ..
        }) = feature.evaluation.definition()
        else {
            continue;
        };
        if placements.is_some() {
            continue;
        }
        let Some(diameter) = shape.diameter() else {
            continue;
        };
        let diameter = diameter.get();
        let radius = diameter / 2.0;
        let Some(native_feature) = feature
            .native_ref
            .as_deref()
            .and_then(|native| native_features.get(native))
        else {
            continue;
        };
        let Some(position_feature) = hole_positions.get(native_feature.id.as_str()).copied() else {
            continue;
        };
        let solution: Result<Option<Vec<HolePlacement>>, CodecError> = (|| {
            let mut frames = lanes.iter().filter_map(|lane| {
                feature_frames
                    .get(&(lane.id.as_str(), position_feature.id.as_str()))
                    .copied()
            });
            if hole_diameter_counts.get(&diameter.to_bits()) == Some(&1) {
                if let Some(frame) = frames.next() {
                    let same_frame = |candidate: (Point3, Vector3, Vector3)| {
                        frame.1.dot(candidate.1).abs() >= 1.0 - EPS_HOLE_GEOMETRY
                            && Vector3::new(
                                candidate.0.x - frame.0.x,
                                candidate.0.y - frame.0.y,
                                candidate.0.z - frame.0.z,
                            )
                            .dot(frame.1)
                            .abs()
                                <= EPS_HOLE_POSITION
                    };
                    if frames.all(same_frame) {
                        if let Some(bore_placements) =
                            plane_owned_bore_placements(frame.0, frame.1, radius, topology)
                        {
                            return Ok(Some(bore_placements));
                        }
                    }
                }
                if let Some(bore_placements) = bore_carrier_placements(radius, topology) {
                    return Ok(Some(bore_placements));
                }
            }
            let mut solutions = Vec::new();
            for lane in lanes {
                let Some(&frame) =
                    feature_frames.get(&(lane.id.as_str(), position_feature.id.as_str()))
                else {
                    continue;
                };
                let relations = compact_position_relations(lane, position_feature.id.as_str());
                if relations.is_empty() {
                    continue;
                }
                if let Some(solution) =
                    constrained_bore_axes(ctx, frame, radius, surfaces, &relations)?
                {
                    solutions.push(solution);
                }
            }
            if solutions.is_empty() {
                for lane in lanes {
                    let temporary_axis = cache
                        .and_then(|cache| cache.get(lane))
                        .map(super::lane_cache::CachedLane::feature_ranges)
                        .or_else(|| owned_feature_ranges.get(lane.id.as_str()))
                        .and_then(|ranges| ranges.get(position_feature.id.as_str()))
                        .and_then(|(_, start, end)| {
                            hole_temporary_axis(&lane.native_payload, *start, *end)
                        })
                        .map(|(_, direction)| direction);
                    if let Some(solution) = marker_pattern_bore_axes(
                        ctx,
                        lane,
                        position_feature.id.as_str(),
                        radius,
                        surfaces,
                        temporary_axis,
                    )? {
                        solutions.push(solution);
                    }
                }
            }
            let placement_key = |placement: &HolePlacement| match placement {
                HolePlacement::Axis { origin, axis } => [
                    origin.x.to_bits(),
                    origin.y.to_bits(),
                    origin.z.to_bits(),
                    axis.x.to_bits(),
                    axis.y.to_bits(),
                    axis.z.to_bits(),
                ],
                HolePlacement::Directed { .. } => [0; 6],
            };
            solutions.sort_unstable_by(|left, right| {
                left.iter()
                    .map(placement_key)
                    .cmp(right.iter().map(placement_key))
            });
            solutions.dedup();
            let mut solutions = solutions.into_iter();
            Ok(match (solutions.next(), solutions.next()) {
                (Some(solution), None) => Some(solution),
                _ => None,
            })
        })();
        if let Some(solution) = solution? {
            feature.evaluation.edit(|definition, _| {
                if let FeatureDefinition::Operation(FeatureOperation::Hole { placements, .. }) =
                    definition
                {
                    *placements = Some(solution);
                }
            });
        }
    }
    Ok(())
}

fn cylindrical_bore_axes(
    radius: f64,
    topology: &HoleTopology<'_>,
) -> Vec<(Point3, FeatureDirection3)> {
    let surfaces = topology_index(topology.surfaces, |surface| &surface.id);
    let tolerance = (radius.abs() * EPS_HOLE_GEOMETRY).max(EPS_HOLE_GEOMETRY);
    let mut axes = Vec::new();
    for face in topology.faces {
        if face.sense != Sense::Reversed {
            continue;
        }
        let Some(surface) = surfaces.get(&face.surface) else {
            continue;
        };
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) =
            surface.geometry
        else {
            continue;
        };
        let origin = cylinder_surface.origin().get();
        let axis = FeatureDirection3::from(*cylinder_surface.frame().axis());
        let candidate = cylinder_surface.radius().get();
        if (candidate - radius).abs() <= tolerance {
            axes.push((origin, axis));
        }
    }
    axes.sort_unstable_by(|(left_origin, left_axis), (right_origin, right_axis)| {
        [
            left_origin.x.to_bits(),
            left_origin.y.to_bits(),
            left_origin.z.to_bits(),
            left_axis.x.to_bits(),
            left_axis.y.to_bits(),
            left_axis.z.to_bits(),
        ]
        .cmp(&[
            right_origin.x.to_bits(),
            right_origin.y.to_bits(),
            right_origin.z.to_bits(),
            right_axis.x.to_bits(),
            right_axis.y.to_bits(),
            right_axis.z.to_bits(),
        ])
    });
    axes.dedup();
    axes
}

fn plane_owned_bore_placements(
    plane_origin: Point3,
    plane_normal: Vector3,
    radius: f64,
    topology: &HoleTopology<'_>,
) -> Option<Vec<HolePlacement>> {
    const AXIS_QUANTUM: f64 = EPS_HOLE_POSITION;
    let quantize = |value: f64| GridCoordinate::new(value, AXIS_QUANTUM);
    let mut by_position = HashMap::new();
    for (origin, axis) in cylindrical_bore_axes(radius, topology) {
        if axis.dot(plane_normal).abs() < 1.0 - EPS_HOLE_GEOMETRY {
            continue;
        }
        let station = Vector3::new(
            plane_origin.x - origin.x,
            plane_origin.y - origin.y,
            plane_origin.z - origin.z,
        )
        .dot(axis.get());
        let origin = FinitePoint3::new(Point3::new(
            origin.x + station * axis.x,
            origin.y + station * axis.y,
            origin.z + station * axis.z,
        ))?;
        let axis = FeatureDirection3::new(plane_normal)?;
        let key = [quantize(origin.x), quantize(origin.y), quantize(origin.z)];
        by_position.entry(key).or_insert((origin, axis));
    }
    let mut placements = by_position.into_iter().collect::<Vec<_>>();
    placements.sort_unstable_by_key(|(left, _)| *left);
    let axes = placements
        .into_iter()
        .map(|(_, (origin, axis))| HolePlacement::Axis { origin, axis })
        .collect::<Vec<_>>();
    (!axes.is_empty()).then_some(axes)
}

fn bore_carrier_placements(radius: f64, topology: &HoleTopology<'_>) -> Option<Vec<HolePlacement>> {
    carrier_placements(cylindrical_bore_axes(radius, topology))
}

fn cylindrical_surface_placements(radius: f64, surfaces: &[Surface]) -> Option<Vec<HolePlacement>> {
    let tolerance = (radius.abs() * EPS_HOLE_GEOMETRY).max(EPS_HOLE_GEOMETRY);
    carrier_placements(surfaces.iter().filter_map(|surface| {
        let Some(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) = surface.geometry.solved()
        else {
            return None;
        };
        let origin = cylinder_surface.origin().get();
        let axis = FeatureDirection3::from(*cylinder_surface.frame().axis());
        let candidate = cylinder_surface.radius().get();
        ((candidate - radius).abs() <= tolerance).then_some((origin, axis))
    }))
}

fn carrier_placements(
    axes: impl IntoIterator<Item = (Point3, FeatureDirection3)>,
) -> Option<Vec<HolePlacement>> {
    const AXIS_QUANTUM: f64 = EPS_HOLE_POSITION;
    let quantize = |value: f64| GridCoordinate::new(value, AXIS_QUANTUM);
    let mut by_axis = HashMap::new();
    for (origin, axis) in axes {
        let axis = canonical_direction(axis);
        let station = Vector3::new(origin.x, origin.y, origin.z).dot(axis.get());
        let closest = Point3::new(
            origin.x - station * axis.x,
            origin.y - station * axis.y,
            origin.z - station * axis.z,
        );
        let origin = FinitePoint3::new(closest)?;
        let key = [
            quantize(closest.x),
            quantize(closest.y),
            quantize(closest.z),
            quantize(axis.x),
            quantize(axis.y),
            quantize(axis.z),
        ];
        by_axis.insert(key, HolePlacement::Axis { origin, axis });
    }
    let mut carriers = by_axis.into_iter().collect::<Vec<_>>();
    carriers.sort_unstable_by_key(|(left, _)| *left);
    let placements = carriers
        .into_iter()
        .map(|(_, placement)| placement)
        .collect::<Vec<_>>();
    (!placements.is_empty()).then_some(placements)
}

fn topology_index<'a, T, K: Eq + std::hash::Hash>(
    records: &'a [T],
    key: impl Fn(&'a T) -> &'a K,
) -> HashMap<&'a K, &'a T> {
    let mut index = HashMap::new();
    for record in records {
        index.insert(key(record), record);
    }
    index
}

#[derive(Debug)]
struct BoreFaceSpan(Point3, FeatureDirection3, f64, f64, bool);

fn cylindrical_bore_face_spans(topology: &HoleTopology<'_>) -> Vec<BoreFaceSpan> {
    let surfaces = topology_index(topology.surfaces, |surface| &surface.id);
    let loops = topology_index(topology.loops, |loop_| &loop_.id);
    let coedges = topology_index(topology.coedges, |coedge| &coedge.id);
    let edges = topology_index(topology.edges, |edge| &edge.id);
    let vertices = topology_index(topology.vertices, |vertex| &vertex.id);
    let points = topology_index(topology.points, |point| &point.id);
    let mut spans = Vec::new();
    for face in topology.faces {
        let Some(surface) = surfaces.get(&face.surface) else {
            continue;
        };
        let Some(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) = surface.geometry.solved()
        else {
            continue;
        };
        let origin = cylinder_surface.origin().get();
        let axis = FeatureDirection3::from(*cylinder_surface.frame().axis());
        let radius = cylinder_surface.radius().get();
        let Some(face_loops) = face.loops.boundary() else {
            continue;
        };
        let mut stations = face_loops
            .iter()
            .filter_map(|loop_id| loops.get(loop_id))
            .flat_map(|loop_| {
                loop_
                    .coedges()
                    .iter()
                    .filter_map(|coedge_id| coedges.get(coedge_id))
                    .filter_map(|coedge| edges.get(&coedge.edge))
                    .flat_map(|edge| edge.vertices())
                    .chain(loop_.vertices())
            })
            .filter_map(|vertex_id| vertices.get(vertex_id))
            .filter_map(|vertex| points.get(&vertex.point))
            .map(|point| {
                Vector3::new(
                    point.position().get().x - origin.x,
                    point.position().get().y - origin.y,
                    point.position().get().z - origin.z,
                )
                .dot(axis.get())
            });
        let Some(first) = stations.next() else {
            continue;
        };
        let mut minimum = first;
        let mut maximum = first;
        for station in stations {
            minimum = minimum.min(station);
            maximum = maximum.max(station);
        }
        let span = maximum - minimum;
        if span.is_finite() && span > 0.0 {
            spans.push(BoreFaceSpan(
                origin,
                axis,
                radius,
                span,
                face.sense == Sense::Reversed,
            ));
        }
    }
    spans
}

pub(crate) fn project_topological_hole_constructions(
    features: &mut [cadmpeg_ir::features::Feature],
    topology: &HoleTopology<'_>,
) -> Result<(), cadmpeg_core::CodecError> {
    let bore_faces = cylindrical_bore_face_spans(topology);
    for feature in features {
        let mut result = Ok(());
        feature.evaluation.edit(|definition, _| {
            result = (|| -> Result<(), CodecError> {
                let FeatureDefinition::Operation(FeatureOperation::Hole {
                    placements,
                    shape,
                    extent,
                    ..
                }) = definition
                else {
                    return Ok(());
                };
                let mut diameter = shape.diameter();
                let Some(placements) = placements.as_deref() else {
                    return Ok(());
                };
                if placements.is_empty()
                    || (diameter.is_some()
                        && extent.as_ref().is_some_and(|extent| {
                            !matches!(extent, LinearTermination::Unresolved {})
                        }))
                {
                    return Ok(());
                }
                let mut common = None::<Vec<(f64, f64)>>;
                for placement in placements {
                    let HolePlacement::Axis {
                        origin: placement_origin,
                        axis: placement_axis,
                    } = placement
                    else {
                        common = Some(Vec::new());
                        break;
                    };
                    let mut candidates = Vec::new();
                    for BoreFaceSpan(origin, axis, radius, span, reversed) in &bore_faces {
                        if !reversed {
                            continue;
                        }
                        let parallel =
                            axis.dot(placement_axis.get()).abs() >= 1.0 - EPS_HOLE_GEOMETRY;
                        let distance = point_axis_distance_squared(
                            placement_origin.get(),
                            *origin,
                            axis.get(),
                        );
                        if parallel && distance <= EPS_HOLE_EXACT_GEOMETRY {
                            candidates.push((*radius, *span));
                        }
                    }
                    candidates.sort_unstable_by(|left, right| {
                        left.0
                            .total_cmp(&right.0)
                            .then_with(|| left.1.total_cmp(&right.1))
                    });
                    candidates.dedup_by(|left, right| {
                        (left.0 - right.0).abs() <= EPS_HOLE_GEOMETRY
                            && (left.1 - right.1).abs() <= EPS_HOLE_GEOMETRY
                    });
                    common = Some(match common {
                        None => candidates,
                        Some(previous) => {
                            let mut shared = Vec::new();
                            for candidate in previous {
                                if candidates.iter().any(|other| {
                                    (candidate.0 - other.0).abs() <= EPS_HOLE_GEOMETRY
                                        && (candidate.1 - other.1).abs() <= EPS_HOLE_GEOMETRY
                                }) {
                                    shared.push(candidate);
                                }
                            }
                            shared
                        }
                    });
                }
                let Some([(radius, depth)]) = common.as_deref() else {
                    return Ok(());
                };
                if diameter.is_none() {
                    diameter = Some(
                        cadmpeg_ir::scalar::PositiveLength::new(radius * 2.0).ok_or_else(|| {
                            cadmpeg_core::CodecError::Malformed(
                                "SolidWorks projected length must be finite".into(),
                            )
                        })?,
                    );
                }
                let new_extent = if extent
                    .as_ref()
                    .is_none_or(|extent| matches!(extent, LinearTermination::Unresolved {}))
                {
                    Some(LinearTermination::Blind {
                        length: cadmpeg_ir::scalar::NonZeroLength::new(*depth).ok_or_else(
                            || {
                                cadmpeg_core::CodecError::Malformed(
                                    "SolidWorks projected length must be finite".into(),
                                )
                            },
                        )?,
                    })
                } else {
                    None
                };
                shape
                    .try_set_diameter(diameter)
                    .map_err(cadmpeg_core::CodecError::malformed)?;
                if let Some(new_extent) = new_extent {
                    *extent = Some(new_extent);
                }
                Ok(())
            })();
        });
        result?;
    }

    Ok(())
}

pub(crate) fn project_bore_backed_position_sketches(
    features: &mut [cadmpeg_ir::features::Feature],
    sketches: &mut Vec<Sketch>,
    entities: &mut Vec<SketchEntity>,
    surfaces: &[Surface],
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) {
    struct Projection {
        feature: usize,
        sketch: Sketch,
        entities: Vec<SketchEntity>,
    }
    let native_features = crate::records::HistoryFeatures::new(histories);
    let position_sketches = HolePositionSketches::new(histories, lanes);
    let mut model_features = HashMap::new();
    for feature in features.iter() {
        let Some(native) = feature.native_ref.as_deref() else {
            continue;
        };
        model_features.insert(native, &feature.id);
    }
    let mut projections = Vec::new();
    for hole in features.iter() {
        let FeatureDefinition::Operation(FeatureOperation::Hole {
            placements: Some(placements),
            ..
        }) = hole.evaluation.definition()
        else {
            continue;
        };
        let axes = placements.iter().filter_map(|placement| match placement {
            HolePlacement::Axis { origin, axis } => Some((*origin, *axis)),
            HolePlacement::Directed { .. } => None,
        });
        let Some((_, first_axis)) = axes.clone().next() else {
            continue;
        };
        if axes.clone().count() != placements.len() {
            continue;
        }
        let Some(native_hole) = hole
            .native_ref
            .as_deref()
            .and_then(|native| native_features.get(native))
        else {
            continue;
        };
        let Some(position) = position_sketches.of(native_hole) else {
            continue;
        };
        let Some(position_feature) = model_features.get(position.id.as_str()) else {
            continue;
        };
        let Some(feature_index) = features
            .iter()
            .position(|feature| &feature.id == *position_feature)
        else {
            continue;
        };
        let model_position = &features[feature_index];
        if !matches!(
            model_position.evaluation.definition(),
            FeatureDefinition::Operation(FeatureOperation::Sketch {
                sketch: cadmpeg_ir::features::SketchFeatureBinding::Unresolved
                    | cadmpeg_ir::features::SketchFeatureBinding::Planar(None)
            })
        ) {
            continue;
        }
        let canonical = canonical_axis(first_axis.get());
        if !axes
            .clone()
            .all(|(_, axis)| canonical_axis(axis.get()).dot(canonical) >= 1.0 - EPS_HOLE_GEOMETRY)
        {
            continue;
        }
        let mut frames = surfaces
            .iter()
            .filter_map(|surface| match surface.geometry {
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane))
                    if {
                        let origin = plane.origin().get();
                        let normal = *plane.frame().axis().as_raw();
                        normal.dot(canonical).abs() >= 1.0 - EPS_HOLE_GEOMETRY
                            && axes.clone().all(|(point, _)| {
                                Vector3::new(
                                    point.x - origin.x,
                                    point.y - origin.y,
                                    point.z - origin.z,
                                )
                                .dot(normal)
                                .abs()
                                    <= EPS_HOLE_POSITION
                            })
                    } =>
                {
                    Some((
                        plane.origin().get(),
                        *plane.frame().axis().as_raw(),
                        *plane.frame().reference().as_raw(),
                    ))
                }
                _ => None,
            });
        let Some(frame) = frames.next() else {
            continue;
        };
        if frames.any(|candidate| {
            reference_plane_frame_key(&candidate) != reference_plane_frame_key(&frame)
        }) {
            continue;
        }
        let (origin, normal, u_axis) = frame;
        let mut owning_lanes = lanes.iter().filter(|lane| {
            hole_position_sketch_source(native_hole, lane) == position.source_value()
        });
        let Some(lane) = owning_lanes.next() else {
            continue;
        };
        if owning_lanes.any(|candidate| candidate.id != lane.id) {
            continue;
        }
        let lane_key = lane
            .id
            .rsplit_once('#')
            .map_or(lane.id.as_str(), |(_, key)| key);
        let Ok(sketch_id) = SketchId::mint(format!(
            "sldprt:model:sketch#bore:{lane_key}:{}",
            position.ordinal
        )) else {
            continue;
        };
        let v_axis = normal.cross(u_axis);
        let mut projected_entities = Vec::new();
        let mut admitted_geometry = true;
        for (ordinal, (point, _)) in axes.enumerate() {
            let Ok(entity_id) =
                SketchEntityId::mint(format!("{}:entity:{ordinal}", sketch_id.as_str()))
            else {
                admitted_geometry = false;
                break;
            };
            let delta = Vector3::new(point.x - origin.x, point.y - origin.y, point.z - origin.z);
            let Ok(geometry) = SketchGeometry::try_from(SketchGeometryDefinition::Point {
                position: Point2::new(delta.dot(u_axis), delta.dot(v_axis)),
            }) else {
                admitted_geometry = false;
                break;
            };
            let sketch_ref = sketch_id.clone();
            projected_entities.push(SketchEntity::new(entity_id, sketch_ref, geometry));
        }
        if !admitted_geometry {
            continue;
        }
        let Ok(placement) =
            cadmpeg_ir::sketches::SketchPlacement::try_resolved(origin, normal, u_axis)
        else {
            continue;
        };
        let name = model_position.name.clone();
        let configuration = lane.configuration.clone();
        let native_ref = Some(lane.id.clone());
        projections.push(Projection {
            feature: feature_index,
            sketch: Sketch {
                id: sketch_id,
                name,
                configuration,
                visible: None,
                placement,
                profiles: cadmpeg_ir::sketches::SketchProfiles::default(),
                native_ref,
            },
            entities: projected_entities,
        });
    }
    for projection in projections {
        let feature = &mut features[projection.feature];
        let FeatureDefinition::Operation(FeatureOperation::Sketch { sketch, .. }) =
            feature.evaluation.definition()
        else {
            continue;
        };
        if sketch.id().is_some() {
            continue;
        }
        let sketch_id = projection.sketch.id.clone();
        feature.evaluation.edit(|definition, _| {
            if let FeatureDefinition::Operation(FeatureOperation::Sketch { sketch, .. }) =
                definition
            {
                *sketch = cadmpeg_ir::features::SketchFeatureBinding::Planar(Some(sketch_id));
            }
        });
        entities.extend(projection.entities);
        sketches.push(projection.sketch);
    }
}

fn marker_pattern_bore_axes(
    ctx: &DecodeContext<'_>,
    lane: &FeatureInputLane,
    feature: &str,
    radius: f64,
    surfaces: &[Surface],
    direction: Option<Vector3>,
) -> Result<Option<Vec<HolePlacement>>, CodecError> {
    let mut paired_marker_ids = HashSet::new();
    let mut reduced_marker_ids = HashSet::new();
    for (paired, [paired_u, paired_v]) in paired_object_locus_markers(lane, feature) {
        paired_marker_ids.insert(paired.id());
        let reduced = if paired.kind() == SketchInputKind::Point {
            !lane.sketch_entities.iter().any(|candidate| {
                candidate.id() != paired.id()
                    && candidate.feature_ref.as_deref() == Some(feature)
                    && candidate.object_index().is_some()
                    && candidate.coordinates_m.is_some_and(|coordinates| {
                        let [u, v] = coordinates.get();
                        same_dimension_length(paired_u * 1000.0, u * 1000.0)
                            && same_dimension_length(paired_v * 1000.0, v * 1000.0)
                    })
            })
        } else {
            true
        };
        if reduced {
            reduced_marker_ids.insert(paired.id());
        }
    }
    let marker_loci = |paired: &HashSet<&str>| -> Vec<Point2> {
        let mut loci = Vec::new();
        for marker in &lane.sketch_entities {
            if marker.feature_ref.as_deref() != Some(feature)
                || marker.object_index().is_none()
                || !(matches!(
                    marker.kind(),
                    SketchInputKind::LineOrCircle | SketchInputKind::Arc
                ) || paired.contains(marker.id()))
            {
                continue;
            }
            let Some(coordinates) = marker.coordinates_m else {
                continue;
            };
            let [u, v] = coordinates.get();
            loci.push(Point2::new(u * 1000.0, v * 1000.0));
        }
        loci.sort_unstable_by(|left, right| {
            left.u
                .total_cmp(&right.u)
                .then_with(|| left.v.total_cmp(&right.v))
        });
        loci.dedup_by(|left, right| {
            same_dimension_length(left.u, right.u) && same_dimension_length(left.v, right.v)
        });
        loci
    };
    let curve_loci = marker_loci(&HashSet::new());
    let complete_loci = marker_loci(&paired_marker_ids);
    let reduced_loci = marker_loci(&reduced_marker_ids);
    if let Some(solution) =
        match_marker_loci_to_bore_axes(ctx, &curve_loci, radius, surfaces, direction)?
    {
        return Ok(Some(solution));
    }
    if let Some(solution) =
        match_marker_loci_to_bore_axes(ctx, &complete_loci, radius, surfaces, direction)?
    {
        return Ok(Some(solution));
    }
    if reduced_loci == complete_loci {
        return Ok(None);
    }
    match_marker_loci_to_bore_axes(ctx, &reduced_loci, radius, surfaces, direction)
}

fn match_marker_loci_to_bore_axes(
    ctx: &DecodeContext<'_>,
    marker_loci: &[Point2],
    radius: f64,
    surfaces: &[Surface],
    direction: Option<Vector3>,
) -> Result<Option<Vec<HolePlacement>>, CodecError> {
    const QUANTUM: f64 = EPS_HOLE_POSITION;
    if marker_loci.is_empty() {
        return Ok(None);
    }
    let radius_tolerance = (radius.abs() * EPS_HOLE_GEOMETRY).max(EPS_HOLE_GEOMETRY);
    let quantize_scalar = |value: f64| GridCoordinate::new(value, QUANTUM);
    let mut grouped = HashMap::<
        [GridCoordinate; 3],
        HashMap<[GridCoordinate; 3], Vec<(FinitePoint3, FeatureDirection3)>>,
    >::new();
    for surface in surfaces {
        let Some(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) = surface.geometry.solved()
        else {
            continue;
        };
        let origin = cylinder_surface.origin();
        let axis = FeatureDirection3::from(*cylinder_surface.frame().axis());
        let candidate = cylinder_surface.radius().get();
        if (candidate - radius).abs() > radius_tolerance {
            continue;
        }
        let canonical = canonical_axis(axis.get());
        let closest_distance = Vector3::new(origin.x, origin.y, origin.z).dot(canonical);
        let closest = Point3::new(
            origin.x - closest_distance * canonical.x,
            origin.y - closest_distance * canonical.y,
            origin.z - closest_distance * canonical.z,
        );
        if !closest.is_finite() || !canonical.is_finite() {
            continue;
        }
        let axis_key = [
            quantize_scalar(canonical.x),
            quantize_scalar(canonical.y),
            quantize_scalar(canonical.z),
        ];
        let point_key = [
            quantize_scalar(closest.x),
            quantize_scalar(closest.y),
            quantize_scalar(closest.z),
        ];
        let lines = grouped.entry(axis_key).or_default();
        let origins = lines.entry(point_key).or_default();
        origins.push((origin, axis));
    }
    let mut solutions = HashMap::new();
    'lines: for lines in grouped.into_values() {
        let mut candidates = Vec::new();
        for (point, origins) in lines {
            let compare_origins =
                |left: &&(FinitePoint3, FeatureDirection3),
                 right: &&(FinitePoint3, FeatureDirection3)| {
                    left.0
                        .x
                        .total_cmp(&right.0.x)
                        .then_with(|| left.0.y.total_cmp(&right.0.y))
                        .then_with(|| left.0.z.total_cmp(&right.0.z))
                };
            let candidate = match direction {
                Some(expected) => origins
                    .iter()
                    .filter(|(_, axis)| expected.dot(axis.get()) >= 1.0 - EPS_HOLE_GEOMETRY)
                    .min_by(compare_origins),
                None => origins.iter().min_by(compare_origins),
            };
            let Some((origin, axis)) = candidate else {
                continue;
            };
            let axis = direction.map_or_else(|| canonical_direction(*axis), |_| *axis);
            candidates.push((point, *origin, axis));
        }
        candidates.sort_unstable_by_key(|(left, _, _)| *left);
        let mut candidate_loci = Vec::new();
        for ([x, y, z], ..) in &candidates {
            let (Some(x), Some(y), Some(z)) = (
                x.coordinate(QUANTUM),
                y.coordinate(QUANTUM),
                z.coordinate(QUANTUM),
            ) else {
                continue 'lines;
            };
            candidate_loci.push(Point3::new(x, y, z));
        }
        if candidates.len() < marker_loci.len() {
            if !has_unique_marker_loci_subset(ctx, marker_loci, &candidate_loci)? {
                continue;
            }
            if retain_bore_solution(&candidates, 0..candidates.len(), &mut solutions) {
                return Ok(None);
            }
            continue;
        }
        let mut subsets = HashSet::new();
        if (BoreSubsetSearch {
            ctx,
            marker_loci,
            candidate_loci: &candidate_loci,
            reverse: false,
        })
        .collect(0, &mut Vec::new(), &mut HashSet::new(), &mut subsets)?
        {
            return Ok(None);
        }
        for subset in subsets {
            if retain_bore_solution(&candidates, subset, &mut solutions) {
                return Ok(None);
            }
        }
    }
    let mut solutions = solutions.into_values();
    Ok(match (solutions.next(), solutions.next()) {
        (Some(solution), None) => Some(solution),
        _ => None,
    })
}

fn retain_bore_solution(
    candidates: &[([GridCoordinate; 3], FinitePoint3, FeatureDirection3)],
    indices: impl IntoIterator<Item = usize>,
    solutions: &mut HashMap<Vec<[GridCoordinate; 6]>, Vec<HolePlacement>>,
) -> bool {
    let quantize_scalar = |value: f64| GridCoordinate::new(value, EPS_HOLE_POSITION);
    let mut placements = Vec::new();
    let mut key = Vec::new();
    for index in indices {
        let (_, origin, axis) = candidates[index];
        placements.push(HolePlacement::Axis { origin, axis });
        key.push([
            quantize_scalar(origin.x),
            quantize_scalar(origin.y),
            quantize_scalar(origin.z),
            quantize_scalar(axis.x),
            quantize_scalar(axis.y),
            quantize_scalar(axis.z),
        ]);
    }
    solutions.insert(key, placements);
    solutions.len() > 1
}

/// The sign that moves `axis` into the canonical hemisphere: the sign of its
/// first component whose magnitude exceeds the exact-geometry tolerance, or
/// one when no component does.
fn canonical_sign(axis: Vector3) -> f64 {
    [axis.x, axis.y, axis.z]
        .into_iter()
        .find(|component| component.abs() > EPS_HOLE_EXACT_GEOMETRY)
        .map_or(1.0, f64::signum)
}

fn canonical_axis(axis: Vector3) -> Vector3 {
    let sign = canonical_sign(axis);
    Vector3::new(axis.x * sign, axis.y * sign, axis.z * sign)
}

/// The admitted form of [`canonical_axis`]. Multiplying a finite component by
/// one or minus one is exact, so the components equal the raw form bit for bit.
fn canonical_direction(axis: FeatureDirection3) -> FeatureDirection3 {
    if canonical_sign(axis.get()) < 0.0 {
        axis.reversed()
    } else {
        axis
    }
}

struct BoreSubsetSearch<'a, 'root> {
    ctx: &'a DecodeContext<'root>,
    marker_loci: &'a [Point2],
    candidate_loci: &'a [Point3],
    reverse: bool,
}

impl BoreSubsetSearch<'_, '_> {
    fn collect(
        &self,
        index: usize,
        assigned: &mut Vec<usize>,
        used: &mut HashSet<usize>,
        subsets: &mut HashSet<Vec<usize>>,
    ) -> Result<bool, CodecError> {
        const OPERATION: &str = "search SLDPRT congruent bore subsets";
        let _depth = self.ctx.enter_nested(OPERATION)?;
        let (count, choices) = if self.reverse {
            (self.candidate_loci.len(), self.marker_loci.len())
        } else {
            (self.marker_loci.len(), self.candidate_loci.len())
        };
        if index == count {
            let mut subset = assigned.clone();
            subset.sort_unstable_by(Ord::cmp);
            subsets.insert(subset);
            return Ok(subsets.len() > 1);
        }
        for choice in 0..choices {
            if used.contains(&choice) {
                continue;
            }
            used.insert(choice);
            let valid = assigned
                .iter()
                .copied()
                .enumerate()
                .all(|(previous, previous_choice)| {
                    let (marker, previous_marker, candidate, previous_candidate) = if self.reverse {
                        (choice, previous_choice, index, previous)
                    } else {
                        (index, previous, choice, previous_choice)
                    };
                    let marker_u = self.marker_loci[marker].u - self.marker_loci[previous_marker].u;
                    let marker_v = self.marker_loci[marker].v - self.marker_loci[previous_marker].v;
                    let marker_distance = if self.reverse {
                        Vector3::new(marker_u, marker_v, 0.0).norm()
                    } else {
                        marker_u.hypot(marker_v)
                    };
                    let delta = Vector3::new(
                        self.candidate_loci[candidate].x
                            - self.candidate_loci[previous_candidate].x,
                        self.candidate_loci[candidate].y
                            - self.candidate_loci[previous_candidate].y,
                        self.candidate_loci[candidate].z
                            - self.candidate_loci[previous_candidate].z,
                    );
                    same_dimension_length(marker_distance, delta.norm())
                });
            if valid {
                assigned.push(choice);
                let ambiguous = self.collect(index + 1, assigned, used, subsets)?;
                assigned.pop();
                used.remove(&choice);
                if ambiguous {
                    return Ok(true);
                }
            } else {
                used.remove(&choice);
            }
        }
        Ok(false)
    }
}

fn has_unique_marker_loci_subset(
    ctx: &DecodeContext<'_>,
    marker_loci: &[Point2],
    candidate_loci: &[Point3],
) -> Result<bool, CodecError> {
    if candidate_loci.is_empty() || candidate_loci.len() > marker_loci.len() {
        return Ok(false);
    }
    let mut subsets = HashSet::new();
    (BoreSubsetSearch {
        ctx,
        marker_loci,
        candidate_loci,
        reverse: true,
    })
    .collect(0, &mut Vec::new(), &mut HashSet::new(), &mut subsets)?;
    Ok(subsets.len() == 1)
}

pub(crate) fn feature_object_byte_ranges<'a>(
    histories: &'a [crate::records::FeatureHistory],
    lane: &FeatureInputLane,
) -> HashMap<&'a str, (usize, usize, usize)> {
    let names = FeatureObjectNames::new(&lane.names);
    let mut objects = Vec::new();
    for (input_index, feature) in histories
        .iter()
        .flat_map(|history| &history.features)
        .enumerate()
    {
        let Some(name) = names.of(feature) else {
            continue;
        };
        objects.push((name.offset, input_index, feature));
    }
    objects.sort_unstable_by(
        |(left_offset, left_index, _), (right_offset, right_index, _)| {
            (*left_offset, *left_index).cmp(&(*right_offset, *right_index))
        },
    );
    let mut ranges = HashMap::new();
    for (index, (offset, _, feature)) in objects.iter().enumerate() {
        let Some(start) = usize::try_from(*offset).ok() else {
            continue;
        };
        let context_start = index
            .checked_sub(1)
            .and_then(|index| objects.get(index))
            .and_then(|(offset, _, _)| usize::try_from(*offset).ok())
            .unwrap_or(0);
        let end = objects
            .get(index + 1)
            .and_then(|(offset, _, _)| usize::try_from(*offset).ok())
            .unwrap_or(lane.native_payload.len());
        ranges.insert(feature.id.as_str(), (context_start, start, end));
    }
    ranges
}

fn hole_temporary_axis(payload: &[u8], start: usize, end: usize) -> Option<(Point3, Vector3)> {
    const DECLARATION: &[u8] = b"\xff\xff\x01\x00\x0f\x00moTempAxisRef_w";
    const HANDLE_PAIR: &[u8] = b"\xc7\xcf\xff\xff\xc7\xcf\xff\xff";
    const NATIVE_TO_IR: f64 = 1000.0;

    let last_declaration = end.checked_sub(364)?;
    let mut axes = (start..=last_declaration).filter_map(|declaration| {
        if payload.get(declaration..declaration + DECLARATION.len()) != Some(DECLARATION)
            || payload.get(declaration + 267..declaration + 275) != Some(HANDLE_PAIR)
            || payload.get(declaration + 275..declaration + 279) != Some(&[0; 4])
            || View::u32_le_at(payload, declaration + 279).is_none_or(|address| address == 0)
            || payload.get(declaration + 283..declaration + 299) != Some(&[0; 16])
        {
            return None;
        }
        let scalar = |index: usize| {
            let offset = declaration + 299 + index * 8;
            let value = View::f64_le_at(payload, offset)?;
            value.is_finite().then_some(value)
        };
        let depth = scalar(0)?;
        let origin = Point3::new(
            scalar(1)? * NATIVE_TO_IR,
            scalar(2)? * NATIVE_TO_IR,
            scalar(3)? * NATIVE_TO_IR,
        );
        let direction = Vector3::new(scalar(4)?, scalar(5)?, scalar(6)?);
        let norm = direction.norm();
        let record_end = declaration + 355;
        let next_record = (record_end..=record_end + 24).find(|offset| {
            payload.get(record_end..*offset).is_some_and(|padding| {
                padding.iter().all(|byte| *byte == 0)
                    && (payload.get(*offset..*offset + 4) == Some(CLASS_MARKER)
                        || View::u16_le_at(payload, *offset).is_some_and(is_class_token))
            })
        })?;
        (depth > 0.0 && (norm - 1.0).abs() <= EPS_HOLE_GEOMETRY && next_record < end).then_some((
            origin,
            Vector3::new(direction.x / norm, direction.y / norm, direction.z / norm),
        ))
    });
    let axis = axes.next()?;
    axes.all(|candidate| candidate == axis).then_some(axis)
}

fn resolved_support_component_frame(
    plane_frames: &HashMap<u32, SketchPlaneFrame>,
    plane_index: &CompactReferencePlaneIndex,
    [context_start, start, end]: [usize; 3],
) -> Option<(Point3, Vector3, Vector3)> {
    let source = plane_index.profile_source(context_start, start, end)?;
    let reference = plane_frames.get(&source)?;
    if reference.u_axis_source != SketchPlaneUAxisSource::ResolvedSupportPlane {
        return None;
    }
    let component = plane_index.profile_model_space_component_frame(context_start, start, end)?;
    coplanar_plane_frames(reference.as_tuple(), component).then_some(component)
}

/// The transform of a feature-input profile's marker pairs. `principal` is
/// whether the binding that gave the sketch its frame is a principal-plane
/// component record (`PlaneBinding::Principal`), so the frame and the
/// coordinate reading come from one decision.
pub(super) fn feature_input_sketch_marker_transform(
    plane_frames: &HashMap<u32, SketchPlaneFrame>,
    plane_index: &CompactReferencePlaneIndex,
    interval: [usize; 3],
    sketch: &Sketch,
    quantum: f64,
    principal: bool,
) -> Option<MarkerTransform> {
    if resolved_support_component_frame(plane_frames, plane_index, interval).is_some() {
        Some(MarkerTransform::identity())
    } else {
        component_sketch_marker_transform(sketch, quantum, principal)
    }
}

/// The principal plane, and its frame, that the principal-plane component
/// records of a profile name (`sldprt.md` §2): the profile's own plane record,
/// which decides over the reference of the preceding object and the lane
/// default. A profile whose own object holds a declared or component source
/// record keeps that source, unless the source is the declared Front plane
/// (feature number 2 or 3); a custom component frame from the preceding object
/// on keeps its frame.
pub(super) fn principal_profile_frame(
    plane_frames: &HashMap<u32, SketchPlaneFrame>,
    plane_index: &CompactReferencePlaneIndex,
    context_start: usize,
    start: usize,
    end: usize,
) -> Option<(
    (Point3, Vector3, Vector3),
    cadmpeg_ir::features::PrincipalPlane,
)> {
    let plane = plane_index.principal_profile_plane(start, end)?;
    if plane_index.has_component_frame(context_start.min(start), end) {
        return None;
    }
    let declared_front = || {
        let Some(source) = plane_index.profile_source(context_start, start, end) else {
            return false;
        };
        plane_index.profile_declared_source(context_start, start, end) == Some(source)
            && plane_frames.get(&source).is_some_and(|reference| {
                reference.u_axis_source == SketchPlaneUAxisSource::Native
                    && reference.as_tuple()
                        == super::compact_reference_planes::principal_sketch_frame(
                            cadmpeg_ir::features::PrincipalPlane::Front,
                        )
            })
    };
    (plane_index.reference_source(start, end).is_none() || declared_front()).then(|| {
        (
            super::compact_reference_planes::principal_sketch_frame(plane),
            plane,
        )
    })
}

#[cfg(test)]
pub(super) fn feature_input_sketch_frame(
    payload: &[u8],
    plane_frames: &HashMap<u32, SketchPlaneFrame>,
    plane_index: &CompactReferencePlaneIndex,
    context_start: usize,
    start: usize,
    end: usize,
) -> Option<(Point3, Vector3, Vector3)> {
    feature_input_sketch_frame_with_cache(
        None,
        payload,
        plane_frames,
        plane_index,
        context_start,
        start,
        end,
    )
}

fn feature_input_sketch_frame_with_cache(
    cached_lane: Option<&super::lane_cache::CachedLane<'_>>,
    payload: &[u8],
    plane_frames: &HashMap<u32, SketchPlaneFrame>,
    plane_index: &CompactReferencePlaneIndex,
    context_start: usize,
    start: usize,
    end: usize,
) -> Option<(Point3, Vector3, Vector3)> {
    feature_input_support_frame_with_cache(
        cached_lane,
        payload,
        plane_frames,
        plane_index,
        context_start,
        start,
        end,
    )
    .map(|support| support.frame)
}

/// The support frame of a feature-input profile, and the route that gave it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct SupportFrame {
    pub(super) frame: (Point3, Vector3, Vector3),
    /// How the frame was chosen (open item DI-73).
    pub(super) binding: PlaneBinding,
}

impl SupportFrame {
    fn stored(frame: (Point3, Vector3, Vector3)) -> Self {
        Self {
            frame,
            binding: PlaneBinding::Stored,
        }
    }
}

/// The support frame of a sketch or hole-position profile: the plane that a
/// principal-plane component record of the profile's own object names
/// (`principal_profile_frame`), otherwise [`reference_support_frame`].
#[cfg(test)]
pub(super) fn feature_input_support_frame(
    payload: &[u8],
    plane_frames: &HashMap<u32, SketchPlaneFrame>,
    plane_index: &CompactReferencePlaneIndex,
    context_start: usize,
    start: usize,
    end: usize,
) -> Option<SupportFrame> {
    feature_input_support_frame_with_cache(
        None,
        payload,
        plane_frames,
        plane_index,
        context_start,
        start,
        end,
    )
}

pub(super) fn feature_input_support_frame_with_cache(
    cached_lane: Option<&super::lane_cache::CachedLane<'_>>,
    payload: &[u8],
    plane_frames: &HashMap<u32, SketchPlaneFrame>,
    plane_index: &CompactReferencePlaneIndex,
    context_start: usize,
    start: usize,
    end: usize,
) -> Option<SupportFrame> {
    if let Some((frame, plane)) =
        principal_profile_frame(plane_frames, plane_index, context_start, start, end)
    {
        return Some(SupportFrame {
            frame,
            binding: PlaneBinding::Principal(plane),
        });
    }
    reference_support_frame_with_cache(
        cached_lane,
        payload,
        plane_frames,
        plane_index,
        context_start,
        start,
        end,
    )
}

/// The support frame that a profile's plane reference, component frame
/// records or explicit frame give, without its principal-plane component
/// records. A sketch block definition takes this frame.
#[cfg(test)]
pub(super) fn reference_support_frame(
    payload: &[u8],
    plane_frames: &HashMap<u32, SketchPlaneFrame>,
    plane_index: &CompactReferencePlaneIndex,
    context_start: usize,
    start: usize,
    end: usize,
) -> Option<SupportFrame> {
    reference_support_frame_with_cache(
        None,
        payload,
        plane_frames,
        plane_index,
        context_start,
        start,
        end,
    )
}

pub(super) fn reference_support_frame_with_cache(
    cached_lane: Option<&super::lane_cache::CachedLane<'_>>,
    payload: &[u8],
    plane_frames: &HashMap<u32, SketchPlaneFrame>,
    plane_index: &CompactReferencePlaneIndex,
    context_start: usize,
    start: usize,
    end: usize,
) -> Option<SupportFrame> {
    if let Some(frame) =
        resolved_support_component_frame(plane_frames, plane_index, [context_start, start, end])
    {
        return Some(SupportFrame::stored(frame));
    }
    let reference = plane_index
        .profile_source_route(context_start, start, end)
        .and_then(|(source, route)| {
            plane_frames.get(&source).copied().map(|reference| {
                if source == 2
                    && reference.u_axis_source == SketchPlaneUAxisSource::Native
                    && reference.as_tuple()
                        == super::compact_reference_planes::principal_sketch_frame(
                            cadmpeg_ir::features::PrincipalPlane::Front,
                        )
                {
                    if let Some(frame) = plane_index.preserved_principal_fallback(start, end) {
                        return (
                            SketchPlaneFrame::from_frame(frame, reference.u_axis_source),
                            PlaneBinding::FrontFallback,
                        );
                    }
                }
                let binding =
                    if reference.principal == Some(cadmpeg_ir::features::PrincipalPlane::Top) {
                        PlaneBinding::TopReference
                    } else if route == SourceRoute::Profile {
                        PlaneBinding::Stored
                    } else {
                        PlaneBinding::Borrowed {
                            own_records: plane_index.holds_plane_record(start, end),
                        }
                    };
                (reference, binding)
            })
        });
    let component = plane_index.profile_component_frame(context_start, start, end);
    let explicit = || -> Option<(Point3, Vector3, Vector3)> {
        let (origin, normal, u_axis) = if let Some(cached) = cached_lane {
            cached.explicit_frame(start, end)?
        } else {
            let object = payload.get(start..end)?;
            let Ok(Some(frame)) = explicit_reference_plane_frame(object) else {
                return None;
            };
            frame
        };
        let finite_zero = |value: f64| {
            if value.abs() <= EPS_HOLE_EXACT_GEOMETRY {
                0.0
            } else {
                value
            }
        };
        Some((
            Point3::new(
                finite_zero(origin.x),
                finite_zero(origin.y),
                finite_zero(origin.z),
            ),
            Vector3::new(
                finite_zero(normal.x),
                finite_zero(normal.y),
                finite_zero(normal.z),
            ),
            Vector3::new(
                finite_zero(u_axis.x),
                finite_zero(u_axis.y),
                finite_zero(u_axis.z),
            ),
        ))
    };
    match reference {
        Some((reference, binding)) => {
            let component = component
                .filter(|component| coplanar_plane_frames(reference.as_tuple(), *component));
            if reference.u_axis_source == SketchPlaneUAxisSource::ConstructedMidPlane {
                match component {
                    Some(component) => Some(SupportFrame::stored(component)),
                    None => explicit()
                        .filter(|frame| coplanar_plane_frames(reference.as_tuple(), *frame))
                        .map(SupportFrame::stored),
                }
            } else {
                Some(component.map_or(
                    SupportFrame {
                        frame: reference.as_tuple(),
                        binding,
                    },
                    SupportFrame::stored,
                ))
            }
        }
        None => component.or_else(explicit).map(SupportFrame::stored),
    }
}

pub(crate) fn coplanar_plane_frames(
    reference: (Point3, Vector3, Vector3),
    candidate: (Point3, Vector3, Vector3),
) -> bool {
    let reference_normal_length = reference.1.norm();
    let candidate_normal_length = candidate.1.norm();
    if !reference_normal_length.is_finite()
        || !candidate_normal_length.is_finite()
        || reference_normal_length <= f64::EPSILON
        || candidate_normal_length <= f64::EPSILON
    {
        return false;
    }
    let normal_alignment = (reference.1.x * candidate.1.x
        + reference.1.y * candidate.1.y
        + reference.1.z * candidate.1.z)
        / (reference_normal_length * candidate_normal_length);
    if (normal_alignment.abs() - 1.0).abs() > EPS_HOLE_POSITION {
        return false;
    }
    let displacement = Vector3::new(
        candidate.0.x - reference.0.x,
        candidate.0.y - reference.0.y,
        candidate.0.z - reference.0.z,
    );
    let normal_distance = (displacement.x * reference.1.x
        + displacement.y * reference.1.y
        + displacement.z * reference.1.z)
        / reference_normal_length;
    let scale = reference
        .0
        .x
        .abs()
        .max(reference.0.y.abs())
        .max(reference.0.z.abs())
        .max(candidate.0.x.abs())
        .max(candidate.0.y.abs())
        .max(candidate.0.z.abs())
        .max(1.0);
    normal_distance.abs() <= EPS_HOLE_POSITION * scale
}

pub(super) fn sketch_feature_frames_with_cache(
    cache: Option<&super::lane_cache::LaneScanCache<'_>>,
    shared_plane_frames: Option<&HashMap<usize, HashMap<u32, SketchPlaneFrame>>>,
    features: &[cadmpeg_ir::features::Feature],
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) -> HashMap<String, SupportFrame> {
    let mut candidates = HashMap::<String, Option<SupportFrame>>::new();
    for lane in lanes {
        let cached = cache.and_then(|cache| cache.get(lane));
        let owned_ranges;
        let ranges = if let Some(cached) = cached {
            cached.feature_ranges()
        } else {
            owned_ranges = feature_object_byte_ranges(histories, lane);
            &owned_ranges
        };
        let owned_plane_frames;
        let plane_frames = if let Some(frames) =
            shared_plane_frames.and_then(|map| map.get(&std::ptr::from_ref(lane).addr()))
        {
            frames
        } else {
            owned_plane_frames = lane_sketch_plane_frames(features, histories, lane);
            &owned_plane_frames
        };
        let owned_plane_index;
        let plane_index = if let Some(cached) = cached {
            cached.plane_index()
        } else {
            owned_plane_index = CompactReferencePlaneIndex::new(&lane.native_payload);
            &owned_plane_index
        };
        for feature in histories
            .iter()
            .flat_map(|history| &history.features)
            .filter(|feature| feature.xml_tag == "Sketch")
        {
            let Some(&(context_start, start, end)) = ranges.get(feature.id.as_str()) else {
                continue;
            };
            let Some(frame) = feature_input_support_frame_with_cache(
                cached,
                &lane.native_payload,
                plane_frames,
                plane_index,
                context_start,
                start,
                end,
            ) else {
                continue;
            };
            if let Some(candidate) = candidates.get_mut(feature.id.as_str()) {
                if candidate.as_ref().is_some_and(|current| {
                    reference_plane_frame_key(&current.frame)
                        != reference_plane_frame_key(&frame.frame)
                }) {
                    *candidate = None;
                }
            } else {
                candidates.insert(feature.id.clone(), Some(frame));
            }
        }
    }
    let mut unique = HashMap::new();
    for (feature, frame) in candidates {
        if let Some(frame) = frame {
            unique.insert(feature, frame);
        }
    }
    unique
}

fn compact_position_relations(
    lane: &FeatureInputLane,
    feature: &str,
) -> Vec<(FeatureInputRelationFamily, u16, u16, f64)> {
    let mut scalars = HashMap::new();
    for scalar in &lane.scalars {
        scalars.insert(scalar.id.as_str(), scalar);
    }
    let mut result = Vec::new();
    for relation in &lane.relation_instances {
        if relation.feature_ref != feature {
            continue;
        }
        let [first, second] = relation.operands.as_slice() else {
            continue;
        };
        if first.kind != FeatureInputOperandKind::Native(NativeOperandTag::TAG_8152)
            || second.kind != FeatureInputOperandKind::Native(NativeOperandTag::TAG_8152)
        {
            continue;
        }
        let Some(scalar) = relation
            .parameter_scalar_ref()
            .and_then(|id| scalars.get(id))
        else {
            continue;
        };
        if !(scalar.role == FeatureInputScalarRole::Driving && scalar.value.get() >= 0.0) {
            continue;
        }
        result.push((
            relation.family,
            first.entity_index,
            second.entity_index,
            scalar.value.get() * 1000.0,
        ));
    }
    result
}

fn constrained_bore_axes(
    ctx: &DecodeContext<'_>,
    (origin, normal, u_axis): (Point3, Vector3, Vector3),
    radius: f64,
    surfaces: &[Surface],
    relations: &[(FeatureInputRelationFamily, u16, u16, f64)],
) -> Result<Option<Vec<HolePlacement>>, CodecError> {
    const QUANTUM: f64 = EPS_HOLE_POSITION;
    let v_axis = normal.cross(u_axis);
    let radius_tolerance = (radius.abs() * EPS_HOLE_GEOMETRY).max(EPS_HOLE_GEOMETRY);
    let mut axes = Vec::new();
    for surface in surfaces {
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) =
            surface.geometry
        else {
            continue;
        };
        let axis = *cylinder_surface.frame().axis().as_raw();
        let candidate_radius = cylinder_surface.radius().get();
        if !((candidate_radius - radius).abs() <= radius_tolerance
            && axis.dot(normal).abs() >= 1.0 - EPS_HOLE_GEOMETRY)
        {
            continue;
        }
        let candidate = cylinder_surface.origin().get();
        let delta = Vector3::new(
            candidate.x - origin.x,
            candidate.y - origin.y,
            candidate.z - origin.z,
        );
        axes.push(quantize(
            Point2::new(delta.dot(u_axis), delta.dot(v_axis)),
            QUANTUM,
        ));
    }
    axes.sort_unstable_by(Ord::cmp);
    axes.dedup();
    if axes.is_empty() {
        return Ok(None);
    }
    let mut loci = Vec::new();
    loci.push(Point2::new(0.0, 0.0));
    let mut bore_loci = HashSet::new();
    for point in axes {
        let Some(point) = point.point(QUANTUM) else {
            return Ok(None);
        };
        let index = if let Some(index) = loci.iter().position(|candidate| *candidate == point) {
            index
        } else {
            loci.push(point);
            loci.len() - 1
        };
        bore_loci.insert(index);
    }
    let Some(indices) = compact_position_loci(ctx, &loci, &bore_loci, relations)? else {
        return Ok(None);
    };
    let mut placements = Vec::new();
    for index in indices {
        let point = loci[index];
        let (Some(origin), Some(axis)) = (
            FinitePoint3::new(Point3::new(
                origin.x + point.u * u_axis.x + point.v * v_axis.x,
                origin.y + point.u * u_axis.y + point.v * v_axis.y,
                origin.z + point.u * u_axis.z + point.v * v_axis.z,
            )),
            FeatureDirection3::new(normal),
        ) else {
            return Ok(None);
        };
        placements.push(HolePlacement::Axis { origin, axis });
    }
    Ok(Some(placements))
}

fn compact_position_loci(
    ctx: &DecodeContext<'_>,
    loci: &[Point2],
    placement_loci: &HashSet<usize>,
    relations: &[(FeatureInputRelationFamily, u16, u16, f64)],
) -> Result<Option<Vec<usize>>, CodecError> {
    let mut nodes = Vec::new();
    for (_, first, second, _) in relations {
        nodes.extend([*first, *second]);
    }
    nodes.sort_unstable_by(Ord::cmp);
    nodes.dedup();
    if nodes.is_empty() || nodes.len() > loci.len() {
        return Ok(None);
    }
    let mut solutions = HashSet::new();
    for swap_axes in [false, true] {
        CompactPositionSearch {
            ctx,
            nodes: &nodes,
            loci,
            relations,
            placement_loci,
            swap_axes,
        }
        .assign(0, &mut HashMap::new(), &mut HashSet::new(), &mut solutions)?;
    }
    let mut solutions = solutions.into_iter();
    Ok(match (solutions.next(), solutions.next()) {
        (Some(solution), None) => Some(solution),
        _ => None,
    })
}

struct CompactPositionSearch<'a, 'root> {
    ctx: &'a DecodeContext<'root>,
    nodes: &'a [u16],
    loci: &'a [Point2],
    relations: &'a [(FeatureInputRelationFamily, u16, u16, f64)],
    placement_loci: &'a HashSet<usize>,
    swap_axes: bool,
}

impl CompactPositionSearch<'_, '_> {
    fn assign(
        &self,
        node_index: usize,
        assigned: &mut HashMap<u16, usize>,
        used: &mut HashSet<usize>,
        solutions: &mut HashSet<Vec<usize>>,
    ) -> Result<(), CodecError> {
        const OPERATION: &str = "search SLDPRT compact position assignments";
        let _depth = self.ctx.enter_nested(OPERATION)?;
        if solutions.len() > 1 {
            return Ok(());
        }
        if node_index == self.nodes.len() {
            let mut solution = Vec::new();
            for index in used.iter().copied() {
                if self.placement_loci.contains(&index) {
                    solution.push(index);
                }
            }
            if solution.is_empty() {
                return Ok(());
            }
            solution.sort_unstable_by(Ord::cmp);
            solutions.insert(solution);
            return Ok(());
        }
        let node = self.nodes[node_index];
        for locus_index in 0..self.loci.len() {
            if used.contains(&locus_index) {
                continue;
            }
            used.insert(locus_index);
            assigned.insert(node, locus_index);
            let valid = self
                .relations
                .iter()
                .all(|(family, first, second, distance)| {
                    let (Some(&first), Some(&second)) = (assigned.get(first), assigned.get(second))
                    else {
                        return true;
                    };
                    let first = self.loci[first];
                    let second = self.loci[second];
                    let measured = match family {
                        FeatureInputRelationFamily::PointPointDistance => {
                            (second.u - first.u).hypot(second.v - first.v)
                        }
                        FeatureInputRelationFamily::PointPointHorizontalDistance => {
                            if self.swap_axes {
                                (second.v - first.v).abs()
                            } else {
                                (second.u - first.u).abs()
                            }
                        }
                        FeatureInputRelationFamily::PointPointVerticalDistance => {
                            if self.swap_axes {
                                (second.u - first.u).abs()
                            } else {
                                (second.v - first.v).abs()
                            }
                        }
                        _ => return false,
                    };
                    same_dimension_length(measured, *distance)
                });
            if valid {
                self.assign(node_index + 1, assigned, used, solutions)?;
            }
            assigned.remove(&node);
            used.remove(&locus_index);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
