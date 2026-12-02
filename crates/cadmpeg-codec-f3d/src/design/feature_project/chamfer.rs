// SPDX-License-Identifier: Apache-2.0
use super::{unique_feature_match, ProjectInputs};
use crate::design::decode::scopes::chamfer_set as set_layout;
use crate::design::edge_resolve::arena::resolved_edge_treatment_group_with_corners;
use crate::ids::native_stream;
use crate::records::feature::chamfer_set::{DesignChamferSet, DesignChamferSetSpec};
use crate::records::feature::scope::DesignParameterScope;
use crate::records::parameters::{DesignParameter, DesignParameterOwner};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::edge_treatments::{ChamferForm, ChamferGroup, ChamferSpec};
use cadmpeg_ir::features::selections::EdgeSelection;
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
use cadmpeg_ir::report::loss::LossNote;

struct SetSpecification {
    spec: ChamferSpec,
    /// Every scalar is a parameter of the named owner with the source kind and
    /// the unit of its slot.
    exact: bool,
}

pub(super) struct Projection<'p, 'data> {
    legacy_compatible: bool,
    scope: &'p DesignParameterScope,
    inputs: &'p ProjectInputs<'data>,
    specifications: Option<Vec<Option<SetSpecification>>>,
}

pub(super) fn prepare<'p, 'data>(
    scope: &'p DesignParameterScope,
    inputs: &'p ProjectInputs<'data>,
    parameters: &[(u32, &DesignParameter)],
) -> Projection<'p, 'data> {
    let specifications = scope.chamfer_sets().map(|sets| {
        sets.sets
            .iter()
            .map(|set| set_spec(scope, set.spec, inputs))
            .collect::<Vec<_>>()
    });
    let extra_parameters = scope.chamfer_sets().map_or(0, |sets| {
        let claimed = sets
            .sets
            .iter()
            .flat_map(|set| set_layout::spec_owners(set.spec))
            .flatten()
            .collect::<std::collections::HashSet<_>>();
        let claimed_parameters = inputs
            .owners
            .iter()
            .filter(|owner| {
                native_stream(owner.id()) == native_stream(&scope.id)
                    && owner.scope_record_index() == scope.record_index
                    && claimed.contains(&owner.record_index())
            })
            .map(DesignParameterOwner::parameter_record_index)
            .collect::<std::collections::HashSet<_>>();
        parameters
            .iter()
            .filter(|(_, parameter)| {
                !claimed_parameters.contains(&parameter.record_index)
                    && parameter
                        .owner_record_index()
                        .is_none_or(|owner| !claimed.contains(&owner))
            })
            .count()
    });
    let legacy_compatible = extra_parameters == 0
        && scope.chamfer_sets().is_none_or(|sets| {
            sets.sets.first().is_some_and(|first| {
                sets.sets.iter().all(|set| {
                    !set.distance_reversed
                        && set_form(set.spec) == set_form(first.spec)
                        && unique_feature_match(inputs.construction_groups.iter().filter(|group| {
                            native_stream(&group.id) == native_stream(&scope.id)
                                && group.scope_record_index == scope.record_index
                                && group.record_index == set.group_record_index
                        }))
                        .is_some()
                })
            }) && set_layout::agrees_with_owner_order(scope, sets, inputs.owners) == Some(true)
                && specifications.as_ref().is_some_and(|specs| {
                    specs
                        .iter()
                        .all(|spec| spec.as_ref().is_some_and(|set| set.exact))
                })
        });
    Projection {
        legacy_compatible,
        scope,
        inputs,
        specifications,
    }
}

