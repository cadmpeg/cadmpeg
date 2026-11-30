// SPDX-License-Identifier: Apache-2.0
//! Fillet and chamfer operands in the v11 design layer.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ops::dressup::{
    Along, BlendControls, Chamfer, ChamferSet, ChamferSize, Fillet, FilletSection, FilletSet,
    FilletSize, RoundSide, StationAt, Stations, ValueStation,
};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterValue};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::features::edge_treatments::{ChamferSpec, RadiusSpec};
use cadmpeg_ir::features::parameters::DesignParameter as LegacyParameter;
use cadmpeg_ir::features::selections::EdgeSelection;
use cadmpeg_ir::features::{FeatureId, FeatureOperation as LegacyOperation};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{InteriorAngle, PositiveLength, PositiveReal};

use super::{parameters::OwnerPlace, selections};
use crate::loss::F3dLossCode;
use crate::records::feature::chamfer_set::{DesignChamferSet, DesignChamferSetSpec};
use crate::records::feature::fillet_set::{DesignFilletSet, DesignFilletSetLaw};
use crate::records::feature::scope::DesignParameterScope;
use crate::records::topology::construction::DesignConstructionOperandGroup;

struct Inputs<'a> {
    legacy: &'a [&'a LegacyParameter],
    parameters: &'a [&'a DesignParameter],
    places: &'a HashMap<String, OwnerPlace>,
    scope: Option<&'a DesignParameterScope>,
    groups: &'a HashMap<&'a str, Option<&'a DesignConstructionOperandGroup>>,
    single: bool,
}

impl Inputs<'_> {
    fn dimension<T: Copy>(
        &self,
        value: T,
        number: f64,
        quantity: Quantity,
        roles: &[&str],
        owner: Option<u32>,
    ) -> Result<Dimension<T>, &'static str> {
        const EPS_TREATMENT_PARAMETER_MATCH: f64 = 1e-9;
        let relevant = |parameter: &&LegacyParameter| {
            parameter.properties.iter().any(|(name, value)| {
                name.as_str() == "source_kind" && roles.contains(&value.as_str())
            })
        };
        let place = |parameter: &LegacyParameter| {
            parameter
                .native_ref
                .as_ref()
                .and_then(|id| self.places.get(id))
        };
        let mut candidates = self.legacy.iter().copied().filter(|parameter| {
            if let Some(owner) = owner {
                place(parameter).is_some_and(|place| {
                    place.owner_index == owner
                        && self.scope.is_some_and(|scope| {
                            crate::ids::native_stream(&scope.id) == Some(place.list.0.as_str())
                                && scope.record_index == place.list.1
                        })
                })
            } else {
                self.single && relevant(parameter)
            }
        });
        let first = candidates.next();
        if candidates.next().is_some() {
            return Err("an ambiguous parameter binding");
        }
        let Some(source) = first else {
            if self.legacy.iter().copied().any(|parameter| {
                relevant(&parameter) && (owner.is_none() || place(parameter).is_none())
            }) {
                return Err("an unbound parameter");
            }
            return Ok(Dimension::Literal(value));
        };
        let mut projected = self
            .parameters
            .iter()
            .copied()
            .filter(|parameter| parameter.id == source.id);
        let Some(parameter) = projected.next() else {
            return Err("an unprojected parameter");
        };
        if projected.next().is_some() || parameter.kind != Some(ValueKind::Quantity(quantity)) {
            return Err("an ambiguous parameter");
        }
        let Some(ParameterValue::Number(cached)) = &parameter.value else {
            return Err("an unread parameter value");
        };
        if (cached.get() - number).abs() > EPS_TREATMENT_PARAMETER_MATCH * number.abs().max(1.0) {
            return Err("a parameter value that differs from the operand");
        }
        Ok(Dimension::Parameter(parameter.id.clone()))
    }

    fn group_record(&self, edges: &EdgeSelection) -> Option<u32> {
        let native = match edges {
            EdgeSelection::Native(native) | EdgeSelection::Resolved { native, .. } => {
                native.as_str()
            }
            EdgeSelection::Historical { native, .. }
            | EdgeSelection::HistoricalPartial { native, .. } => native.as_str(),
            EdgeSelection::Generated { native, .. } => native.as_str(),
            _ => return None,
        };
        let group = self.groups.get(native)?.as_ref()?;
        let scope = self.scope?;
        (group.scope_record_index == scope.record_index
            && crate::ids::native_stream(&group.id) == crate::ids::native_stream(&scope.id))
        .then_some(group.record_index)
    }

    fn fillet_set(&self, edges: &EdgeSelection) -> Option<&DesignFilletSet> {
        let sets = &self.scope?.fillet_sets()?.sets;
        if let Some(record) = self.group_record(edges) {
            let mut found = sets.iter().filter(|set| set.group_record_index == record);
            return match (found.next(), found.next()) {
                (Some(set), None) => Some(set),
                _ => None,
            };
        }
        if self.single && matches!(edges, EdgeSelection::Unresolved) {
            if let [set] = sets.as_slice() {
                return Some(set);
            }
        }
        None
    }

    fn chamfer_set(&self, edges: &EdgeSelection) -> Option<&DesignChamferSet> {
        let sets = &self.scope?.chamfer_sets()?.sets;
        if let Some(record) = self.group_record(edges) {
            let mut found = sets.iter().filter(|set| set.group_record_index == record);
            return match (found.next(), found.next()) {
                (Some(set), None) => Some(set),
                _ => None,
            };
        }
        if self.single && matches!(edges, EdgeSelection::Unresolved) {
            if let [set] = sets.as_slice() {
                return Some(set);
            }
        }
        None
    }
}

