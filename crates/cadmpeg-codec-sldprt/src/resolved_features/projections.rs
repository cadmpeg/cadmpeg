//! Parameter scalar and compact selection projection.

use super::parameters::{thin_revolve_scalar_unit, value_only_scalar_offset, ScalarUnit};
use super::relation_geometry::{
    owned_relation_parameters, relation_display_scalar_for_parameter, LaneIds,
    RELATION_DISPLAY_SCALAR_ID_PROPERTY, RELATION_PARAMETER_ID_PROPERTY,
    RELATION_PARAMETER_ROLE_DRIVING, RELATION_PARAMETER_ROLE_PROPERTY,
    RELATION_PARAMETER_ROLE_REFERENCE,
};
use super::relation_loci::same_dimension_length;
use super::scalars::FeatureObjectNames;
use super::selections::{
    variable_fillet_control_references, variable_fillet_dimension_index_for_feature,
};
use crate::design_read::nodes::{Node, Role};
use crate::design_read::parameters::{DimensionDisplay, Parameter, ParameterValue};
use crate::design_read::sketches::{Sketch, SketchEntity, SketchGeometryDefinition};
use crate::records::{
    FeatureInputEdgeSelection, FeatureInputLane, FeatureInputRelationFamily,
    FeatureInputRelationInstance, FeatureInputScalar, FeatureInputScalarRole,
};
use cadmpeg_core::convert::f64_from_index;
use cadmpeg_ir::design::feature::FeatureOperation as DesignOperation;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ops::dressup::FilletSet;
use cadmpeg_ir::design::selection::Picks;
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};
use std::collections::{BTreeMap, HashMap, HashSet};

fn reference_name(source_name: &str, offset: Option<u64>, suffix: Option<u32>) -> String {
    let offset = offset
        .map(|offset| format!(":{offset}"))
        .unwrap_or_default();
    let suffix = suffix
        .map(|suffix| format!(":{suffix}"))
        .unwrap_or_default();
    format!("{source_name}@reference{offset}{suffix}")
}

/// Design parameter names taken per owner.
#[derive(Default)]
struct ReferenceNames {
    taken: HashMap<cadmpeg_ir::design::ids::FeatureId, HashSet<String>>,
    /// Where the offset search for an owner, source name and offset resumes.
    next_suffixes: HashMap<(cadmpeg_ir::design::ids::FeatureId, String, u64), u32>,
}

impl ReferenceNames {
    fn insert(&mut self, owner: &cadmpeg_ir::design::ids::FeatureId, name: String) {
        self.taken.entry(owner.clone()).or_default().insert(name);
    }

    fn is_taken(&self, owner: &cadmpeg_ir::design::ids::FeatureId, name: &str) -> bool {
        self.taken
            .get(owner)
            .is_some_and(|names| names.contains(name))
    }

    /// The plain reference name for `source_name` if `owner` has not taken it,
    /// else the first free name with `offset`, then with `offset` and suffix
    /// 1, 2, and so on.
    ///
    /// Names are never released, so every name a search passed over stays
    /// taken and the next search for the same key resumes where this one
    /// stopped.
    fn free(
        &mut self,
        owner: &cadmpeg_ir::design::ids::FeatureId,
        source_name: &str,
        offset: u64,
    ) -> Result<String, cadmpeg_core::CodecError> {
        let plain = reference_name(source_name, None, None);
        if !self.is_taken(owner, &plain) {
            return Ok(plain);
        }
        let mut suffix = self
            .next_suffixes
            .get(&(owner.clone(), source_name.to_owned(), offset))
            .copied()
            .unwrap_or(0);
        loop {
            let candidate =
                reference_name(source_name, Some(offset), (suffix != 0).then_some(suffix));
            if !self.is_taken(owner, &candidate) {
                self.next_suffixes
                    .insert((owner.clone(), source_name.to_owned(), offset), suffix);
                return Ok(candidate);
            }
            suffix = suffix.checked_add(1).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed(
                    "SLDPRT reference parameter name suffix overflows u32",
                )
            })?;
        }
    }
}

/// Bind each sketch that `read_from_profiles` admits and whose one profile is
/// one circle to the only sketch feature with a radius or diameter dimension
/// of that circle, and give the sketch that feature's name. A sketch read from
/// a feature's own records already has its feature, so `read_from_profiles`
/// admits only the sketches read from profile streams.
pub(super) fn bind_circular_profile_by_dimension(
    nodes: &mut [Node],
    sketches: &mut [Sketch],
    sketch_entities: &[SketchEntity],
    parameters: &[crate::design_read::parameters::Parameter],
    read_from_profiles: impl Fn(&Sketch) -> bool,
) {
    let mut proposals = Vec::new();
    for (sketch_index, sketch) in sketches.iter().enumerate() {
        if !read_from_profiles(sketch) {
            continue;
        }
        let [profile] = sketch.profiles.as_slice() else {
            continue;
        };
        let [entity_use] = profile.as_slice() else {
            continue;
        };
        let mut geometry = None;
        for entity in sketch_entities.iter().rev() {
            if entity.id() == &entity_use.entity {
                geometry = Some(&entity.geometry);
                break;
            }
        }
        let Some(SketchGeometryDefinition::Circle { radius, .. }) =
            geometry.map(crate::design_read::sketches::SketchGeometry::definition)
        else {
            continue;
        };
        let radius = radius.get();
        let mut matched = None;
        let mut ambiguous = false;
        for (feature_index, node) in nodes.iter().enumerate() {
            if !matches!(node.role, Role::Sketch(_)) {
                continue;
            }
            let mut matches_dimension = false;
            for parameter in parameters {
                if parameter.owner.as_ref() != Some(&node.id) {
                    continue;
                }
                let Some(ParameterValue::Length(value)) = &parameter.value else {
                    continue;
                };
                let expected = match parameter.display {
                    Some(DimensionDisplay::Radius) => value.get(),
                    Some(DimensionDisplay::Diameter) => value.get() * 0.5,
                    None => continue,
                };
                if same_dimension_length(expected, radius) {
                    matches_dimension = true;
                    break;
                }
            }
            if matches_dimension {
                if matched.is_some() {
                    ambiguous = true;
                    break;
                }
                matched = Some(feature_index);
            }
        }
        if !ambiguous {
            if let Some(feature_index) = matched {
                proposals.push((sketch_index, feature_index));
            }
        }
    }
    let mut feature_counts = HashMap::<usize, usize>::new();
    for &(_, feature_index) in &proposals {
        *feature_counts.entry(feature_index).or_default() += 1;
    }
    for (sketch_index, feature_index) in proposals {
        if feature_counts.get(&feature_index) != Some(&1) {
            continue;
        }
        let sketch_id = sketches[sketch_index].id.clone();
        let name_index = sketches.iter().position(|sketch| sketch.id == sketch_id);
        for node in nodes.iter_mut() {
            if node.sketch() == Some(&sketch_id) {
                node.role = Role::Sketch(None);
            }
        }
        let name = nodes[feature_index].name.clone();
        nodes[feature_index].role = Role::Sketch(Some(sketch_id));
        if let Some(index) = name_index {
            sketches[index].name = name;
        }
    }
}

