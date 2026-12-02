//! Hole construction, bore topology and hole axis projection.

use super::compact_reference_planes::{CompactReferencePlaneIndex, PlaneBinding, SourceRoute};
use super::curves::{lane_sketch_plane_frames, SketchPlaneFrame, SketchPlaneUAxisSource};
use super::grid::GridCoordinate;
use super::hole_profile::{
    drawn_hole, hole_sketch_construction, is_hole_profile_construction, DrawnHole, HoleHead,
    HoleProfile, HoleTip, Shown,
};
use super::reference_geometry::{explicit_reference_plane_frame, reference_plane_frame_key};
use super::scalars::{feature_object_name, FeatureObjectNames};
use super::transforms::{component_sketch_marker_transform, MarkerTransform};
use crate::classification::{classify, FeatureClass};
use crate::design_read::nodes::{Node, Role};
use crate::design_read::sketches::{
    Sketch, SketchEntity, SketchGeometry, SketchGeometryDefinition,
};
use crate::records::FeatureInputLane;
use cadmpeg_core::decode::View;
use cadmpeg_ir::features::geometry::{FeatureDirection3, FinitePoint3};
use cadmpeg_ir::geometry::analytic::CylinderSurface;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::SlopeAngle;
use cadmpeg_ir::sketches::{SketchEntityId, SketchId};
use cadmpeg_ir::topology::Face;
use cadmpeg_ir::units::FinitePoint2;
use std::collections::{HashMap, HashSet};

const EPS_HOLE_POSITION: f64 = 1.0e-8;
const EPS_HOLE_GEOMETRY: f64 = 1.0e-9;
const EPS_HOLE_EXACT_GEOMETRY: f64 = 1.0e-12;

use crate::records::FeatureSource;
use crate::records::ObjectId;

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
) {
    for history in histories {
        let profiles = hole_profiles(history, lanes)
            .into_iter()
            .map(|(hole, profile)| (hole, hole_profile_source(profile)))
            .collect::<Vec<_>>();
        for (hole, profile) in profiles {
            history.features[hole].properties.insert(
                cadmpeg_core::nonblank_literal!("DissectableChildren"),
                profile,
            );
        }
    }
}

/// The profile sketch of each hole of `history` that lists no children, by
/// the hole's index.
pub(crate) fn hole_profiles<'a>(
    history: &'a crate::records::FeatureHistory,
    lanes: &[FeatureInputLane],
) -> Vec<(usize, &'a crate::records::Feature)> {
    let mut found = Vec::new();
    for (feature_index, feature) in history.features.iter().enumerate() {
        if classify(feature) != Some(FeatureClass::Hole)
            || feature.properties.contains_key("DissectableChildren")
        {
            continue;
        }
        let profile =
            if let Some(profile) = hole_profile_from_position_source(feature, history, lanes) {
                Some(profile)
            } else {
                hole_profile_from_child_order(feature, history)
            };
        found.extend(profile.map(|(profile, rank)| (feature_index, profile, rank)));
    }
    let mut claimed_profiles = claimed_hole_profiles(&history.features);
    let mut profile_claim_ranks = HashMap::<&str, (u8, usize)>::new();
    for (_, profile, rank) in &found {
        let entry = profile_claim_ranks
            .entry(profile.id.as_str())
            .or_insert((0, 0));
        match rank.cmp(&entry.0) {
            std::cmp::Ordering::Greater => *entry = (*rank, 1),
            std::cmp::Ordering::Equal => entry.1 += 1,
            std::cmp::Ordering::Less => {}
        }
    }
    let claims = |claimed: &HashSet<String>, profile: &crate::records::Feature| {
        claimed.contains(&hole_profile_source(profile))
    };
    let mut profiles = found
        .iter()
        .filter(|(_, profile, rank)| {
            !claims(&claimed_profiles, profile)
                && profile_claim_ranks.get(profile.id.as_str()) == Some(&(*rank, 1))
        })
        .map(|(hole, profile, _)| (*hole, *profile))
        .collect::<Vec<_>>();
    claimed_profiles.extend(
        profiles
            .iter()
            .map(|(_, profile)| hole_profile_source(profile)),
    );
    let mut interval = Vec::new();
    for (feature_index, feature) in history.features.iter().enumerate() {
        if classify(feature) != Some(FeatureClass::Hole)
            || feature.properties.contains_key("DissectableChildren")
            || profiles.iter().any(|(hole, _)| *hole == feature_index)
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
            if claims(&claimed_profiles, candidate)
                || !candidate
                    .source_value()
                    .is_some_and(|candidate| source < candidate && candidate < upper)
                || classify(candidate) != Some(FeatureClass::Sketch)
                || !is_hole_profile_construction(candidate)
            {
                continue;
            }
            if first.is_some() {
                ambiguous = true;
                break;
            }
            first = Some(candidate);
        }
        if let (Some(profile), false) = (first, ambiguous) {
            interval.push((feature_index, profile));
        }
    }
    let mut interval_claim_counts = HashMap::<&str, usize>::new();
    for (_, profile) in &interval {
        *interval_claim_counts
            .entry(profile.id.as_str())
            .or_insert(0) += 1;
    }
    profiles.extend(
        interval
            .iter()
            .filter(|(_, profile)| interval_claim_counts.get(profile.id.as_str()) == Some(&1)),
    );
    profiles
}

