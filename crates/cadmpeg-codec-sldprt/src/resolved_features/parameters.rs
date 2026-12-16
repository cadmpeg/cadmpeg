//! Design parameter enrichment and scalar synchronisation.

use super::scalars::{value_only_value_offset, FeatureObjectNames};
use super::{NAME_MARKER, VALUE_ONLY_SCALAR_HEADER};
use crate::records::{
    FeatureInputClass, FeatureInputLane, FeatureInputName, FeatureInputRelationFamily,
    FeatureInputScalar, FeatureInputScalarRole,
};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScalarUnit {
    Native,
    Length,
    Angle,
    Count,
}

/// A lane's scalars by owner. A scalar naming a feature belongs to it; an
/// unreferenced scalar belongs to the object whose open span holds its offset.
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

    /// Indices, in scalar order, of the scalars `feature` owns over the span
    /// after `start` and before `end`.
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

/// A lane's class declarations and name records in offset order.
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

    /// The last class declared before `name`, the later of two at one
    /// offset, when no other name lies between them.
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

/// Project stored dimension values into native feature parameters.
pub(crate) fn enrich_history_parameters<'a>(
    histories: &mut [crate::records::FeatureHistory],
    lanes: impl IntoIterator<Item = &'a FeatureInputLane>,
    replace_existing: bool,
) {
    enrich_parameters(histories, lanes, replace_existing, |_, _| {});
}