/// Bind neutral parameters to uniquely owned native scalar records.
pub(crate) fn bind_parameter_scalars<'a>(
    parameters: &mut [crate::design_read::parameters::Parameter],
    nodes: &[Node],
    histories: &[crate::records::FeatureHistory],
    lanes: impl IntoIterator<Item = &'a FeatureInputLane>,
) -> Result<(), cadmpeg_core::CodecError> {
    let mut neutral_owners = HashMap::new();
    for node in nodes {
        neutral_owners.insert(&node.id, node.native_ref.as_str());
    }
    let native_features = crate::records::HistoryFeatures::new(histories);
    let mut by_owner = HashMap::new();
    for (index, parameter) in parameters.iter().enumerate() {
        if let Some(&owner) = parameter
            .owner
            .as_ref()
            .and_then(|owner| neutral_owners.get(owner))
        {
            by_owner.entry(owner).or_insert_with(Vec::new).push(index);
        }
    }
    for lane in lanes {
        let stated = if lane.scalars.iter().any(|scalar| scalar.value.is_none()) {
            super::parameter_classes::stated_parameters(lane, None)
        } else {
            HashMap::new()
        };
        let mut length_scalars = HashSet::new();
        let mut angle_scalars = HashSet::new();
        let mut detached_scalars = HashSet::new();
        let mut detached_by_id = HashMap::new();
        for scalar in &lane.scalars {
            detached_by_id
                .entry(scalar.id.as_str())
                .or_insert(scalar.operands.is_empty());
        }
        for relation in &lane.relation_instances {
            let Some(id) = relation.parameter_scalar_ref() else {
                continue;
            };
            let family = if relation.family == FeatureInputRelationFamily::Angle {
                &mut angle_scalars
            } else {
                &mut length_scalars
            };
            family.insert(id);
            if detached_by_id.get(id) == Some(&true) {
                detached_scalars.insert(id);
            }
        }
        let padded = super::scalars::padded_header(&lane.native_payload, &lane.names);
        let mut names_by_id = HashMap::new();
        for name in &lane.names {
            names_by_id.insert(name.id.as_str(), name);
        }
        let mut by_name = HashMap::new();
        for scalar in &lane.scalars {
            if let Some(name) = names_by_id.get(scalar.name.as_str()) {
                by_name
                    .entry(name.value.as_str())
                    .or_insert_with(Vec::new)
                    .push(scalar);
            }
        }
        let object_names = FeatureObjectNames::new(&lane.names);
        let mut starts = Vec::<(Option<u64>, &crate::records::Feature)>::new();
        for feature in native_features.iter() {
            let start = object_names.of(feature).map(|name| name.offset);
            starts.push((start, feature));
        }
        starts.sort_by_key(|left| (left.0.is_none(), left.0));
        for (index, &(start, native_feature)) in starts.iter().enumerate() {
            let end = starts.get(index + 1).and_then(|next| next.0);
            let Some(indices) = by_owner.get(native_feature.id.as_str()) else {
                continue;
            };
            for &index in indices {
                let parameter = &mut parameters[index];
                if parameter.native_ref.is_some() {
                    continue;
                }
                let thin_unit = thin_revolve_scalar_unit(native_feature, &parameter.name);
                let thin_value_only = |scalar: &crate::records::FeatureInputScalar| {
                    thin_unit.is_some()
                        && names_by_id.get(scalar.name.as_str()).is_some_and(|name| {
                            value_only_scalar_offset(&lane.native_payload, name, padded)
                                == usize::try_from(scalar.offset).ok()
                        })
                        && match scalar.archive_class {
                            None => true,
                            Some(crate::records::ArchiveParameterClass::Length) => {
                                thin_unit == Some(ScalarUnit::Length)
                            }
                            Some(crate::records::ArchiveParameterClass::Angle) => {
                                thin_unit == Some(ScalarUnit::Angle)
                            }
                            _ => false,
                        }
                };
                let mut scalars = Vec::new();
                let Some(named) = by_name.get(parameter.name.as_str()) else {
                    continue;
                };
                for &scalar in named {
                    let owned = match scalar.feature_ref.as_deref() {
                        Some(owner) => owner == native_feature.id,
                        None => {
                            start.is_some_and(|start| scalar.offset > start)
                                && end.is_none_or(|end| scalar.offset < end)
                        }
                    };
                    if !owned {
                        continue;
                    }
                    let name_matches = names_by_id.get(scalar.name.as_str()).is_some_and(|name| {
                        name.value == parameter.name
                            && (value_only_scalar_offset(&lane.native_payload, name, padded)
                                != usize::try_from(scalar.offset).ok()
                                || thin_value_only(scalar))
                    });
                    if name_matches {
                        scalars.push(scalar);
                    }
                }
                let mut driving = Vec::new();
                for scalar in &scalars {
                    if scalar.role == FeatureInputScalarRole::Driving {
                        driving.push(*scalar);
                    }
                }
                let mut candidates = Vec::new();
                if driving.is_empty() {
                    for scalar in scalars {
                        if scalar.role == FeatureInputScalarRole::Native {
                            candidates.push(scalar);
                        }
                    }
                } else {
                    candidates = driving;
                }
                let mut compatible = Vec::new();
                for scalar in candidates {
                    let Some(value) = scalar.value else {
                        if parameter.value.is_none() {
                            compatible.push(scalar);
                            continue;
                        }
                        if let (
                            Some(crate::design_read::parameters::ParameterValue::Integer(expected)),
                            Some(super::parameter_classes::Statement::Parameter(
                                super::parameter_classes::StatedParameter::Count(actual),
                            )),
                        ) = (parameter.value.as_ref(), stated.get(scalar.id.as_str()))
                        {
                            if *expected == i64::from(*actual) {
                                compatible.push(scalar);
                            }
                        }
                        continue;
                    };
                    let matches_value = thin_value_only(scalar)
                        || match parameter.value.as_ref() {
                            Some(crate::design_read::parameters::ParameterValue::Integer(
                                expected,
                            )) => {
                                let Some(expected) =
                                    crate::history::parameters::eval::exact_integer_f64(*expected)
                                else {
                                    continue;
                                };
                                if length_scalars.contains(scalar.id.as_str())
                                    || angle_scalars.contains(scalar.id.as_str())
                                {
                                    same_dimension_length(value.get() * 1000.0, expected)
                                } else {
                                    value.get() == expected
                                }
                            }
                            Some(crate::design_read::parameters::ParameterValue::Boolean(
                                expected,
                            )) => {
                                let expected = if *expected { 1.0 } else { 0.0 };
                                if length_scalars.contains(scalar.id.as_str())
                                    || angle_scalars.contains(scalar.id.as_str())
                                {
                                    same_dimension_length(value.get() * 1000.0, expected)
                                } else {
                                    value.get() == expected
                                }
                            }
                            _ => true,
                        };
                    if matches_value {
                        compatible.push(scalar);
                    }
                }
                if let [scalar] = compatible.as_slice() {
                    parameter.native_ref = Some(scalar.id.clone());
                    let Some(value) = scalar.value else { continue };
                    let scalar_is_detached = detached_scalars.contains(scalar.id.as_str());
                    let scalar_is_untyped_real = matches!(
                        parameter.value,
                        Some(crate::design_read::parameters::ParameterValue::Real(_))
                    ) && !scalar_is_detached;
                    if scalar_is_detached && length_scalars.contains(scalar.id.as_str()) {
                        parameter.expression = crate::history::literals::format_length_mm(
                            cadmpeg_ir::scalar::Length::new(value.get() * 1000.0).ok_or_else(
                                || {
                                    cadmpeg_core::CodecError::Malformed(
                                        "SolidWorks projected length must be finite".into(),
                                    )
                                },
                            )?,
                        );
                    } else if scalar_is_detached && angle_scalars.contains(scalar.id.as_str()) {
                        parameter.expression = crate::history::literals::format_angle_rad(
                            cadmpeg_ir::scalar::Angle::from_assigned_real(value),
                        );
                    }
                    let exact = scalar.archive_class;
                    let evaluated = if exact == Some(crate::records::ArchiveParameterClass::Length)
                        || (thin_value_only(scalar) && thin_unit == Some(ScalarUnit::Length))
                        || (length_scalars.contains(scalar.id.as_str()) && !scalar_is_untyped_real)
                    {
                        Some(crate::design_read::parameters::ParameterValue::Length(
                            cadmpeg_ir::scalar::Length::new(value.get() * 1000.0).ok_or_else(
                                || {
                                    cadmpeg_core::CodecError::Malformed(
                                        "SolidWorks projected length must be finite".into(),
                                    )
                                },
                            )?,
                        ))
                    } else if exact == Some(crate::records::ArchiveParameterClass::Angle)
                        || (thin_value_only(scalar) && thin_unit == Some(ScalarUnit::Angle))
                        || (angle_scalars.contains(scalar.id.as_str()) && !scalar_is_untyped_real)
                    {
                        Some(crate::design_read::parameters::ParameterValue::Angle(
                            cadmpeg_ir::scalar::Angle::from_assigned_real(value),
                        ))
                    } else {
                        match parameter.value.as_ref() {
                            Some(crate::design_read::parameters::ParameterValue::Length(_)) => {
                                Some(crate::design_read::parameters::ParameterValue::Length(
                                    cadmpeg_ir::scalar::Length::new(value.get() * 1000.0)
                                        .ok_or_else(|| {
                                            cadmpeg_core::CodecError::Malformed(
                                                "SolidWorks projected length must be finite".into(),
                                            )
                                        })?,
                                ))
                            }
                            Some(crate::design_read::parameters::ParameterValue::Angle(_)) => {
                                Some(crate::design_read::parameters::ParameterValue::Angle(
                                    cadmpeg_ir::scalar::Angle::from_assigned_real(value),
                                ))
                            }
                            Some(crate::design_read::parameters::ParameterValue::Real(_)) => {
                                Some(crate::design_read::parameters::ParameterValue::Real(value))
                            }
                            _ => None,
                        }
                    };
                    if let Some(evaluated) = evaluated {
                        parameter.value = Some(evaluated);
                    }
                }
            }
        }
    }

    Ok(())
}