fn hole_profile_source(profile: &crate::records::Feature) -> String {
    match profile.source_id {
        Some(FeatureSource::Reserved) => "-1".to_owned(),
        Some(FeatureSource::Id(source)) => source.value().to_string(),
        None => profile.id.clone(),
    }
}

fn claimed_hole_profiles(features: &[crate::records::Feature]) -> HashSet<String> {
    features
        .iter()
        .filter_map(|feature| feature.properties.get("DissectableChildren"))
        .flat_map(|children| children.split(','))
        .map(str::trim)
        .filter(|child| !child.is_empty())
        .map(str::to_owned)
        .collect()
}

fn hole_profile_from_position_source<'a>(
    feature: &crate::records::Feature,
    history: &'a crate::records::FeatureHistory,
    lanes: &[FeatureInputLane],
) -> Option<(&'a crate::records::Feature, u8)> {
    let mut sources = lanes
        .iter()
        .filter_map(|lane| hole_position_sketch_source(feature, lane));
    let source = sources.next()?;
    if sources.any(|candidate| candidate != source) {
        return None;
    }
    let unique_position = || {
        let mut positions = history.features.iter().filter(|candidate| {
            (candidate.source_value() == Some(source) || candidate.ordinal == source)
                && classify(candidate) == Some(FeatureClass::Sketch)
        });
        let position = positions.next()?;
        positions.next().is_none().then_some(position)
    };
    let serialized_successor = || -> Option<(&'a crate::records::Feature, u8)> {
        let position = unique_position()?;
        let mut profile: Option<&crate::records::Feature> = None;
        for lane in lanes {
            if hole_position_sketch_source(feature, lane) != Some(source) {
                continue;
            }
            let names = FeatureObjectNames::new(&lane.names);
            let position_offset = names.of(position).map(|name| name.offset)?;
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
            let successor = successor?;
            if ambiguous
                || classify(successor) != Some(FeatureClass::Sketch)
                || !is_hole_profile_construction(successor)
            {
                return None;
            }
            if profile.is_some_and(|profile| profile.id != successor.id) {
                return None;
            }
            if profile.is_none() {
                profile = Some(successor);
            }
        }
        profile.map(|profile| (profile, 4))
    };
    if let Some(profile) = serialized_successor() {
        return Some(profile);
    }
    let adjacent_sources = [source.checked_sub(1), source.checked_add(1)];
    let mut first = None;
    let mut ambiguous = false;
    for candidate in &history.features {
        if !candidate
            .source_value()
            .is_some_and(|source| adjacent_sources.contains(&Some(source)))
            || classify(candidate) != Some(FeatureClass::Sketch)
            || !is_hole_profile_construction(candidate)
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
            return Some((profile, 3));
        }
    }
    let hole_source = feature.source_value()?;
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
            || !is_hole_profile_construction(candidate)
        {
            continue;
        }
        if bounded.is_some() {
            return None;
        }
        bounded = Some(candidate);
    }
    if let Some(profile) = bounded {
        return Some((profile, 2));
    }
    let position = unique_position()?;
    let adjacent_ordinals = [
        position.ordinal.checked_sub(1),
        position.ordinal.checked_add(1),
    ];
    let mut first = None;
    for candidate in &history.features {
        if !adjacent_ordinals.contains(&Some(candidate.ordinal))
            || candidate.id == position.id
            || classify(candidate) != Some(FeatureClass::Sketch)
            || !is_hole_profile_construction(candidate)
        {
            continue;
        }
        if first.is_some() {
            return None;
        }
        first = Some(candidate);
    }
    first.map(|profile| (profile, 1))
}

