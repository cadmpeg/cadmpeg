// SPDX-License-Identifier: Apache-2.0
//! The v11 design layer of a Creo model: its scope, its regeneration timeline,
//! one feature per feature record, its parameters, and its sketches.
//!
//! The projection reads the feature, section and parameter records of the
//! decoder. A model whose feature list the decoder does not read states no
//! design records: whether its bodies belong to members minted for them is
//! under review (interim, errata A1).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::container::{Container, OrderedKind, UnorderedKind};
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::feature::BooleanPaths;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::refs::{ConfigurationRef, Member, Position};
use cadmpeg_ir::design::scope::{DesignScope, OccurrenceDesign};
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, IdentityNamespace, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use crate::container::ContainerScan;
use crate::decode::feature_record::FeatureRecord;
use crate::decode::operation::Operation;
use crate::decode::source_carriers::SourceUnitCarriers;
use crate::legacy::PrincipalUnitSystem;

pub(super) mod blends;
mod datums;
pub(in crate::decode) mod names;
mod operations;
mod options;
mod parameters;
mod sketches;

const TIMELINE: IdentityNamespace = cadmpeg_ir::identity_namespace!("creo", "model", "timeline");
const SECTIONS: IdentityNamespace = cadmpeg_ir::identity_namespace!("creo", "model", "sections");

