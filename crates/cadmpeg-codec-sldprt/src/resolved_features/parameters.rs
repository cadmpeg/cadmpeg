//! Design parameter enrichment and scalar synchronisation.

use super::scalars::{stating, value_only_header_end_at, value_only_value_offset, FeatureObjects};
use super::stream_votes::{Reading, StreamVotes};
use crate::classification::FeatureInputRelationFamily;
use crate::records::{
    indexed_features, FeatureInputClass, FeatureInputLane, FeatureInputName, FeatureInputScalar,
};
use crate::stored::NATIVE_TO_IR;
use cadmpeg_core::decode::u64_from_index;
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScalarUnit {
    Native,
    Length,
    Angle,
    Count,
}

struct ScalarOwners<'a> {
    referenced: HashMap<&'a str, Vec<usize>>,
    unreferenced: Vec<(u64, usize)>,
}

impl<'a> ScalarOwners<'a> {
    fn new(scalars: &'a [FeatureInputScalar]) -> Self {
        let mut referenced = HashMap::<_, Vec<_>>::new();
        let mut unreferenced = Vec::new();
        for (index, scalar) in scalars.iter().enumerate() {
            match scalar.feature_ref.as_deref() {
                Some(feature) => referenced.entry(feature).or_default().push(index),
                None => unreferenced.push((scalar.offset, index)),
            }
        }
        unreferenced.sort_unstable();
        Self {
            referenced,
            unreferenced,
        }
    }

    fn owned(&self, feature: &str, start: u64, end: Option<u64>) -> Vec<usize> {
        let first = self
            .unreferenced
            .partition_point(|&(offset, _)| offset <= start);
        let last = end.map_or(self.unreferenced.len(), |end| {
            self.unreferenced
                .partition_point(|&(offset, _)| offset < end)
        });
        let mut owned = self.referenced.get(feature).cloned().unwrap_or_default();
        owned.extend(
            self.unreferenced
                .get(first..last)
                .into_iter()
                .flatten()
                .map(|&(_, index)| index),
        );
        owned.sort_unstable();
        owned
    }
}

struct DeclaredParameters<'a> {
    classes: Vec<&'a FeatureInputClass>,
    name_offsets: Vec<u64>,
}

impl<'a> DeclaredParameters<'a> {
    fn new(lane: &'a FeatureInputLane) -> Self {
        let mut classes = lane.classes.iter().collect::<Vec<_>>();
        classes.sort_by_key(|class| class.offset);
        let mut name_offsets = lane
            .names
            .iter()
            .map(|name| name.offset)
            .collect::<Vec<_>>();
        name_offsets.sort_unstable();
        Self {
            classes,
            name_offsets,
        }
    }

    fn class_of(&self, name: &FeatureInputName) -> Option<&'a FeatureInputClass> {
        let before = self
            .classes
            .partition_point(|class| class.offset < name.offset);
        let class = *self.classes.get(before.checked_sub(1)?)?;
        let after_class = self
            .name_offsets
            .partition_point(|&offset| offset <= class.offset);
        let before_name = self
            .name_offsets
            .partition_point(|&offset| offset < name.offset);
        (after_class >= before_name).then_some(class)
    }
}

/// The unit of the scalar of a relation of `family`: an angle or a length.
pub(super) fn relation_unit(family: FeatureInputRelationFamily) -> ScalarUnit {
    match family {
        FeatureInputRelationFamily::Angle => ScalarUnit::Angle,
        FeatureInputRelationFamily::LineLineDistance
        | FeatureInputRelationFamily::PointPointDistance
        | FeatureInputRelationFamily::PointLineDistance
        | FeatureInputRelationFamily::PointPointHorizontalDistance
        | FeatureInputRelationFamily::PointPointVerticalDistance
        | FeatureInputRelationFamily::CircleDiameter => ScalarUnit::Length,
    }
}

/// The unit of each scalar of a stream.
pub(super) struct ScalarUnits<'a> {
    classes: HashMap<&'a str, ScalarUnit>,
    relations: HashMap<&'a str, ScalarUnit>,
}