fn hole_profile_from_child_order<'a>(
    feature: &crate::records::Feature,
    history: &'a crate::records::FeatureHistory,
) -> Option<(&'a crate::records::Feature, u8)> {
    let (Some(first_ordinal), Some(second_ordinal)) = (
        feature.ordinal.checked_add(1),
        feature.ordinal.checked_add(2),
    ) else {
        return None;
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
        return None;
    };
    let children = [first_child, second_child];
    if children
        .iter()
        .any(|child| classify(child) != Some(FeatureClass::Sketch))
    {
        return None;
    }
    let mut first = None;
    for child in children {
        if !is_hole_profile_construction(child) {
            continue;
        }
        if first.is_some() {
            return None;
        }
        first = Some(child);
    }
    first.map(|profile| (profile, 1))
}

pub(crate) fn enrich_history_cosmetic_thread_diameters(
    histories: &mut [crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) {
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
                    let Some(value) = threaded_hole_major_diameter(
                        producer,
                        &features_by_source,
                        &history.features,
                    ) else {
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
}

fn threaded_hole_major_diameter(
    feature: &crate::records::Feature,
    features_by_source: &HashMap<FeatureSource, &crate::records::Feature>,
    history_features: &[crate::records::Feature],
) -> Option<f64> {
    if classify(feature) != Some(FeatureClass::Hole)
        || [
            "CounterboreDiameter",
            "CounterboreDepth",
            "CountersinkDiameter",
            "CountersinkAngle",
        ]
        .iter()
        .any(|name| feature.parameters.contains_key(*name))
    {
        return None;
    }
    let profile = feature
        .properties
        .get("DissectableChildren")
        .and_then(|children| {
            let mut found = None;
            for child in children
                .split(',')
                .map(str::trim)
                .filter(|child| !child.is_empty())
            {
                let record = FeatureSource::try_from(child)
                    .ok()
                    .and_then(|source| features_by_source.get(&source).copied())
                    .or_else(|| {
                        let mut matches = history_features
                            .iter()
                            .filter(|feature| feature.id == child);
                        let record = matches.next()?;
                        matches.next().is_none().then_some(record)
                    });
                let Some(profile) = record
                    .filter(|record| classify(record) == Some(FeatureClass::Sketch))
                    .and_then(hole_sketch_construction)
                else {
                    continue;
                };
                if found.is_some() {
                    return None;
                }
                found = Some(profile);
            }
            found
        });
    let length = |name: &str| {
        feature
            .parameters
            .get(name)
            .and_then(|value| crate::history::literals::parse_positive_length_mm(value))
    };
    let bore = length("Diameter").or_else(|| profile.as_ref().map(|profile| profile.diameter))?;
    let drill = feature
        .parameters
        .get("DrillPointAngle")
        .and_then(|value| crate::history::literals::parse_bounded_angle_rad(value));
    let explicit = length("ThreadMajorDiameter")
        .zip(length("ThreadDepth"))
        .zip(drill)
        .map(|((major, _), _)| major);
    let major = explicit.or_else(|| {
        if drill.is_some() {
            return None;
        }
        let profile = profile.as_ref()?;
        if !matches!(profile.tip, Some(HoleTip::Point(_))) {
            return None;
        }
        profile.thread.map(|(major, _)| major)
    })?;
    if major.get() <= bore.get()
        || profile
            .as_ref()
            .and_then(|profile| profile.exit)
            .is_some_and(|(diameter, _)| diameter.get() <= bore.get())
    {
        return None;
    }
    Some(major.get())
}

#[cfg(test)]
mod thread_diameter_tests {
    use super::threaded_hole_major_diameter;
    use crate::records::{Feature, FeatureContent, FeatureSource};
    use std::collections::HashMap;

    #[test]
    fn a_thread_major_diameter_requires_a_valid_thread_and_bore() {
        let mut hole: Feature = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
            "id": "hole", "parent": "history", "ordinal": 0,
            "name": "Hole", "kind": "Hole", "xml_tag": "Hole",
            "parameters": {"Diameter": "5mm", "ThreadMajorDiameter": "6mm",
                "ThreadDepth": "10mm", "DrillPointAngle": "118deg"}
        }))
        .unwrap();
        let diameter = |hole: &Feature| threaded_hole_major_diameter(hole, &HashMap::new(), &[]);
        assert_eq!(diameter(&hole), Some(6.0));
        hole.parameters
            .insert(cadmpeg_core::nonblank_literal!("Diameter"), "6mm".into());
        assert_eq!(diameter(&hole), None);
        hole.parameters
            .insert(cadmpeg_core::nonblank_literal!("Diameter"), "5mm".into());
        hole.parameters.remove("ThreadDepth");
        assert_eq!(diameter(&hole), None);
        hole.parameters.insert(
            cadmpeg_core::nonblank_literal!("ThreadDepth"),
            "10mm".into(),
        );
        hole.parameters.insert(
            cadmpeg_core::nonblank_literal!("CounterboreDepth"),
            "2mm".into(),
        );
        assert_eq!(diameter(&hole), None);
    }

    #[test]
    fn a_threaded_profile_states_its_major_diameter() {
        let mut hole: Feature = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
            "id": "hole", "parent": "history", "ordinal": 0,
            "name": "Hole", "kind": "Hole", "xml_tag": "Hole",
            "input_class": "moHoleWzd_c", "properties": {"DissectableChildren": "11"}
        }))
        .unwrap();
        let mut profile: Feature =
            cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
                "id": "profile", "parent": "history", "ordinal": 1,
                "name": "Sketch", "kind": "Sketch", "xml_tag": "Sketch",
                "input_class": "moProfileFeature_c",
                "parameters": {"bore": "<MOD-DIAM>2.5", "drill depth": "7.5",
                    "major": "<MOD-DIAM>3", "thread depth": "6", "angle": "118°"}
            }))
            .unwrap();
        profile.source_id = FeatureSource::from_value(11);
        profile.content = ["bore", "drill depth", "major", "thread depth", "angle"]
            .into_iter()
            .map(|name| FeatureContent::Dimension(name.into()))
            .collect();
        let sources = HashMap::from([(profile.source_id.unwrap(), &profile)]);
        assert_eq!(
            threaded_hole_major_diameter(&hole, &sources, std::slice::from_ref(&profile)),
            Some(3.0)
        );
        hole.parameters
            .insert(cadmpeg_core::nonblank_literal!("Diameter"), "3mm".into());
        assert_eq!(
            threaded_hole_major_diameter(&hole, &sources, std::slice::from_ref(&profile)),
            None
        );
    }
}

