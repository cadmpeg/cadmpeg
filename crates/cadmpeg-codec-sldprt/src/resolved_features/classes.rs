//! History feature class binding.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::is_class_token;
use super::operations::repeated_class_token;
use super::profiles::ExactProfiles;
use super::scalars::FeatureObjectNames;
use crate::classification::FeatureInputClassRole;
use crate::classification::{native_object_class, NativeClassKind};
use crate::history::WalkedClasses;
use crate::records::{FeatureInputClass, FeatureInputLane, FeatureInputName};
use cadmpeg_core::collections::insert_consistent;
use cadmpeg_core::decode::u64_from_index;
use std::borrow::Borrow;
use std::collections::{HashMap, HashSet};

use crate::records::{Feature, FeatureHistory, ObjectId};
use crate::sole::{sole, unanimous};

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
            .all(|pair| pair[0].ordinal.checked_add(1) == Some(pair[1].ordinal))
}

/// Bind the class of each record, and give the records whose class is an
/// assumption ([`HistoryClasses::assumed`]).
pub(crate) fn bind_history_classes<L: Borrow<FeatureInputLane>>(
    histories: &mut [FeatureHistory],
    lanes: &[L],
) -> HashSet<String> {
    let HistoryClasses { classes, assumed } = history_classes(histories, lanes);
    let features = histories.iter().flat_map(|history| &history.features);
    let assumed = features
        .zip(assumed)
        .filter(|(_, assumed)| *assumed)
        .map(|(feature, _)| feature.id.clone())
        .collect();
    let classes = classes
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
    assumed
}

/// The classes that the lanes declare at the objects with a number, each with the name of its
/// object.
struct DeclaredClasses<'a> {
    by_object: HashMap<u32, Vec<(&'a str, &'a str)>>,
    /// The numbers and the names of all objects.
    named: HashSet<(u32, &'a str)>,
}

impl<'a> DeclaredClasses<'a> {
    fn new(lanes: &[&'a FeatureInputLane]) -> Self {
        let mut by_object = HashMap::<u32, Vec<_>>::new();
        let mut named = HashSet::new();
        for lane in lanes {
            for (object, class, name) in declared_objects(&lane.classes, &lane.names) {
                by_object.entry(object).or_default().push((class, name));
            }
            named.extend(lane.names.iter().filter_map(|name| {
                let object = name.object_id.and_then(ObjectId::value)?;
                Some((object, name.value.as_str()))
            }));
        }
        Self { by_object, named }
    }

    /// The class of the object of `feature`. The objects of an inserted part keep the numbers of
    /// that part, so several objects can have one number, and the name tells them apart.
    fn of(&self, feature: &Feature) -> Option<&'a str> {
        let object = feature.source_value()?;
        let own = self.named.contains(&(object, feature.name.as_str()));
        let classes = self.by_object.get(&object)?.iter();
        let classes = classes.filter(|(_, name)| !own || *name == feature.name);
        unanimous(classes.map(|(class, _)| *class))
    }
}

pub(super) fn declared_objects<'a>(
    classes: &'a [FeatureInputClass],
    names: &'a [FeatureInputName],
) -> Vec<(u32, &'a str, &'a str)> {
    let names_by_offset = names
        .iter()
        .map(|name| (name.offset, name))
        .collect::<HashMap<_, _>>();
    classes
        .iter()
        .filter_map(|class| {
            let offset = class
                .offset
                .checked_add(6)?
                .checked_add(u64_from_index(class.name.len()))?;
            let name = names_by_offset.get(&offset)?;
            Some((
                name.object_id.and_then(ObjectId::value)?,
                class.name.as_str(),
                name.value.as_str(),
            ))
        })
        .collect()
}