fn controls() -> BlendControls {
    BlendControls {
        corner_style: None,
        corners: Vec::new(),
        limits: Vec::new(),
        keep: None,
        transitions: Vec::new(),
        overflow: None,
        keep_features: None,
        round_corners: None,
    }
}

fn length(
    inputs: &Inputs<'_>,
    value: PositiveLength,
    roles: &[&str],
    owner: Option<u32>,
) -> Result<Dimension<PositiveLength>, &'static str> {
    inputs.dimension(value, value.get(), Quantity::LENGTH, roles, owner)
}

fn fillet_size(
    inputs: &Inputs<'_>,
    value: &RadiusSpec,
    set: Option<&DesignFilletSet>,
) -> Result<Option<FilletSize>, &'static str> {
    Ok(match value {
        RadiusSpec::Unresolved { .. } => None,
        RadiusSpec::Constant { radius } => Some(FilletSize::Radius(length(
            inputs,
            *radius,
            &["Radius", "radius"],
            set.and_then(|set| match set.law {
                DesignFilletSetLaw::Constant {
                    radius_owner_record_index,
                } => Some(radius_owner_record_index),
                _ => None,
            }),
        )?)),
        RadiusSpec::Chordal { chord_length } => Some(FilletSize::Chord(length(
            inputs,
            *chord_length,
            &["ChordLen"],
            set.and_then(|set| match set.law {
                DesignFilletSetLaw::Chordal {
                    chord_length_owner_record_index,
                } => Some(chord_length_owner_record_index),
                _ => None,
            }),
        )?)),
        RadiusSpec::Asymmetric { .. } => Some(FilletSize::Native(cadmpeg_core::nonblank_literal!(
            "f3d:asymmetric"
        ))),
        RadiusSpec::Variable { points } => {
            const EPS_STATION_POSITION_MATCH: f64 = 1e-12;
            let owners = set.and_then(|set| match set.law {
                DesignFilletSetLaw::Variable {
                    start_radius_owner_record_index,
                    end_radius_owner_record_index,
                    middle,
                } => Some((
                    start_radius_owner_record_index,
                    end_radius_owner_record_index,
                    middle,
                )),
                _ => None,
            });
            let mut stations = Vec::new();
            for (index, point) in points.as_slice().iter().enumerate() {
                let last = index + 1 == points.as_slice().len();
                let (radius_role, radius_owner, position_owner) = if index == 0 {
                    ("StartRadius", owners.map(|value| value.0), None)
                } else if last {
                    ("EndRadius", owners.map(|value| value.1), None)
                } else if let Some((_, _, middle)) = owners {
                    let mut candidates = middle.iter().filter(|candidate| inputs.parameters.iter().any(|parameter| {
                        let Some(native) = &parameter.native_ref else { return false };
                        inputs.places.get(native).is_some_and(|place| place.owner_index == candidate.position_owner_record_index)
                            && matches!(&parameter.value, Some(ParameterValue::Number(value)) if (value.get() - point.parameter.get()).abs() <= EPS_STATION_POSITION_MATCH)
                    }));
                    let (Some(owner), None) = (candidates.next(), candidates.next()) else {
                        return Err("a variable-radius station binding");
                    };
                    (
                        "MidRadius",
                        Some(owner.radius_owner_record_index),
                        Some(owner.position_owner_record_index),
                    )
                } else {
                    ("MidRadius", None, None)
                };
                let fraction = if index == 0 || last {
                    Dimension::Literal(point.parameter)
                } else {
                    inputs.dimension(
                        point.parameter,
                        point.parameter.get(),
                        Quantity::REAL,
                        &["MidParams"],
                        position_owner,
                    )?
                };
                stations.push(ValueStation {
                    at: StationAt::Parameter {
                        along: Along::Chain {},
                        fraction: Some(fraction),
                    },
                    value: Some(inputs.dimension(
                        point.radius,
                        point.radius.get(),
                        Quantity::LENGTH,
                        &[radius_role],
                        radius_owner,
                    )?),
                });
            }
            Some(FilletSize::Variable(Stations {
                points: stations,
                law: None,
                chain_start: None,
            }))
        }
    })
}

