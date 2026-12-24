// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, FuzzyTolerance};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::options::{Boolean, LoopNesting, Targets};
use cadmpeg_ir::design::parameter::ParameterOwner;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::{MemberOrder, PickTarget, Picks, Selection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::products::Storage;
use cadmpeg_ir::report::loss::LossNote;

use super::features::{self, Bodies, Sweep};
use super::parameters::Parameters;
use super::sketch::{self, SketchPlan};
use super::{local_settings, omitted_fields, unsupported};
use crate::writer::synthesis::dropped;

pub(super) struct Plan<'a> {
    pub(super) sheet: Option<&'a Feature>,
    pub(super) parameters: Parameters,
    pub(super) steps: Vec<Step<'a>>,
}

pub(super) struct Step<'a> {
    pub(super) sketch_feature: &'a Feature,
    pub(super) sketch_label: Option<&'a str>,
    pub(super) body: usize,
    pub(super) sketch: SketchPlan,
    pub(super) sweep: Sweep,
    pub(super) feature: &'a Feature,
}

fn scope(ir: &CadIr) -> Result<&DesignScope, CodecError> {
    let design = &ir.design;
    let ([scope], [definition]) = (
        design.scopes.as_slice(),
        ir.model.product_definitions.as_slice(),
    ) else {
        return Err(unsupported("expected one scope and one product definition"));
    };
    if definition.id != scope.definition
        || definition.unstated.is_some()
        || scope.unstated.is_some()
        || matches!(definition.storage, Storage::External(_))
        || definition.active == Some(false)
    {
        return Err(unsupported("unresolved or inactive product definition"));
    }
    if !ir.model.occurrences.is_empty()
        || !definition.occurrences.is_empty()
        || !scope.occurrences.is_empty()
        || !definition.instance_bodies.is_empty()
        || scope.current.iter().any(|state| !state.poses.is_empty())
    {
        return Err(unsupported("assembly occurrences and overrides"));
    }
    if !design.configurations.is_empty()
        || !design.arrangements.is_empty()
        || definition.generated_from.is_some()
        || scope.active_configuration.is_some()
        || !scope.active_arrangements.is_empty()
        || design.evaluations.iter().any(|e| e.configuration.is_some())
    {
        return Err(unsupported("configuration tables and arrangements"));
    }
    if !design.programs.is_empty()
        || !design.publications.is_empty()
        || !design.sheet_metal_rules.is_empty()
    {
        return Err(unsupported(
            "parameter programs, publications or sheet-metal rules",
        ));
    }
    if !design.spatial_sketches.is_empty()
        || !design.spatial_sketch_entities.is_empty()
        || !design.spatial_sketch_constraints.is_empty()
    {
        return Err(unsupported("spatial sketch"));
    }
    if let Some(id) = scope.unproduced.first() {
        return Err(unsupported(format!(
            "unproduced body {id} has no construction history"
        )));
    }
    Ok(scope)
}

struct Entry<'a> {
    feature: &'a Feature,
    body: Option<&'a ContainerId>,
}