impl<'a> ScalarUnits<'a> {
    pub(super) fn new(
        lane: &'a FeatureInputLane,
        names_by_id: &HashMap<&str, &'a FeatureInputName>,
    ) -> Self {
        use crate::records::ArchiveParameterClass;

        let declared = DeclaredParameters::new(lane);
        let class = |scalar: &FeatureInputScalar| match scalar.archive_class {
            Some(ArchiveParameterClass::Length) => Some(ScalarUnit::Length),
            Some(ArchiveParameterClass::Angle) => Some(ScalarUnit::Angle),
            Some(_) | None => {
                let name = names_by_id.get(scalar.name.as_str())?;
                match declared.class_of(name)?.name.as_str() {
                    "moLengthParameter_c" => Some(ScalarUnit::Length),
                    "moAngleParameter_c" => Some(ScalarUnit::Angle),
                    _ => None,
                }
            }
        };
        let bindings = lane.relation_bindings.iter();
        let bindings =
            bindings.map(|binding| (binding.scalar_ref.as_str(), relation_unit(binding.family)));
        let instances = lane.relation_instances.iter().flat_map(|instance| {
            let unit = relation_unit(instance.family);
            instance
                .scalar_refs()
                .iter()
                .map(move |id| (id.as_str(), unit))
        });
        Self {
            classes: lane
                .scalars
                .iter()
                .filter_map(|scalar| Some((scalar.id.as_str(), class(scalar)?)))
                .collect(),
            relations: bindings.chain(instances).collect(),
        }
    }

    /// The unit that the parameter class of the scalar gives.
    pub(super) fn of_class(&self, scalar: &str) -> Option<ScalarUnit> {
        self.classes.get(scalar).copied()
    }

    /// The unit that a relation gives, else the one of the parameter class.
    pub(super) fn of(&self, scalar: &str) -> Option<ScalarUnit> {
        let relation = self.relations.get(scalar).copied();
        relation.or_else(|| self.of_class(scalar))
    }
}

pub(crate) struct LaneScalars<'l, 'f> {
    lane: &'l FeatureInputLane,
    padded: bool,
    names_by_id: HashMap<&'l str, &'l FeatureInputName>,
    owners: ScalarOwners<'l>,
    objects: FeatureObjects<'l, 'f>,
    units: ScalarUnits<'l>,
}

impl<'l, 'f> LaneScalars<'l, 'f> {
    pub(crate) fn new(lane: &'l FeatureInputLane, objects: FeatureObjects<'l, 'f>) -> Self {
        let padded = super::scalars::padded_header(&lane.native_payload, &lane.names);
        let names_by_id = lane
            .names
            .iter()
            .map(|name| (name.id.as_str(), name))
            .collect::<HashMap<_, _>>();
        let owners = ScalarOwners::new(&lane.scalars);
        let units = ScalarUnits::new(lane, &names_by_id);
        Self {
            lane,
            padded,
            names_by_id,
            owners,
            objects,
            units,
        }
    }

    pub(super) fn padded(&self) -> bool {
        self.padded
    }