pub(super) fn project(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    carriers: &SourceUnitCarriers,
    ir: &mut CadIr,
    definition: &ProductDefinitionId,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let timeline = carriers.features().iter().collect::<Vec<_>>();
    let occurrences = assembly_occurrence_designs(scan, ir, definition)?;
    if timeline.is_empty()
        && carriers.sections().is_empty()
        && carriers.parameters().is_empty()
        && occurrences.is_empty()
    {
        return Ok(());
    }
    let length_unit = scan
        .framing
        .principal_unit
        .and_then(PrincipalUnitSystem::length_unit)
        .unwrap_or(UnitSymbol::Mm);
    super::ir::push_length_unit_assumed_loss(scan, carriers, false, losses);
    let owners = sketches::Owners::new(scan, &timeline, carriers.sections())?;
    let mut names = names::Names::new(scan, timeline.iter().map(|record| &record.id));
    names.retain_witnesses(ir);
    parameters::project(
        ctx,
        ir,
        carriers.parameters(),
        &owners,
        length_unit,
        definition,
        losses,
    )?;
    sketches::project(
        ctx,
        carriers.sections(),
        &timeline,
        &owners,
        &names,
        ir,
        losses,
    )?;
    parameters::omit_measured_display(ir);
    project_scope(ctx, ir, definition, &timeline, &owners, &names, occurrences)?;
    datums::project(scan, carriers, &names, ir, losses);
    ir.separate_unproduced_bodies();
    for record in &timeline {
        if let Operation::ClassStep(step) = &record.operation {
            let mut codes = step.losses();
            if !codes.contains(&crate::loss::CreoLossCode::FeatureClassOperandsUnresolved)
                && ir
                    .design
                    .features
                    .iter()
                    .any(|feature| feature.id == record.id && feature.unstated.is_some())
            {
                codes.push(crate::loss::CreoLossCode::FeatureClassOperandsUnresolved);
            }
            for code in codes {
                let detail = match code {
                    crate::loss::CreoLossCode::FeatureDivideToolInferred =>
                        "The only sketch reference is assumed to be the dividing tool",
                    crate::loss::CreoLossCode::FeatureThreadFacesInferred =>
                        "The external cylinder and plane are assumed to be the threaded face and start plane",
                    _ => "Class-only feature operands remain unread",
                };
                losses.push(
                    code.note(format!("{detail}: {}", record.id))
                        .with_entity(record.id.as_str()),
                );
            }
        }
    }
    let unread_directions = ir
        .design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Extrude(extrude) if extrude.direction.is_none() => {
                Some(feature.id.to_string())
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    losses.extend(
        crate::loss::CreoLossCode::ExtrudeDirectionUnresolved.notes_about(
            "Extrusion travel directions are unread; source feature records remain native",
            &unread_directions,
        ),
    );
    let unread_starts = ir
        .design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Extrude(extrude) if extrude.origin.is_none() => {
                Some(feature.id.to_string())
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    losses.extend(
        crate::loss::CreoLossCode::ExtrudeStartUnresolved.notes_about(
            "Extrusion start relative to the profile is unread; source feature records remain native",
            &unread_starts,
        ),
    );
    let unread_extents = ir
        .design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Extrude(extrude) if extrude.span.is_none() => {
                Some(feature.id.to_string())
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    losses.extend(
        crate::loss::CreoLossCode::ExtrudeExtentUnresolved.notes_about(
            "Extrusion termination is unread; source choices and dimensions remain native",
            &unread_extents,
        ),
    );
    for feature in &ir.design.features {
        let FeatureOperation::Sweep(sweep) = &feature.definition.operation else {
            continue;
        };
        let (code, text) = match &sweep.path.picks {
            Picks::Named(picks)
                if picks
                    .as_slice()
                    .iter()
                    .any(|pick| matches!(pick.target, PickTarget::Sketch(_))) =>
            {
                (
                    crate::loss::CreoLossCode::FeatureSweepPathInferred,
                    "The path of the sweep is assumed to be the sketch whose curves its reference list names, because the order of the curves is unread",
                )
            }
            Picks::Named(_) => (
                crate::loss::CreoLossCode::FeatureSweepPathInferred,
                "The path of the sweep is assumed to be the sketch curves that its reference list names",
            ),
            Picks::Unread | Picks::Rule { .. } => (
                crate::loss::CreoLossCode::FeatureSweepPathUnresolved,
                "The path of the sweep is unread; its reference list names no one path of sketch curves",
            ),
        };
        losses.extend(code.notes_about(text, &[feature.id.to_string()]));
    }
    for record in &timeline {
        if let Operation::Hole(hole) = &record.operation {
            if matches!(
                hole.form,
                crate::decode::operation::HoleForm::Counterbore { diameter: None, .. }
                    | crate::decode::operation::HoleForm::Counterbore { depth: None, .. }
            ) || (matches!(
                hole.form,
                crate::decode::operation::HoleForm::Counterbore { .. }
            ) && hole.diameter.is_none())
            {
                losses.push(crate::loss::CreoLossCode::FeatureHoleSectionUnresolved.note(format!("No single section states all sizes of this counterbore; the missing sizes stay unread: {}", record.id)).with_entity(record.id.as_str()));
            }
            if let Some(code) = hole.depth_loss() {
                let source = if code == crate::loss::CreoLossCode::FeatureHoleLengthInferred {
                    "The hole length is assumed to be the last row of the hole's own section"
                } else {
                    "The hole depth is measured on its generated surfaces; no stored depth is read"
                };
                losses.push(
                    code.note(format!("{source}: {}", record.id))
                        .with_entity(record.id.as_str()),
                );
            }
        }
    }
    let mut name_records =
        |code: crate::loss::CreoLossCode, text: &str, holds: fn(&Operation) -> bool| {
            let named = timeline
                .iter()
                .filter(|record| holds(&record.operation))
                .map(|record| record.id.to_string())
                .collect::<Vec<_>>();
            losses.extend(code.notes_about(text, &named));
        };
    name_records(
        crate::loss::CreoLossCode::FeatureFlangeOperandsUnresolved,
        "Attachment, height, radius, relief, datum, and direction operands of flanges are unread",
        |operation| matches!(operation, Operation::Flange { .. }),
    );
    name_records(
        crate::loss::CreoLossCode::FeatureFlangeAngleAssumed,
        "The consensus owner-bound type-10 dimension of each flange is read as its bend sweep in degrees",
        |operation| matches!(operation, Operation::Flange { angle: Some(_) }),
    );
    name_records(
        crate::loss::CreoLossCode::FeatureWallOperandsUnresolved,
        "The material side, and each unresolved profile and thickness operand, of flat walls is unread",
        |operation| matches!(operation, Operation::Wall { .. }),
    );
    name_records(
        crate::loss::CreoLossCode::FeatureSweepSectionConstantAssumed,
        "The section of the sweep is assumed to stay constant along its path",
        |operation| matches!(operation, Operation::Sweep(_)),
    );
    name_records(
        crate::loss::CreoLossCode::FeatureSweepFormAssumed,
        "Only the feature form states the sweep along a path; no name record states its recipe",
        |operation| matches!(operation, Operation::Sweep(sweep) if sweep.form_only),
    );
    name_records(
        crate::loss::CreoLossCode::FeatureSweepSolidInferred,
        "The sweep is assumed to make a solid because it has a cap face at both ends",
        |operation| matches!(operation, Operation::Sweep(sweep) if sweep.solid.is_some()),
    );
    name_records(
        crate::loss::CreoLossCode::FeatureHoleDirectionAssumed,
        "The stored axis sign of each hole is read as its drilling direction; no record that confirms the sense is read",
        |operation| matches!(operation, Operation::Hole(hole) if hole.direction_from_axis),
    );
    name_records(
        crate::loss::CreoLossCode::FeatureShellDirectionInferred,
        "Shell wall direction follows linked planar surface offsets",
        |operation| matches!(operation, Operation::Shell { side: Some(_), .. }),
    );
    name_records(
        crate::loss::CreoLossCode::FeatureShellRemovedFaceAssumed,
        "The removed face is the one the shell's entity table references without an offset; no affected-geometry roster states it",
        |operation| {
            matches!(
                operation,
                Operation::Shell {
                    removed_from_reference: true,
                    ..
                }
            )
        },
    );
    name_records(
        crate::loss::CreoLossCode::FeatureShellDefinitionIncomplete,
        "Shell wall dimension, direction, or removed-face selection is unread",
        |operation| {
            matches!(
                operation,
                Operation::Shell { removed, thickness, side, .. }
                    if super::coverage::shell_incomplete(removed, *thickness, side.as_ref())
            )
        },
    );
    ir.design.names = names.table(ctx, ir)?;
    Ok(())
}

pub(super) fn mark_inferred(
    scan: &ContainerScan,
    carriers: &SourceUnitCarriers,
    ir: &CadIr,
    annotations: &mut AnnotationBuilder,
) -> Result<(), CodecError> {
    const BOOLEAN: &str = BooleanPaths::OF_OUTPUT.field;
    const ORDER: &str = "value.members";

    let inferred = carriers
        .features()
        .iter()
        .filter(|record| match &record.operation {
            Operation::Extrude(extrude) => extrude.effect.is_inferred(),
            Operation::Revolve(revolve) => revolve.effect.is_inferred(),
            Operation::Sweep(sweep) => sweep.effect.is_inferred(),
            _ => false,
        })
        .map(|record| &record.id)
        .collect::<BTreeSet<_>>();
    for feature in &ir.design.features {
        if inferred.contains(&feature.id) {
            annotations.field_exactness(&feature.id, BOOLEAN, Exactness::Inferred)?;
        }
    }
    let operations = scan
        .features
        .operations
        .iter()
        .map(|operation| operation.feature_id)
        .collect::<BTreeSet<_>>();
    let stored = |member: &Member| match member {
        Member::Feature(feature) => {
            crate::identity::numbered_identity(feature.as_str(), names::FEATURE)
                .is_some_and(|key| operations.contains(&key))
        }
        Member::Container(_) => false,
    };
    for container in &ir.design.containers {
        let Container::Ordered { id, members, .. } = container else {
            continue;
        };
        if members.len() > 1 && !members.iter().all(stored) {
            annotations.field_exactness(id, ORDER, Exactness::Inferred)?;
        }
    }
    Ok(())
}

fn definition_bodies(ir: &CadIr, definition: &ProductDefinitionId) -> Vec<BodyId> {
    let owned = ir
        .model
        .product_definitions
        .iter()
        .filter(|candidate| candidate.id == *definition)
        .flat_map(|candidate| &candidate.bodies)
        .collect::<BTreeSet<_>>();
    ir.geometry
        .bodies
        .iter()
        .filter(|body| owned.contains(&body.id))
        .map(|body| body.id.clone())
        .collect()
}

fn assembly_occurrence_designs(
    scan: &ContainerScan,
    ir: &CadIr,
    definition: &ProductDefinitionId,
) -> Result<BTreeMap<OccurrenceId, OccurrenceDesign>, CodecError> {
    let Some(components) = scan.assembly.as_ref() else {
        return Ok(BTreeMap::new());
    };
    let owned: BTreeSet<OccurrenceId> = ir
        .model
        .product_definitions
        .iter()
        .find(|row| &row.id == definition)
        .map(|row| row.occurrences.iter().cloned().collect())
        .unwrap_or_default();
    let mut identifiers = BTreeSet::new();
    let mut designs = BTreeMap::new();
    for member in components.members() {
        let key = crate::decode::assembly::member_occurrence_key(&mut identifiers, member);
        let id = crate::identity::compose_checked::<OccurrenceId>(
            &crate::identity::MODEL_OCCURRENCE,
            &key,
        )?;
        let Some(configuration) = member
            .config_name
            .as_ref()
            .and_then(|name| NonBlankString::new(name.clone()))
        else {
            continue;
        };
        if !owned.contains(&id) {
            continue;
        }
        designs.insert(
            id,
            OccurrenceDesign {
                configuration: Some(ConfigurationRef::Named(configuration)),
                ..OccurrenceDesign::new()
            },
        );
    }
    Ok(designs)
}

/// The scope of the model: one ordered timeline with the features its rows
/// list, in their order, and one group with the sections no feature lists.
/// The decoder reads no insert position (part 11, entry B.94), so the rollback
/// is unstated and the current geometry is the timeline's current state at
/// `After(Container(timeline))` (§5.3). A scope with no timeline has no current
/// state (§5.2).
fn project_scope(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    definition: &ProductDefinitionId,
    timeline: &[&FeatureRecord],
    owners: &sketches::Owners<'_>,
    names: &names::Names,
    occurrences: BTreeMap<OccurrenceId, OccurrenceDesign>,
) -> Result<(), CodecError> {
    ctx.charge_entities(1, "project Creo v11 scope")?;
    let mut scope = DesignScope {
        occurrences,
        ..DesignScope::new(definition.clone())
    };
    let bodies = definition_bodies(ir, definition);
    let stated = operations::Stated::new(&ir.design.sketches, owners, names);
    let active = active_features(ir, &bodies, timeline, names);
    let mut features = Vec::new();
    for record in timeline {
        ctx.charge_entities(1, "project Creo v11 feature")?;
        let mut projected = project_feature(record, &stated)?;
        projected.suppressed = active
            .contains(&record.id)
            .then_some(cadmpeg_ir::design::dimension::Dimension::Literal(false));
        features.push(projected);
    }
    if !timeline.is_empty() {
        let id = crate::identity::compose_checked::<ContainerId>(&TIMELINE, "root")?;
        ctx.charge_entities(1, "project Creo v11 timeline")?;
        scope.current.push(CurrentState {
            bodies,
            ..CurrentState::new(
                Position::After(Member::Container(id.clone())),
                EvaluationStatus::Current,
            )
        });
        scope.roots.push(id.clone());
        ir.design.containers.push(Container::Ordered {
            name: None,
            id,
            kind: OrderedKind::Timeline,
            members: timeline
                .iter()
                .map(|record| Member::Feature(record.id.clone()))
                .collect(),
            folders: Vec::new(),
            rollback: None,
            placement: None,
        });
    }
    let mut members = BTreeSet::new();
    for (section, owner) in owners.outside() {
        ctx.charge_entities(1, "project Creo v11 feature")?;
        members.insert(Member::Feature(owner.clone()));
        features.push(feature(
            owner.clone(),
            FeatureOperation::Sketch(section.id.clone()),
            section.native_ref.clone(),
        ));
    }
    if !members.is_empty() {
        let id = crate::identity::compose_checked::<ContainerId>(&SECTIONS, "root")?;
        ctx.charge_entities(1, "project Creo v11 section group")?;
        scope.roots.push(id.clone());
        ir.design.containers.push(Container::Unordered {
            name: None,
            id,
            kind: UnorderedKind::Group,
            members,
        });
    }
    ir.design.features.extend(features);
    scope.unproduced = ir.unproduced_bodies(&scope);
    ir.design.scopes.push(scope);
    Ok(())
}

fn active_features(
    ir: &CadIr,
    bodies: &[BodyId],
    timeline: &[&FeatureRecord],
    names: &names::Names,
) -> BTreeSet<FeatureId> {
    use cadmpeg_ir::design::names::NameKind;

    let wanted: BTreeSet<&BodyId> = bodies.iter().collect();
    let held: BTreeSet<_> = ir
        .geometry
        .bodies
        .iter()
        .map(|body| &body.id)
        .filter(|body| wanted.contains(body))
        .collect();
    let unique_timeline =
        cadmpeg_core::decode::unique_index(timeline.iter().map(|record| (&record.id, *record)));
    ir.geometry
        .faces_of_bodies(|body| held.contains(body))
        .filter_map(|face| {
            let surface =
                crate::identity::numbered_identity(face.surface.as_str(), names::SURFACE)?;
            let producer = names.producer(NameKind::Surface, surface)?;
            unique_timeline.get(&producer).copied().flatten()?;
            Some(producer)
        })
        .collect()
}

fn feature(id: FeatureId, operation: FeatureOperation, native_ref: Option<String>) -> Feature {
    Feature {
        native_ref: native_ref.and_then(native_record_id),
        ..Feature::new(id, FeatureDefinition::new(operation))
    }
}

fn project_feature(
    record: &FeatureRecord,
    stated: &operations::Stated<'_>,
) -> Result<Feature, CodecError> {
    let mut projected = operations::operation(record, stated)?;
    let settings = options::source_settings(record)?;
    if !settings.is_empty() {
        if let Some(destination) = projected.operation.source_settings_mut() {
            destination.extend(settings);
        } else if !matches!(projected.operation, FeatureOperation::Sketch(_)) {
            return Err(CodecError::malformed(
                "Creo recipe has no source-settings home",
            ));
        }
    }
    let typed = !matches!(
        projected.operation,
        FeatureOperation::Sketch(_)
            | FeatureOperation::Native { .. }
            | FeatureOperation::Unresolved { .. }
    );
    let unstated = projected.partial || (typed && record.choices);
    Ok(Feature {
        name: record.name.clone(),
        unstated: unstated.then_some(Unstated::Members),
        ..feature(
            record.id.clone(),
            projected.operation,
            record.native_ref.clone(),
        )
    })
}

#[cfg(test)]
mod tests;