fn history<'a>(
    ir: &'a CadIr,
    scope: &DesignScope,
    parameters: &Parameters,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<Entry<'a>>, CodecError> {
    let mut containers: BTreeMap<_, _> = ir.design.containers.iter().map(|c| (c.id(), c)).collect();
    let mut features: BTreeMap<_, _> = ir.design.features.iter().map(|f| (&f.id, f)).collect();
    if containers.len() != ir.design.containers.len() || features.len() != ir.design.features.len()
    {
        return Err(CodecError::malformed("duplicate container or feature id"));
    }
    for parameter in &ir.design.parameters {
        if parameters.holds(&parameter.id) {
            omitted_fields(
                losses,
                parameter.id.as_str(),
                &[
                    (
                        parameter.name.is_some(),
                        "parameter name replaced by a cell alias",
                    ),
                    (parameter.owner.is_some(), "parameter owner"),
                    (parameter.position.is_some(), "display position"),
                    (parameter.comment.is_some(), "comment"),
                    (parameter.decimals.is_some(), "decimal places"),
                    (
                        parameter.value.is_some() && !parameters.holds_stored_value(&parameter.id),
                        "cached value",
                    ),
                    (parameter.unit.is_some(), "separate unit declaration"),
                    (
                        local_settings(&parameter.source_settings).next().is_some(),
                        "source settings",
                    ),
                    (parameter.native_ref.is_some(), "native reference"),
                ],
            );
        }
        match &parameter.owner {
            None => (),
            Some(ParameterOwner::Feature(id)) if features.contains_key(id) => (),
            Some(ParameterOwner::Container(id)) if containers.contains_key(id) => (),
            _ => {
                return Err(CodecError::malformed(format_args!(
                    "parameter {} has an unresolved owner",
                    parameter.id
                )))
            }
        }
    }
    let mut pending: Vec<_> = scope
        .roots
        .iter()
        .rev()
        .map(|id| (Member::Container(id.clone()), None))
        .collect();
    let mut ordered = Vec::new();
    while let Some((member, body)) = pending.pop() {
        match member {
            Member::Feature(id) => {
                let feature = features.remove(&id).ok_or_else(|| {
                    CodecError::malformed(format_args!("missing or repeated feature {id}"))
                })?;
                ordered.push(Entry { feature, body });
            }
            Member::Container(id) => {
                let container = containers.remove(&id).ok_or_else(|| {
                    CodecError::malformed(format_args!("missing or repeated container {id}"))
                })?;
                match container {
                    Container::Ordered {
                        kind,
                        members,
                        rollback,
                        placement,
                        ..
                    } => {
                        if let Some(Rollback::Before(member)) = rollback {
                            return Err(unsupported(format!(
                                "container {id} is rolled back before {member:?}"
                            )));
                        }
                        if placement.is_some() {
                            return Err(unsupported(format!("container {id} has a placement")));
                        }
                        let owner = if *kind == OrderedKind::Body {
                            Some(container.id())
                        } else {
                            body
                        };
                        pending.extend(members.iter().rev().map(|member| (member.clone(), owner)));
                    }
                    Container::Unordered { members, .. } => {
                        // A group's independent sweeps can depend on sketches in that group.
                        let mut group = Vec::new();
                        for member in members {
                            let Member::Feature(id) = member else {
                                return Err(unsupported("nested unordered group"));
                            };
                            let feature = features.get(id).ok_or_else(|| {
                                CodecError::malformed(format_args!("missing group feature {id}"))
                            })?;
                            let sweep = matches!(
                                feature.definition.operation,
                                FeatureOperation::Extrude(_)
                            );
                            if let FeatureOperation::Extrude(extrude) =
                                &feature.definition.operation
                            {
                                if !matches!(extrude.output.boolean, Some(Boolean::NewBody)) {
                                    return Err(unsupported(format!("feature {id}: unordered group cannot resolve a Boolean target")));
                                }
                            }
                            group.push((sweep, member));
                        }
                        group.sort_by_key(|(sweep, _)| *sweep);
                        pending.extend(
                            group
                                .into_iter()
                                .rev()
                                .map(|(_, member)| (member.clone(), body)),
                        );
                    }
                    Container::Unstated { .. } => {
                        return Err(unsupported(format!(
                            "container {id} has no execution order"
                        )))
                    }
                }
            }
        }
    }
    if !features.is_empty() || !containers.is_empty() {
        return Err(unsupported("feature or container outside the design scope"));
    }
    Ok(ordered)
}

fn selection_metadata<O: MemberOrder>(selection: &Selection<O>) -> bool {
    selection.native.is_some()
        || matches!(&selection.picks, Picks::Named(picks) if picks.as_slice().iter().any(|pick| pick.native.is_some() || pick.resolved.is_some() || pick.witness.is_some()))
}