/// Materialize evaluated relation dimensions that have no driving scalar.
///
/// A display scalar is a measurement, not a writable native parameter. Keep
/// its relation and scalar identities in parameter properties so later
/// relation projection can join the derived value without assigning a
/// display record to `native_ref`.
pub(crate) fn synthesize_display_relation_parameters<'a>(
    parameters: &mut Vec<Parameter>,
    nodes: &[Node],
    lanes: impl IntoIterator<Item = &'a FeatureInputLane>,
) -> Result<(), cadmpeg_core::CodecError> {
    let mut lane_refs = Vec::new();
    for lane in lanes {
        lane_refs.push(lane);
    }
    let owned = owned_relation_parameters(nodes, parameters, lane_refs.iter().copied());
    let mut features_by_native_ref = HashMap::new();
    for node in nodes {
        features_by_native_ref.insert(node.native_ref.as_str(), node);
    }
    let mut relation_ids = HashSet::new();
    let mut parameter_ids = HashSet::new();
    let mut names = ReferenceNames::default();
    let mut next_ordinals = HashMap::<cadmpeg_ir::design::ids::FeatureId, u32>::new();
    for parameter in parameters.iter() {
        if let Some(relation_id) = parameter.properties.get(RELATION_PARAMETER_ID_PROPERTY) {
            if !relation_ids.contains(relation_id.as_str()) {
                relation_ids.insert(relation_id.clone());
            }
        }
        if !parameter_ids.contains(&parameter.id) {
            parameter_ids.insert(parameter.id.clone());
        }
        let Some(owner) = parameter.owner.as_ref() else {
            continue;
        };
        names.insert(owner, parameter.name.clone());
        let next = if parameter.ordinal == u32::MAX {
            parameter.ordinal
        } else {
            parameter.ordinal + 1
        };
        if let Some(current) = next_ordinals.get_mut(owner) {
            *current = (*current).max(next);
        } else {
            next_ordinals.insert(owner.clone(), next);
        }
    }

    for lane in lane_refs {
        // Name lookup keeps the first directory record at a repeated identity.
        let mut names_by_id = HashMap::<&str, &str>::new();
        for name in &lane.names {
            names_by_id
                .entry(name.id.as_str())
                .or_insert(name.value.as_str());
        }
        let ids = LaneIds::new(lane);
        for relation in &lane.relation_instances {
            if relation.parameter_scalar_ref().is_some()
                || owned.get(&relation.id).is_some_and(Option::is_some)
                || relation_ids.contains(&relation.id)
            {
                continue;
            }
            let Some(scalar) = relation_display_scalar_for_parameter(relation, &ids) else {
                continue;
            };
            let Some(feature) = features_by_native_ref.get(relation.feature_ref.as_str()) else {
                continue;
            };
            let Some(source_name) = names_by_id
                .get(scalar.name.as_str())
                .copied()
                .filter(|name| !name.is_empty())
            else {
                continue;
            };
            let Some((value, display, expression)) = scalar
                .value
                .and_then(|value| relation_display_parameter_value(relation.family, value.get()))
            else {
                continue;
            };
            let owner = &feature.id;
            let current_ordinal = next_ordinals.get(owner).copied().unwrap_or(0);
            let Some(next_ordinal) = current_ordinal.checked_add(1) else {
                continue;
            };
            if let Some(ordinal) = next_ordinals.get_mut(owner) {
                *ordinal = next_ordinal;
            } else {
                next_ordinals.insert(owner.clone(), next_ordinal);
            }
            let candidate = names.free(owner, source_name, relation.offset)?;
            let relation_key = relation
                .id
                .rsplit_once('#')
                .map_or(relation.id.as_str(), |(_, key)| key);
            let Ok(relation_key) = cadmpeg_ir::ids::IdentityKey::try_new(relation_key.to_owned())
            else {
                continue;
            };
            let id_text = format!("sldprt:model:parameter#reference:{relation_key}");
            let Ok(id) = ParameterId::mint(id_text) else {
                continue;
            };
            if parameter_ids.contains(&id) {
                continue;
            }
            parameter_ids.insert(id.clone());
            let mut properties = BTreeMap::new();
            properties.insert(
                cadmpeg_core::nonblank_const!(RELATION_PARAMETER_ID_PROPERTY),
                relation.id.clone(),
            );
            properties.insert(
                cadmpeg_core::nonblank_const!(RELATION_DISPLAY_SCALAR_ID_PROPERTY),
                scalar.id.clone(),
            );
            properties.insert(
                cadmpeg_core::nonblank_const!(RELATION_PARAMETER_ROLE_PROPERTY),
                RELATION_PARAMETER_ROLE_REFERENCE.into(),
            );
            properties.insert(
                cadmpeg_core::nonblank_literal!("source_name"),
                source_name.to_string(),
            );
            parameters.push(Parameter {
                id,
                owner: Some(owner.clone()),
                ordinal: current_ordinal,
                name: candidate.clone(),
                expression,
                display,
                value: Some(value),
                dependencies: Vec::new(),
                properties,
                pmi: None,
                native_ref: None,
            });
            names.insert(owner, candidate);
            if !relation_ids.contains(relation.id.as_str()) {
                relation_ids.insert(relation.id.clone());
            }
        }
    }
    Ok(())
}

