// SPDX-License-Identifier: Apache-2.0
//! The v11 design layer of an NX part, stated from the records the decoder
//! reads.
//!
//! The scope is the design of the part's root definition. The part navigator
//! history is one ordered timeline of the operations in construction order. A
//! part with no decoded history states a scope only where it holds expressions
//! or arrangements; its bodies are then unproduced (§5.5).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::configuration::{Arrangement, Overrides};
use cadmpeg_ir::design::container::{Container, OrderedKind};
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::document::{CadIr, Design};
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::native::{native_record_id, NativeToken};
use cadmpeg_ir::products::{ExternalDocument, ProductDefinition, ProductDefinitionKind};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::unknown::part::Cause;
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use crate::loss::NxLossCode;
use crate::native::operation::{Definition, History};
use operation::Operands;

mod native_values;
mod operation;
mod parameters;
mod results;
mod sketches;
pub(super) mod states;
mod unread;

/// The root definition of an NX part that states no assembly root.
pub(super) const PART_ROOT: &str = "nx:document:product-definition#root";
const TIMELINE: &str = "nx:feature-history:timeline#root";

/// States `history` and the expressions of the part as the design of
/// `definition`. A design that cannot be stated is given up as one part: `ir`
/// keeps the design it holds, and one loss names the layer.
pub(super) fn project(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut CadIr,
    definition: &ProductDefinitionId,
    history: &History,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut design = ir.design.clone();
    let mut raised = Vec::new();
    match ctx.run_part(|| state(token, ir, definition, history, &mut design, &mut raised))? {
        Ok(()) => {
            ir.design = design;
            losses.append(&mut raised);
        }
        Err(error) => losses
            .push(Cause::Undecoded.note(format!("nx v11 design layer is not stated: {error}"))),
    }
    Ok(())
}