pub(crate) fn enrich_history_cosmetic_thread_diameters_without_hole_constructions(
    histories: &mut [crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    mut observed: impl FnMut(&str, &str),
) {
    let mut projection = histories.to_vec();
    enrich_history_hole_constructions(&mut projection, lanes);
    enrich_history_cosmetic_thread_diameters(&mut projection, lanes);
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
}

const DISPLAY_DIMENSION_TOLERANCE_MM: f64 = 1.0e-5;
const GENERATED_PROFILE_TERMINAL_OVERRUN_MM: [f64; 4] = [0.0, 0.000_025, 0.000_05, 0.001];

/// What the sketch of a hole profile draws.
#[derive(Default)]
pub(crate) struct ProfileGeometry {
    pub(crate) lines: Vec<(FinitePoint2, FinitePoint2)>,
    pub(crate) points: Vec<FinitePoint2>,
}

/// Whether `later` and `kept` show one value within `tolerance`, of which
/// `kept` then names no dimension.
fn same<Q: Copy + Into<f64>>(
    later: &Shown<'_, Q>,
    kept: &mut Shown<'_, Q>,
    tolerance: f64,
) -> bool {
    let (later, value): (f64, f64) = (later.value.into(), kept.value.into());
    let same = (later - value).abs() <= tolerance;
    if same {
        kept.name = None;
    }
    same
}

/// The hole that the dimensions of `profile` and what its sketch draws state.
pub(crate) fn axial_hole_profile<'a>(
    profile: &'a crate::records::Feature,
    ProfileGeometry { lines, points }: &ProfileGeometry,
) -> Option<DrawnHole<'a>> {
    let has_source_dimensions = profile
        .content
        .iter()
        .any(|content| matches!(content, crate::records::FeatureContent::Dimension(_)));
    let mut diameters = Vec::new();
    let mut angles = Vec::new();
    let mut lengths = Vec::new();
    let mut flat_bottom = false;
    let mut add_expression = |name: &'a str, value: &str| {
        let name = Some(name);
        if let Some(value) = crate::history::literals::strip_diameter_modifier(value)
            .and_then(crate::history::literals::parse_dimension_length_mm)
            .and_then(|value| cadmpeg_ir::scalar::PositiveLength::try_from(value).ok())
        {
            diameters.push(Shown { name, value });
        }
        if let Some(angle) = crate::history::literals::parse_bounded_angle_rad(value) {
            angles.push(Shown { name, value: angle });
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
                lengths.push(Shown {
                    name,
                    value: length,
                });
            }
        }
    };
    if has_source_dimensions {
        for content in &profile.content {
            let crate::records::FeatureContent::Dimension(name) = content else {
                continue;
            };
            if let Some(value) = profile.parameters.get(name.as_str()) {
                add_expression(name.as_str(), value);
            }
        }
    } else {
        for (name, value) in &profile.parameters {
            add_expression(name.as_str(), value);
        }
    }
    diameters.sort_by(|left, right| left.get().total_cmp(&right.get()));
    diameters.dedup_by(|later, kept| same(later, kept, EPS_HOLE_GEOMETRY));
    angles.sort_by(|left, right| left.get().total_cmp(&right.get()));
    angles.dedup_by(|later, kept| same(later, kept, EPS_HOLE_EXACT_GEOMETRY));
    lengths.sort_by(|left, right| left.get().total_cmp(&right.get()));
    lengths.dedup_by(|later, kept| same(later, kept, EPS_HOLE_GEOMETRY));
    let dimension_only = drawn_hole(profile).filter(|_| {
        matches!(
            (diameters.as_slice(), lengths.as_slice(), angles.as_slice()),
            ([_], [_], [] | [_])
        )
    });
    if let Some(construction) = dimension_only {
        return Some(construction);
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
    if let Some((construction, length)) =
        dimension_only.and_then(|construction| Some((construction, construction.depth?)))
    {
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
                        return Some(construction);
                    }
                }
            }
        }
        return None;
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
            return None;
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
                            return Some(HoleProfile {
                                head: HoleHead::Counterdrill {
                                    diameter: admitted_recess_diameter,
                                    depth: admitted_recess_depth,
                                    entry_diameter: admitted_entry_diameter,
                                    angle: admitted_entry_angle,
                                },
                                ..HoleProfile::plain(bore_diameter)
                            });
                        }
                    }
                }
            }
        }
        return None;
    }
    let [diameter, entry_diameter] = diameters.as_slice() else {
        return None;
    };
    if diameter.get() >= entry_diameter.get() {
        return None;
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
                    for (entry_shown, entry_radius, terminal_radius) in [
                        (*diameter, bore_radius, entry_radius),
                        (*entry_diameter, entry_radius, bore_radius),
                    ] {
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
                        let wall = ((entry_radius - terminal_radius) / depth.get()).atan();
                        if !wall.is_finite() || wall == 0.0 {
                            continue;
                        }
                        let taper = SlopeAngle::new(wall)?;
                        return Some(HoleProfile {
                            depth: Some(*depth),
                            tip: Some(HoleTip::Flat),
                            taper: Some(taper),
                            ..HoleProfile::plain(entry_shown)
                        });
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
                        let (depth, tip) = match angles.as_slice() {
                            [] => (
                                flat_bottom.then_some(*depth),
                                flat_bottom.then_some(HoleTip::Flat),
                            ),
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
                                (Some(*depth), Some(HoleTip::Point(*drill_point_angle)))
                            }
                            _ => continue,
                        };
                        return Some(HoleProfile {
                            depth,
                            tip,
                            head: HoleHead::Counterbore {
                                diameter: *entry_diameter,
                                depth: *entry_depth,
                            },
                            ..HoleProfile::plain(*diameter)
                        });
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
                        return Some(HoleProfile {
                            head: HoleHead::Countersink {
                                diameter: *entry_diameter,
                                angle: *sink_angle,
                            },
                            ..HoleProfile::plain(*diameter)
                        });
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
                        return Some(HoleProfile {
                            depth: Some(*depth),
                            tip: Some(HoleTip::Point(drill_point_angle)),
                            head: HoleHead::Countersink {
                                diameter: *entry_diameter,
                                angle: sink_angle,
                            },
                            ..HoleProfile::plain(*diameter)
                        });
                    }
                }
            }
        }
    }
    None
}