fn relation_display_parameter_value(
    family: FeatureInputRelationFamily,
    value: f64,
) -> Option<(ParameterValue, Option<DimensionDisplay>, String)> {
    Some(match family {
        FeatureInputRelationFamily::Angle => {
            let angle = Angle::new(value)?;
            (
                ParameterValue::Angle(angle),
                None,
                crate::history::literals::format_angle_rad(angle),
            )
        }
        FeatureInputRelationFamily::CircleDiameter => {
            let millimetres = Length::new(value * 1000.0)?;
            (
                ParameterValue::Length(millimetres),
                Some(DimensionDisplay::Diameter),
                format!(
                    "<MOD-DIAM>{}",
                    crate::history::literals::format_length_mm(millimetres)
                ),
            )
        }
        FeatureInputRelationFamily::LineLineDistance
        | FeatureInputRelationFamily::PointPointDistance
        | FeatureInputRelationFamily::PointLineDistance
        | FeatureInputRelationFamily::PointPointHorizontalDistance
        | FeatureInputRelationFamily::PointPointVerticalDistance => {
            let millimetres = Length::new(value * 1000.0)?;
            (
                ParameterValue::Length(millimetres),
                None,
                crate::history::literals::format_length_mm(millimetres),
            )
        }
    })
}

#[derive(Clone, Copy)]
struct RelationDriver<'a> {
    relation: &'a FeatureInputRelationInstance,
    scalar: &'a FeatureInputScalar,
}

fn owned_driving_scalars<'a>(
    ownership: &HashMap<String, Option<ParameterId>>,
    lanes: &'a [FeatureInputLane],
) -> HashMap<ParameterId, Option<RelationDriver<'a>>> {
    let mut drivers = HashMap::<ParameterId, Option<RelationDriver<'a>>>::new();
    for lane in lanes {
        let mut scalars = HashMap::new();
        for scalar in &lane.scalars {
            scalars
                .entry(scalar.id.as_str())
                .and_modify(|unique| *unique = None)
                .or_insert(Some(scalar));
        }
        for relation in &lane.relation_instances {
            let Some(Some(parameter)) = ownership.get(&relation.id) else {
                continue;
            };
            let candidate = (|| {
                let source = relation.parameter_scalar_ref()?;
                let scalar = scalars.get(source).copied().flatten()?;
                (scalar.role == FeatureInputScalarRole::Driving
                    && scalar.feature_ref.as_deref() == Some(relation.feature_ref.as_str())
                    && scalar.parent == lane.id
                    && scalar.value.is_some_and(|value| value.get() >= 0.0))
                .then_some(RelationDriver { relation, scalar })
            })();
            drivers
                .entry(parameter.clone())
                .and_modify(|previous| {
                    if !matches!((*previous, candidate), (Some(first), Some(second))
                        if first.scalar.id == second.scalar.id)
                    {
                        *previous = None;
                    }
                })
                .or_insert(candidate);
        }
    }
    drivers
}