    pub(crate) fn name(&self, scalar: &FeatureInputScalar) -> Option<&'l FeatureInputName> {
        self.names_by_id.get(scalar.name.as_str()).copied()
    }

    pub(crate) fn is_value_only(&self, scalar: &FeatureInputScalar) -> bool {
        self.name(scalar).is_some_and(|name| {
            value_only_scalar_offset(&self.lane.native_payload, name, self.padded)
                == usize::try_from(scalar.offset).ok()
        })
    }

    pub(crate) fn resolved_unit(
        &self,
        scalar_id: &str,
        feature: &crate::records::Feature,
        name: &str,
    ) -> Option<ScalarUnit> {
        self.unit(scalar_id)
            .or_else(|| scalar_unit_from_feature_parameter(feature, name))
    }

    pub(crate) fn keeps_value_only(
        &self,
        scalar: &FeatureInputScalar,
        feature: &crate::records::Feature,
        name: &str,
        is_count: bool,
    ) -> bool {
        if is_count {
            return true;
        }
        let Some(thin_unit) = thin_revolve_scalar_unit(feature, name) else {
            return false;
        };
        if let Some(unit) = self.resolved_unit(scalar.id.as_str(), feature, name) {
            return unit == thin_unit;
        }
        match scalar.archive_class {
            None => true,
            Some(crate::records::ArchiveParameterClass::Length) => thin_unit == ScalarUnit::Length,
            Some(crate::records::ArchiveParameterClass::Angle) => thin_unit == ScalarUnit::Angle,
            _ => false,
        }
    }

    pub(crate) fn owner_id<'a>(&'a self, scalar: &'a FeatureInputScalar) -> Option<&'a str> {
        if let Some(feature) = scalar.feature_ref.as_deref() {
            return Some(feature);
        }
        let (_, feature) = self
            .objects
            .before(usize::try_from(scalar.offset).ok()?)
            .last()?;
        Some(feature.id.as_str())
    }

    pub(crate) fn unit(&self, scalar: &str) -> Option<ScalarUnit> {
        self.units.of(scalar)
    }

    pub(super) fn class_unit(&self, scalar: &str) -> Option<ScalarUnit> {
        self.units.of_class(scalar)
    }

    pub(super) fn owned(
        &self,
        feature: &crate::records::Feature,
        require_interval: bool,
    ) -> Option<Vec<&'l FeatureInputScalar>> {
        let interval = self.objects.interval(feature);
        if require_interval && interval.is_none() {
            return None;
        }
        let (start, end) = match interval {
            Some((start, end)) => (Some(u64_from_index(start)), end.map(u64_from_index)),
            None => (None, None),
        };
        let indices = match start {
            Some(start) => self.owners.owned(&feature.id, start, end),
            None => self
                .owners
                .referenced
                .get(feature.id.as_str())
                .cloned()
                .unwrap_or_default(),
        };
        Some(
            indices
                .into_iter()
                .filter_map(|index| self.lane.scalars.get(index))
                .collect(),
        )
    }
}

pub(crate) fn enrich_history_parameters<'a>(
    histories: &mut [crate::records::FeatureHistory],
    lanes: impl IntoIterator<Item = &'a FeatureInputLane>,
    replace_existing: bool,
    votes: &mut StreamVotes,
) {
    enrich_parameters(histories, lanes, replace_existing, votes, |_, _| {});
}

