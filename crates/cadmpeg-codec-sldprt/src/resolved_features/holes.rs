//! Hole construction, bore topology and hole axis projection.

use super::compact_reference_planes::{
    CompactReferencePlaneIndex, PlaneBinding, PlaneSource, PrincipalPlacement, SourceRoute,
};
use super::curves::{lane_sketch_plane_frames, SketchPlaneFrame, SketchPlaneUAxisSource};
use super::hole_profile::{
    display_length, drawn_hole, is_hole_profile_construction, DrawnHole, HoleHead, HoleProfile,
    HoleTip, Shown,
};
use super::reference_geometry::{
    explicit_reference_plane_frame, reference_plane_frame_key, WalkedClasses,
};
use super::scalars::{feature_object_name, FeatureObjectNames, FeatureObjects, LaneObjects};
use crate::carchive::reader::{PlaneObject, SketchPlanePointer};
use crate::classification::{classify, FeatureClass};
use crate::design_read::nodes::Node;
use crate::records::FeatureInputLane;
use crate::sole::{sole, unanimous};
use cadmpeg_core::decode::View;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{PositiveLength, SlopeAngle};
use cadmpeg_ir::units::FinitePoint2;
use std::cell::LazyCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

pub(crate) mod catalog;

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
            .map(|(hole, profile)| (hole, profile.source_text()))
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
        let profile = if let Some(profile) = hole_profile_from_position_source(
            feature,
            history,
            lanes,
            &is_hole_profile_construction,
            false,
        ) {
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
        claimed.contains(&profile.source_text())
    };
    let mut profiles = found
        .iter()
        .filter(|(_, profile, rank)| {
            !claims(&claimed_profiles, profile)
                && profile_claim_ranks.get(profile.id.as_str()) == Some(&(*rank, 1))
        })
        .map(|(hole, profile, _)| (*hole, *profile))
        .collect::<Vec<_>>();
    claimed_profiles.extend(profiles.iter().map(|(_, profile)| profile.source_text()));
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
    profile_matches: &impl Fn(&'a crate::records::Feature) -> bool,
    serialized_only: bool,
) -> Option<(&'a crate::records::Feature, u8)> {
    let source = unanimous(
        lanes
            .iter()
            .filter_map(|lane| hole_position_sketch_source(feature, lane)),
    )?;
    let unique_position = || {
        let mut positions = history.features.iter().filter(|candidate| {
            (candidate.source_value() == Some(source) || candidate.source_ordinal() == source)
                && classify(candidate) == Some(FeatureClass::Sketch)
        });
        let position = positions.next()?;
        positions.next().is_none().then_some(position)
    };
    let serialized_successor = || -> Option<(&'a crate::records::Feature, u8)> {
        let position = unique_position()?;
        let hole_source = feature.source_value();
        let next_hole = hole_source.and_then(|source| {
            history
                .features
                .iter()
                .filter(|other| classify(other) == Some(FeatureClass::Hole))
                .filter_map(crate::records::Feature::source_value)
                .filter(|other| *other > source)
                .min()
        });
        let mut profile: Option<(&crate::records::Feature, u8)> = None;
        for lane in lanes {
            if hole_position_sketch_source(feature, lane) != Some(source) {
                continue;
            }
            let objects = FeatureObjects::among(&history.features, lane);
            let successors = objects.after(objects.names().start(position)?);
            let mut skipped_threads = false;
            let mut successor = None;
            for (index, &(offset, candidate)) in successors.iter().enumerate() {
                if successors
                    .get(index + 1)
                    .is_some_and(|next| next.0 == offset)
                {
                    return None;
                }
                if classify(candidate) == Some(FeatureClass::CosmeticThread) {
                    let thread = candidate.source_value()?;
                    if !(hole_source? < thread && thread < next_hole?) {
                        return None;
                    }
                    skipped_threads = true;
                    continue;
                }
                if classify(candidate) != Some(FeatureClass::Sketch) || !profile_matches(candidate)
                {
                    return None;
                }
                successor = Some((candidate, if skipped_threads { 3 } else { 4 }));
                break;
            }
            let successor = successor?;
            if profile
                .is_some_and(|profile| profile.0.id != successor.0.id || profile.1 != successor.1)
            {
                return None;
            }
            if profile.is_none() {
                profile = Some(successor);
            }
        }
        profile
    };
    if let Some(profile) = serialized_successor() {
        return Some(profile);
    }
    if serialized_only {
        return None;
    }
    let adjacent_sources = [source.checked_sub(1), source.checked_add(1)];
    let mut first = None;
    let mut ambiguous = false;
    for candidate in &history.features {
        if !candidate
            .source_value()
            .is_some_and(|source| adjacent_sources.contains(&Some(source)))
            || classify(candidate) != Some(FeatureClass::Sketch)
            || !profile_matches(candidate)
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
            || !profile_matches(candidate)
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
        position.source_ordinal().checked_sub(1),
        position.source_ordinal().checked_add(1),
    ];
    let mut first = None;
    for candidate in &history.features {
        if !adjacent_ordinals.contains(&Some(candidate.source_ordinal()))
            || candidate.id == position.id
            || classify(candidate) != Some(FeatureClass::Sketch)
            || !profile_matches(candidate)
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

/// Profiles immediately following a hole's serialized position sketch, where
/// their source identities and geometry establish the association and no
/// other hole claims it.
pub(crate) fn serialized_hole_profiles<'a>(
    history: &'a crate::records::FeatureHistory,
    lanes: &[FeatureInputLane],
    profile_matches: &impl Fn(&'a crate::records::Feature) -> bool,
) -> Vec<(&'a crate::records::Feature, &'a crate::records::Feature)> {
    let claimed = claimed_hole_profiles(&history.features);
    let candidates = history
        .features
        .iter()
        .filter(|hole| {
            classify(hole) == Some(FeatureClass::Hole)
                && !hole.properties.contains_key("DissectableChildren")
        })
        .filter_map(|hole| {
            let (profile, rank) =
                hole_profile_from_position_source(hole, history, lanes, profile_matches, true)?;
            let position = lanes
                .iter()
                .find_map(|lane| hole_position_sketch_source(hole, lane))?;
            let source = hole.source_value()?;
            let profile_source = profile.source_value()?;
            let between =
                source.min(position) < profile_source && profile_source < source.max(position);
            let preceding = position < source && profile_source.checked_add(1) == Some(position);
            let following = position < source
                && source - position <= 2
                && profile_source > source
                && (profile_source - source <= 2
                    || position.checked_add(1) == Some(source)
                    || rank == 3);
            let following_position = source.checked_add(1) == Some(position)
                && position.checked_add(2) == Some(profile_source);
            if !between && !preceding && !following && !following_position {
                return None;
            }
            (!claimed.contains(&profile.source_text()) && !claimed.contains(&profile.id))
                .then_some((hole, profile))
        })
        .collect::<Vec<_>>();
    let mut counts = HashMap::<&str, usize>::new();
    for (_, profile) in &candidates {
        *counts.entry(profile.id.as_str()).or_default() += 1;
    }
    candidates
        .into_iter()
        .filter(|(_, profile)| counts.get(profile.id.as_str()) == Some(&1))
        .collect()
}

fn hole_profile_from_child_order<'a>(
    feature: &crate::records::Feature,
    history: &'a crate::records::FeatureHistory,
) -> Option<(&'a crate::records::Feature, u8)> {
    let (Some(first_ordinal), Some(second_ordinal)) = (
        feature.source_ordinal().checked_add(1),
        feature.source_ordinal().checked_add(2),
    ) else {
        return None;
    };
    let ordinals = [first_ordinal, second_ordinal];
    let unique_child = |ordinal| {
        let mut children = history
            .features
            .iter()
            .filter(|child| child.source_ordinal() == ordinal);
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

/// Gives each cosmetic thread that states no `D2` the major diameter of the
/// threaded holes on the paths of its faces, where these holes agree (§2).
pub(crate) fn enrich_history_cosmetic_thread_diameters(
    histories: &mut [crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) {
    let diameters = inherited_thread_diameters(histories, lanes);
    for feature in histories
        .iter_mut()
        .flat_map(|history| &mut history.features)
        .filter(|feature| !feature.parameters.contains_key("D2"))
    {
        let Some(diameter) = diameters
            .get(&feature.id)
            .copied()
            .flatten()
            .and_then(cadmpeg_ir::scalar::Length::new)
        else {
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

/// The major diameter of the threaded holes on the paths of the faces of each
/// cosmetic thread, by the thread's record. `None` where two holes differ.
fn inherited_thread_diameters(
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) -> HashMap<String, Option<f64>> {
    let objects = LazyCell::new(|| LaneObjects::new(histories, lanes));
    let mut inherited = HashMap::<String, Option<f64>>::new();
    for history in histories {
        let mut by_id = HashMap::new();
        let mut by_source = HashMap::new();
        for feature in &history.features {
            by_id.entry(feature.id.as_str()).or_insert(feature);
            if let Some(source) = feature.source_id {
                by_source.insert(source, feature);
            }
        }
        let mut majors = HashMap::new();
        for selection in lanes.iter().flat_map(|lane| &lane.surface_selections) {
            let Some(thread) = by_id
                .get(selection.feature_ref.as_str())
                .filter(|thread| classify(thread) == Some(FeatureClass::CosmeticThread))
            else {
                continue;
            };
            let holes = selection
                .producer_feature_refs
                .iter()
                .chain(&selection.terminal_feature_ref)
                .filter_map(|producer| by_id.get(producer.as_str()).copied());
            for hole in holes {
                let major = *majors.entry(hole.id.as_str()).or_insert_with(|| {
                    threaded_hole_major_diameter(hole, &by_source, &history.features, || {
                        hole_data(&objects, hole).family.value()
                    })
                });
                let Some(diameter) = major else {
                    continue;
                };
                inherited
                    .entry(thread.id.clone())
                    .and_modify(|kept| *kept = kept.filter(|kept| *kept == diameter))
                    .or_insert(Some(diameter));
            }
        }
    }
    inherited
}

/// What the data records of the hole `hole` state in the lanes of `objects`.
pub(crate) fn hole_data(
    objects: &LaneObjects<'_>,
    hole: &crate::records::Feature,
) -> catalog::HoleData {
    objects
        .iter()
        .filter_map(|(lane, objects)| {
            let block = hole_data_block(objects, hole)?;
            lane.native_payload.get(block).map(catalog::read)
        })
        .fold(catalog::HoleData::UNSTATED, catalog::HoleData::merge)
        .checked()
}

/// Whether the dimensions of the record of a hole state a counterbore, and
/// whether they state a countersink.
pub(crate) fn stated_recesses(hole: &crate::records::Feature) -> [bool; 2] {
    let states = |names: [&str; 2]| names.iter().any(|name| hole.parameters.contains_key(*name));
    [
        states(["CounterboreDiameter", "CounterboreDepth"]),
        states(["CountersinkDiameter", "CountersinkAngle"]),
    ]
}

/// The dimension that gives the major diameter of the thread of `hole`, and the
/// record that holds it: `ThreadMajorDiameter` of the hole, where the hole
/// states its drill point and its thread depth too, else the thread that its
/// profile draws (§2). `profile` is the sketch and the hole that it draws; a
/// hole of `family` can draw a counterbore in the dimensions of a thread.
///
/// A hole that states a recess gives none, and neither does a diameter that is
/// not larger than the bore.
pub(crate) fn thread_major_diameter<'a>(
    hole: &'a crate::records::Feature,
    profile: Option<(&'a crate::records::Feature, DrawnHole<'a>)>,
    family: impl FnOnce() -> Option<catalog::Family>,
) -> Option<(&'a crate::records::Feature, Shown<'a, PositiveLength>)> {
    const STATED: &str = "ThreadMajorDiameter";
    if classify(hole) != Some(FeatureClass::Hole) || stated_recesses(hole) != [false; 2] {
        return None;
    }
    let length = |name: &str| {
        let text = hole.parameters.get(name)?;
        crate::history::literals::parse_positive_length_mm(text)
    };
    let bore = length("Diameter").or_else(|| Some(profile?.1.diameter.value))?;
    let states_drill_point = hole
        .parameters
        .get("DrillPointAngle")
        .is_some_and(|text| crate::history::literals::parse_bounded_angle_rad(text).is_some());
    let (record, major) = if states_drill_point {
        length("ThreadDepth")?;
        let stated = Shown {
            name: Some(STATED),
            value: length(STATED)?,
        };
        (hole, stated)
    } else {
        let (sketch, drawn) = profile?;
        drawn.thread?;
        (sketch, drawn.of_family(family()).thread?.0)
    };
    let exit = profile.and_then(|(_, drawn)| drawn.exit);
    let exceeds_bore = |diameter: PositiveLength| diameter.get() > bore.get();
    (exceeds_bore(major.value) && exit.is_none_or(|(diameter, _)| exceeds_bore(diameter.value)))
        .then_some((record, major))
}

/// The major diameter of the thread of `hole`, whose profile is the one child
/// of the hole that draws a hole.
fn threaded_hole_major_diameter(
    hole: &crate::records::Feature,
    features_by_source: &HashMap<FeatureSource, &crate::records::Feature>,
    history_features: &[crate::records::Feature],
    family: impl FnOnce() -> Option<catalog::Family>,
) -> Option<f64> {
    let children = hole.properties.get("DissectableChildren");
    let drawn = children
        .into_iter()
        .flat_map(|children| children.split(','))
        .map(str::trim)
        .filter(|child| !child.is_empty())
        .filter_map(|child| {
            let record = FeatureSource::try_from(child)
                .ok()
                .and_then(|source| features_by_source.get(&source).copied())
                .or_else(|| sole(history_features.iter().filter(|record| record.id == child)))
                .filter(|record| classify(record) == Some(FeatureClass::Sketch))?;
            Some((record, drawn_hole(record, &display_length)?))
        });
    let (_, major) = thread_major_diameter(hole, sole(drawn), family)?;
    Some(major.get())
}

#[cfg(test)]
mod thread_diameter_tests {
    use super::catalog::Family;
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
        let diameter =
            |hole: &Feature| threaded_hole_major_diameter(hole, &HashMap::new(), &[], || None);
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
    fn holes_of_two_diameters_give_a_thread_none_whatever_face_names_them() {
        use crate::records::{FeatureInputSurfaceSelection, FeatureInputSurfaceSelectionKind};
        use crate::test_support::records::feature_lane;

        let hole = |id: &str, major: &str| {
            cadmpeg_core::json!({
                "id": id, "parent": "history", "ordinal": 0,
                "name": id, "kind": "Hole", "xml_tag": "Hole",
                "parameters": {"Diameter": "4mm", "ThreadMajorDiameter": major,
                    "ThreadDepth": "10mm", "DrillPointAngle": "118deg"}
            })
        };
        let features = [
            hole("five", "5mm"),
            hole("six", "6mm"),
            cadmpeg_core::json!({
                "id": "thread", "parent": "history", "ordinal": 2,
                "name": "thread", "kind": "Feature", "xml_tag": "Feature",
                "input_class": "moCosmeticThread_c"
            }),
        ]
        .map(|feature| cadmpeg_core::serde_erase::json::from_value::<Feature>(feature).unwrap());
        let histories = [crate::records::FeatureHistory {
            id: "history".into(),
            part_name: None,
            properties: std::collections::BTreeMap::new(),
            content: Vec::new(),
            configurations: Vec::new(),
            features: features.into(),
        }];
        let diameter = |faces: &[&[&str]]| {
            let mut lane = feature_lane("lane", Vec::new());
            lane.surface_selections = faces
                .iter()
                .zip(0..)
                .map(|(holes, ordinal)| FeatureInputSurfaceSelection {
                    id: format!("face:{ordinal}"),
                    parent: "lane".into(),
                    ordinal,
                    offset: u64::from(ordinal),
                    selector: 0,
                    kind: FeatureInputSurfaceSelectionKind::Component,
                    object_name_ref: "thread".into(),
                    feature_ref: "thread".into(),
                    producer_feature_refs: holes.iter().map(|hole| (*hole).to_owned()).collect(),
                    terminal_feature_ref: None,
                    components: Vec::new(),
                })
                .collect();
            super::inherited_thread_diameters(&histories, &[lane])["thread"]
        };
        assert_eq!(diameter(&[&["five"], &["five"]]), Some(5.0));
        assert_eq!(diameter(&[&["five", "six"]]), None);
        assert_eq!(diameter(&[&["five", "six"], &["five"]]), None);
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
        let diameter = |hole: &Feature, family| {
            let features = std::slice::from_ref(&profile);
            threaded_hole_major_diameter(hole, &sources, features, || family)
        };
        assert_eq!(diameter(&hole, None), Some(3.0));
        assert_eq!(diameter(&hole, Some(Family::Tapped)), Some(3.0));
        assert_eq!(diameter(&hole, Some(Family::Counterbore)), None);
        hole.parameters
            .insert(cadmpeg_core::nonblank_literal!("Diameter"), "3mm".into());
        assert_eq!(diameter(&hole, None), None);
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
    length: &impl Fn(&str, &str) -> Option<cadmpeg_ir::scalar::PositiveLength>,
) -> Option<DrawnHole<'a>> {
    let has_source_dimensions = profile
        .content
        .iter()
        .any(|content| matches!(content, crate::records::FeatureContent::Dimension(_)));
    let mut diameters = Vec::new();
    let mut angles = Vec::new();
    let mut lengths = Vec::new();
    let mut flat_bottom = false;
    let mut unread_length = false;
    let mut add_expression = |name: &'a str, value: &str| {
        if crate::history::literals::strip_diameter_modifier(value).is_some() {
            if let Some(value) = length(name, value) {
                diameters.push(Shown {
                    name: Some(name),
                    value,
                });
            } else {
                unread_length = true;
            }
        }
        if let Some(angle) = crate::history::literals::parse_bounded_angle_rad(value) {
            angles.push(Shown {
                name: Some(name),
                value: angle,
            });
        }
        flat_bottom |= crate::history::literals::parse_angle_rad(value).is_some_and(|angle| {
            (angle.get() - std::f64::consts::PI).abs() <= EPS_HOLE_EXACT_GEOMETRY
        });
        if crate::history::literals::strip_diameter_modifier(value).is_none()
            && crate::history::literals::parse_bounded_angle_rad(value).is_none()
        {
            if let Some(value) = length(name, value) {
                lengths.push(Shown {
                    name: Some(name),
                    value,
                });
            } else if crate::history::literals::parse_positive_dimension_length_mm(value).is_some()
            {
                unread_length = true;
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
    if unread_length {
        return None;
    }
    diameters.sort_by(|left, right| left.get().total_cmp(&right.get()));
    diameters.dedup_by(|later, kept| same(later, kept, EPS_HOLE_GEOMETRY));
    angles.sort_by(|left, right| left.get().total_cmp(&right.get()));
    angles.dedup_by(|later, kept| same(later, kept, EPS_HOLE_EXACT_GEOMETRY));
    lengths.sort_by(|left, right| left.get().total_cmp(&right.get()));
    lengths.dedup_by(|later, kept| same(later, kept, EPS_HOLE_GEOMETRY));
    let dimension_only = drawn_hole(profile, length).filter(|_| {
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
        let sources = self.lanes.iter();
        self.named(unanimous(
            sources.filter_map(|lane| hole_position_sketch_source(hole, lane)),
        )?)
    }

    /// The one sketch that names `source`.
    pub(super) fn named(&self, source: u32) -> Option<&'a crate::records::Feature> {
        self.by_source.get(&source).copied().flatten()
    }
}

/// The objects that bound the profile of a sketch in `lane`. A sketch picture
/// stands inside the object of its sketch and does not end it.
pub(super) fn profile_objects<'l, 'f>(
    histories: &'f [crate::records::FeatureHistory],
    lane: &'l FeatureInputLane,
) -> FeatureObjects<'l, 'f> {
    let features = histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|feature| feature.input_class.as_deref() != Some("moSketchBitmap_c"));
    FeatureObjects::among(features, lane)
}

/// The start of the object before that of `feature`, or of the lane, and the
/// start and end of the object of `feature`.
pub(super) fn profile_interval(
    objects: &FeatureObjects<'_, '_>,
    feature: &crate::records::Feature,
) -> Option<[usize; 3]> {
    let object = objects.span(feature)?;
    let context = objects.before(object.start).last();
    Some([
        context.map_or(0, |(start, _)| *start),
        object.start,
        object.end,
    ])
}

/// The bytes that hold `feature`'s Hole Wizard data record: from its object to
/// the object of the next Hole Wizard feature (§2). Objects of other
/// features, such as a cosmetic thread, can stand before the record.
fn hole_data_block(
    objects: &FeatureObjects<'_, '_>,
    feature: &crate::records::Feature,
) -> Option<Range<usize>> {
    objects.span_until(feature, |next| classify(next) == Some(FeatureClass::Hole))
}

fn resolved_support_component_frame(
    plane_frames: &HashMap<u32, SketchPlaneFrame>,
    plane_index: &CompactReferencePlaneIndex,
    source: Option<u32>,
    [context_start, start, end]: [usize; 3],
) -> Option<(Point3, Vector3, Vector3)> {
    let reference = plane_frames.get(&source?)?;
    if reference.u_axis_source != SketchPlaneUAxisSource::ResolvedSupportPlane {
        return None;
    }
    let component = plane_index.profile_component_frame(context_start, start, end)?;
    coplanar_plane_frames(reference.as_tuple(), component).then_some(component)
}

/// The placement that the principal-plane component records of a profile
/// give (`sldprt.md` §2): the profile's own plane record, which decides over
/// the reference of the preceding object and the lane default. A profile whose
/// own object holds a declared or component source record keeps that source,
/// unless the source is the declared Front plane; a custom component frame
/// from the preceding object on keeps its frame.
pub(super) fn principal_profile_frame(
    plane_frames: &HashMap<u32, SketchPlaneFrame>,
    plane_index: &CompactReferencePlaneIndex,
    context_start: usize,
    start: usize,
    end: usize,
) -> Option<PrincipalPlacement> {
    let placement = plane_index.principal_profile_plane(start, end)?;
    if plane_index.has_component_frame([context_start, start, end]) {
        return None;
    }
    let declared_front = || {
        let interval = [context_start, start, end];
        let Some(source) = plane_index.profile_source(interval, plane_frames) else {
            return false;
        };
        plane_index.profile_declared_source(interval, plane_frames) == Some(source)
            && source
                .feature(plane_frames)
                .and_then(|feature| plane_frames.get(&feature))
                .is_some_and(|reference| is_front_reference(*reference))
    };
    (plane_index
        .reference_source(start, end, plane_frames)
        .is_none()
        || declared_front())
    .then_some(placement)
}

/// Whether a plane frame of the lane is the Front plane: the principal Front
/// plane, or a stored frame equal to the Front frame.
fn is_front_reference(reference: SketchPlaneFrame) -> bool {
    reference.u_axis_source == SketchPlaneUAxisSource::Native
        && reference.as_tuple()
            == super::compact_reference_planes::principal_sketch_frame(
                crate::classification::PrincipalPlane::Front,
            )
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
        LaneWalk::default(),
        [context_start, start, end],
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

    /// Whether a record of the interval read gave the frame, rather than an
    /// assumption of open item DI-73.
    fn settled(self) -> bool {
        matches!(
            self.binding,
            PlaneBinding::Stored
                | PlaneBinding::Principal(_)
                | PlaneBinding::PrincipalAxesAssumed(_)
                | PlaneBinding::PaddedReference(_)
        )
    }
}

/// What the archive walk of a lane read for sketch planes: the `sgSketch`
/// plane pointers (§2.3), the class that each map index names and where the
/// walk stopped.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct LaneWalk<'a> {
    pub(crate) pointers: &'a [SketchPlanePointer],
    pub(crate) classes: WalkedClasses<'a>,
}

/// The support frame of the profile `[start, end)`. A frame that its own
/// records do not settle (open item DI-73) gives way to the frame of the
/// `moCompRefPlane_c` object that the profile's `sgSketch` plane pointer names
/// (`walk`, §2.3), where that object's own records settle one, then to a
/// component frame record of the profile object.
pub(super) fn feature_input_support_frame_with_cache(
    cached_lane: Option<&super::lane_cache::CachedLane<'_>>,
    payload: &[u8],
    plane_frames: &HashMap<u32, SketchPlaneFrame>,
    plane_index: &CompactReferencePlaneIndex,
    walk: LaneWalk<'_>,
    [context_start, start, end]: [usize; 3],
) -> Option<SupportFrame> {
    let support = own_support_frame(
        cached_lane,
        payload,
        plane_frames,
        plane_index,
        walk.classes,
        [context_start, start, end],
        Inheritance::Inherited,
    );
    if support.is_some_and(SupportFrame::settled) {
        return support.map(|support| kind_three_binding(plane_index, [start, end], support));
    }
    pointed_plane(walk.pointers, start, end)
        .and_then(|plane| {
            own_support_frame(
                cached_lane,
                payload,
                plane_frames,
                plane_index,
                walk.classes,
                [plane.start, plane.start, plane.end],
                Inheritance::Own {
                    feature: plane.feature,
                },
            )
        })
        .filter(|pointed| pointed.settled())
        .or_else(|| own_component_frame(plane_frames, plane_index, [context_start, start, end]))
        .or(support)
        .map(|support| kind_three_binding(plane_index, [start, end], support))
}

/// `support`, whose stored frame a single-frame component frame record of
/// the profile object with the trailer-kind word `3` gives where the object
/// holds one (open item DI-73).
fn kind_three_binding(
    plane_index: &CompactReferencePlaneIndex,
    [start, end]: [usize; 2],
    support: SupportFrame,
) -> SupportFrame {
    if support.binding == PlaneBinding::Stored && plane_index.placed_by_kind_three(start, end) {
        SupportFrame {
            binding: PlaneBinding::KindThreeFrame,
            ..support
        }
    } else {
        support
    }
}

/// The frame of a component frame record of the profile object, which places
/// the profile over a plane reference from the preceding object or the lane
/// (`sldprt.md` §2).
fn own_component_frame(
    plane_frames: &HashMap<u32, SketchPlaneFrame>,
    plane_index: &CompactReferencePlaneIndex,
    [context_start, start, end]: [usize; 3],
) -> Option<SupportFrame> {
    let route = plane_index.profile_source_route([context_start, start, end], plane_frames);
    if route.is_some_and(|(_, route)| route == SourceRoute::Profile) {
        return None;
    }
    plane_index
        .profile_component_frame(start, start, end)
        .map(SupportFrame::stored)
}

/// The support frame that the plane records of `[start, end)` give: its
/// principal-plane component records, then its plane reference, component
/// frame records, face frame or explicit frame. `classes` names the class of
/// each map index the archive walk read. `inheritance` says whether a
/// reference of the preceding object from `context_start`, or the lane
/// default, stands in for a reference the interval lacks.
fn own_support_frame(
    cached_lane: Option<&super::lane_cache::CachedLane<'_>>,
    payload: &[u8],
    plane_frames: &HashMap<u32, SketchPlaneFrame>,
    plane_index: &CompactReferencePlaneIndex,
    classes: WalkedClasses<'_>,
    [context_start, start, end]: [usize; 3],
    inheritance: Inheritance,
) -> Option<SupportFrame> {
    if let Some(placement) =
        principal_profile_frame(plane_frames, plane_index, context_start, start, end)
    {
        return Some(SupportFrame {
            frame: placement.frame,
            binding: if placement.axes_assumed {
                PlaneBinding::PrincipalAxesAssumed(placement.plane)
            } else {
                PlaneBinding::Principal(placement.plane)
            },
        });
    }
    scoped_reference_support_frame(
        cached_lane,
        payload,
        plane_frames,
        plane_index,
        classes,
        [context_start, start, end],
        inheritance,
    )
}

/// Where a profile's plane reference may come from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Inheritance {
    /// The reference of the preceding object, then the lane default, stand in
    /// for a reference the profile's own object lacks.
    Inherited,
    /// Only the records of the `moCompRefPlane_c` object that the interval
    /// is; `feature` is the plane's feature number that the object stores,
    /// which names the plane where no record of the object is read.
    Own { feature: Option<u32> },
}

/// The one `moCompRefPlane_c` object that every `sgSketch` plane pointer
/// read inside the profile `[start, end)` names (§2.3). A pointer that names
/// no object the walk read to its end gives none.
pub(crate) fn pointed_plane(
    pointers: &[SketchPlanePointer],
    start: usize,
    end: usize,
) -> Option<PlaneObject> {
    let mut unique = None;
    for pointer in pointers
        .iter()
        .filter(|pointer| (start..end).contains(&pointer.site))
    {
        let plane = pointer.plane?;
        if unique.is_some_and(|named| named != plane) {
            return None;
        }
        unique = Some(plane);
    }
    unique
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
        WalkedClasses::default(),
        [context_start, start, end],
    )
}

pub(super) fn reference_support_frame_with_cache(
    cached_lane: Option<&super::lane_cache::CachedLane<'_>>,
    payload: &[u8],
    plane_frames: &HashMap<u32, SketchPlaneFrame>,
    plane_index: &CompactReferencePlaneIndex,
    classes: WalkedClasses<'_>,
    interval: [usize; 3],
) -> Option<SupportFrame> {
    scoped_reference_support_frame(
        cached_lane,
        payload,
        plane_frames,
        plane_index,
        classes,
        interval,
        Inheritance::Inherited,
    )
}

fn scoped_reference_support_frame(
    cached_lane: Option<&super::lane_cache::CachedLane<'_>>,
    payload: &[u8],
    plane_frames: &HashMap<u32, SketchPlaneFrame>,
    plane_index: &CompactReferencePlaneIndex,
    classes: WalkedClasses<'_>,
    [context_start, start, end]: [usize; 3],
    inheritance: Inheritance,
) -> Option<SupportFrame> {
    let source_route = match inheritance {
        Inheritance::Inherited => {
            plane_index.profile_source_route([context_start, start, end], plane_frames)
        }
        Inheritance::Own { feature } => plane_index
            .reference_source(start, end, plane_frames)
            .or(feature.map(PlaneSource::Feature))
            .map(|source| (source, SourceRoute::Profile)),
    };
    let padded = source_route.and_then(|(source, route)| match source {
        PlaneSource::Padded { plane, .. } if route == SourceRoute::Profile => Some(plane),
        _ => None,
    });
    let source_route =
        source_route.and_then(|(source, route)| Some((source.feature(plane_frames)?, route)));
    if let Some(frame) = resolved_support_component_frame(
        plane_frames,
        plane_index,
        source_route.map(|(source, _)| source),
        [context_start, start, end],
    ) {
        return Some(SupportFrame::stored(frame));
    }
    if !plane_index.holds_plane_record(start, end)
        && !plane_index.holds_unread_frame_record(start, end)
    {
        if let Some(face) =
            super::reference_geometry::profile_face_plane_frame(payload, [start, end], classes)
        {
            return Some(SupportFrame {
                frame: face.frame,
                binding: if face.class_assumed {
                    PlaneBinding::FaceClassAssumed
                } else {
                    PlaneBinding::Stored
                },
            });
        }
    }
    let reference = source_route.and_then(|(source, route)| {
        plane_frames.get(&source).copied().map(|reference| {
            if is_front_reference(reference) {
                if let Some(frame) = plane_index.preserved_principal_fallback(start, end) {
                    return (
                        SketchPlaneFrame::from_frame(frame, reference.u_axis_source),
                        PlaneBinding::FrontFallback,
                    );
                }
            }
            let binding = if let Some(plane) = padded {
                PlaneBinding::PaddedReference(plane)
            } else if reference.principal == Some(crate::classification::PrincipalPlane::Top) {
                PlaneBinding::TopReference
            } else if route == SourceRoute::Profile {
                PlaneBinding::Stored
            } else if route == SourceRoute::Lane {
                PlaneBinding::LaneDefault {
                    own_records: plane_index.holds_plane_record(start, end),
                }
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

/// The one support frame that the objects of each sketch feature state.
pub(super) struct SketchFeatureFrames {
    /// The frames over all lanes.
    pub(super) all: HashMap<String, SupportFrame>,
    /// The frames over the lanes that are not supplemental config-object
    /// lanes.
    pub(super) main: HashMap<String, SupportFrame>,
}

pub(super) fn sketch_feature_frames_with_cache(
    context: super::lane_cache::CachedLaneContext<'_, '_>,
    nodes: &[Node],
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) -> SketchFeatureFrames {
    fn admit(
        candidates: &mut HashMap<String, Option<SupportFrame>>,
        feature: &str,
        frame: SupportFrame,
    ) {
        if let Some(candidate) = candidates.get_mut(feature) {
            if candidate.as_ref().is_some_and(|current| {
                reference_plane_frame_key(&current.frame) != reference_plane_frame_key(&frame.frame)
            }) {
                *candidate = None;
            }
        } else {
            candidates.insert(feature.to_owned(), Some(frame));
        }
    }
    fn unique(candidates: HashMap<String, Option<SupportFrame>>) -> HashMap<String, SupportFrame> {
        candidates
            .into_iter()
            .filter_map(|(feature, frame)| Some((feature, frame?)))
            .collect()
    }

    let cache = context.cache;
    let shared_plane_frames = context.plane_frames;
    let mut candidates = HashMap::<String, Option<SupportFrame>>::new();
    let mut main_candidates = HashMap::<String, Option<SupportFrame>>::new();
    for lane in lanes {
        let main = !super::assembly::is_supplemental_config_lane(lane);
        let cached = cache.and_then(|cache| cache.get(lane));
        let owned_objects;
        let objects = if let Some(cached) = cached {
            cached.profile_objects()
        } else {
            owned_objects = profile_objects(histories, lane);
            &owned_objects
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
            let Some(interval) = profile_interval(objects, feature) else {
                continue;
            };
            let Some(frame) = feature_input_support_frame_with_cache(
                cached,
                &lane.native_payload,
                plane_frames,
                plane_index,
                context.walk(lane),
                interval,
            ) else {
                continue;
            };
            if main {
                admit(&mut main_candidates, feature.id.as_str(), frame);
            }
            admit(&mut candidates, feature.id.as_str(), frame);
        }
    }
    SketchFeatureFrames {
        all: unique(candidates),
        main: unique(main_candidates),
    }
}

#[cfg(test)]
mod tests;