/// Apply relation-defined units and evaluated driving values to owned parameters.
pub(crate) fn type_display_relation_parameters(
    parameters: &mut [crate::design_read::parameters::Parameter],
    nodes: &[Node],
    lanes: &[FeatureInputLane],
) -> Result<(), cadmpeg_core::CodecError> {
    let ownership = owned_relation_parameters(nodes, parameters, lanes);
    let drivers = owned_driving_scalars(&ownership, lanes);
    let mut families = HashMap::<&cadmpeg_ir::design::ids::ParameterId, HashSet<_>>::new();
    for relation in lanes.iter().flat_map(|lane| &lane.relation_instances) {
        if let Some(Some(parameter)) = ownership.get(&relation.id) {
            let family_set = families.entry(parameter).or_default();
            family_set.insert(relation.family);
        }
    }
    for parameter in parameters {
        let Some(families) = families.get(&parameter.id) else {
            continue;
        };
        let mut families = families.iter();
        let (Some(&family), None) = (families.next(), families.next()) else {
            continue;
        };
        if matches!(
            family,
            FeatureInputRelationFamily::PointPointDistance
                | FeatureInputRelationFamily::PointLineDistance
        ) && parameter.native_ref.is_none()
            && matches!(parameter.value, Some(ParameterValue::Real(_)))
            && parameter.dependencies.is_empty()
            && parameter
                .expression
                .trim()
                .parse::<f64>()
                .is_ok_and(f64::is_finite)
        {
            if let Some(driver) = drivers
                .get(&parameter.id)
                .copied()
                .flatten()
                .filter(|driver| {
                    driver
                        .scalar
                        .value
                        .is_some_and(|value| parameter.value != Some(ParameterValue::Real(value)))
                })
            {
                if let Some((value, display, expression)) = driver
                    .scalar
                    .value
                    .and_then(|value| relation_display_parameter_value(family, value.get()))
                {
                    parameter.value = Some(value);
                    parameter.expression = expression;
                    parameter.native_ref = Some(driver.scalar.id.clone());
                    parameter.display = parameter.display.or(display);
                    parameter.properties.insert(
                        cadmpeg_core::nonblank_const!(RELATION_PARAMETER_ID_PROPERTY),
                        driver.relation.id.clone(),
                    );
                    parameter.properties.insert(
                        cadmpeg_core::nonblank_const!(RELATION_PARAMETER_ROLE_PROPERTY),
                        RELATION_PARAMETER_ROLE_DRIVING.into(),
                    );
                }
            }
        }
        match family {
            FeatureInputRelationFamily::Angle => {
                // Every relation that owns the parameter is an angle relation.
                if let Some(crate::design_read::parameters::ParameterValue::Real(value)) =
                    parameter.value
                {
                    let angle = cadmpeg_ir::scalar::Angle::from_assigned_real(value);
                    parameter.expression = crate::history::literals::format_angle_rad(angle);
                    parameter.value =
                        Some(crate::design_read::parameters::ParameterValue::Angle(angle));
                }
            }
            FeatureInputRelationFamily::LineLineDistance
            | FeatureInputRelationFamily::PointPointDistance
            | FeatureInputRelationFamily::PointLineDistance
            | FeatureInputRelationFamily::PointPointHorizontalDistance
            | FeatureInputRelationFamily::PointPointVerticalDistance
            | FeatureInputRelationFamily::CircleDiameter => {
                if let Some(crate::design_read::parameters::ParameterValue::Real(value)) =
                    parameter.value
                {
                    let value =
                        cadmpeg_ir::scalar::Length::new(value.get() * 1000.0).ok_or_else(|| {
                            cadmpeg_core::CodecError::Malformed(
                                "SolidWorks projected length must be finite".into(),
                            )
                        })?;
                    parameter.expression = if family == FeatureInputRelationFamily::CircleDiameter {
                        format!(
                            "<MOD-DIAM>{}",
                            crate::history::literals::format_length_mm(value)
                        )
                    } else {
                        crate::history::literals::format_length_mm(value)
                    };
                    parameter.value = Some(crate::design_read::parameters::ParameterValue::Length(
                        value,
                    ));
                }
                if let Some(crate::design_read::parameters::ParameterValue::Integer(value)) =
                    parameter.value.as_ref()
                {
                    let Some(value) = crate::history::parameters::eval::exact_integer_f64(*value)
                    else {
                        continue;
                    };
                    let value = cadmpeg_ir::scalar::Length::new(value).ok_or_else(|| {
                        cadmpeg_core::CodecError::Malformed(
                            "SolidWorks projected length must be finite".into(),
                        )
                    })?;
                    parameter.expression = if family == FeatureInputRelationFamily::CircleDiameter {
                        format!(
                            "<MOD-DIAM>{}",
                            crate::history::literals::format_length_mm(value)
                        )
                    } else {
                        crate::history::literals::format_length_mm(value)
                    };
                    parameter.value = Some(crate::design_read::parameters::ParameterValue::Length(
                        value,
                    ));
                }
                if family == FeatureInputRelationFamily::CircleDiameter
                    && matches!(
                        parameter.value,
                        Some(crate::design_read::parameters::ParameterValue::Length(_))
                    )
                    && parameter.display.is_none()
                {
                    parameter.display =
                        Some(crate::design_read::parameters::DimensionDisplay::Diameter);
                }
            }
        }
    }

    Ok(())
}

/// Charge one loss for each fillet or chamfer of `features` whose stated edge
/// picks do not all name their generators: a pick that keeps its native path,
/// and a face beside or at the end of a picked edge that is a side face with
/// no sketch generator or whose class has no established role.
pub(crate) fn note_blend_edge_generators(
    features: &[cadmpeg_ir::design::feature::Feature],
    lanes: &[crate::records::FeatureInputLane],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    for lane in lanes {
        let classes = super::side_generators::SurfaceClasses::of(lane, None);
        if classes.is_some_and(|classes| classes.assumed) {
            losses.push(crate::loss::SldprtLossCode::FeatureSurfaceClassCellAssumed.note(
                "the sole unmatched surface class cell is taken as the end-face class after inline identity joins".to_owned()));
        }
    }
    for feature in features {
        let picks = match &feature.definition.operation {
            DesignOperation::Fillet(fillet) => fillet
                .sets
                .iter()
                .filter_map(|set| match set {
                    FilletSet::Edges { edges, .. } => Some(named_picks(&edges.picks)),
                    _ => None,
                })
                .flatten()
                .collect::<Vec<_>>(),
            DesignOperation::Chamfer(chamfer) => chamfer
                .sets
                .iter()
                .flat_map(|set| named_picks(&set.edges.picks))
                .collect(),
            _ => continue,
        };
        if picks.is_empty() {
            continue;
        }
        let name = feature
            .name
            .as_deref()
            .or(feature
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str))
            .unwrap_or(feature.id.as_str());
        let name = name.chars().take(160).collect::<String>();
        let reasons = picks
            .into_iter()
            .flat_map(unstated_generators)
            .collect::<Vec<_>>();
        if !reasons.is_empty() {
            losses.push(
                crate::loss::SldprtLossCode::FeatureBlendEdgeGeneratorUnstated.note(format!(
                    "the sketch entities that generate some edges of {name} are not stated: {}",
                    summarize_generator_reasons(&reasons)
                )),
            );
        }
    }
}

/// The picks `picks` names, none where it is unread or a rule.
fn named_picks<O: cadmpeg_ir::design::selection::MemberOrder>(
    picks: &Picks<O>,
) -> &[cadmpeg_ir::design::selection::Picked] {
    match picks {
        Picks::Named(picks) => picks.as_slice(),
        _ => &[],
    }
}