pub(crate) fn enrich_parameters<'a>(
    histories: &mut [crate::records::FeatureHistory],
    lanes: impl IntoIterator<Item = &'a FeatureInputLane>,
    replace_existing: bool,
    mut observed: impl FnMut(&str, &str),
) {
    let mut candidates = BTreeMap::<(usize, usize, String), Vec<(f64, ScalarUnit)>>::new();
    let mut unread = HashSet::<(usize, usize, String)>::new();
    for lane in lanes {
        let padded = super::scalars::padded_header(&lane.native_payload, &lane.names);
        let short_classes =
            super::scalars::short_header_witnesses(&lane.native_payload, &lane.names, padded);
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
        let names_by_id = lane
            .names
            .iter()
            .map(|name| (name.id.as_str(), name))
            .collect::<HashMap<_, _>>();
        let relation_unit = |family| match family {
            FeatureInputRelationFamily::Angle => ScalarUnit::Angle,
            FeatureInputRelationFamily::LineLineDistance
            | FeatureInputRelationFamily::PointPointDistance
            | FeatureInputRelationFamily::PointLineDistance
            | FeatureInputRelationFamily::PointPointHorizontalDistance
            | FeatureInputRelationFamily::PointPointVerticalDistance
            | FeatureInputRelationFamily::CircleDiameter => ScalarUnit::Length,
        };
        let declared = DeclaredParameters::new(lane);
        let units = lane
            .scalars
            .iter()
            .filter_map(|scalar| {
                match scalar.archive_class {
                    Some(crate::records::ArchiveParameterClass::Length) => {
                        return Some((scalar.id.as_str(), ScalarUnit::Length));
                    }
                    Some(crate::records::ArchiveParameterClass::Angle) => {
                        return Some((scalar.id.as_str(), ScalarUnit::Angle));
                    }
                    Some(_) | None => {}
                }
                let name = names_by_id.get(scalar.name.as_str())?;
                let parameter_class = declared.class_of(name)?;
                let unit = match parameter_class.name.as_str() {
                    "moLengthParameter_c" => ScalarUnit::Length,
                    "moAngleParameter_c" => ScalarUnit::Angle,
                    _ => return None,
                };
                Some((scalar.id.as_str(), unit))
            })
            .chain(
                lane.relation_bindings
                    .iter()
                    .map(|binding| (binding.scalar_ref.as_str(), relation_unit(binding.family))),
            );
        let mut scalar_units = units.collect::<HashMap<_, _>>();
        for relation in &lane.relation_instances {
            let unit = relation_unit(relation.family);
            for scalar in relation.scalar_refs() {
                scalar_units.insert(scalar.as_str(), unit);
            }
        }
        let object_names = FeatureObjectNames::new(&lane.names);
        let mut starts = Vec::<(u64, usize, usize)>::new();
        for (history_index, history) in histories.iter().enumerate() {
            for (feature_index, feature) in history.features.iter().enumerate() {
                let Some(name) = object_names.of(feature) else {
                    continue;
                };
                starts.push((name.offset, history_index, feature_index));
            }
        }
        starts.sort_by_key(|left| left.0);
        let owners = ScalarOwners::new(&lane.scalars);
        for (index, &(start, history_index, feature_index)) in starts.iter().enumerate() {
            let end = starts.get(index + 1).map(|next| next.0);
            let feature = &histories[history_index].features[feature_index];
            let mut owned = BTreeMap::<&str, Vec<&FeatureInputScalar>>::new();
            for scalar in owners
                .owned(&feature.id, start, end)
                .into_iter()
                .filter_map(|index| lane.scalars.get(index))
            {
                let Some(name) = names_by_id.get(scalar.name.as_str()) else {
                    continue;
                };
                owned.entry(name.value.as_str()).or_default().push(scalar);
            }
            for (name, scalars) in owned {
                let driving = scalars
                    .iter()
                    .copied()
                    .filter(|scalar| scalar.role == FeatureInputScalarRole::Driving)
                    .collect::<Vec<_>>();
                let candidates_for_name = if driving.is_empty() {
                    scalars
                        .into_iter()
                        .filter(|scalar| scalar.role == FeatureInputScalarRole::Native)
                        .collect()
                } else {
                    driving
                };
                if let [scalar] = candidates_for_name.as_slice() {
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
                        unread.insert((history_index, feature_index, name.to_owned()));
                        continue;
                    };
                    let value_only = names_by_id.get(scalar.name.as_str()).is_some_and(|name| {
                        value_only_scalar_offset(&lane.native_payload, name, padded)
                            == usize::try_from(scalar.offset).ok()
                    });
                    let unit = if count.is_some() {
                        ScalarUnit::Count
                    } else {
                        scalar_units
                            .get(scalar.id.as_str())
                            .copied()
                            .or_else(|| scalar_unit_from_feature_parameter(feature, name))
                            .unwrap_or(ScalarUnit::Native)
                    };
                    let thin_revolve_value = thin_revolve_scalar_unit(feature, name) == Some(unit);
                    if value_only && count.is_none() && !thin_revolve_value {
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
                        if names_by_id.get(scalar.name.as_str()).is_some_and(|name| {
                            super::scalars::dimension_class_token(&lane.native_payload, name)
                                .is_some_and(|token| short_classes.contains(&token))
                        }) && usize::try_from(scalar.offset).ok().is_some_and(|offset| {
                            super::parameter_classes::count_cell(&lane.native_payload, offset)
                                .is_some_and(|cell| offset.checked_add(4) == Some(cell))
                        }) && !previously_recovered
                        {
                            unread.insert((history_index, feature_index, name.to_owned()));
                        }
                        continue;
                    }
                    candidates
                        .entry((history_index, feature_index, name.to_owned()))
                        .or_default()
                        .push((value, unit));
                }
            }
        }
    }

    for ((history_index, feature_index, name), values) in candidates {
        let Some((&(first, unit), rest)) = values.split_first() else {
            continue;
        };
        if rest.iter().any(|(value, candidate_unit)| {
            value.to_bits() != first.to_bits() || *candidate_unit != unit
        }) {
            continue;
        }
        let feature = &mut histories[history_index].features[feature_index];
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
                        crate::history::literals::strip_diameter_modifier(expression).is_some()
                    }) =>
            {
                crate::history::parameters::format_native_scalar(
                    feature,
                    &name,
                    first,
                    feature.parameters.get(name.as_str()).map(String::as_str),
                )
            }
            ScalarUnit::Length => cadmpeg_ir::scalar::Length::new(first * 1000.0)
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
    // Keep the named cell in the parameter roster, without fabricating a
    // numeric expression, so later parameters retain their identities.
    for (history, feature, name) in unread {
        let Some(name) = cadmpeg_core::text::NonBlankString::new(name) else {
            continue;
        };
        histories[history].features[feature]
            .parameters
            .entry(name)
            .or_default();
    }
}

/// Infer a length unit from the owning operation and its native display role.
/// A dimension that its feature's role makes a length (an extrude depth, an
/// offset plane distance, a linear pattern spacing, a Move Face distance;
/// `native_parameter_is_length`) stores metres, as the parameter bound to it
/// does. A standard fillet placeholder such as `R0` also identifies a
/// radius; variable fillets use indexed radii instead.
fn scalar_unit_from_feature_parameter(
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
    let source_sketch_dimension = crate::classification::classify(feature)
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

/// The value offset of the value-only scalar named by `name`, in a lane that
/// writes the zero-padded 22-byte header where `padded` is set (see
/// [`super::scalars::padded_header`]).
pub(super) fn value_only_scalar_offset(
    payload: &[u8],
    name: &FeatureInputName,
    padded: bool,
) -> Option<usize> {
    let name_offset = usize::try_from(name.offset).ok()?;
    let header_offset = name_offset
        .checked_add(NAME_MARKER.len() + 1)?
        .checked_add(name.value.encode_utf16().count().checked_mul(2)?)?;
    let header_end = header_offset.checked_add(VALUE_ONLY_SCALAR_HEADER.len())?;
    (payload.get(header_offset..header_end) == Some(VALUE_ONLY_SCALAR_HEADER))
        .then(|| value_only_value_offset(payload, header_end, padded))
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
