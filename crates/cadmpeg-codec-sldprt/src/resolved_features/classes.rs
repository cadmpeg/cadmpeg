//! History feature class binding.

use super::is_class_token;
use super::operations::repeated_class_token;
use super::profiles::ExactProfiles;
use super::scalars::FeatureObjectNames;
use crate::classification::{native_object_class, NativeClassKind};
use crate::records::{
    FeatureInputClass, FeatureInputClassRole, FeatureInputLane, FeatureInputName,
};
use cadmpeg_core::collections::insert_consistent;
use cadmpeg_core::decode::u64_from_index;
use std::borrow::Borrow;
use std::collections::{HashMap, HashSet};

use crate::records::{Feature, FeatureHistory, ObjectId};
use crate::sole::unanimous;

/// Recognize the source-less legacy plane/origin/sketch/extrusion prefix.
///
/// `classes` are the classes bound so far to `records`.
fn idless_legacy_startup_shape(records: &[Feature], classes: &[Option<&str>]) -> bool {
    let [front, top, right, origin, sketch, extrusion] = records else {
        return false;
    };
    if classes.iter().any(Option::is_some) {
        return false;
    }
    let plain = |record: &Feature| {
        record.source_id.is_none()
            && record.tree_parent.is_none()
            && record.xml_tag.eq_ignore_ascii_case("Feature")
            && record.properties.is_empty()
    };
    [front, top, right, origin, sketch, extrusion]
        .into_iter()
        .all(plain)
        && [front, top, right, origin]
            .into_iter()
            .all(|record| record.parameters.is_empty())
        && !extrusion.parameters.is_empty()
        && !front.kind.is_empty()
        && front.kind == top.kind
        && front.kind == right.kind
        && origin.kind != front.kind
        && sketch.kind != origin.kind
        && extrusion.kind != sketch.kind
        && [front, top, right, origin, sketch, extrusion]
            .windows(2)
            .all(|pair| pair[1].ordinal == pair[0].ordinal + 1)
}

/// Bind Keywords history records to their serialized feature-input object classes.
pub(crate) fn bind_history_classes<L: Borrow<FeatureInputLane>>(
    histories: &mut [FeatureHistory],
    lanes: &[L],
) {
    let classes = history_classes(histories, lanes)
        .into_iter()
        .map(|class| class.map(str::to_owned))
        .collect::<Vec<_>>();
    for (feature, class) in histories
        .iter_mut()
        .flat_map(|history| &mut history.features)
        .zip(classes)
    {
        feature.input_class = class;
    }
}

/// The classes that `lanes` declare for each object identifier: the class of each declaration that
/// the object's name record follows.
fn declared_object_classes<'a>(lanes: &[&'a FeatureInputLane]) -> HashMap<u32, Vec<&'a str>> {
    let mut classes = HashMap::<u32, Vec<&str>>::new();
    for lane in lanes {
        for (object, class) in declared_objects(&lane.classes, &lane.names) {
            classes.entry(object).or_default().push(class);
        }
    }
    classes
}

/// Each class of `classes` that declares an object, with the identifier that its name record of
/// `names` gives.
pub(super) fn declared_objects<'a>(
    classes: &'a [FeatureInputClass],
    names: &[FeatureInputName],
) -> Vec<(u32, &'a str)> {
    let names_by_offset = names
        .iter()
        .map(|name| (name.offset, name))
        .collect::<HashMap<_, _>>();
    classes
        .iter()
        .filter_map(|class| {
            let name =
                names_by_offset.get(&(class.offset + 6 + u64_from_index(class.name.len())))?;
            Some((
                name.object_id.and_then(ObjectId::value)?,
                class.name.as_str(),
            ))
        })
        .collect()
}