pub(crate) fn enrich_parameters<'a>(
    histories: &mut [crate::records::FeatureHistory],
    lanes: impl IntoIterator<Item = &'a FeatureInputLane>,
    replace_existing: bool,
    votes: &mut StreamVotes,
    mut observed: impl FnMut(&str, &str),
) {
    let mut candidates =
        BTreeMap::<(usize, usize, String), Vec<Reading<'_, (f64, ScalarUnit)>>>::new();
    let mut unread = BTreeMap::<(usize, usize, String), bool>::new();
    for lane in lanes {
        let active = votes.is_active(lane);
        let lane_scalars = LaneScalars::new(lane, FeatureObjects::new(histories, lane));
        let short_classes = super::scalars::short_header_witnesses(
            &lane.native_payload,
            &lane.names,
            lane_scalars.padded(),
        );
        let self_contained = crate::archive::resolved_count(&lane.native_payload).is_none();
        let has_unread = lane.scalars.iter().any(|scalar| scalar.value.is_none());
        let stated = if has_unread {
            super::parameter_classes::stated_parameters(lane, None)
        } else {
            HashMap::new()
        };
        let prior_stated = if !has_unread && self_contained && !short_classes.is_empty() {
            super::parameter_classes::stated_parameters(lane, None)
        } else {
            HashMap::new()
        };
        for ((history_index, feature_index), feature) in indexed_features(histories) {
            let Some(feature_scalars) = lane_scalars.owned(feature, true) else {
                continue;
            };
            let mut owned = BTreeMap::<&str, Vec<&FeatureInputScalar>>::new();
            for scalar in feature_scalars {
                let Some(name) = lane_scalars.name(scalar) else {
                    continue;
                };
                owned.entry(name.value.as_str()).or_default().push(scalar);
            }
            for (name, scalars) in owned {
                if let [scalar] = stating(scalars, |scalar| scalar.role).as_slice() {
                    let count = match stated.get(scalar.id.as_str()) {
                        Some(super::parameter_classes::Statement::Parameter(
                            super::parameter_classes::StatedParameter::Count(value),
                        )) => Some(*value),
                        _ => None,
                    };
                    let Some(value) = scalar
                        .value
                        .map(cadmpeg_ir::scalar::FiniteReal::get)
                        .or_else(|| count.map(f64::from))
                    else {
                        *unread
                            .entry((history_index, feature_index, name.to_owned()))
                            .or_default() |= active;
                        continue;
                    };
                    let value_only = lane_scalars.is_value_only(scalar);
                    let unit = if count.is_some() {
                        ScalarUnit::Count
                    } else {
                        lane_scalars
                            .resolved_unit(scalar.id.as_str(), feature, name)
                            .unwrap_or(ScalarUnit::Native)
                    };
                    if value_only
                        && !lane_scalars.keeps_value_only(scalar, feature, name, count.is_some())
                    {
                        let previously_recovered = self_contained
                            && matches!(
                                stated
                                    .get(scalar.id.as_str())
                                    .or_else(|| prior_stated.get(scalar.id.as_str())),
                                Some(super::parameter_classes::Statement::Parameter(
                                    super::parameter_classes::StatedParameter::Length(_)
                                        | super::parameter_classes::StatedParameter::Angle(_)
                                        | super::parameter_classes::StatedParameter::Scaler(_)
                                ))
                            );
                        if lane_scalars.name(scalar).is_some_and(|name| {
                            super::scalars::dimension_class_token(&lane.native_payload, name)
                                .is_some_and(|token| short_classes.contains(&token))
                        }) && usize::try_from(scalar.offset).ok().is_some_and(|offset| {
                            super::parameter_classes::count_cell(&lane.native_payload, offset)
                                .is_some_and(|cell| offset.checked_add(4) == Some(cell))
                        }) && !previously_recovered
                        {
                            *unread
                                .entry((history_index, feature_index, name.to_owned()))
                                .or_default() |= active;
                        }
                        continue;
                    }
                    candidates
                        .entry((history_index, feature_index, name.to_owned()))
                        .or_default()
                        .push((lane, Some((value, unit))));
                }
            }
        }
    }

    for (key, readings) in candidates {
        if unread.get(&key) == Some(&true) {
            continue;
        }
        let (history_index, feature_index, name) = key;
        let feature = &mut histories[history_index].features[feature_index];
        let value = if feature.parameters.contains_key(name.as_str()) {
            votes.decided(&readings).copied()
        } else {
            votes.settle(format!("{}/{name}", feature.id), &readings)
        };
        let Some((first, unit)) = value else {
            continue;
        };
        let source_dimension = feature.content.iter().any(|content| {
            matches!(content, crate::records::FeatureContent::Dimension(dimension) if dimension == &name)
        });
        if unit == ScalarUnit::Native
            && source_dimension
            && feature.parameters.contains_key(name.as_str())
        {
            continue;
        }
        if matches!(unit, ScalarUnit::Native | ScalarUnit::Count)
            && feature
                .parameters
                .get(name.as_str())
                .is_some_and(|expression| {
                    !native_scalar_matches_discrete_parameter(feature, &name, expression, first)
                })
        {
            continue;
        }
        let expression = match unit {
            ScalarUnit::Count => Some(format!("{first:.0}")),
            ScalarUnit::Native => crate::history::parameters::format_native_scalar(
                feature,
                &name,
                first,
                feature.parameters.get(name.as_str()).map(String::as_str),
            ),
            ScalarUnit::Length
                if feature
                    .parameters
                    .get(name.as_str())
                    .is_some_and(|expression| {
                        crate::history::literals::dimension_display(expression)
                            == Some(crate::design_read::parameters::DimensionDisplay::Diameter)
                    }) =>
            {
                crate::history::parameters::format_native_scalar(
                    feature,
                    &name,
                    first,
                    feature.parameters.get(name.as_str()).map(String::as_str),
                )
            }
            ScalarUnit::Length => cadmpeg_ir::scalar::Length::new(first * NATIVE_TO_IR)
                .map(crate::history::literals::format_length_mm),
            ScalarUnit::Angle => cadmpeg_ir::scalar::Angle::new(first)
                .map(crate::history::literals::format_angle_rad),
        };
        let Some(expression) = expression else {
            continue;
        };
        let Some(name) = cadmpeg_core::text::NonBlankString::new(name) else {
            continue;
        };
        if replace_existing {
            observed(&feature.id, name.as_str());
            feature.parameters.insert(name, expression);
        } else {
            feature.parameters.entry(name).or_insert(expression);
        }
    }
    for (history, feature, name) in unread.into_keys() {
        let Some(name) = cadmpeg_core::text::NonBlankString::new(name) else {
            continue;
        };
        histories[history].features[feature]
            .parameters
            .entry(name)
            .or_default();
    }
}