impl Projection<'_, '_> {
    pub(super) fn legacy_compatible(&self) -> bool {
        self.legacy_compatible
    }
    pub(super) fn project(
        self,
        ctx: &DecodeContext<'_>,
        losses: &mut Vec<LossNote>,
    ) -> Result<FeatureDefinition, CodecError> {
        let Self {
            scope,
            inputs,
            specifications,
            ..
        } = self;
        if let (Some(sets), Some(specifications)) = (scope.chamfer_sets(), specifications) {
            let mut groups = Vec::new();
            let mut asymmetric_flips = Vec::new();
            for (set, specification) in sets.sets.iter().zip(specifications) {
                let spec = match specification {
                    Some(set) => set.spec,
                    None => ChamferSpec::Unresolved {
                        form: Some(set_form(set.spec)),
                    },
                };
                if matches!(
                    spec,
                    ChamferSpec::TwoDistances { .. } | ChamferSpec::DistanceAngle { .. }
                ) {
                    asymmetric_flips.push(set.distance_reversed);
                }
                let group =
                    unique_feature_match(inputs.construction_groups.iter().filter(|group| {
                        native_stream(&group.id) == native_stream(&scope.id)
                            && group.scope_record_index == scope.record_index
                            && group.record_index == set.group_record_index
                    }));
                let edges = match group {
                    Some(group) => selection(scope, group, inputs, ctx, losses)?,
                    None => unresolved_selection(scope, Some(set)),
                };
                groups.push(ChamferGroup { edges, spec });
            }
            if let Ok(groups) = groups.try_into() {
                let flip_direction = asymmetric_flips.contains(&true);
                return Ok(FeatureDefinition::Operation(FeatureOperation::Chamfer {
                    groups,
                    flip_direction,
                }));
            }
        }
        let mut groups = Vec::new();
        let mut native_groups = inputs
            .construction_groups
            .iter()
            .filter(|group| {
                native_stream(&group.id) == native_stream(&scope.id)
                    && group.scope_record_index == scope.record_index
                    && group.extrude_role().is_none()
            })
            .collect::<Vec<_>>();
        native_groups.sort_by_key(|group| group.scope_reference_ordinal);
        for group in native_groups {
            groups.push(ChamferGroup {
                edges: selection(scope, group, inputs, ctx, losses)?,
                spec: ChamferSpec::Unresolved { form: None },
            });
        }
        let groups = groups.try_into().unwrap_or_else(|_| {
            cadmpeg_ir::features::selections::NonEmptyMembers::one(ChamferGroup {
                edges: unresolved_selection(scope, None),
                spec: ChamferSpec::Unresolved { form: None },
            })
        });
        Ok(FeatureDefinition::Operation(FeatureOperation::Chamfer {
            groups,
            flip_direction: false,
        }))
    }
}

fn set_form(spec: DesignChamferSetSpec) -> ChamferForm {
    match spec {
        DesignChamferSetSpec::EqualDistance { .. } => ChamferForm::Distance,
        DesignChamferSetSpec::TwoDistances { .. } => ChamferForm::TwoDistances,
        DesignChamferSetSpec::DistanceAngle { .. } => ChamferForm::DistanceAngle,
    }
}

#[derive(Clone, Copy, Debug)]
enum Slot {
    Distance,
    FirstDistance,
    SecondDistance,
    Angle,
}

struct Scalar<'a> {
    value: f64,
    kind: Option<&'a str>,
    exact: bool,
}

fn source_scalar<'a>(
    scope: &DesignParameterScope,
    record_index: u32,
    slot: Slot,
    inputs: &ProjectInputs<'a>,
) -> Option<Scalar<'a>> {
    let stream = native_stream(&scope.id)?;
    let mut owners = inputs.owners.iter().filter(|owner| {
        native_stream(owner.id()) == Some(stream) && owner.record_index() == record_index
    });
    let owner = owners.next();
    if owners.next().is_some()
        || owner.is_some_and(|owner| owner.scope_record_index() != scope.record_index)
    {
        return None;
    }
    let mut parameters = inputs.native.iter().filter(|parameter| {
        native_stream(&parameter.id) == Some(stream)
            && owner.map_or_else(
                || parameter.owner_record_index() == Some(record_index),
                |owner| parameter.record_index == owner.parameter_record_index(),
            )
    });
    let parameter = parameters.next();
    if parameters.next().is_some() {
        return None;
    }
    let Some(parameter) = parameter else {
        let value = match owner {
            Some(owner) => owner.evaluated_value().get(),
            None => {
                use crate::records::feature::fixed_parameters::DesignFixedChamferParameters;
                match scope.fixed_chamfer_parameters()? {
                    DesignFixedChamferParameters::EqualDistance { distance }
                        if distance.record_index == record_index =>
                    {
                        distance.value.get()
                    }
                    DesignFixedChamferParameters::TwoDistances { first, .. }
                        if first.record_index == record_index =>
                    {
                        first.value.get()
                    }
                    DesignFixedChamferParameters::TwoDistances { second, .. }
                        if second.record_index == record_index =>
                    {
                        second.value.get()
                    }
                    _ => return None,
                }
            }
        };
        return Some(Scalar {
            value,
            kind: None,
            exact: false,
        });
    };
    if parameter.owner_record_index() != Some(record_index) {
        return None;
    }
    let unit = parameter.unit().map(|field| field.value.as_str());
    let valid_unit = unit.is_some_and(|unit| match slot {
        Slot::Angle => crate::design::parameters::design_angle_unit(unit),
        _ => crate::design::parameters::design_length_unit(unit),
    });
    let kinds = match slot {
        Slot::Distance => set_layout::DISTANCE_KINDS,
        Slot::FirstDistance => set_layout::FIRST_DISTANCE_KINDS,
        Slot::SecondDistance => set_layout::SECOND_DISTANCE_KINDS,
        Slot::Angle => set_layout::ANGLE_KINDS,
    };
    let kind = parameter.source_kind_str();
    Some(Scalar {
        value: parameter.evaluated_value().get(),
        kind: Some(kind),
        exact: valid_unit && owner.is_some() && kinds.contains(&kind),
    })
}