/// The class of each named object of `lanes`, by object identifier, from the archive walks:
/// the class that the walk of the object's lane gives the class tag before the object's name.
/// A name at or after the stop of a walk, and an identifier that two objects give different
/// classes, have none.
pub(crate) fn walked_object_classes(
    lanes: &[FeatureInputLane],
    exact: &ExactProfiles,
) -> HashMap<u32, String> {
    let mut classes = HashMap::<u32, Option<&str>>::new();
    for lane in lanes {
        let stop = exact.walk_stop(&lane.id).map(|stop| stop.at);
        for name in &lane.names {
            let class = usize::try_from(name.offset)
                .ok()
                .filter(|&offset| stop.is_none_or(|stop| offset < stop))
                .and_then(|offset| {
                    exact.class_of_tag_before(&lane.id, &lane.native_payload, offset)
                });
            let (Some(object), Some(class)) = (name.object_id.and_then(ObjectId::value), class)
            else {
                continue;
            };
            insert_consistent(&mut classes, object, class);
        }
    }
    classes
        .into_iter()
        .filter_map(|(object, class)| Some((object, class?.to_owned())))
        .collect()
}

/// The feature-input object class of every history feature, in history and
/// then feature order. The classes a feature already carries are not read.
pub(crate) fn history_classes<'a, L: Borrow<FeatureInputLane>>(
    histories: &[FeatureHistory],
    lanes: &'a [L],
) -> Vec<Option<&'a str>> {
    let lanes = lanes.iter().map(Borrow::borrow).collect::<Vec<_>>();
    let lanes = lanes.as_slice();
    let features = histories
        .iter()
        .flat_map(|history| &history.features)
        .collect::<Vec<_>>();
    let mut bound = vec![None::<&str>; features.len()];
    let classes_by_object = declared_object_classes(lanes);
    for (feature, bound) in features.iter().zip(&mut bound) {
        *bound = feature
            .source_value()
            .and_then(|object| unanimous(classes_by_object.get(&object)?).copied());
    }

    let mut direct_classes_by_name = HashMap::<&str, Vec<&str>>::new();
    for lane in lanes {
        let names_by_offset = lane
            .names
            .iter()
            .map(|name| (name.offset, name.value.as_str()))
            .collect::<HashMap<_, _>>();
        for class in &lane.classes {
            let name_offset = class.offset + 6 + u64_from_index(class.name.len());
            let Some(name) = names_by_offset.get(&name_offset) else {
                continue;
            };
            if class.role() != FeatureInputClassRole::Native {
                direct_classes_by_name
                    .entry(name)
                    .or_default()
                    .push(&class.name);
            }
        }
    }
    for classes in direct_classes_by_name.values_mut() {
        classes.sort_unstable_by(Ord::cmp);
        classes.dedup();
    }
    let mut history_name_counts = HashMap::<&str, usize>::new();
    for feature in &features {
        if !feature.name.is_empty() {
            *history_name_counts.entry(&feature.name).or_default() += 1;
        }
    }
    for (feature, bound) in features.iter().zip(&mut bound) {
        if bound.is_none()
            && feature.source_id.is_none()
            && history_name_counts.get(feature.name.as_str()) == Some(&1)
        {
            let Some([class]) = direct_classes_by_name
                .get(feature.name.as_str())
                .map(Vec::as_slice)
            else {
                continue;
            };
            *bound = Some(*class);
        }
    }

    let mut cosmetic_thread_classes = HashMap::<&str, Vec<&str>>::new();
    for lane in lanes {
        let mut declared = lane
            .classes
            .iter()
            .filter(|class| native_object_class(&class.name) == NativeClassKind::CosmeticThread)
            .map(|class| class.name.as_str())
            .collect::<Vec<_>>();
        declared.sort_by(Ord::cmp);
        declared.dedup();
        let [class] = declared.as_slice() else {
            continue;
        };
        let direct_name_offsets = lane
            .classes
            .iter()
            .map(|class| class.offset + 6 + u64_from_index(class.name.len()))
            .collect::<HashSet<_>>();
        let names = FeatureObjectNames::new(&lane.names);
        let mut groups = HashMap::<u16, Vec<&Feature>>::new();
        for (feature, _) in features
            .iter()
            .copied()
            .zip(&bound)
            .filter(|(_, bound)| bound.is_none())
        {
            let Some(name) = names.of(feature).filter(|name| {
                !direct_name_offsets.contains(&name.offset)
                    && name.object_id.and_then(ObjectId::value).is_some()
                    && name.value == feature.name
            }) else {
                continue;
            };
            let Some(token) = usize::try_from(name.offset)
                .ok()
                .and_then(|offset| repeated_class_token(&lane.native_payload, offset))
                .filter(|token| is_class_token(*token))
            else {
                continue;
            };
            groups.entry(token).or_default().push(feature);
        }
        for features in groups.values() {
            if features
                .iter()
                .all(|feature| cosmetic_thread_parameter_shape(feature))
            {
                for feature in features {
                    cosmetic_thread_classes
                        .entry(&feature.id)
                        .or_default()
                        .push(*class);
                }
            }
        }
    }
    for classes in cosmetic_thread_classes.values_mut() {
        classes.sort_by(Ord::cmp);
        classes.dedup();
    }
    for (feature, bound) in features.iter().zip(&mut bound) {
        if bound.is_some() {
            continue;
        }
        if let Some([class]) = cosmetic_thread_classes
            .get(feature.id.as_str())
            .map(Vec::as_slice)
        {
            *bound = Some(*class);
        }
    }

    let mut native_startups = Vec::<[&str; 6]>::new();
    for lane in lanes {
        let resolved = lane
            .classes
            .iter()
            .filter_map(|class| {
                matches!(
                    native_object_class(&class.name),
                    NativeClassKind::ReferencePlane
                        | NativeClassKind::OriginProfileFeature
                        | NativeClassKind::ProfileFeature
                        | NativeClassKind::Extrusion
                )
                .then_some(class.name.as_str())
            })
            .collect::<Vec<_>>();
        for classes in resolved.windows(4) {
            let [plane, origin, sketch, extrusion] = classes else {
                continue;
            };
            if native_object_class(plane) == NativeClassKind::ReferencePlane
                && native_object_class(origin) == NativeClassKind::OriginProfileFeature
                && native_object_class(sketch) == NativeClassKind::ProfileFeature
                && native_object_class(extrusion) == NativeClassKind::Extrusion
            {
                native_startups.push([plane, plane, plane, origin, sketch, extrusion]);
            }
        }
    }
    native_startups.sort_unstable_by(Ord::cmp);
    native_startups.dedup();
    if let [classes] = native_startups.as_slice() {
        let mut history_start = 0;
        for history in histories {
            let history_bound = &mut bound[history_start..history_start + history.features.len()];
            history_start += history.features.len();
            let (first, second) = {
                let mut candidates = history
                    .features
                    .windows(6)
                    .enumerate()
                    .filter(|(index, records)| {
                        idless_legacy_startup_shape(records, &history_bound[*index..*index + 6])
                    })
                    .map(|(index, _)| index);
                (candidates.next(), candidates.next())
            };
            if let (Some(index), None) = (first, second) {
                for (bound, class) in history_bound[index..index + 6].iter_mut().zip(classes) {
                    *bound = Some(*class);
                }
            }
        }
    }

    let mut classes_by_type = HashMap::<&str, Vec<&str>>::new();
    for (feature, bound) in features.iter().zip(&bound) {
        if let Some(class) = bound {
            classes_by_type
                .entry(&feature.kind)
                .or_default()
                .push(*class);
        }
    }
    for classes in classes_by_type.values_mut() {
        classes.sort_by(Ord::cmp);
        classes.dedup();
    }
    for (feature, bound) in features.iter().zip(&mut bound) {
        if bound.is_some() {
            continue;
        }
        if let Some([class]) = classes_by_type
            .get(feature.kind.as_str())
            .map(Vec::as_slice)
        {
            *bound = Some(*class);
        }
    }

    let name_tokens = IndirectNameTokens::new(lanes);
    let mut classes_by_token = HashMap::<(&str, u16), Vec<&str>>::new();
    for (feature, bound) in features.iter().zip(&bound) {
        let Some(class) = bound else {
            continue;
        };
        for &key in name_tokens.of(feature, &history_name_counts) {
            classes_by_token.entry(key).or_default().push(class);
        }
    }
    for classes in classes_by_token.values_mut() {
        classes.sort_by(Ord::cmp);
        classes.dedup();
    }
    for (feature, bound) in features.iter().zip(&mut bound) {
        if bound.is_some() {
            continue;
        }
        let mut candidates = name_tokens
            .of(feature, &history_name_counts)
            .iter()
            .filter_map(|key| match classes_by_token.get(key).map(Vec::as_slice) {
                Some([class]) => Some(*class),
                _ => None,
            })
            .collect::<Vec<_>>();
        candidates.sort_by(Ord::cmp);
        candidates.dedup();
        if let [class] = candidates.as_slice() {
            *bound = Some(*class);
        }
    }

    let legacy_hole_bindings = legacy_repeated_hole_wizard_classes(histories, &bound, lanes);
    for (feature, bound) in features.iter().zip(&mut bound) {
        if bound.is_none() {
            if let Some(class) = legacy_hole_bindings.get(feature.id.as_str()) {
                *bound = Some(*class);
            }
        }
    }

    for (feature, bound) in features.iter().zip(&mut bound) {
        if bound.is_none() {
            *bound = classless_dimension_schema_class(feature);
        }
    }
    bound
}