pub(super) fn lower<'a>(ir: &'a CadIr, losses: &mut Vec<LossNote>) -> Result<Plan<'a>, CodecError> {
    let scope = scope(ir)?;
    let design = &ir.design;
    let parameters = Parameters::lower(&design.parameters, &scope.definition, losses)?;
    let order = history(ir, scope, &parameters, losses)?;
    let mut sketches: BTreeMap<_, _> = design
        .sketches
        .iter()
        .map(|s| (&s.id, (s, sketch::Members::default())))
        .collect();
    if sketches.len() != design.sketches.len() {
        return Err(CodecError::malformed("duplicate sketch"));
    }
    let mut entities = BTreeSet::new();
    for e in &design.sketch_entities {
        if !entities.insert(&e.id) {
            return Err(CodecError::malformed(format_args!(
                "duplicate entity {}",
                e.id
            )));
        }
        sketches
            .get_mut(&e.sketch)
            .ok_or_else(|| CodecError::malformed(format_args!("entity {} has no sketch", e.id)))?
            .1
            .entities
            .push(e);
    }
    let mut constraints = BTreeSet::new();
    for c in &design.sketch_constraints {
        if !constraints.insert(&c.id) {
            return Err(CodecError::malformed(format_args!(
                "duplicate constraint {}",
                c.id
            )));
        }
        sketches
            .get_mut(&c.sketch)
            .ok_or_else(|| {
                CodecError::malformed(format_args!("constraint {} has no sketch", c.id))
            })?
            .1
            .constraints
            .push(c);
    }
    let mut available = BTreeMap::new();
    let mut lineage = Bodies::default();
    let mut steps = Vec::new();
    let mut sheet = None;
    for Entry { feature, body } in order {
        let id = &feature.id;
        let refuse = |reason: &str| unsupported(format!("feature {id}: {reason}"));
        if !matches!(feature.suppressed, None | Some(Dimension::Literal(false))) {
            return Err(refuse("suppressed or conditional feature"));
        }
        if feature
            .component
            .as_ref()
            .is_some_and(|c| c != &scope.definition)
            || feature.placement.is_some()
            || feature.driven_by.is_some()
            || feature.unstated.is_some()
            || feature.definition.assembly.is_some()
            || !matches!(
                feature.definition.fuzzy_tolerance,
                None | Some(FuzzyTolerance::KernelDefault)
            )
        {
            return Err(refuse(
                "unresolved operands, placement, assembly context or custom tolerance",
            ));
        }
        omitted_fields(
            losses,
            id.as_str(),
            &[
                (feature.native_ref.is_some(), "feature native reference"),
                (feature.component.is_some(), "explicit component ownership"),
                (
                    feature.definition.fuzzy_tolerance.is_some(),
                    "explicit kernel tolerance setting",
                ),
                (
                    feature.definition.refine.is_some()
                        && !matches!(feature.definition.operation, FeatureOperation::Extrude(_)),
                    "refine setting",
                ),
            ],
        );
        match &feature.definition.operation {
            FeatureOperation::Sketch(sketch) => {
                if sketches.get(sketch).is_none_or(|(s, _)| &s.owner != id)
                    || available.insert(sketch, (body, feature)).is_some()
                {
                    return Err(refuse("unresolved sketch or conflicting owner"));
                }
            }
            FeatureOperation::Extrude(extrude) => {
                let context = |error: CodecError| match error {
                    CodecError::NotImplemented(reason) => refuse(&reason),
                    other => other,
                };
                let boundary;
                let (profile, region) = match features::profile(extrude).map_err(context)? {
                    PickTarget::Sketch(id) => (id, None),
                    PickTarget::SketchRegion { sketch, region } => (sketch, Some(region)),
                    PickTarget::SketchLoopRegion {
                        sketch,
                        outer,
                        holes,
                    } => {
                        let (source, _) = sketches
                            .get(sketch)
                            .ok_or_else(|| refuse("missing profile sketch"))?;
                        boundary = source.loop_region(*outer, holes).map_err(refuse)?;
                        (sketch, Some(&boundary))
                    }
                    _ => return Err(refuse("Extrude requires a sketch or sketch region")),
                };
                let Some((owner, sketch_feature)) = available.remove(profile) else {
                    return Err(refuse("missing, shared or out-of-order profile sketch"));
                };
                let (source, members) = sketches
                    .remove(profile)
                    .ok_or_else(|| refuse("missing profile sketch"))?;
                let (index, sweep) = lineage
                    .lower(id, body, extrude, &parameters)
                    .map_err(context)?;
                let sketch_label = source.name.as_deref().or(sketch_feature.name.as_deref());
                if sketch_feature.name.is_some() && sketch_label != sketch_feature.name.as_deref() {
                    dropped(
                        losses,
                        sketch_feature.id.as_str(),
                        "feature name replaced by sketch name",
                    );
                }
                omitted_fields(
                    losses,
                    id.as_str(),
                    &[
                        (
                            region.is_some(),
                            "explicit profile boundary replaced by whole sketch",
                        ),
                        (
                            extrude.loops == Some(LoopNesting::EveryLevel),
                            "every-level nesting replaced by one-level nesting for a single loop",
                        ),
                        (
                            !extrude.native_options.is_empty(),
                            "native extrusion options",
                        ),
                        (
                            selection_metadata(&extrude.profile),
                            "profile selection metadata",
                        ),
                        (
                            matches!(&extrude.output.boolean, Some(Boolean::Apply { targets: Some(Targets::Selected(selection)), .. }) if selection_metadata(selection)),
                            "cut selection metadata",
                        ),
                    ],
                );
                let sketch = sketch::lower(ir, source, members, region, &parameters, owner, losses)
                    .map_err(context)?;
                steps.push(Step {
                    body: index,
                    sketch,
                    sweep,
                    sketch_feature,
                    sketch_label,
                    feature,
                });
            }
            FeatureOperation::Spreadsheet(sheet_id) => {
                let [record] = design.spreadsheets.as_slice() else {
                    return Err(refuse("expected one parameter spreadsheet"));
                };
                let owner = ParameterOwner::Feature(id.clone());
                let owned: BTreeSet<_> = design
                    .parameters
                    .iter()
                    .filter(|p| p.owner.as_ref() == Some(&owner))
                    .map(|p| &p.id)
                    .collect();
                if sheet.is_some()
                    || &record.id != sheet_id
                    || record.cells().is_empty()
                    || record
                        .cells()
                        .iter()
                        .any(|cell| !owned.contains(&cell.parameter))
                {
                    return Err(refuse("unresolved spreadsheet or cell"));
                }
                parameters.report_sheet(record, losses);
                sheet = Some(feature);
            }
            operation => {
                let kind = match operation {
                    FeatureOperation::Native { kind, .. } => kind.to_string(),
                    FeatureOperation::Unresolved { family, .. } => format!("unresolved {family:?}"),
                    other => format!("{other:?}")
                        .split(['(', '{', ' '])
                        .next()
                        .unwrap_or("operation")
                        .to_owned(),
                };
                return Err(refuse(&format!("unsupported {kind}")));
            }
        }
    }
    if let Some(id) = sketches.keys().next() {
        return Err(unsupported(format!("sketch {id} has no sweep")));
    }
    if sheet.is_none() && !design.spreadsheets.is_empty() {
        return Err(unsupported("spreadsheet outside the history"));
    }
    let current: BTreeSet<_> = scope
        .current
        .iter()
        .flat_map(|state| &state.bodies)
        .collect();
    if current.len() > lineage.len()
        || ir.geometry.bodies.iter().any(|b| !current.contains(&b.id))
        || ir.model.product_definitions[0]
            .bodies
            .iter()
            .any(|id| !current.contains(id))
    {
        return Err(unsupported("body without a resolved history result"));
    }
    if steps.is_empty() && parameters.is_empty() {
        return Err(unsupported("empty construction history"));
    }
    dropped(
        losses,
        scope.definition.as_str(),
        "source scope roots and current state records replaced by PartDesign bodies",
    );
    for container in &design.containers {
        dropped(
            losses,
            container.id().as_str(),
            "source container structure replaced by PartDesign groups",
        );
    }
    Ok(Plan {
        sheet,
        parameters,
        steps,
    })
}