fn chamfer_size(
    inputs: &Inputs<'_>,
    value: ChamferSpec,
    set: Option<&DesignChamferSet>,
) -> Result<Option<ChamferSize>, &'static str> {
    use crate::design::decode::scopes::chamfer_set::{
        ANGLE_KINDS, DISTANCE_KINDS, FIRST_DISTANCE_KINDS, SECOND_DISTANCE_KINDS,
    };
    Ok(match value {
        ChamferSpec::Unresolved { .. } => None,
        ChamferSpec::Distance { distance } => {
            let owner = set.and_then(|set| match set.spec {
                DesignChamferSetSpec::EqualDistance {
                    distance_owner_record_index,
                } => Some(distance_owner_record_index),
                _ => None,
            });
            Some(ChamferSize::Distance(length(
                inputs,
                distance,
                DISTANCE_KINDS,
                owner,
            )?))
        }
        ChamferSpec::TwoDistances { first, second } => {
            let owners = set.and_then(|set| match set.spec {
                DesignChamferSetSpec::TwoDistances {
                    first_owner_record_index,
                    second_owner_record_index,
                } => Some((first_owner_record_index, second_owner_record_index)),
                _ => None,
            });
            Some(ChamferSize::Distances {
                first: Some(length(
                    inputs,
                    first,
                    FIRST_DISTANCE_KINDS,
                    owners.map(|pair| pair.0),
                )?),
                second: Some(length(
                    inputs,
                    second,
                    SECOND_DISTANCE_KINDS,
                    owners.map(|pair| pair.1),
                )?),
            })
        }
        ChamferSpec::DistanceAngle { distance, angle } => {
            let owners = set.and_then(|set| match set.spec {
                DesignChamferSetSpec::DistanceAngle {
                    distance_owner_record_index,
                    angle_owner_record_index,
                } => Some((distance_owner_record_index, angle_owner_record_index)),
                _ => None,
            });
            Some(ChamferSize::DistanceAngle {
                distance: Some(length(
                    inputs,
                    distance,
                    DISTANCE_KINDS,
                    owners.map(|pair| pair.0),
                )?),
                angle: Some(inputs.dimension::<InteriorAngle>(
                    angle,
                    angle.get(),
                    Quantity::ANGLE,
                    ANGLE_KINDS,
                    owners.map(|pair| pair.1),
                )?),
            })
        }
    })
}