fn set_spec(
    scope: &DesignParameterScope,
    spec: DesignChamferSetSpec,
    inputs: &ProjectInputs<'_>,
) -> Option<SetSpecification> {
    let length = |value: f64| cadmpeg_ir::scalar::PositiveLength::new(value * 10.0);
    let scalar = |record_index, slot| source_scalar(scope, record_index, slot, inputs);
    Some(match spec {
        DesignChamferSetSpec::EqualDistance {
            distance_owner_record_index,
        } => {
            let distance = scalar(distance_owner_record_index, Slot::Distance)?;
            SetSpecification {
                spec: ChamferSpec::Distance {
                    distance: length(distance.value)?,
                },
                exact: distance.exact,
            }
        }
        DesignChamferSetSpec::TwoDistances {
            first_owner_record_index,
            second_owner_record_index,
        } => {
            let first = scalar(first_owner_record_index, Slot::FirstDistance)?;
            let second = scalar(second_owner_record_index, Slot::SecondDistance)?;
            let paired = first
                .kind
                .zip(second.kind)
                .is_none_or(|(first, second)| set_layout::two_distance_kinds_pair(first, second));
            SetSpecification {
                spec: ChamferSpec::TwoDistances {
                    first: length(first.value)?,
                    second: length(second.value)?,
                },
                exact: first.exact && second.exact && paired,
            }
        }
        DesignChamferSetSpec::DistanceAngle {
            distance_owner_record_index,
            angle_owner_record_index,
        } => {
            let distance = scalar(distance_owner_record_index, Slot::Distance)?;
            let angle = scalar(angle_owner_record_index, Slot::Angle)?;
            SetSpecification {
                spec: ChamferSpec::DistanceAngle {
                    distance: length(distance.value)?,
                    angle: cadmpeg_ir::scalar::InteriorAngle::try_from(
                        cadmpeg_ir::scalar::Angle::new(angle.value)?,
                    )
                    .ok()?,
                },
                exact: distance.exact && angle.exact,
            }
        }
    })
}

fn selection(
    scope: &DesignParameterScope,
    group: &DesignConstructionOperandGroup,
    inputs: &ProjectInputs<'_>,
    ctx: &DecodeContext<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<EdgeSelection, CodecError> {
    resolved_edge_treatment_group_with_corners(
        group,
        crate::design::edge_resolve::EdgeTreatmentInputs {
            groups: inputs.construction_groups,
            operands: inputs.edge_operands,
            identity_operands: inputs.edge_identity_operands,
            vertex_operands: inputs.edge_treatment_vertex_operands,
            histories: inputs.histories,
            previous_state_id: scope.previous_history_state_id(),
            feature_id: &crate::ids::neutral_feature_id(scope),
            treatment_radius: None,
        },
        ctx,
        losses,
    )
}

pub(super) fn unresolved_selection(
    scope: &DesignParameterScope,
    set: Option<&DesignChamferSet>,
) -> EdgeSelection {
    let selection = match set.zip(native_stream(&scope.id)) {
        Some((set, stream)) => format!("{stream}:design-record-header#{}", set.byte_offset),
        None => scope.id.clone(),
    };
    EdgeSelection::Native(selection)
}

pub(super) fn retained_parameters<'a>(
    scope: &DesignParameterScope,
    inputs: &ProjectInputs<'a>,
) -> Vec<&'a DesignParameter> {
    let stream = native_stream(&scope.id);
    let mut references = scope
        .reference_members()
        .values()
        .copied()
        .collect::<std::collections::HashSet<_>>();
    if let Some(sets) = scope.chamfer_sets() {
        references.extend(
            sets.sets
                .iter()
                .flat_map(|set| set_layout::spec_owners(set.spec))
                .flatten(),
        );
    }
    let owned = inputs
        .owners
        .iter()
        .filter(|owner| {
            native_stream(owner.id()) == stream && owner.scope_record_index() == scope.record_index
        })
        .map(DesignParameterOwner::parameter_record_index)
        .collect::<std::collections::HashSet<_>>();
    inputs
        .native
        .iter()
        .filter(|parameter| {
            native_stream(&parameter.id) == stream
                && (owned.contains(&parameter.record_index)
                    || parameter
                        .owner_record_index()
                        .is_some_and(|owner| references.contains(&owner)))
        })
        .collect()
}