pub(crate) fn scalar_unit_from_feature_parameter(
    feature: &crate::records::Feature,
    name: &str,
) -> Option<ScalarUnit> {
    if let Some(unit) = thin_revolve_scalar_unit(feature, name) {
        return Some(unit);
    }
    if matches!(name, "D5" | "D6" | "D7")
        && crate::history::classify::matches_alnum_ascii(&feature.kind, b"cutextrudethin")
    {
        return Some(ScalarUnit::Length);
    }
    if crate::history::parameters::native_parameter_is_length(
        feature,
        name,
        feature.parameters.get(name).map(String::as_str),
    ) {
        return Some(ScalarUnit::Length);
    }
    let expression = feature.parameters.get(name)?;
    let source_sketch_dimension = crate::records::classify(feature)
        == Some(crate::classification::FeatureClass::Sketch)
        && feature.content.iter().any(|content| {
            matches!(content, crate::records::FeatureContent::Dimension(dimension) if dimension == name)
        });
    if source_sketch_dimension {
        return if crate::history::literals::parse_angle_rad(expression).is_some() {
            Some(ScalarUnit::Angle)
        } else {
            crate::history::literals::parse_dimension_display_length(expression)
                .map(|_| ScalarUnit::Length)
        };
    }
    if crate::history::project::modify::fillet_radius_parameter_has_native_display(
        feature, name, expression,
    ) {
        return Some(ScalarUnit::Length);
    }
    None
}

pub(super) fn thin_revolve_scalar_unit(
    feature: &crate::records::Feature,
    name: &str,
) -> Option<ScalarUnit> {
    if !crate::history::classify::is_thin_revolve(feature) {
        return None;
    }
    match name {
        "D1" if feature.parameters.get(name).is_some_and(|expression| {
            crate::history::literals::parse_angle_rad(expression).is_some()
        }) =>
        {
            Some(ScalarUnit::Angle)
        }
        "D3" | "D4"
            if crate::history::parameters::native_parameter_is_length(
                feature,
                name,
                feature.parameters.get(name).map(String::as_str),
            ) =>
        {
            Some(ScalarUnit::Length)
        }
        _ => None,
    }
}

pub(super) fn value_only_scalar_offset(
    payload: &[u8],
    name: &FeatureInputName,
    padded: bool,
) -> Option<usize> {
    let header_end = value_only_header_end_at(payload, name.end()?)?;
    Some(value_only_value_offset(payload, header_end, padded))
}

fn native_scalar_matches_discrete_parameter(
    feature: &crate::records::Feature,
    name: &str,
    expression: &str,
    value: f64,
) -> bool {
    match crate::history::parameters::parse_native_parameter_literal(feature, name, expression) {
        Some(crate::design_read::parameters::ParameterValue::Integer(expected)) => {
            crate::history::parameters::eval::exact_integer_f64(expected) == Some(value)
        }
        Some(crate::design_read::parameters::ParameterValue::Boolean(expected)) => {
            value == if expected { 1.0 } else { 0.0 }
        }
        _ => true,
    }
}

#[cfg(test)]
mod parameters_tests;