/// Why the pick `picked` of a blend edge does not name the generators of its
/// faces: a pick that keeps its native path, and each face beside or at the
/// end of its edge that is a side face with no sketch generator or whose
/// class has no established role.
fn unstated_generators(picked: &cadmpeg_ir::design::selection::Picked) -> Vec<String> {
    use cadmpeg_ir::design::names::{GenerationRole, TopoName};
    use cadmpeg_ir::design::selection::PickTarget;

    match &picked.target {
        PickTarget::Native { .. } => vec!["edge keeps its native component path".to_owned()],
        PickTarget::Entity(TopoName::Bounded { faces, ends, .. }) => faces
            .iter()
            .chain(ends)
            .filter_map(|face| match face {
                TopoName::Generated {
                    role: Some(GenerationRole::Side),
                    generator: None,
                    index,
                    ..
                } => Some(match index {
                    Some(index) => format!("side face {index} has no unique sketch generator"),
                    None => "side face has no unique sketch generator".to_owned(),
                }),
                TopoName::Generated {
                    role: Some(GenerationRole::Other(class)),
                    ..
                } => Some(format!("face of class {class} has no established role")),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The selections of `selections` that are operands of their feature: those
/// outside a `moPMarkRecord_c`, whose own edge references are the record's.
/// In a feature with no selection outside a record, the record's references
/// are the operands.
pub(crate) fn operand_selections<'a>(
    selections: &[&'a FeatureInputEdgeSelection],
) -> Vec<&'a FeatureInputEdgeSelection> {
    let operands = selections
        .iter()
        .copied()
        .filter(|selection| !selection.mark_reference)
        .collect::<Vec<_>>();
    if operands.is_empty() {
        selections.to_vec()
    } else {
        operands
    }
}

/// The edge references of the `moPMarkRecord_c` records of a chamfer whose
/// edge list holds no edge vectors: its one vector outside the records is the
/// edge of its end block, which repeats the path of one of the references of
/// the records, and these name two or more edges by their `hops` and their
/// path (`sldprt.md` §2.3). `None` for selections of another form.
pub(crate) fn chamfer_record_edges<'a, H: PartialEq>(
    selections: &[&'a FeatureInputEdgeSelection],
    hops: impl Fn(&FeatureInputEdgeSelection) -> H,
) -> Option<Vec<&'a FeatureInputEdgeSelection>> {
    let (records, outside): (Vec<_>, Vec<_>) = selections
        .iter()
        .copied()
        .partition(|selection| selection.mark_reference);
    let ([end], [first, ..]) = (&outside[..], &records[..]) else {
        return None;
    };
    let path = super::component_paths::compact_edge_path_value;
    let end = path(end);
    let repeats = records.iter().any(|record| path(record) == end);
    let edge = |selection: &FeatureInputEdgeSelection| (hops(selection), path(selection));
    let first = edge(first);
    let several = records.iter().any(|record| edge(record) != first);
    (repeats && several).then_some(records)
}

/// One radius of a variable fillet along the chain of its edges: the
/// position, 0 at the start and 1 at the end, and the dimension that holds
/// the radius.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RadiusStation {
    pub(crate) vertex: Option<Vec<crate::records::FeatureInputComponentPathEntry>>,
    pub(crate) position: f64,
    pub(crate) dimension: String,
    pub(crate) radius: PositiveLength,
}

/// The edges of a variable fillet that share their radii.
#[derive(Debug)]
pub(crate) struct RadiusSelectionGroup<'a> {
    pub(crate) stations: Vec<RadiusStation>,
    pub(crate) selections: Vec<&'a FeatureInputEdgeSelection>,
}

/// Variable fillet records and their histories' lane objects, indexed once
/// for every fillet a projection pass resolves.
pub(crate) struct VariableFilletObjects<'a> {
    lanes: &'a [FeatureInputLane],
    /// The first history holding each record id, and the first variable
    /// fillet with that id in it.
    fillets: HashMap<&'a str, (usize, &'a crate::records::Feature)>,
    /// The named objects, in every lane, of each history that holds a
    /// variable fillet.
    lane_objects: HashMap<usize, Vec<LaneObjects<'a>>>,
}

/// One lane's named history objects sorted by offset, with each record id's
/// first position.
struct LaneObjects<'a> {
    starts: Vec<(u64, &'a crate::records::Feature)>,
    first: HashMap<&'a str, usize>,
}

impl<'a> LaneObjects<'a> {
    fn new(features: &'a [crate::records::Feature], lane: &FeatureInputLane) -> Self {
        let names = FeatureObjectNames::new(&lane.names);
        let mut starts = Vec::new();
        for candidate in features {
            if let Some(name) = names.of(candidate) {
                starts.push((name.offset, candidate));
            }
        }
        starts.sort_unstable_by_key(|(left, _)| *left);
        let mut first = HashMap::new();
        for (index, (_, candidate)) in starts.iter().enumerate() {
            first.entry(candidate.id.as_str()).or_insert(index);
        }
        Self { starts, first }
    }
}

impl<'a> VariableFilletObjects<'a> {
    pub(crate) fn new(
        histories: &'a [crate::records::FeatureHistory],
        lanes: &'a [FeatureInputLane],
    ) -> Self {
        let mut first_history = HashMap::new();
        let mut fillets = HashMap::new();
        for (history_index, history) in histories.iter().enumerate() {
            for feature in &history.features {
                let id = feature.id.as_str();
                if *first_history.entry(id).or_insert(history_index) == history_index
                    && crate::history::project::modify::variable_fillet(feature)
                {
                    fillets.entry(id).or_insert((history_index, feature));
                }
            }
        }
        let mut lane_objects = HashMap::new();
        for (index, _) in fillets.values() {
            lane_objects.entry(*index).or_insert_with(|| {
                let features = histories.get(*index).map(|history| &history.features[..]);
                let features = features.unwrap_or_default();
                let objects = lanes.iter().map(|lane| LaneObjects::new(features, lane));
                objects.collect()
            });
        }
        Self {
            lanes,
            fillets,
            lane_objects,
        }
    }

    fn fillet(&self, feature_ref: &str) -> Option<(usize, &'a crate::records::Feature)> {
        self.fillets.get(feature_ref).copied()
    }

    /// Each lane that names `feature_ref` among the history's objects, with
    /// the end of its object: the next object's start, else the payload end.
    fn object_ends(&self, history: usize, feature_ref: &str) -> Vec<(&'a FeatureInputLane, usize)> {
        let objects = self.lane_objects.get(&history).into_iter().flatten();
        self.lanes
            .iter()
            .zip(objects)
            .filter_map(|(lane, objects)| {
                let index = *objects.first.get(feature_ref)?;
                let end = objects
                    .starts
                    .get(index + 1)
                    .and_then(|(offset, _)| usize::try_from(*offset).ok())
                    .unwrap_or(lane.native_payload.len());
                Some((lane, end))
            })
            .collect()
    }
}