pub(crate) fn walked_object_classes<'a>(
    lanes: impl IntoIterator<Item = &'a FeatureInputLane>,
    exact: &ExactProfiles,
) -> WalkedClasses {
    let mut classes = HashMap::<u32, Option<&str>>::new();
    let mut named = HashMap::<(u32, &str), Option<&str>>::new();
    for lane in lanes {
        for (object, class, name) in declared_objects(&lane.classes, &lane.names) {
            insert_consistent(&mut classes, object, class);
            insert_consistent(&mut named, (object, name), class);
        }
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
            insert_consistent(&mut named, (object, name.value.as_str()), class);
        }
    }
    let shared = named
        .into_iter()
        .filter(|((object, _), _)| matches!(classes.get(object), Some(None)))
        .filter_map(|((object, name), class)| Some(((object, name.to_owned()), class?.to_owned())))
        .collect();
    let by_object = classes
        .into_iter()
        .filter_map(|(object, class)| Some((object, class?.to_owned())))
        .collect();
    WalkedClasses { by_object, shared }
}

pub(crate) struct HistoryClasses<'a> {
    pub(crate) classes: Vec<Option<&'a str>>,
    /// Whether the class of the record is that of other records of its kind,
    /// or the one that the form of its dimensions suggests.
    assumed: Vec<bool>,
}