pub(super) fn project(
    features: &mut [Feature],
    model: &cadmpeg_ir::document::Model,
    parameters: &[&DesignParameter],
    scopes: &[DesignParameterScope],
    groups: &[DesignConstructionOperandGroup],
    places: &HashMap<String, OwnerPlace>,
    losses: &mut Vec<LossNote>,
) {
    let mut legacy = BTreeMap::new();
    for feature in &model.features {
        legacy
            .entry(&feature.id)
            .and_modify(|entry| *entry = None)
            .or_insert(Some(feature));
    }
    let feature_ids = features
        .iter()
        .map(|feature| feature.id.clone())
        .collect::<BTreeSet<_>>();
    let mut scoped = HashMap::new();
    for scope in scopes {
        scoped
            .entry(scope.id.as_str())
            .and_modify(|entry| *entry = None)
            .or_insert(Some(scope));
    }
    let mut grouped = HashMap::new();
    for group in groups {
        grouped
            .entry(group.id.as_str())
            .and_modify(|entry| *entry = None)
            .or_insert(Some(group));
    }
    let mut by_feature = BTreeMap::<&FeatureId, Vec<&LegacyParameter>>::new();
    for parameter in &model.parameters {
        if let Some(owner) = &parameter.owner {
            by_feature.entry(owner).or_default().push(parameter);
        }
    }
    let mut owned = BTreeMap::<&FeatureId, Vec<&DesignParameter>>::new();
    for parameter in parameters {
        if let Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(owner)) =
            &parameter.owner
        {
            owned.entry(owner).or_default().push(parameter);
        }
    }
    for feature in features {
        let Some(Some(source)) = legacy.get(&feature.id) else {
            continue;
        };
        let operation = source.evaluation.definition().operation();
        let scope = source
            .native_ref
            .as_deref()
            .and_then(|id| scoped.get(id).copied().flatten());
        let legacy = by_feature.get(&feature.id).map_or(&[][..], Vec::as_slice);
        let parameters = owned.get(&feature.id).map_or(&[][..], Vec::as_slice);
        let mut omitted = Vec::new();
        let value = match operation {
            LegacyOperation::Fillet { groups: sets } => {
                let inputs = Inputs {
                    legacy,
                    parameters,
                    places,
                    scope,
                    groups: &grouped,
                    single: sets.len() == 1,
                };
                let mut projected = Vec::new();
                let mut native_options = BTreeMap::new();
                for (index, set) in sets.iter().enumerate() {
                    let source_set = inputs.fillet_set(&set.edges);
                    let (edges, lost) =
                        selections::edges(&set.edges, model, &feature.id, &feature_ids);
                    if lost {
                        omitted.push("selected edges");
                    }
                    let size =
                        fillet_size(&inputs, &set.radius, source_set).unwrap_or_else(|reason| {
                            omitted.push(reason);
                            None
                        });
                    if let RadiusSpec::Asymmetric {
                        offset_one,
                        offset_two,
                    } = &set.radius
                    {
                        let owners = source_set.and_then(|set| match set.law {
                            DesignFilletSetLaw::Asymmetric {
                                offset_one_owner_record_index,
                                offset_two_owner_record_index,
                            } => {
                                Some((offset_one_owner_record_index, offset_two_owner_record_index))
                            }
                            _ => None,
                        });
                        for (value, role, owner) in [
                            (*offset_one, "EdgeOffset1", owners.map(|pair| pair.0)),
                            (*offset_two, "EdgeOffset2", owners.map(|pair| pair.1)),
                        ] {
                            let value = cadmpeg_ir::scalar::Length::from(value);
                            let dimension = inputs
                                .dimension(value, value.get(), Quantity::LENGTH, &[role], owner)
                                .unwrap_or_else(|reason| {
                                    omitted.push(reason);
                                    Dimension::Literal(value)
                                });
                            let name = if sets.len() == 1 {
                                role.to_owned()
                            } else {
                                format!("set{}:{role}", index + 1)
                            };
                            let Some(key) = cadmpeg_ir::design::names::CodecName::new(
                                &cadmpeg_ir::codec_id!("f3d"),
                                &name,
                            ) else {
                                omitted.push("an asymmetric offset option name");
                                continue;
                            };
                            native_options.insert(
                                key,
                                cadmpeg_ir::design::options::NativeOption::Length(dimension),
                            );
                        }
                    }
                    let weight = set.tangency_weight.and_then(|weight| {
                        let value = PositiveReal::new(weight.get());
                        if value.is_none() {
                            omitted.push("the tangency weight");
                        }
                        value.and_then(|value| {
                            inputs
                                .dimension(
                                    value,
                                    value.get(),
                                    Quantity::REAL,
                                    &["TangencyWeight"],
                                    source_set
                                        .and_then(|set| set.tangency_weight_owner_record_index),
                                )
                                .map_err(|reason| omitted.push(reason))
                                .ok()
                        })
                    });
                    projected.push(FilletSet::Edges {
                        edges,
                        section: FilletSection {
                            size,
                            profile: None,
                            weight,
                        },
                        spine: None,
                        hold: [None, None],
                    });
                }
                Some(FeatureOperation::Fillet(Box::new(Fillet {
                    sets: projected,
                    controls: controls(),
                    native_options,
                    source_settings: BTreeMap::new(),
                })))
            }
            LegacyOperation::Chamfer {
                groups: sets,
                flip_direction,
            } => {
                let inputs = Inputs {
                    legacy,
                    parameters,
                    places,
                    scope,
                    groups: &grouped,
                    single: sets.len() == 1,
                };
                let mut projected = Vec::new();
                for set in sets {
                    let source_set = inputs.chamfer_set(&set.edges);
                    let (edges, lost) =
                        selections::edges(&set.edges, model, &feature.id, &feature_ids);
                    if lost {
                        omitted.push("selected edges");
                    }
                    let size =
                        chamfer_size(&inputs, set.spec, source_set).unwrap_or_else(|reason| {
                            omitted.push(reason);
                            None
                        });
                    let asymmetric = matches!(
                        set.spec,
                        ChamferSpec::TwoDistances { .. } | ChamferSpec::DistanceAngle { .. }
                    );
                    let flip = if asymmetric {
                        Some(Dimension::Literal(*flip_direction))
                    } else {
                        None
                    };
                    projected.push(ChamferSet {
                        edges,
                        size,
                        reference: None,
                        flip,
                        measure: None,
                    });
                }
                Some(FeatureOperation::Chamfer(Box::new(Chamfer {
                    sets: projected,
                    controls: controls(),
                    native_options: BTreeMap::new(),
                    source_settings: BTreeMap::new(),
                })))
            }
            LegacyOperation::FullRoundFillet { groups: sets } => {
                use cadmpeg_ir::features::edge_treatments::FullRoundSideSelection;
                let mut projected = Vec::new();
                for set in sets {
                    let mut face = |selection| {
                        let (selection, lost) =
                            selections::faces(selection, model, &feature.id, &feature_ids);
                        if lost {
                            omitted.push("selected faces");
                        }
                        selection
                    };
                    let first = match set.side_one_faces() {
                        FullRoundSideSelection::Automatic => Some(RoundSide::Automatic {}),
                        FullRoundSideSelection::Explicit(selection) => {
                            Some(RoundSide::Faces(face(selection)))
                        }
                        FullRoundSideSelection::Unresolved => None,
                    };
                    let center = face(set.center_faces());
                    let second = match set.side_two_faces() {
                        FullRoundSideSelection::Automatic => Some(RoundSide::Automatic {}),
                        FullRoundSideSelection::Explicit(selection) => {
                            Some(RoundSide::Faces(face(selection)))
                        }
                        FullRoundSideSelection::Unresolved => None,
                    };
                    let (Some(first), Some(second)) = (first, second) else {
                        omitted.push("the full-round side");
                        projected.clear();
                        break;
                    };
                    projected.push(FilletSet::FullRound {
                        first,
                        center,
                        second,
                    });
                }
                if projected.is_empty() {
                    losses.push(
                        F3dLossCode::FeatureTreatmentDesignOperandOmitted.note(format!(
                            "feature {}: its design operation does not state {}.",
                            feature.id,
                            omitted.join(", ")
                        )),
                    );
                    None
                } else {
                    Some(FeatureOperation::Fillet(Box::new(Fillet {
                        sets: projected,
                        controls: controls(),
                        native_options: BTreeMap::new(),
                        source_settings: BTreeMap::new(),
                    })))
                }
            }
            _ => None,
        };
        if let Some(value) = value {
            feature.definition.operation = value;
            if !omitted.is_empty() {
                losses.push(
                    F3dLossCode::FeatureTreatmentDesignOperandOmitted.note(format!(
                        "feature {}: its design operation does not state {}.",
                        feature.id,
                        omitted.join(", ")
                    )),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::feature::{FeatureDefinition, OperationFamily};
    use cadmpeg_ir::design::selection::Picks;
    use cadmpeg_ir::features::edge_treatments::{
        ChamferGroup, FilletGroup, VariableRadii, VariableRadius,
    };
    use cadmpeg_ir::features::evaluation::FeatureEvaluation;
    use cadmpeg_ir::features::selections::{DistinctMembers, NonEmptyMembers};
    use cadmpeg_ir::features::{
        Feature as LegacyFeature, FeatureContent, FeatureDefinition as LegacyDefinition,
    };
    use cadmpeg_ir::scalar::Length;

    fn fixture(operation: LegacyOperation) -> (Vec<Feature>, cadmpeg_ir::document::Model) {
        let id = FeatureId::mint("f3d:model:feature#treatment").unwrap();
        let family = match operation {
            LegacyOperation::Chamfer { .. } => OperationFamily::Chamfer,
            _ => OperationFamily::Fillet,
        };
        let mut model = cadmpeg_ir::document::Model::default();
        model.features.push(LegacyFeature {
            product_definition: None,
            id: id.clone(),
            ordinal: 0,
            name: None,
            suppressed: None,
            dependencies: DistinctMembers::default(),
            source_properties: BTreeMap::new(),
            source_tag: None,
            source_text: None,
            source_content: FeatureContent::default(),
            evaluation: FeatureEvaluation::from_definition(LegacyDefinition::Operation(operation)),
            native_ref: None,
        });
        let features = vec![Feature {
            unstated: None,
            id,
            name: None,
            suppressed: None,
            definition: FeatureDefinition {
                operation: FeatureOperation::unresolved(family),
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            native_ref: None,
        }];
        (features, model)
    }

    #[test]
    fn fillet_keeps_radius_and_native_edge_group() {
        let radius = PositiveLength::new(2.0).unwrap();
        let (mut features, model) = fixture(LegacyOperation::Fillet {
            groups: NonEmptyMembers::one(FilletGroup {
                edges: EdgeSelection::Native("f3d:selection#edge".into()),
                radius: RadiusSpec::Constant { radius },
                tangency_weight: None,
            }),
        });
        let mut losses = Vec::new();
        project(
            &mut features,
            &model,
            &[],
            &[],
            &[],
            &HashMap::new(),
            &mut losses,
        );
        let FeatureOperation::Fillet(fillet) = &features[0].definition.operation else {
            panic!("expected a fillet")
        };
        let [FilletSet::Edges { edges, section, .. }] = fillet.sets.as_slice() else {
            panic!("expected one edge set")
        };
        assert!(matches!(edges.picks, Picks::Unread));
        assert_eq!(
            edges.native.as_ref().unwrap().as_slice(),
            &["f3d:selection#edge"]
        );
        assert_eq!(
            section.size,
            Some(FilletSize::Radius(Dimension::Literal(radius)))
        );
        assert!(losses.is_empty());
    }

    #[test]
    fn asymmetric_fillet_keeps_each_set_and_both_offsets() {
        use cadmpeg_ir::design::options::NativeOption;
        let group = |one, two| FilletGroup {
            edges: EdgeSelection::Native(format!("f3d:edge#{one}")),
            radius: RadiusSpec::Asymmetric {
                offset_one: PositiveLength::new(one).unwrap(),
                offset_two: PositiveLength::new(two).unwrap(),
            },
            tangency_weight: None,
        };
        for groups in [
            vec![group(1.0, 2.0)],
            vec![group(1.0, 2.0), group(3.0, 4.0)],
        ] {
            let count = groups.len();
            let (mut features, model) = fixture(LegacyOperation::Fillet {
                groups: groups.try_into().unwrap(),
            });
            let mut losses = Vec::new();
            project(
                &mut features,
                &model,
                &[],
                &[],
                &[],
                &HashMap::new(),
                &mut losses,
            );
            let FeatureOperation::Fillet(fillet) = &features[0].definition.operation else {
                panic!("expected a fillet")
            };
            assert_eq!(fillet.sets.len(), count);
            for (index, (set, values)) in
                fillet.sets.iter().zip([[1.0, 2.0], [3.0, 4.0]]).enumerate()
            {
                assert!(
                    matches!(set, FilletSet::Edges { section: FilletSection { size: Some(FilletSize::Native(name)), .. }, .. } if name.as_str() == "f3d:asymmetric")
                );
                for (side, expected) in [(1, values[0]), (2, values[1])] {
                    let name = if count == 1 {
                        format!("f3d:EdgeOffset{side}")
                    } else {
                        format!("f3d:set{}:EdgeOffset{side}", index + 1)
                    };
                    let key = cadmpeg_ir::design::names::CodecName::try_from(name).unwrap();
                    assert_eq!(
                        fillet.native_options.get(&key),
                        Some(&NativeOption::Length(Dimension::Literal(
                            Length::new(expected).unwrap()
                        )))
                    );
                }
            }
            assert!(losses.is_empty());
        }
    }

    #[test]
    fn asymmetric_offset_binds_its_source_parameter() {
        use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterOwner};
        use cadmpeg_ir::features::parameters::{
            DesignParameter as OldParameter, ParameterValue as OldValue,
        };
        use cadmpeg_ir::scalar::FiniteReal;
        let (mut features, mut model) = fixture(LegacyOperation::Fillet {
            groups: NonEmptyMembers::one(FilletGroup {
                edges: EdgeSelection::Native("f3d:selection#edge".into()),
                radius: RadiusSpec::Asymmetric {
                    offset_one: PositiveLength::new(2.0).unwrap(),
                    offset_two: PositiveLength::new(3.0).unwrap(),
                },
                tangency_weight: None,
            }),
        });
        let id = cadmpeg_ir::features::ParameterId::mint("f3d:model:parameter#offset").unwrap();
        model.parameters.push(OldParameter {
            product_definition: None,
            id: id.clone(),
            owner: Some(features[0].id.clone()),
            ordinal: 0,
            name: "offset".into(),
            expression: "2 mm".into(),
            display: None,
            value: Some(OldValue::Length(Length::new(2.0).unwrap())),
            dependencies: DistinctMembers::default(),
            properties: BTreeMap::from([(
                cadmpeg_core::nonblank_literal!("source_kind"),
                "EdgeOffset1".into(),
            )]),
            pmi: None,
            native_ref: None,
        });
        let parameter = DesignParameter {
            id: id.clone(),
            scope: cadmpeg_ir::ids::ProductDefinitionId::mint("f3d:model:component#root").unwrap(),
            owner: Some(ParameterOwner::Feature(features[0].id.clone())),
            position: None,
            name: None,
            kind: Some(ValueKind::Quantity(Quantity::LENGTH)),
            unit: None,
            definition: ParameterDefinition::Unset,
            value: Some(ParameterValue::Number(FiniteReal::new(2.0).unwrap())),
            display: None,
            tolerance: None,
            decimals: None,
            comment: None,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
            native_ref: None,
        };
        let mut losses = Vec::new();
        project(
            &mut features,
            &model,
            &[&parameter],
            &[],
            &[],
            &HashMap::new(),
            &mut losses,
        );
        let FeatureOperation::Fillet(fillet) = &features[0].definition.operation else {
            panic!("expected fillet")
        };
        assert_eq!(
            fillet
                .native_options
                .get(&cadmpeg_ir::codec_name!("f3d:EdgeOffset1")),
            Some(&cadmpeg_ir::design::options::NativeOption::Length(
                Dimension::Parameter(id)
            ))
        );
        assert!(losses.is_empty());

        let native = "f3d:Design/BulkStream.dat:parameter#one";
        let other_native = "f3d:Design/BulkStream.dat:parameter#two";
        model.parameters[0].native_ref = Some(native.into());
        let mut other = model.parameters[0].clone();
        other.id = cadmpeg_ir::features::ParameterId::mint("f3d:model:parameter#other").unwrap();
        other.native_ref = Some(other_native.into());
        model.parameters.push(other);
        let mut other_parameter = parameter.clone();
        other_parameter.id = model.parameters[1].id.clone();
        let scope = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:scope#test",
            crate::records::feature::scope::DesignFeatureKind::Fillet,
            10,
        );
        let places = HashMap::from([
            (
                native.to_owned(),
                OwnerPlace {
                    list: ("f3d:Design/BulkStream.dat".into(), 10),
                    ordinal: 0,
                    owner_index: 11,
                    evaluated: FiniteReal::new(2.0).unwrap(),
                },
            ),
            (
                other_native.to_owned(),
                OwnerPlace {
                    list: ("f3d:Design/BulkStream.dat".into(), 10),
                    ordinal: 1,
                    owner_index: 12,
                    evaluated: FiniteReal::new(2.0).unwrap(),
                },
            ),
        ]);
        let inputs = Inputs {
            legacy: &[&model.parameters[0], &model.parameters[1]],
            parameters: &[&parameter, &other_parameter],
            places: &places,
            scope: Some(&scope),
            groups: &HashMap::new(),
            single: false,
        };
        assert_eq!(
            inputs
                .dimension(
                    Length::new(2.0).unwrap(),
                    2.0,
                    Quantity::LENGTH,
                    &["EdgeOffset1"],
                    Some(12)
                )
                .unwrap(),
            Dimension::Parameter(other_parameter.id)
        );
    }

    #[test]
    fn chamfer_keeps_distance_and_angle() {
        let distance = PositiveLength::new(2.0).unwrap();
        let angle = InteriorAngle::new(0.6).unwrap();
        let (mut features, model) = fixture(LegacyOperation::Chamfer {
            groups: NonEmptyMembers::one(ChamferGroup {
                edges: EdgeSelection::Native("f3d:selection#edge".into()),
                spec: ChamferSpec::DistanceAngle { distance, angle },
            }),
            flip_direction: false,
        });
        let mut losses = Vec::new();
        project(
            &mut features,
            &model,
            &[],
            &[],
            &[],
            &HashMap::new(),
            &mut losses,
        );
        let FeatureOperation::Chamfer(chamfer) = &features[0].definition.operation else {
            panic!("expected a chamfer")
        };
        let [set] = chamfer.sets.as_slice() else {
            panic!("expected one set")
        };
        assert_eq!(
            set.size,
            Some(ChamferSize::DistanceAngle {
                distance: Some(Dimension::Literal(distance)),
                angle: Some(Dimension::Literal(angle))
            })
        );
        assert_eq!(set.flip, Some(Dimension::Literal(false)));
        assert!(losses.is_empty());
    }

    #[test]
    fn variable_radius_keeps_station_positions_and_values() {
        let law = VariableRadii::new(vec![
            VariableRadius {
                parameter: 0.0,
                radius: Length::new(1.0).unwrap(),
            },
            VariableRadius {
                parameter: 0.4,
                radius: Length::new(2.0).unwrap(),
            },
            VariableRadius {
                parameter: 1.0,
                radius: Length::new(3.0).unwrap(),
            },
        ])
        .unwrap();
        let inputs = Inputs {
            legacy: &[],
            parameters: &[],
            places: &HashMap::new(),
            scope: None,
            groups: &HashMap::new(),
            single: true,
        };
        let Some(FilletSize::Variable(stations)) =
            fillet_size(&inputs, &RadiusSpec::Variable { points: law }, None).unwrap()
        else {
            panic!("expected stations")
        };
        assert_eq!(stations.points.len(), 3);
        assert!(
            matches!(&stations.points[1].at, StationAt::Parameter { fraction: Some(Dimension::Literal(value)), .. } if value.get() == 0.4)
        );
        assert!(
            matches!(&stations.points[1].value, Some(Dimension::Literal(value)) if value.get() == 2.0)
        );
    }

    #[test]
    fn radius_uses_its_owned_parameter() {
        use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterOwner};
        use cadmpeg_ir::features::parameters::{
            DesignParameter as OldParameter, ParameterValue as OldValue,
        };
        use cadmpeg_ir::scalar::FiniteReal;
        let feature = FeatureId::mint("f3d:model:feature#treatment").unwrap();
        let id = cadmpeg_ir::features::ParameterId::mint("f3d:model:parameter#radius").unwrap();
        let legacy = OldParameter {
            product_definition: None,
            id: id.clone(),
            owner: Some(feature.clone()),
            ordinal: 0,
            name: "r".into(),
            expression: "2 mm".into(),
            display: None,
            value: Some(OldValue::Length(Length::new(2.0).unwrap())),
            dependencies: DistinctMembers::default(),
            properties: BTreeMap::from([(
                cadmpeg_core::nonblank_literal!("source_kind"),
                "Radius".into(),
            )]),
            pmi: None,
            native_ref: None,
        };
        let parameter = DesignParameter {
            id: id.clone(),
            scope: cadmpeg_ir::ids::ProductDefinitionId::mint("f3d:model:component#root").unwrap(),
            owner: Some(ParameterOwner::Feature(feature)),
            position: None,
            name: None,
            kind: Some(ValueKind::Quantity(Quantity::LENGTH)),
            unit: None,
            definition: ParameterDefinition::Unset,
            value: Some(ParameterValue::Number(FiniteReal::new(2.0).unwrap())),
            display: None,
            tolerance: None,
            decimals: None,
            comment: None,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
            native_ref: None,
        };
        let inputs = Inputs {
            legacy: &[&legacy],
            parameters: &[&parameter],
            places: &HashMap::new(),
            scope: None,
            groups: &HashMap::new(),
            single: true,
        };
        let value = fillet_size(
            &inputs,
            &RadiusSpec::Constant {
                radius: PositiveLength::new(2.0).unwrap(),
            },
            None,
        )
        .unwrap();
        assert_eq!(value, Some(FilletSize::Radius(Dimension::Parameter(id))));
    }
}