pub(crate) fn variable_fillet_radius_groups<'a>(
    feature_ref: &str,
    objects: &VariableFilletObjects<'_>,
    selections: &[&'a FeatureInputEdgeSelection],
    only: Option<&FeatureInputLane>,
) -> Option<Vec<RadiusSelectionGroup<'a>>> {
    let (history, feature) = objects.fillet(feature_ref)?;
    let mut parameter_names = HashSet::new();
    for name in feature.parameters.keys() {
        if variable_fillet_dimension_index_for_feature(feature, name.as_str()).is_some() {
            parameter_names.insert(name);
        }
    }
    if parameter_names.len() != feature.parameters.len() || parameter_names.len() < 2 {
        return None;
    }

    // A legacy VarFillet with exactly the two ordered controls 0 and 1 may
    // omit endpoint markers entirely. Its three-reference edge-control
    // roster supplies one feature-wide radius profile for every selected edge.
    // Require that roster shape and reject any endpoint-bearing reference so a
    // feature with several endpoint-specific profiles cannot enter this path.
    let has_legacy_edge_control_roster = selections.iter().any(|selection| {
        selection.references.len() == 3
            && selection.local_edge_ids.len() == selection.references.len()
            && selection
                .references
                .iter()
                .zip(&selection.local_edge_ids)
                .all(|(reference, local_id)| {
                    let [component] = reference.as_slice() else {
                        return false;
                    };
                    component.local_id == Some(*local_id)
                })
    });
    let has_endpoint_reference = selections
        .iter()
        .flat_map(|selection| selection.references.iter())
        .flat_map(|reference| reference.iter())
        .any(|component| component.instance == Some(0x8083));
    if parameter_names.len() == 2 && has_legacy_edge_control_roster && !has_endpoint_reference {
        let mut ordered_parameters = Vec::new();
        for name in &parameter_names {
            let index = variable_fillet_dimension_index_for_feature(feature, name.as_str())?;
            let radius = feature.parameters.get(*name).and_then(|value| {
                crate::history::literals::parse_positive_dimension_length_mm(value)
            })?;
            ordered_parameters.push((index, name.to_string(), radius));
        }
        ordered_parameters.sort_unstable_by_key(|(left, _, _)| *left);
        if ordered_parameters
            .iter()
            .enumerate()
            .all(|(expected, (actual, _, _))| expected == *actual)
        {
            let mut selections = selections.to_vec();
            selections.sort_unstable_by_key(|left| left.ordinal);
            return Some(vec![RadiusSelectionGroup {
                stations: ordered_stations(ordered_parameters)?,
                selections,
            }]);
        }
    }

    let mut vertex_radii = HashMap::<[u8; 12], (PositiveLength, String)>::new();
    let mut control_names = HashSet::<String>::new();
    let mut non_vertex_control_names = HashSet::<String>::new();
    let mut non_vertex_controls = Vec::new();
    for (lane, object_end) in objects.object_ends(history, feature_ref) {
        if only.is_some_and(|only| only.id != lane.id) {
            continue;
        }
        let Some(controls) = variable_fillet_control_references(feature, lane, object_end) else {
            continue;
        };
        for super::selections::VariableFilletControl(name, references) in controls {
            let mut vertices = references
                .iter()
                .flat_map(|reference| reference.iter())
                .filter(|component| component.instance == Some(0x8083));
            match (vertices.next(), vertices.next()) {
                (Some(vertex), None) => {
                    if control_names.contains(&name) {
                        return None;
                    }
                    control_names.insert(name.clone());
                    let radius = feature.parameters.get(name.as_str()).and_then(|value| {
                        crate::history::literals::parse_positive_dimension_length_mm(value)
                    })?;
                    match vertex_radii.entry(*vertex.type_signature) {
                        std::collections::hash_map::Entry::Vacant(entry) => {
                            entry.insert((radius, name));
                        }
                        std::collections::hash_map::Entry::Occupied(entry)
                            if !same_dimension_length(entry.get().0.get(), radius.get()) =>
                        {
                            return None;
                        }
                        std::collections::hash_map::Entry::Occupied(_) => {}
                    }
                }
                (None, None) => {
                    if !non_vertex_control_names.insert(name.clone()) {
                        return None;
                    }
                    non_vertex_controls.push((name, references));
                }
                _ => return None,
            }
        }
    }
    if vertex_radii.is_empty() {
        if parameter_names.len() != 2
            || !control_names.is_empty()
            || non_vertex_control_names.len() != parameter_names.len()
            || !parameter_names
                .iter()
                .all(|name| non_vertex_control_names.contains(name.as_str()))
            || non_vertex_controls
                .iter()
                .all(|(_, references)| references.is_empty())
        {
            return None;
        }
        let mut ordered_parameters = Vec::new();
        for name in &parameter_names {
            let index = variable_fillet_dimension_index_for_feature(feature, name.as_str())?;
            let radius = feature.parameters.get(*name).and_then(|value| {
                crate::history::literals::parse_positive_dimension_length_mm(value)
            })?;
            ordered_parameters.push((index, name.to_string(), radius));
        }
        ordered_parameters.sort_unstable_by_key(|(left, _, _)| *left);
        if ordered_parameters
            .iter()
            .enumerate()
            .any(|(expected, (actual, _, _))| expected != *actual)
            || selections.iter().any(|selection| {
                selection
                    .references
                    .iter()
                    .flat_map(|reference| reference.iter())
                    .any(|component| component.instance == Some(0x8083))
            })
        {
            return None;
        }
        for reference in non_vertex_controls
            .iter()
            .flat_map(|(_, references)| references)
        {
            let mut present = false;
            for selected in selections
                .iter()
                .flat_map(|selection| selection.references.iter())
            {
                if selected == reference {
                    present = true;
                    break;
                }
            }
            if !present {
                return None;
            }
        }
        if let Some(groups) =
            roster_endpoint_groups(selections, &non_vertex_controls, &ordered_parameters)
        {
            return Some(groups);
        }
        let mut selections = selections.to_vec();
        selections.sort_unstable_by_key(|left| left.ordinal);
        return Some(vec![RadiusSelectionGroup {
            stations: ordered_stations(ordered_parameters)?,
            selections,
        }]);
    }
    if control_names.len() != parameter_names.len()
        || !parameter_names
            .iter()
            .all(|name| control_names.contains(name.as_str()))
    {
        return None;
    }

    for signature in vertex_radii.keys() {
        let mut found = false;
        for component in selections
            .iter()
            .flat_map(|selection| selection.references.iter())
            .flat_map(|reference| reference.iter())
        {
            if component.instance == Some(0x8083) && component.type_signature == (*signature) {
                found = true;
                break;
            }
        }
        if !found {
            return None;
        }
    }

    let mut groups = Vec::<(
        [&(PositiveLength, String); 2],
        Vec<&FeatureInputEdgeSelection>,
    )>::new();
    let mut unassigned = Vec::new();
    for &selection in selections {
        let mut endpoints = selection
            .references
            .iter()
            .flat_map(|reference| reference.iter())
            .filter(|component| component.instance == Some(0x8083))
            .map(|component| component.type_signature);
        let first = endpoints.next();
        let second = endpoints.next();
        let third = endpoints.next();
        match (first, second, third) {
            (Some(first), Some(second), None) => {
                let (Some(first_radius), Some(second_radius)) =
                    (vertex_radii.get(&*first), vertex_radii.get(&*second))
                else {
                    return None;
                };
                let pair = [first_radius, second_radius];
                let same = |candidate: &[&(PositiveLength, String); 2]| {
                    candidate[0].0 == pair[0].0 && candidate[1].0 == pair[1].0
                };
                if let Some((_, grouped)) = groups.iter_mut().find(|(candidate, _)| same(candidate))
                {
                    grouped.push(selection);
                } else {
                    groups.push((pair, vec![selection]));
                }
            }
            (None, None, None) => {
                unassigned.push(selection);
            }
            _ => return None,
        }
    }
    if groups.len() == 1 {
        groups[0].1.append(&mut unassigned);
        groups[0].1.sort_unstable_by_key(|left| left.ordinal);
    } else if !unassigned.is_empty() {
        return None;
    }
    if groups.is_empty() {
        return None;
    }
    Some(
        groups
            .into_iter()
            .map(|(ends, selections)| {
                let vertices = selections
                    .iter()
                    .find(|selection| {
                        selection
                            .references
                            .iter()
                            .flatten()
                            .any(|component| component.instance == Some(0x8083))
                    })
                    .into_iter()
                    .flat_map(|selection| &selection.references)
                    .filter(|reference| {
                        reference
                            .iter()
                            .any(|component| component.instance == Some(0x8083))
                    })
                    .collect::<Vec<_>>();
                RadiusSelectionGroup {
                    stations: ends
                        .into_iter()
                        .zip([0.0, 1.0])
                        .enumerate()
                        .map(|(index, ((radius, dimension), position))| RadiusStation {
                            vertex: vertices.get(index).map(|reference| (*reference).clone()),
                            position,
                            dimension: dimension.clone(),
                            radius: *radius,
                        })
                        .collect(),
                    selections,
                }
            })
            .collect(),
    )
}