pub(crate) fn history_classes<'a, L: Borrow<FeatureInputLane>>(
    histories: &[FeatureHistory],
    lanes: &'a [L],
) -> HistoryClasses<'a> {
    let lanes = lanes.iter().map(Borrow::borrow).collect::<Vec<_>>();
    let lanes = lanes.as_slice();
    let features = histories
        .iter()
        .flat_map(|history| &history.features)
        .collect::<Vec<_>>();
    let mut bound = vec![None::<&str>; features.len()];
    let declared = DeclaredClasses::new(lanes);
    for (feature, bound) in features.iter().zip(&mut bound) {
        *bound = declared.of(feature);
    }

    let mut direct_classes_by_name = HashMap::<&str, Vec<&str>>::new();
    for lane in lanes {
        let names_by_offset = lane
            .names
            .iter()
            .map(|name| (name.offset, name.value.as_str()))
            .collect::<HashMap<_, _>>();
        for class in &lane.classes {
            let Some(name_offset) = class
                .offset
                .checked_add(6)
                .and_then(|offset| offset.checked_add(u64_from_index(class.name.len())))
            else {
                continue;
            };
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
    let names = features.iter().map(|feature| feature.name.as_str());
    let unique_names = cadmpeg_core::decode::unique_keys(names.filter(|name| !name.is_empty()));
    for (feature, bound) in features.iter().zip(&mut bound) {
        if bound.is_none()
            && feature.source_id.is_none()
            && unique_names.contains(feature.name.as_str())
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
            .filter_map(|class| {
                class
                    .offset
                    .checked_add(6)?
                    .checked_add(u64_from_index(class.name.len()))
            })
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
        let mut history_start = 0_usize;
        for history in histories {
            let Some(history_end) = history_start.checked_add(history.features.len()) else {
                break;
            };
            let history_bound = &mut bound[history_start..history_end];
            history_start = history_end;
            let index = sole(
                history
                    .features
                    .windows(6)
                    .enumerate()
                    .filter(|(index, records)| {
                        index.checked_add(6).is_some_and(|end| {
                            idless_legacy_startup_shape(records, &history_bound[*index..end])
                        })
                    })
                    .map(|(index, _)| index),
            );
            if let Some(index) = index {
                if let Some(end) = index.checked_add(6) {
                    for (bound, class) in history_bound[index..end].iter_mut().zip(classes) {
                        *bound = Some(*class);
                    }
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
    let mut assumed = vec![false; features.len()];
    for ((feature, bound), assumed) in features.iter().zip(&mut bound).zip(&mut assumed) {
        if bound.is_some() {
            continue;
        }
        if let Some([class]) = classes_by_type
            .get(feature.kind.as_str())
            .map(Vec::as_slice)
        {
            *bound = Some(*class);
            *assumed = true;
        }
    }

    let name_tokens = IndirectNameTokens::new(lanes);
    let mut classes_by_token = HashMap::<(&str, u16), Vec<&str>>::new();
    for (feature, bound) in features.iter().zip(&bound) {
        let Some(class) = bound else {
            continue;
        };
        for key in name_tokens.of(feature, &unique_names) {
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
            .of(feature, &unique_names)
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

    for ((feature, bound), assumed) in features.iter().zip(&mut bound).zip(&mut assumed) {
        if bound.is_none() {
            *bound = classless_dimension_schema_class(feature);
            *assumed = bound.is_some();
        }
    }
    HistoryClasses {
        classes: bound,
        assumed,
    }
}

/// The tokens of the objects with one name, each with its lane.
type NameTokens<'a> = Vec<(&'a str, u16)>;

struct IndirectNameTokens<'a> {
    /// The tokens of the objects with a number, by the number and the name.
    by_object: HashMap<u32, HashMap<&'a str, NameTokens<'a>>>,
    by_value: HashMap<&'a str, Vec<(&'a str, u16)>>,
    identified_by_value: HashMap<&'a str, Option<()>>,
}

impl<'a> IndirectNameTokens<'a> {
    fn new(lanes: &[&'a FeatureInputLane]) -> Self {
        let direct_name_offsets = lanes
            .iter()
            .flat_map(|lane| {
                lane.classes.iter().filter_map(|class| {
                    let offset = class
                        .offset
                        .checked_add(6)?
                        .checked_add(u64_from_index(class.name.len()))?;
                    Some((lane.id.as_str(), offset))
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
                if let Some(object) = object_id {
                    let by_name = tokens.by_object.entry(object).or_default();
                    by_name.entry(name.value.as_str()).or_default();
                    let identified = &mut tokens.identified_by_value;
                    cadmpeg_core::decode::insert_unique(identified, name.value.as_str(), ());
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
                    let by_name = tokens.by_object.entry(object_id).or_default();
                    by_name.entry(name.value.as_str()).or_default().push(key);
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

    /// The tokens of the object of `feature`: those of the object with its number and its name,
    /// or, where no object has both, those of all objects with its number.
    fn of(&self, feature: &Feature, unique_names: &HashSet<&str>) -> NameTokens<'a> {
        let name = feature.name.as_str();
        let Some(object) = feature.source_value() else {
            let tokens = self.by_value.get(name).filter(|_| {
                unique_names.contains(name) && self.identified_by_value.get(name) == Some(&Some(()))
            });
            return tokens.cloned().unwrap_or_default();
        };
        let Some(by_name) = self.by_object.get(&object) else {
            return Vec::new();
        };
        let own = by_name.get(name).cloned();
        own.unwrap_or_else(|| by_name.values().flatten().copied().collect())
    }
}

fn legacy_repeated_hole_wizard_classes<'h, 'a>(
    histories: &'h [FeatureHistory],
    classes: &[Option<&str>],
    lanes: &[&'a FeatureInputLane],
) -> HashMap<&'h str, &'a str> {
    let mut by_name = HashMap::<&str, Option<&Feature>>::new();
    let mut hole_shapes = HashSet::<&str>::new();
    let mut history_start = 0_usize;
    for history in histories {
        let Some(history_end) = history_start.checked_add(history.features.len()) else {
            break;
        };
        let history_classes = &classes[history_start..history_end];
        history_start = history_end;
        for feature in &history.features {
            if !feature.name.is_empty() {
                cadmpeg_core::decode::insert_unique(&mut by_name, &feature.name, feature);
            }
        }
        for (records, classes) in history.features.windows(3).zip(history_classes.windows(3)) {
            let [operation, first_sketch, second_sketch] = records else {
                continue;
            };
            if classes[0].is_none()
                && operation.source_id.is_none()
                && operation.xml_tag.eq_ignore_ascii_case("Feature")
                && operation.ordinal.checked_add(1) == Some(first_sketch.ordinal)
                && operation.ordinal.checked_add(2) == Some(second_sketch.ordinal)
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
            .filter_map(|class| {
                class
                    .offset
                    .checked_add(6)?
                    .checked_add(u64_from_index(class.name.len()))
            })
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
            crate::history::literals::dimension_display(expression)
                == Some(crate::design_read::parameters::DimensionDisplay::Diameter)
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
        unique_names: &HashSet<&str>,
    ) -> Vec<(&'a str, u16)> {
        let direct_name_offsets = lanes
            .iter()
            .flat_map(|lane| {
                lane.classes.iter().filter_map(|class| {
                    let offset = class
                        .offset
                        .checked_add(6)?
                        .checked_add(u64_from_index(class.name.len()))?;
                    Some((lane.id.as_str(), offset))
                })
            })
            .collect::<HashSet<_>>();
        let object_id = feature.source_value();
        let unique_idless_name = object_id.is_none()
            && unique_names.contains(feature.name.as_str())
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
        let has_number =
            |name: &FeatureInputName| name.object_id.and_then(ObjectId::value) == object_id;
        let mut names = lanes.iter().flat_map(|lane| &lane.names);
        let own = names.any(|name| has_number(name) && name.value == feature.name);
        let mut tokens = Vec::new();
        for lane in lanes {
            for name in lane.names.iter().filter(|name| {
                (object_id.is_none() || has_number(name))
                    && ((object_id.is_some() && !own) || name.value == feature.name)
                    && !direct_name_offsets.contains(&(lane.id.as_str(), name.offset))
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
            let names = features.iter().map(|feature| feature.name.as_str());
            let unique_names =
                cadmpeg_core::decode::unique_keys(names.filter(|name| !name.is_empty()));
            let tokens = IndirectNameTokens::new(&lanes);
            for feature in &features {
                let mut indexed = tokens.of(feature, &unique_names);
                let mut scanned = scanned_name_tokens(&lanes, feature, &unique_names);
                indexed.sort_unstable();
                scanned.sort_unstable();
                assert_eq!(indexed, scanned);
            }
        }
    }

    /// Two objects have the number 7. The class is declared at the one with the name `Node`.
    #[test]
    fn a_declared_class_is_that_of_the_object_with_the_name_of_the_record() {
        use crate::test_support::history::history;
        use crate::test_support::records::{input_class, input_name};

        let mut lane = bare_lane("lane");
        let class = "moDocsFolder_c";
        lane.classes = vec![input_class("class", "lane", 0, class)];
        let object = |id: &str, offset, name: &str| FeatureInputName {
            object_id: ObjectId::from_value(7),
            ..input_name(id, "lane", offset, name)
        };
        let declared = 6 + u64_from_index(class.len());
        lane.names = vec![
            object("node", declared, "Node"),
            object("sketch", 500, "Sketch1"),
        ];
        let lanes = [lane];
        let records = ["Node", "Sketch1", "Renamed"].map(|name| {
            let mut record = feature(0, name);
            record.name = name.into();
            record.source_id = FeatureSource::from_value(7);
            record
        });
        let histories = [history(records.to_vec())];
        let classes = super::history_classes(&histories, &lanes).classes;
        assert_eq!(classes, [Some(class), None, Some(class)]);
    }

    /// The lane of the configuration objects can declare the class of an object that the lanes of
    /// the resolved features do not hold.
    #[test]
    fn a_declared_class_of_a_configuration_object_is_a_walked_one() {
        use crate::test_support::records::{input_class, input_name};

        let mut lane = bare_lane("lane");
        let class = "moRevolution_c";
        let name = 6 + u64_from_index(class.len());
        lane.classes = vec![input_class("class", "lane", 0, class)];
        lane.names = vec![FeatureInputName {
            object_id: ObjectId::from_value(33),
            ..input_name("name", "lane", name, "Base")
        }];
        let exact = super::ExactProfiles::default();
        let classes = super::walked_object_classes([&lane], &exact);
        assert_eq!(classes.by_object, HashMap::from([(33, class.to_owned())]));
        assert_eq!(classes.shared, HashMap::new());
    }
}