/// The `(lane id, repeated class token)` of every lane name that is not a
/// direct class declaration, keyed by the object the name identifies and by
/// its value.
struct IndirectNameTokens<'a> {
    by_object: HashMap<u32, Vec<(&'a str, u16)>>,
    by_value: HashMap<&'a str, Vec<(&'a str, u16)>>,
    /// Per value, how many names in every lane carry it with an object id.
    identified_by_value: HashMap<&'a str, usize>,
}

impl<'a> IndirectNameTokens<'a> {
    fn new(lanes: &[&'a FeatureInputLane]) -> Self {
        let direct_name_offsets = lanes
            .iter()
            .flat_map(|lane| {
                lane.classes.iter().map(|class| {
                    (
                        lane.id.as_str(),
                        class.offset + 6 + u64_from_index(class.name.len()),
                    )
                })
            })
            .collect::<HashSet<_>>();
        let mut tokens = Self {
            by_object: HashMap::new(),
            by_value: HashMap::new(),
            identified_by_value: HashMap::new(),
        };
        for lane in lanes {
            for name in &lane.names {
                let object_id = name.object_id.and_then(ObjectId::value);
                if object_id.is_some() {
                    *tokens
                        .identified_by_value
                        .entry(name.value.as_str())
                        .or_default() += 1;
                }
                if direct_name_offsets.contains(&(lane.id.as_str(), name.offset)) {
                    continue;
                }
                let Some(token) = usize::try_from(name.offset)
                    .ok()
                    .and_then(|offset| repeated_class_token(&lane.native_payload, offset))
                else {
                    continue;
                };
                let key = (lane.id.as_str(), token);
                if let Some(object_id) = object_id {
                    tokens.by_object.entry(object_id).or_default().push(key);
                }
                tokens
                    .by_value
                    .entry(name.value.as_str())
                    .or_default()
                    .push(key);
            }
        }
        tokens
    }

    /// The name tokens of `feature`: those of its object, or for a feature
    /// without one, those of its name when exactly one history feature and
    /// exactly one identified lane name carry that name.
    fn of(
        &self,
        feature: &Feature,
        history_name_counts: &HashMap<&str, usize>,
    ) -> &[(&'a str, u16)] {
        let tokens = match feature.source_value() {
            Some(object_id) => self.by_object.get(&object_id),
            None if history_name_counts.get(feature.name.as_str()) == Some(&1)
                && self.identified_by_value.get(feature.name.as_str()) == Some(&1) =>
            {
                self.by_value.get(feature.name.as_str())
            }
            None => None,
        };
        tokens.map_or(&[], Vec::as_slice)
    }
}

/// `classes` are the classes bound so far to the features of `histories`, in
/// history and then feature order.
fn legacy_repeated_hole_wizard_classes<'h, 'a>(
    histories: &'h [FeatureHistory],
    classes: &[Option<&str>],
    lanes: &[&'a FeatureInputLane],
) -> HashMap<&'h str, &'a str> {
    let mut by_name = HashMap::<&str, Option<&Feature>>::new();
    let mut hole_shapes = HashSet::<&str>::new();
    let mut history_start = 0;
    for history in histories {
        let history_classes = &classes[history_start..history_start + history.features.len()];
        history_start += history.features.len();
        for feature in &history.features {
            if !feature.name.is_empty() {
                by_name
                    .entry(&feature.name)
                    .and_modify(|candidate| *candidate = None)
                    .or_insert(Some(feature));
            }
        }
        for (records, classes) in history.features.windows(3).zip(history_classes.windows(3)) {
            let [operation, first_sketch, second_sketch] = records else {
                continue;
            };
            if classes[0].is_none()
                && operation.source_id.is_none()
                && operation.xml_tag.eq_ignore_ascii_case("Feature")
                && first_sketch.ordinal == operation.ordinal + 1
                && second_sketch.ordinal == operation.ordinal + 2
                && classes[1..].iter().all(|class| {
                    class.is_some_and(|class| {
                        native_object_class(class) == NativeClassKind::ProfileFeature
                    })
                })
            {
                hole_shapes.insert(operation.id.as_str());
            }
        }
    }

    let mut bindings = HashMap::new();
    for lane in lanes {
        let mut declared = lane
            .classes
            .iter()
            .filter(|class| native_object_class(&class.name) == NativeClassKind::HoleWizard)
            .map(|class| class.name.as_str())
            .collect::<Vec<_>>();
        declared.sort_unstable_by(Ord::cmp);
        declared.dedup();
        let [class] = declared.as_slice() else {
            continue;
        };
        let direct_name_offsets = lane
            .classes
            .iter()
            .map(|class| class.offset + 6 + u64_from_index(class.name.len()))
            .collect::<HashSet<_>>();
        let mut groups = HashMap::<u16, Vec<&Feature>>::new();
        for name in &lane.names {
            if direct_name_offsets.contains(&name.offset) {
                continue;
            }
            let Some(feature) = by_name.get(name.value.as_str()).copied().flatten() else {
                continue;
            };
            let Some(token) = usize::try_from(name.offset)
                .ok()
                .and_then(|offset| repeated_class_token(&lane.native_payload, offset))
                .filter(|token| is_class_token(*token))
            else {
                continue;
            };
            groups.entry(token).or_default().push(feature);
        }
        for features in groups.values() {
            if features
                .iter()
                .all(|feature| hole_shapes.contains(feature.id.as_str()))
            {
                for feature in features {
                    bindings.insert(feature.id.as_str(), *class);
                }
            }
        }
    }
    bindings
}

fn classless_dimension_schema_class(feature: &crate::records::Feature) -> Option<&'static str> {
    if !feature.xml_tag.eq_ignore_ascii_case("Feature")
        || feature.parameters.is_empty()
        || feature.content.len() != feature.parameters.len()
    {
        return None;
    }
    if feature.parameters.len() > 2
        || !feature.parameters.keys().all(|name| {
            feature.content.iter().filter(|content| matches!(content,
                crate::records::FeatureContent::Dimension(candidate) if candidate == name.as_str()
            )).count() == 1
        })
    {
        return None;
    }
    if cosmetic_thread_parameter_shape(feature) {
        return Some("moCosmeticThread_c");
    }
    if feature.parameters.len() == 2
        && feature
            .parameters
            .keys()
            .all(|name| matches!(name.as_str(), "D1" | "D2"))
        && feature
            .parameters
            .get("D1")
            .and_then(|value| crate::history::literals::parse_positive_dimension_length_mm(value))
            .is_some()
        && feature
            .parameters
            .get("D2")
            .filter(|value| {
                let value = value.trim();
                value.ends_with("deg") || value.ends_with('°') || value.ends_with("rad")
            })
            .and_then(|value| crate::history::literals::parse_angle_rad(value))
            .is_some_and(|angle| angle.get() > 0.0 && angle.get() < std::f64::consts::PI)
    {
        return Some("Chamfer_c");
    }
    None
}

fn cosmetic_thread_parameter_shape(feature: &crate::records::Feature) -> bool {
    feature.xml_tag.eq_ignore_ascii_case("Feature")
        && feature
            .parameters
            .keys()
            .all(|name| matches!(name.as_str(), "D1" | "D2"))
        && feature.parameters.get("D2").is_some_and(|expression| {
            let expression = expression.trim();
            expression.starts_with("<MOD-DIAM>") || expression.starts_with("&lt;MOD-DIAM&gt;")
        })
}

#[cfg(test)]
mod idless_history_binding_tests {
    use super::super::component_paths::profile_owns_intervening_sketch_blocks;
    use super::{repeated_class_token, IndirectNameTokens};
    use crate::records::FeatureInputClass;
    use crate::records::FeatureInputLane;
    use crate::records::FeatureSource;
    use crate::records::ObjectId;
    use crate::records::{Feature, FeatureInputName};
    use crate::test_support::history::bare_feature;
    use crate::test_support::history::bare_lane;
    use cadmpeg_core::decode::u64_from_index;
    use std::collections::{HashMap, HashSet};

    fn feature(ordinal: u32, kind: &str) -> Feature {
        Feature {
            ordinal,
            name: format!("name-{ordinal}"),
            kind: kind.into(),
            ..bare_feature(&format!("feature-{ordinal}"))
        }
    }

    #[test]
    fn incomplete_block_graph_does_not_bind_a_profile() {
        let profile = feature(0, "sketch");
        let mut instance = feature(1, "block instance");
        instance.input_class = Some("moSketchBlockInst_c".into());
        instance.source_id = FeatureSource::from_value(25);
        instance.properties.insert(
            cadmpeg_core::nonblank_literal!("BlockDefinition"),
            "23".into(),
        );
        let mut referenced = feature(2, "block");
        referenced.input_class = Some("moSketchBlockDef_c".into());
        referenced.source_id = FeatureSource::from_value(23);
        let mut unused = feature(3, "block");
        unused.input_class = Some("moSketchBlockDef_c".into());
        unused.source_id = FeatureSource::from_value(24);

        assert!(!profile_owns_intervening_sketch_blocks(
            &profile,
            [&instance, &referenced, &unused]
        ));
        assert!(!profile_owns_intervening_sketch_blocks(
            &profile,
            [&referenced]
        ));

        let mut second_instance = feature(4, "block instance");
        second_instance.input_class = Some("moSketchBlockInst_c".into());
        second_instance.source_id = FeatureSource::from_value(26);
        second_instance.properties.insert(
            cadmpeg_core::nonblank_literal!("BlockDefinition"),
            "23".into(),
        );
        assert!(profile_owns_intervening_sketch_blocks(
            &profile,
            [&instance, &second_instance, &referenced]
        ));
        second_instance.properties.insert(
            cadmpeg_core::nonblank_literal!("BlockDefinition"),
            "24".into(),
        );
        assert!(!profile_owns_intervening_sketch_blocks(
            &profile,
            [&instance, &second_instance, &referenced]
        ));
    }

    fn scanned_name_tokens<'a>(
        lanes: &[&'a FeatureInputLane],
        feature: &Feature,
        history_name_counts: &HashMap<&str, usize>,
    ) -> Vec<(&'a str, u16)> {
        let direct_name_offsets = lanes
            .iter()
            .flat_map(|lane| {
                lane.classes.iter().map(|class| {
                    (
                        lane.id.as_str(),
                        class.offset + 6 + u64_from_index(class.name.len()),
                    )
                })
            })
            .collect::<HashSet<_>>();
        let object_id = feature.source_value();
        let unique_idless_name = object_id.is_none()
            && history_name_counts.get(feature.name.as_str()) == Some(&1)
            && lanes
                .iter()
                .flat_map(|lane| &lane.names)
                .filter(|name| {
                    name.object_id.and_then(ObjectId::value).is_some() && name.value == feature.name
                })
                .count()
                == 1;
        if object_id.is_none() && !unique_idless_name {
            return Vec::new();
        }
        let mut tokens = Vec::new();
        for lane in lanes {
            for name in lane.names.iter().filter(|name| {
                object_id.map_or(name.value == feature.name, |object_id| {
                    name.object_id.and_then(ObjectId::value) == Some(object_id)
                }) && !direct_name_offsets.contains(&(lane.id.as_str(), name.offset))
            }) {
                let Ok(offset) = usize::try_from(name.offset) else {
                    continue;
                };
                if let Some(token) = repeated_class_token(&lane.native_payload, offset) {
                    tokens.push((lane.id.as_str(), token));
                }
            }
        }
        tokens
    }

    #[test]
    fn indexed_name_tokens_match_the_per_feature_lane_scan() {
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = |bound: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % bound
        };
        let values = ["a", "b", "c", ""];
        for _ in 0..200 {
            let lane_ids = ["lane-a", "lane-b", "lane-a"];
            let lanes = lane_ids
                .iter()
                .enumerate()
                .map(|(lane_index, lane_id)| {
                    let payload = (0..24)
                        .map(|_| u8::try_from(next(256)).expect("byte"))
                        .collect::<Vec<_>>();
                    let classes = (0..next(3))
                        .map(|ordinal| FeatureInputClass {
                            id: format!("class-{lane_index}-{ordinal}"),
                            parent: (*lane_id).into(),
                            ordinal: u32::try_from(ordinal).expect("ordinal"),
                            offset: next(8),
                            name: "moX_c".into(),
                        })
                        .collect();
                    let names = (0..next(8))
                        .map(|ordinal| FeatureInputName {
                            id: format!("name-{lane_index}-{}", next(3)),
                            parent: (*lane_id).into(),
                            ordinal: u32::try_from(ordinal).expect("ordinal"),
                            offset: next(30),
                            object_id: ObjectId::from_value(
                                u32::try_from(next(4)).expect("object id"),
                            ),
                            value: values[usize::try_from(next(4)).expect("value")].into(),
                        })
                        .collect();
                    FeatureInputLane {
                        native_payload: payload.into(),
                        classes,
                        names,
                        ..bare_lane(lane_id)
                    }
                })
                .collect::<Vec<_>>();
            let lanes = lanes.iter().collect::<Vec<_>>();
            let features = (0..6)
                .map(|ordinal| {
                    let mut feature = feature(ordinal, "kind");
                    feature.source_id =
                        FeatureSource::from_value(u32::try_from(next(5)).expect("source"));
                    feature.name = values[usize::try_from(next(4)).expect("value")].into();
                    feature
                })
                .collect::<Vec<_>>();
            let mut history_name_counts = HashMap::<&str, usize>::new();
            for feature in &features {
                if !feature.name.is_empty() {
                    *history_name_counts.entry(&feature.name).or_default() += 1;
                }
            }
            let tokens = IndirectNameTokens::new(&lanes);
            for feature in &features {
                let mut indexed = tokens.of(feature, &history_name_counts).to_vec();
                let mut scanned = scanned_name_tokens(&lanes, feature, &history_name_counts);
                indexed.sort_unstable();
                scanned.sort_unstable();
                assert_eq!(indexed, scanned);
            }
        }
    }
}