/// The groups of endpoint-less selected-edge vectors whose last two
/// references are the endpoints: each of two controls omits one of them and
/// states the radius of the one that it keeps.
fn roster_endpoint_groups<'a>(
    selections: &[&'a FeatureInputEdgeSelection],
    controls: &[(
        String,
        Vec<Vec<crate::records::FeatureInputComponentPathEntry>>,
    )],
    parameters: &[(usize, String, PositiveLength)],
) -> Option<Vec<RadiusSelectionGroup<'a>>> {
    let mut groups = Vec::<([usize; 2], RadiusSelectionGroup<'a>)>::new();
    let mut unassigned = Vec::new();
    for &selection in selections {
        let Some((ends, vertices)) = roster_endpoints(&selection.references, controls) else {
            unassigned.push(selection);
            continue;
        };
        if let Some((_, group)) = groups.iter_mut().find(|(candidate, _)| *candidate == ends) {
            group.selections.push(selection);
            continue;
        }
        let stations = ends
            .into_iter()
            .zip(vertices)
            .zip([0.0, 1.0])
            .map(|((control, vertex), position)| {
                let name = &controls.get(control)?.0;
                let (_, _, radius) = parameters.iter().find(|(_, other, _)| other == name)?;
                Some(RadiusStation {
                    vertex: Some(vertex.clone()),
                    position,
                    dimension: name.clone(),
                    radius: *radius,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        groups.push((
            ends,
            RadiusSelectionGroup {
                stations,
                selections: vec![selection],
            },
        ));
    }
    if let [(_, group)] = groups.as_mut_slice() {
        group.selections.append(&mut unassigned);
    }
    if groups.is_empty() || !unassigned.is_empty() {
        return None;
    }
    Some(
        groups
            .into_iter()
            .map(|(_, mut group)| {
                group.selections.sort_unstable_by_key(|left| left.ordinal);
                group
            })
            .collect(),
    )
}

/// The indices of the controls of the two endpoints of `selected`, in endpoint
/// order, with the endpoint references.
fn roster_endpoints<'a>(
    selected: &'a [Vec<crate::records::FeatureInputComponentPathEntry>],
    controls: &[(
        String,
        Vec<Vec<crate::records::FeatureInputComponentPathEntry>>,
    )],
) -> Option<(
    [usize; 2],
    [&'a Vec<crate::records::FeatureInputComponentPathEntry>; 2],
)> {
    let [.., first, second] = selected else {
        return None;
    };
    let unique = |references: &[Vec<crate::records::FeatureInputComponentPathEntry>]| {
        references
            .iter()
            .enumerate()
            .all(|(index, reference)| !references[..index].contains(reference))
    };
    if controls.len() != 2 || !unique(selected) {
        return None;
    }
    // The control that omits an endpoint states the radius of the other.
    let retaining = |omitted| {
        let mut matching = controls.iter().enumerate().filter(|(_, (_, references))| {
            references.len() + 1 == selected.len()
                && unique(references)
                && !references.contains(omitted)
                && references
                    .iter()
                    .all(|reference| selected.contains(reference))
        });
        match (matching.next(), matching.next()) {
            (Some((index, _)), None) => Some(index),
            _ => None,
        }
    };
    Some(([retaining(second)?, retaining(first)?], [first, second]))
}

/// The stations of a fillet whose dimensions are the radii of the two ends of
/// its one chain, in order. The places of more radii are unread.
fn ordered_stations(radii: Vec<(usize, String, PositiveLength)>) -> Option<Vec<RadiusStation>> {
    if radii.len() > 2 {
        return None;
    }
    radii
        .into_iter()
        .enumerate()
        .map(|(position, (_, dimension, radius))| {
            Some(RadiusStation {
                vertex: None,
                position: f64_from_index(position)?,
                dimension,
                radius,
            })
        })
        .collect()
}

#[cfg(test)]
mod projections_tests;

fn summarize_generator_reasons(reasons: &[String]) -> String {
    let mut counts = std::collections::BTreeMap::new();
    for reason in reasons {
        *counts.entry(reason.as_str()).or_insert(0usize) += 1;
    }
    let mut items = counts
        .iter()
        .take(8)
        .map(|(reason, count)| {
            format!("{} ({count})", reason.chars().take(160).collect::<String>())
        })
        .collect::<Vec<_>>();
    if counts.len() > 8 {
        items.push(format!("{} more reason kinds", counts.len() - 8));
    }
    items.join("; ")
}