fn state(
    token: NativeToken,
    ir: &CadIr,
    definition: &ProductDefinitionId,
    history: &History,
    design: &mut Design,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let bodies = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect::<Vec<_>>();
    let parameters = parameters::state(token, ir, &history.operations, definition, losses)?;
    let lengths = parameters
        .stated
        .iter()
        .filter(|parameter| parameter.kind == Some(ValueKind::Quantity(Quantity::LENGTH)))
        .map(|parameter| &parameter.id)
        .collect::<BTreeSet<_>>();
    let mut unread = unread::Unread::default();
    let mut features = Vec::with_capacity(history.operations.len());
    for operation in &history.operations {
        let mut stated = operation::state(operation, &lengths, &ir.tolerances)?;
        let mut sketch = match &operation.definition {
            Definition::Sketch(record) => {
                let (sketch, entities) = sketches::state(&operation.id, record)?;
                if entities.is_empty() {
                    losses.push(NxLossCode::SketchDesignUnprojected.note(format!(
                        "The decoder reads no entity of the sketch of NX feature {}.",
                        operation.id
                    )));
                }
                design.sketch_entities.extend(entities);
                Some(sketch)
            }
            _ => None,
        };
        unread.note(operation, &stated);
        native_values::bind(
            operation,
            &mut stated,
            sketch.as_mut(),
            &parameters.stated,
            losses,
        );
        design.sketches.extend(sketch);
        if matches!(
            &stated.operation,
            FeatureOperation::Combine(combine) if combine.tools_after.is_none()
        ) {
            losses.push(NxLossCode::CombineToolDispositionUnresolved.note(format!(
                "NX combine {} has a tool body in current geometry; its tool disposition is unstated.",
                operation.id
            )));
        }
        features.push(Feature {
            unstated: (stated.operands == Operands::PartlyRead).then_some(Unstated::Members),
            id: operation.id.clone(),
            name: Some(operation.label.clone()),
            suppressed: None,
            definition: FeatureDefinition {
                operation: stated.operation,
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            native_ref: native_record_id(operation.native_ref.clone()),
        });
    }
    unread.charge(history, &parameters, losses);
    let parameters = parameters.stated;
    let initial = initial_unproduced(token, ir, history)?;
    if features.is_empty() && history.arrangements.is_empty() && parameters.is_empty() {
        return Ok(());
    }
    let mut scope = DesignScope {
        definition: definition.clone(),
        roots: Vec::new(),
        active_configuration: None,
        active_arrangements: history
            .arrangements
            .iter()
            .filter(|arrangement| arrangement.active_use.is_some())
            .map(|arrangement| arrangement.id.clone())
            .collect(),
        occurrences: BTreeMap::default(),
        current: Vec::new(),
        unproduced: BTreeSet::default(),
        unstated: None,
    };
    if features.is_empty() {
        scope.unproduced = bodies.into_iter().collect();
    } else {
        scope.unproduced = initial;
        let (container, current) = timeline(
            &features,
            bodies
                .into_iter()
                .filter(|body| !scope.unproduced.contains(body))
                .collect(),
        )?;
        scope.roots.push(container.id().clone());
        scope.current = current;
        design.containers.push(container);
        results::state(ir, history, design, losses);
    }
    design.scopes.push(scope);
    design.features.extend(features);
    design.parameters.extend(parameters);
    design
        .arrangements
        .extend(history.arrangements.iter().map(|arrangement| {
            Arrangement {
                id: arrangement.id.clone(),
                scope: definition.clone(),
                name: NonBlankString::new(arrangement.name.clone()),
                kind: None,
                configuration: None,
                overrides: Overrides::default(),
                appearances: Vec::new(),
                moves: Vec::new(),
                nested: Vec::new(),
                native_ref: native_record_id(arrangement.native_ref.clone()),
                // The arrangement in force is the stored default, which states no
                // overrides (§5.11).
                unstated: arrangement
                    .active_use
                    .is_none()
                    .then_some(Unstated::Members),
            }
        }));
    design
        .scopes
        .sort_by(|a, b| a.definition.cmp(&b.definition));
    design.containers.sort_by(|a, b| a.id().cmp(b.id()));
    design.features.sort_by(|a, b| a.id.cmp(&b.id));
    design.parameters.sort_by(|a, b| a.id.cmp(&b.id));
    design.sketches.sort_by(|a, b| a.id.cmp(&b.id));
    design.sketch_entities.sort_by(|a, b| a.id.cmp(&b.id));
    design.arrangements.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(())
}

/// Segment-backed bodies with no retained operation that names them as a
/// result or a resolved operand. Such bodies stand outside the timeline.
fn initial_unproduced(
    token: NativeToken,
    ir: &CadIr,
    history: &History,
) -> Result<BTreeSet<BodyId>, cadmpeg_ir::native::NativeConvertError> {
    let (bindings, written) = match ir.native.own(token) {
        Some(namespace) => {
            let bindings = namespace
                .arena_as::<crate::native::segments::SegmentBodyBinding>("segment_body_bindings")?;
            let written = crate::native::segments::written_bindings(namespace, &bindings)?;
            (bindings, written)
        }
        None => (Vec::new(), BTreeSet::new()),
    };
    let streams = bindings
        .iter()
        .filter(|binding| !written.contains(&binding.id))
        .map(|binding| binding.stream_ordinal.to_string())
        .collect::<BTreeSet<_>>();
    let written_streams = bindings
        .iter()
        .filter(|binding| written.contains(&binding.id))
        .map(|binding| binding.stream_ordinal.to_string())
        .collect::<BTreeSet<_>>();
    let used = history
        .operations
        .iter()
        .flat_map(|operation| {
            operation.outputs.iter().chain(
                operation
                    .definition
                    .bodies()
                    .into_iter()
                    .flat_map(|operand| operand.current().iter().map(|(_, body)| body)),
            )
        })
        .collect::<BTreeSet<_>>();
    Ok(ir
        .geometry
        .bodies
        .iter()
        .filter(|body| {
            body.id
                .as_str()
                .strip_prefix("nx:s")
                .and_then(|rest| rest.split_once(':'))
                .is_some_and(|(stream, _)| {
                    streams.contains(stream) && !written_streams.contains(stream)
                })
                && !used.contains(&body.id)
        })
        .map(|body| body.id.clone())
        .collect())
}

/// States the exactness of each design record of `ir` that `history` and the
/// expressions state. The decoder composes a feature and an empty sketch from
/// several records; of an expression and an arrangement it reads the name.
pub(super) fn exactness(
    ir: &CadIr,
    history: &History,
    annotations: &mut AnnotationBuilder,
) -> Result<(), CodecError> {
    let design = &ir.design;
    let keys = design
        .features
        .iter()
        .map(|feature| feature.id.as_str())
        .chain(
            design
                .parameters
                .iter()
                .map(|parameter| parameter.id.as_str()),
        )
        .chain(
            design
                .arrangements
                .iter()
                .map(|arrangement| arrangement.id.as_str()),
        )
        .collect::<BTreeSet<_>>();
    annotations.retain_exactness(|owner| !keys.contains(owner));
    for feature in &design.features {
        annotations.exactness(&feature.id, Exactness::Derived);
    }
    for sketch in &design.sketches {
        annotations.exactness(&sketch.id, Exactness::Derived);
    }
    for parameter in &design.parameters {
        let stated = [
            ("definition", true),
            ("kind", true),
            ("native_ref", true),
            ("native_options", !parameter.native_options.is_empty()),
            ("owner", parameter.owner.is_some()),
            ("position", parameter.position.is_some()),
            ("unit", parameter.unit.is_some()),
            ("value", parameter.value.is_some()),
        ];
        for (field, _) in stated.into_iter().filter(|(_, stated)| *stated) {
            annotations.derived(&parameter.id, field)?;
        }
    }
    for arrangement in &design.arrangements {
        annotations.derived(&arrangement.id, "name")?;
        annotations.derived(&arrangement.id, "native_ref")?;
    }
    if history
        .arrangements
        .iter()
        .any(|arrangement| arrangement.active_use.is_some())
    {
        for scope in &design.scopes {
            let derived = annotations
                .annotations()
                .exactness()
                .get(scope.definition.as_str())
                .is_some_and(|note| note.entity() == Exactness::Derived);
            if !derived {
                annotations.derived(&scope.definition, "active_arrangements")?;
            }
        }
    }
    Ok(())
}

/// The root definition of the document: the one the placement attachment
/// states for an assembly, else a part definition stored in the root file
/// that owns every current body. The flag is true where this states it.
pub(super) fn root_definition(ir: &mut CadIr) -> Result<(ProductDefinitionId, bool), CodecError> {
    if let Some(root) = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
    {
        return Ok((root.id.clone(), false));
    }
    let id = ProductDefinitionId::mint(PART_ROOT).map_err(CodecError::malformed)?;
    let mut root = ProductDefinition::root(id.clone(), ExternalDocument::default());
    root.kind = Some(ProductDefinitionKind::Part);
    root.bodies = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect();
    root.bodies.sort();
    ir.model.product_definitions.push(root);
    ir.model.product_definitions.sort_by(|a, b| a.id.cmp(&b.id));
    Ok((id, true))
}

/// One ordered timeline of the history in construction order. The decoder
/// reads no current feature (part 11, entry B.96), so the rollback is
/// unstated and the one current state, at `After(Container(timeline))`
/// (§5.3), holds every current body.
fn timeline(
    features: &[Feature],
    bodies: Vec<BodyId>,
) -> Result<(Container, Vec<CurrentState>), CodecError> {
    let id = ContainerId::mint(TIMELINE).map_err(CodecError::malformed)?;
    let members = features
        .iter()
        .map(|feature| Member::Feature(feature.id.clone()))
        .collect::<Vec<_>>();
    let at = Position::After(Member::Container(id.clone()));
    let container = Container::Ordered {
        name: None,
        id,
        kind: OrderedKind::Timeline,
        members,
        folders: Vec::new(),
        rollback: None,
        placement: None,
    };
    let current = vec![CurrentState {
        at,
        bodies,
        poses: BTreeMap::default(),
        status: EvaluationStatus::Current,
        native_ref: None,
    }];
    Ok((container, current))
}

#[cfg(test)]
mod tests;