/// The sketch each hole position source names, indexed once for every hole a
/// pass places.
///
/// A sketch names the source it records, or else the object id of its name in
/// each lane. A source is ambiguous when two sketches name it.
pub(crate) struct HolePositionSketches<'a> {
    lanes: &'a [FeatureInputLane],
    by_source: HashMap<u32, Option<&'a crate::records::Feature>>,
}

impl<'a> HolePositionSketches<'a> {
    pub(crate) fn new(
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
    pub(crate) fn of(&self, hole: &crate::records::Feature) -> Option<&'a crate::records::Feature> {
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

/// The cylindrical faces that the features of a part generate, and the
/// surfaces of the part.
pub(crate) struct IdentifiedFaces<'a> {
    surfaces: &'a [Surface],
    /// The local identity and the carrier of each face, by the source of the
    /// feature that generates it.
    cylinders: HashMap<u32, Vec<(u32, &'a CylinderSurface)>>,
}

impl<'a> IdentifiedFaces<'a> {
    pub(crate) fn new(
        identities: &[(cadmpeg_ir::ids::FaceId, crate::brep::PersistentFaceIdentity)],
        faces: &[Face],
        surfaces: &'a [Surface],
    ) -> Self {
        let faces = faces
            .iter()
            .map(|face| (&face.id, &face.surface))
            .collect::<HashMap<_, _>>();
        let carriers = surfaces
            .iter()
            .filter_map(|surface| match surface.geometry.solved()? {
                SolvedSurfaceGeometry::Cylinder(cylinder) => Some((&surface.id, cylinder)),
                _ => None,
            })
            .collect::<HashMap<_, _>>();
        let mut cylinders = HashMap::<u32, Vec<(u32, &CylinderSurface)>>::new();
        for (face, identity) in identities {
            if let Some(cylinder) = faces.get(face).and_then(|surface| carriers.get(surface)) {
                cylinders
                    .entry(identity.feature_source_id.value())
                    .or_default()
                    .push((identity.local_id, *cylinder));
            }
        }
        Self {
            surfaces,
            cylinders,
        }
    }

    /// The axes of the cylindrical faces, of `radius` where one is given, that
    /// the feature of `source` generates, where each lane of `lanes` that
    /// identifies such faces identifies the same axes.
    fn generated_axes(
        &self,
        source: crate::brep::feature_source::FeatureSourceId,
        radius: Option<f64>,
        lanes: &[FeatureInputLane],
    ) -> Option<Vec<(FinitePoint3, FeatureDirection3)>> {
        const AXIS_QUANTUM: f64 = EPS_HOLE_POSITION;
        let quantize = |value: f64| GridCoordinate::new(value, AXIS_QUANTUM);
        let key = |origin: &FinitePoint3, axis: &FeatureDirection3| {
            [
                quantize(origin.x),
                quantize(origin.y),
                quantize(origin.z),
                quantize(axis.x),
                quantize(axis.y),
                quantize(axis.z),
            ]
        };
        let cylinders = self.cylinders.get(&source.value())?;
        let mut lane_solutions = Vec::new();
        for lane in lanes {
            let local_ids = lane
                .generated_surface_identities
                .iter()
                .filter(|identity| identity.feature_source_id == source)
                .map(|identity| identity.local_identity)
                .collect::<HashSet<_>>();
            let mut axes = HashMap::new();
            for (local_id, cylinder) in cylinders {
                let radius_fits = radius.is_none_or(|radius| {
                    (cylinder.radius().get() - radius).abs()
                        <= (radius.abs() * EPS_HOLE_GEOMETRY).max(EPS_HOLE_GEOMETRY)
                });
                if !radius_fits || !local_ids.contains(local_id) {
                    continue;
                }
                let origin = cylinder.origin().get();
                let axis = canonical_direction(FeatureDirection3::from(*cylinder.frame().axis()));
                let station = Vector3::new(origin.x, origin.y, origin.z).dot(axis.get());
                let Some(closest) = FinitePoint3::new(Point3::new(
                    origin.x - station * axis.x,
                    origin.y - station * axis.y,
                    origin.z - station * axis.z,
                )) else {
                    axes.clear();
                    break;
                };
                axes.entry(key(&closest, &axis)).or_insert((closest, axis));
            }
            if axes.is_empty() {
                continue;
            }
            let mut solution = axes.into_iter().collect::<Vec<_>>();
            solution.sort_unstable_by_key(|(key, _)| *key);
            lane_solutions.push(
                solution
                    .into_iter()
                    .map(|(_, axis)| axis)
                    .collect::<Vec<_>>(),
            );
        }
        let first = lane_solutions.pop()?;
        lane_solutions
            .iter()
            .all(|other| *other == first)
            .then_some(first)
    }
}

/// Give each position sketch that binds no sketch the points where the axes of
/// the faces that its hole generates meet a plane of the part, where every
/// such plane is one plane.
pub(crate) fn project_bore_backed_position_sketches(
    nodes: &mut [Node],
    sketches: &mut Vec<Sketch>,
    entities: &mut Vec<SketchEntity>,
    faces: &IdentifiedFaces<'_>,
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) {
    let position_sketches = HolePositionSketches::new(histories, lanes);
    for native_hole in histories.iter().flat_map(|history| &history.features) {
        if classify(native_hole) != Some(FeatureClass::Hole) {
            continue;
        }
        let Some(position) = position_sketches.of(native_hole) else {
            continue;
        };
        let Some(node) = nodes
            .iter_mut()
            .find(|node| node.native_ref == position.id)
            .filter(|node| node.is_unbound_sketch())
        else {
            continue;
        };
        let Some(axes) = native_hole
            .source_id
            .and_then(FeatureSource::id)
            .and_then(|source| faces.generated_axes(source, None, lanes))
        else {
            continue;
        };
        let Some((_, first_axis)) = axes.first() else {
            continue;
        };
        let canonical = canonical_axis(first_axis.get());
        if !axes
            .iter()
            .all(|(_, axis)| canonical_axis(axis.get()).dot(canonical) >= 1.0 - EPS_HOLE_GEOMETRY)
        {
            continue;
        }
        let mut frames = faces
            .surfaces
            .iter()
            .filter_map(|surface| match surface.geometry {
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane))
                    if {
                        let origin = plane.origin().get();
                        let normal = *plane.frame().axis().as_raw();
                        normal.dot(canonical).abs() >= 1.0 - EPS_HOLE_GEOMETRY
                            && axes.iter().all(|(point, _)| {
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
        for (ordinal, (point, _)) in axes.iter().enumerate() {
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
            crate::design_read::sketches::SketchPlacement::try_resolved(origin, normal, u_axis)
        else {
            continue;
        };
        node.role = Role::Sketch(Some(sketch_id.clone()));
        entities.extend(projected_entities);
        sketches.push(Sketch {
            id: sketch_id,
            name: node.name.clone(),
            configuration: lane.configuration.clone(),
            placement,
            profiles: crate::design_read::sketches::SketchProfiles::default(),
            native_ref: Some(lane.id.clone()),
        });
    }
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

#[cfg(test)]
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
    nodes: &[Node],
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
            owned_plane_frames = lane_sketch_plane_frames(nodes, histories, lane);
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

#[cfg(test)]
mod tests;
