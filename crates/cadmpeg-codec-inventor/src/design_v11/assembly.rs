// SPDX-License-Identifier: Apache-2.0
//! Occurrence grounding from the assembly state reader.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::{ArenaClass, DecodeContext, DecodeDepth};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::DecodeBody;
use cadmpeg_ir::design::scope::{DesignScope, OccurrenceDesign};
use cadmpeg_ir::ids::{BodyId, OccurrenceId};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::CadIr;

pub(crate) mod constraints;
pub(crate) mod features;

/// The occurrences of the model by numeric occurrence id, each as `value` of
/// it. An id that two occurrences state maps to `None`.
fn occurrence_index<T>(ir: &CadIr, value: impl Fn(&Occurrence) -> T) -> HashMap<u32, Option<T>> {
    let mut index = HashMap::new();
    for occurrence in &ir.model.occurrences {
        let Some(key) = occurrence
            .id
            .as_str()
            .strip_prefix("inventor:assembly:instance#")
        else {
            continue;
        };
        let Ok(id) = key.parse::<u32>() else {
            continue;
        };
        index
            .entry(id)
            .and_modify(|entry| *entry = None)
            .or_insert_with(|| Some(value(occurrence)));
    }
    index
}

pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    body: &mut DecodeBody,
    grounded: &BTreeSet<OccurrenceId>,
) -> Result<(), CodecError> {
    if grounded.is_empty() {
        return Ok(());
    }
    if ctx.depth() < DecodeDepth::Design {
        body.source_holds(ArenaClass::Design);
        return Ok(());
    }
    if let Some(scope) = scope(ir, grounded)? {
        ctx.charge_entities(1, "project Inventor assembly design scope")?;
        ir.design.scopes.push(scope);
    }
    Ok(())
}

/// Project an assembly history of sketches and work-geometry datums. A history
/// with other feature kinds needs assembly participants before its operations
/// can be stated, so it remains for a later projection.
pub(crate) fn stateless_history(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut CadIr,
    reads: super::Reads<'_>,
    records: super::ParameterRecords<'_>,
    (results, bodies): (
        &[crate::feature::result::FeatureResult],
        &std::collections::HashMap<String, BodyId>,
    ),
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<bool, CodecError> {
    use crate::feature::node::{Node, NodeKind, Nodes};
    if reads.nodes.nodes.iter().any(|node| {
        !matches!(
            node.kind,
            NodeKind::Sketch
                | NodeKind::WorkPlane(_)
                | NodeKind::WorkAxis(_)
                | NodeKind::WorkPoint(_)
                | NodeKind::WorkFrame(_)
        )
    }) || !results.is_empty()
    {
        return Ok(false);
    }
    let mut nodes = reads.nodes.nodes.to_vec();
    let mut named = nodes
        .iter()
        .map(|node| node.id.clone())
        .collect::<BTreeSet<_>>();
    for sketch in reads
        .sketches
        .sketches
        .iter()
        .chain(&reads.sketches.partial_sketches)
    {
        if !named.insert(sketch.owner.clone()) {
            continue;
        }
        let Some(record) = &sketch.native_ref else {
            return Ok(false);
        };
        nodes.push(Node {
            id: sketch.owner.clone(),
            record: record.clone(),
            ordinal: 0,
            name: sketch.name.clone(),
            suppressed: None,
            placed: false,
            below_end: false,
            flat_pattern: false,
            holder: crate::feature::history::WorkGeometryHolder::User,
            inputs: Vec::new(),
            shown: None,
            kind: NodeKind::Sketch,
        });
    }
    if nodes.is_empty()
        || reads.parameters.iter().any(|parameter| {
            parameter
                .owner
                .as_ref()
                .is_some_and(|owner| !named.contains(owner))
        })
    {
        return Ok(false);
    }
    let Some(root) = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
    else {
        return Ok(false);
    };
    let root_id = root.id.clone();
    let existing = ir
        .design
        .scopes
        .iter()
        .position(|scope| scope.definition == root_id);
    if existing.is_some_and(|index| {
        !ir.design.scopes[index].roots.is_empty() || !ir.design.scopes[index].current.is_empty()
    }) {
        return Ok(false);
    }
    let added_nodes = nodes.len() - reads.nodes.nodes.len();
    ctx.charge_entities(
        cadmpeg_core::decode::u64_from_index(added_nodes),
        "project Inventor assembly sketch features",
    )?;
    let scope = match existing {
        Some(index) => ir.design.scopes.remove(index),
        None => scope_for(ir, &BTreeSet::new(), true)?
            .ok_or_else(|| CodecError::malformed("Inventor assembly sketch history has no root"))?,
    };
    let reads = super::Reads {
        nodes: Nodes {
            nodes: &nodes,
            operations: reads.nodes.operations,
        },
        ..reads
    };
    super::project_history(ctx, ir, reads, false, losses)?;
    let projected_scope = ir
        .design
        .scopes
        .iter_mut()
        .find(|scope| scope.definition == root_id)
        .ok_or_else(|| CodecError::malformed("Inventor assembly sketch history has no scope"))?;
    projected_scope.occurrences = scope.occurrences;
    projected_scope.unproduced = scope.unproduced;
    super::parameters::project(ctx, ir, reads.parameters, records, &BTreeSet::new())?;
    losses.extend(super::sketches::project(ctx, ir, reads)?);
    super::outputs::project(ir, results, bodies);
    super::omissions::charge(
        token,
        ir,
        reads,
        (results, bodies),
        &[],
        super::omissions::ResultKeys {
            history: &[],
            body_keys: &[],
            sole_part_key: None,
        },
        losses,
    );
    Ok(true)
}

/// State the root assembly's user parameters. A reference to a feature-owned
/// parameter without a projected feature remains in the source expression and
/// is reported as an unresolved dependency.
pub(crate) fn parameters(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    reads: &[crate::design::ReadParameter],
    records: super::ParameterRecords<'_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    let mut selected = reads
        .iter()
        .filter(|parameter| parameter.owner.is_none())
        .cloned()
        .collect::<Vec<_>>();
    selected.sort_by(|a, b| (a.closure_ordinal, &a.id).cmp(&(b.closure_ordinal, &b.id)));
    if selected.is_empty() {
        return Ok(());
    }
    let Some(root) = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
    else {
        return Ok(());
    };
    let root_id = root.id.clone();
    if !ir
        .design
        .scopes
        .iter()
        .any(|scope| scope.definition == root_id)
    {
        let Some(scope) = scope_for(ir, &BTreeSet::new(), true)? else {
            return Ok(());
        };
        ctx.charge_entities(1, "project Inventor assembly design scope")?;
        ir.design.scopes.push(scope);
    }
    let admitted = selected
        .iter()
        .map(|parameter| &parameter.id)
        .collect::<HashSet<_>>();
    for parameter in &selected {
        let missing = parameter
            .dependencies
            .iter()
            .filter(|id| !admitted.contains(id))
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            losses.push(crate::loss::InventorLossCode::ParameterGraphOpen.note(format!(
                "Parameter {} retains its source expression, but its dependencies {} have no design parameters.",
                parameter.id,
                missing.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
            )));
        }
    }
    super::parameters::project(ctx, ir, &selected, records, &BTreeSet::new())?;
    Ok(())
}

/// The design scope of the root assembly definition whose occurrences `grounded`
/// names: those occurrences with their grounding, and as unproduced bodies the
/// bodies of the definitions the scope spans (§5.1), which no member produces
/// (§6.7), and the instance bodies those definitions state (§5.5). No grounded
/// occurrence: no scope.
pub(crate) fn scope(
    ir: &CadIr,
    grounded: &BTreeSet<OccurrenceId>,
) -> Result<Option<DesignScope>, CodecError> {
    scope_for(ir, grounded, false)
}

pub(crate) fn scope_for(
    ir: &CadIr,
    grounded: &BTreeSet<OccurrenceId>,
    has_parameters: bool,
) -> Result<Option<DesignScope>, CodecError> {
    if grounded.is_empty() && !has_parameters {
        return Ok(None);
    }
    let Some(root) = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
    else {
        return Err(CodecError::malformed(
            "Inventor assembly grounding has no root definition",
        ));
    };
    let occurrences = root
        .occurrences
        .iter()
        .filter(|_| !grounded.is_empty())
        .map(|id| {
            (
                id.clone(),
                OccurrenceDesign {
                    configuration: None,
                    arrangements: Vec::new(),
                    grounded: grounded.contains(id).then_some(true),
                    flexible: None,
                    parameters: BTreeMap::new(),
                },
            )
        })
        .collect();
    let spanned = ir.spanned_definitions(&root.id);
    let unproduced = ir
        .model
        .product_definitions
        .iter()
        .filter(|definition| spanned.contains(definition.id.as_str()))
        .flat_map(|definition| {
            definition.bodies.iter().chain(
                definition
                    .instance_bodies
                    .iter()
                    .flat_map(|entry| entry.bodies.iter()),
            )
        })
        .cloned()
        .collect::<BTreeSet<BodyId>>();
    Ok(Some(DesignScope {
        definition: root.id.clone(),
        roots: Vec::new(),
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences,
        current: Vec::new(),
        unproduced,
        unstated: None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_ir::ids::ProductDefinitionId;
    use cadmpeg_ir::products::Storage;
    use cadmpeg_ir::report::decode::DecodeTransfer;

    fn document() -> (CadIr, OccurrenceId) {
        let mut ir = crate::test_support::root_part_ir();
        let id = OccurrenceId::mint("inventor:assembly:occurrence#synthetic").expect("id");
        ir.model.product_definitions[0].occurrences.push(id.clone());
        (ir, id)
    }

    fn grounded(id: &OccurrenceId) -> BTreeSet<OccurrenceId> {
        BTreeSet::from([id.clone()])
    }

    fn decode_body(depth: DecodeDepth) -> DecodeBody {
        DecodeBody::new(DecodeTransfer::at(depth, true))
    }

    #[test]
    fn assembly_sketch_history_keeps_curves_constraints_and_grounding() {
        use crate::feature::node::{NodeKind, Nodes};
        use crate::sketch::read::{ReadCurve, ReadEntity, ReadSketch, SketchAxes, SketchReads};
        use cadmpeg_ir::design::construction::FrameValue;
        use cadmpeg_ir::design::feature::FeatureOperation;
        use cadmpeg_ir::design::ids::FeatureId;
        use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
        use cadmpeg_ir::design::ops::sketch::{PlanarCurve, SketchRelation};
        use cadmpeg_ir::math::{Point2, Point3, Vector3};
        use cadmpeg_ir::units::FinitePoint2;

        let owner = FeatureId::mint("inventor:design:feature#sketch").expect("feature");
        let sketch = SketchId::mint("inventor:design:sketch#sketch").expect("sketch");
        let entity = SketchEntityId::mint("inventor:design:sketch-entity#line").expect("entity");
        let axes = SketchAxes::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("axes");
        let curve = ReadEntity {
            id: entity.clone(),
            sketch: sketch.clone(),
            construction: false,
            native_ref: None,
            endpoint_refs: Vec::new(),
            curve: ReadCurve::geometric(PlanarCurve::Line {
                start: FinitePoint2::new(Point2::new(0.0, 0.0)).expect("point"),
                end: FinitePoint2::new(Point2::new(3.0, 0.0)).expect("point"),
            }),
        };
        let mut constraint = crate::sketch::read::design_constraint(
            &crate::sketch::read::PendingConstraint {
                decision: crate::sketch::read::RelationDecision::Horizontal(entity.clone()),
                orientation: None,
                id: cadmpeg_ir::design::ids::SketchConstraintId::mint(
                    "inventor:design:sketch-constraint#horizontal",
                )
                .expect("id"),
                sketch: sketch.clone(),
                native_ref: "inventor:pmdc:constraint#horizontal".into(),
            },
            std::slice::from_ref(&curve),
            &BTreeMap::new(),
            &BTreeMap::new(),
        );
        constraint.design.native_ref = None;
        let reads = SketchReads {
            sketches: vec![ReadSketch {
                id: sketch.clone(),
                owner: owner.clone(),
                name: Some("profile".into()),
                frame: FrameValue::from_normal_and_u_axis(axes.origin, axes.normal, axes.u_axis),
                axes,
                profiles: Vec::new(),
                native_ref: Some("inventor:pmdc:sketch#profile".into()),
            }],
            partial_sketches: Vec::new(),
            entities: vec![curve],
            open_entities: Vec::new(),
            constraints: vec![constraint],
            projected_edges: Vec::new(),
        };
        let mut ir = crate::test_support::root_part_ir();
        ir.model.product_definitions[0].kind =
            Some(cadmpeg_ir::products::ProductDefinitionKind::Assembly);
        let root_id = ir.model.product_definitions[0].id.clone();
        ir.model.product_definitions.insert(
            0,
            cadmpeg_ir::products::ProductDefinition::new(
                ProductDefinitionId::mint("inventor:document:product#embedded").expect("embedded"),
                Storage::Embedded,
            ),
        );
        crate::test_support::hold_native_record(&mut ir, "inventor:pmdc:sketch#profile");
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let parameter = crate::design::ReadParameter {
            id: cadmpeg_ir::design::ids::ParameterId::mint("inventor:design:parameter#width")
                .expect("id"),
            owner: Some(owner.clone()),
            source_ordinal: 0,
            closure_ordinal: 0,
            name: "width".into(),
            expression: "3 mm".into(),
            dependencies: Vec::new(),
            dimension: crate::design::PmDcUnitDimension::Length,
            number: cadmpeg_ir::scalar::FiniteReal::new(3.0),
            symbol: None,
            native_ref: String::new(),
        };
        let parameters = [parameter];
        let input = super::super::Reads {
            parameters: &parameters,
            sketches: &reads,
            nodes: Nodes::EMPTY,
        };
        let mut losses = Vec::new();
        assert!(stateless_history(
            &ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::InventorCodec),
            &mut ir,
            input,
            super::super::ParameterRecords::default(),
            (&[], &std::collections::HashMap::new()),
            &mut losses
        )
        .expect("projection"));
        cadmpeg_ir::design::projection::name_sketch_owners(
            &mut ir.design,
            &cadmpeg_ir::codec_id!("inventor"),
        );
        assert!(
            matches!(&ir.design.features[0].definition.operation, FeatureOperation::Sketch(id) if id == &sketch)
        );
        assert_eq!(ir.design.sketch_entities[0].id, entity);
        assert!(matches!(
            ir.design.sketch_constraints[0].relation,
            SketchRelation::Horizontal { .. }
        ));
        assert_eq!(ir.design.scopes.len(), 1);
        assert_eq!(ir.design.scopes[0].definition, root_id);
        assert_eq!(ir.design.parameters[0].id, parameters[0].id);
        assert_eq!(ir.design.parameters[0].scope, root_id);
        assert_eq!(
            ir.design.parameters[0].owner,
            Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(
                owner.clone()
            ))
        );
        assert_eq!(ir.design.sketches[0].owner, owner);
        losses.clear();
        super::super::omissions::charge_unprojected(&ir, input, &mut losses);
        assert!(losses.is_empty(), "{losses:?}");
        let errors = cadmpeg_ir::validate::validate_neutral(&ir)
            .expect("validation")
            .findings
            .into_iter()
            .filter(|finding| {
                finding.check == cadmpeg_ir::report::check::Check::Design
                    && finding.severity == cadmpeg_ir::report::Severity::Error
            })
            .map(|finding| finding.message)
            .collect::<Vec<_>>();
        assert!(errors.is_empty(), "{errors:?}");

        let plane_id = FeatureId::mint("inventor:design:feature#plane").expect("plane");
        let plane = crate::feature::node::Node {
            id: plane_id.clone(),
            record: "inventor:pmdc:plane#plane".into(),
            ordinal: 1,
            name: Some("plane".into()),
            suppressed: Some(false),
            placed: true,
            below_end: false,
            flat_pattern: false,
            holder: crate::feature::history::WorkGeometryHolder::User,
            inputs: Vec::new(),
            shown: None,
            kind: NodeKind::WorkPlane(Some(cadmpeg_ir::design::construction::PlaneValue {
                origin: cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))
                    .expect("origin"),
                normal: cadmpeg_ir::units::UnitVector3::Z_AXIS,
                x_axis: cadmpeg_ir::units::UnitVector3::X_AXIS,
            })),
        };
        let nodes = [plane];
        let with_plane = super::super::Reads {
            nodes: Nodes {
                nodes: &nodes,
                operations: &crate::feature::operation::NO_OPERATIONS,
            },
            ..input
        };
        let mut plane_ir = crate::test_support::root_part_ir();
        plane_ir.model.product_definitions[0].kind =
            Some(cadmpeg_ir::products::ProductDefinitionKind::Assembly);
        let native_records = ["inventor:pmdc:sketch#profile", "inventor:pmdc:plane#plane"]
            .into_iter()
            .map(|id| {
                cadmpeg_ir::native::NativeRecord::new(
                    cadmpeg_ir::ids::Identity::new(id).expect("identity"),
                    serde_json::Map::new(),
                )
                .expect("native record")
            })
            .collect();
        plane_ir
            .native
            .namespace_any_mut(cadmpeg_ir::codec_id!("inventor"))
            .arenas_mut()
            .insert(cadmpeg_core::nonblank_literal!("records"), native_records);
        assert!(stateless_history(
            &ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::InventorCodec),
            &mut plane_ir,
            with_plane,
            super::super::ParameterRecords::default(),
            (&[], &std::collections::HashMap::new()),
            &mut Vec::new()
        )
        .expect("datum projection"));
        cadmpeg_ir::design::projection::name_sketch_owners(
            &mut plane_ir.design,
            &cadmpeg_ir::codec_id!("inventor"),
        );
        let plane_feature = plane_ir
            .design
            .features
            .iter()
            .find(|feature| feature.id == plane_id)
            .expect("datum feature");
        let FeatureOperation::Datum(datum) = &plane_feature.definition.operation else {
            panic!("datum")
        };
        let cadmpeg_ir::design::ops::datum::DatumElement::Plane(construction) = &datum.element
        else {
            panic!("plane")
        };
        assert_eq!(
            construction.resolved.as_ref().expect("frame").normal,
            cadmpeg_ir::units::UnitVector3::Z_AXIS
        );
        assert_eq!(plane_ir.design.sketches[0].id, sketch);
        let errors = cadmpeg_ir::validate::validate_neutral(&plane_ir)
            .expect("validation")
            .findings
            .into_iter()
            .filter(|finding| {
                finding.check == cadmpeg_ir::report::check::Check::Design
                    && finding.severity == cadmpeg_ir::report::Severity::Error
            })
            .map(|finding| finding.message)
            .collect::<Vec<_>>();
        assert!(errors.is_empty(), "{errors:?}");

        let (mut grounded_ir, occurrence) = document();
        project(
            &ctx,
            &mut grounded_ir,
            &mut decode_body(DecodeDepth::Design),
            &grounded(&occurrence),
        )
        .expect("grounding");
        assert!(stateless_history(
            &ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::InventorCodec),
            &mut grounded_ir,
            input,
            super::super::ParameterRecords::default(),
            (&[], &std::collections::HashMap::new()),
            &mut Vec::new()
        )
        .expect("projection"));
        assert_eq!(grounded_ir.design.scopes.len(), 1);
        assert_eq!(
            grounded_ir.design.scopes[0].occurrences[&occurrence].grounded,
            Some(true)
        );
        let mut unowned_parameter = parameters[0].clone();
        unowned_parameter.owner =
            Some(FeatureId::mint("inventor:design:feature#missing").expect("feature"));
        let unowned_parameters = [unowned_parameter];
        let unsupported_owner = super::super::Reads {
            parameters: &unowned_parameters,
            ..input
        };
        let mut untouched = crate::test_support::root_part_ir();
        assert!(!stateless_history(
            &ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::InventorCodec),
            &mut untouched,
            unsupported_owner,
            super::super::ParameterRecords::default(),
            (&[], &std::collections::HashMap::new()),
            &mut Vec::new()
        )
        .expect("missing owner is refused"));
        assert!(untouched.design.features.is_empty());

        let other = crate::feature::node::Node {
            id: owner,
            record: "inventor:pmdc:feature#other".into(),
            ordinal: 0,
            name: None,
            suppressed: None,
            placed: true,
            below_end: false,
            flat_pattern: false,
            holder: crate::feature::history::WorkGeometryHolder::User,
            inputs: Vec::new(),
            shown: None,
            kind: NodeKind::Feature("other".into()),
        };
        let nodes = [other.clone()];
        let unsupported = super::super::Reads {
            nodes: Nodes {
                nodes: &nodes,
                operations: &crate::feature::operation::NO_OPERATIONS,
            },
            ..input
        };
        let mut untouched = crate::test_support::root_part_ir();
        assert!(!stateless_history(
            &ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::InventorCodec),
            &mut untouched,
            unsupported,
            super::super::ParameterRecords::default(),
            (&[], &std::collections::HashMap::new()),
            &mut Vec::new()
        )
        .expect("refusal"));
        assert!(untouched.design.features.is_empty());
    }

    #[test]
    fn assembly_user_parameters_keep_source_values_and_report_missing_dependencies() {
        use crate::design::{PmDcUnitDimension, ReadParameter};
        use cadmpeg_ir::design::expr::Expression;
        use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
        use cadmpeg_ir::design::parameter::ParameterDefinition;
        use cadmpeg_ir::scalar::FiniteReal;

        let read = |name: &str, expression: &str, ordinal: u32| ReadParameter {
            id: ParameterId::mint(format!("inventor:design:parameter#{name}")).expect("id"),
            owner: None,
            source_ordinal: ordinal,
            closure_ordinal: ordinal,
            name: name.into(),
            expression: expression.into(),
            dependencies: Vec::new(),
            dimension: PmDcUnitDimension::Length,
            number: FiniteReal::new(2.0),
            symbol: None,
            native_ref: String::new(),
        };
        let first = read("first", "2 mm", 0);
        let mut dependent = read("dependent", "first", 1);
        dependent.dependencies.push(first.id.clone());
        let mut owned = read("pi", "3 mm", 0);
        owned.owner = Some(FeatureId::mint("inventor:design:feature#owner").expect("feature"));
        let mut blocked = read("blocked", "pi", 2);
        blocked.dependencies.push(owned.id.clone());
        let mut bridged = read("bridged", "first", 3);
        bridged
            .dependencies
            .extend([first.id.clone(), owned.id.clone()]);
        let mut ir = crate::test_support::root_part_ir();
        ir.model.product_definitions[0].kind =
            Some(cadmpeg_ir::products::ProductDefinitionKind::Assembly);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let mut losses = Vec::new();
        let reads = vec![
            blocked.clone(),
            bridged.clone(),
            dependent.clone(),
            owned,
            first.clone(),
        ];
        parameters(
            &ctx,
            &mut ir,
            &reads,
            super::super::ParameterRecords::default(),
            &mut losses,
        )
        .expect("projection");
        assert_eq!(ir.design.scopes.len(), 1);
        assert!(ir.design.scopes[0].roots.is_empty());
        assert_eq!(ir.design.parameters.len(), 4);
        let errors = cadmpeg_ir::validate::validate_neutral(&ir)
            .expect("validation")
            .findings
            .into_iter()
            .filter(|finding| {
                finding.check == cadmpeg_ir::report::check::Check::Design
                    && finding.severity == cadmpeg_ir::report::Severity::Error
            })
            .map(|finding| finding.message)
            .collect::<Vec<_>>();
        assert!(errors.is_empty(), "{errors:?}");
        let selected = ir
            .design
            .parameters
            .iter()
            .find(|p| p.id == dependent.id)
            .expect("dependent");
        let ParameterDefinition::Expression(Expression::Neutral(value)) = &selected.definition
        else {
            panic!("neutral expression");
        };
        let wire = cadmpeg_ir::design::expr::print(&value.0).expect("expression");
        assert_eq!(
            wire.refs[0].target,
            cadmpeg_ir::design::dimension::RefTarget::Parameter(first.id.clone())
        );
        let partial = ir
            .design
            .parameters
            .iter()
            .find(|p| p.id == blocked.id)
            .expect("partial parameter");
        assert!(matches!(&partial.definition,
            ParameterDefinition::Expression(Expression::Source { tokens, .. })
            if matches!(tokens.as_slice(), [cadmpeg_ir::design::expr::ExpressionToken::Text(text)] if text == "pi")
        ));
        assert_eq!(
            partial.value,
            Some(cadmpeg_ir::design::parameter::ParameterValue::Number(
                FiniteReal::new(2.0).expect("value")
            ))
        );
        let bridged = ir
            .design
            .parameters
            .iter()
            .find(|p| p.id == bridged.id)
            .expect("bridged parameter");
        assert!(matches!(&bridged.definition,
            ParameterDefinition::Expression(Expression::Source { tokens, unplaced, .. })
            if matches!(tokens.as_slice(), [cadmpeg_ir::design::expr::ExpressionToken::Text(text)] if text == "first")
                && matches!(unplaced.as_slice(), [reference] if reference.target == cadmpeg_ir::design::dimension::RefTarget::Parameter(first.id.clone()))
        ));
        assert_eq!(
            losses
                .iter()
                .filter(|loss| loss.code
                    == crate::loss::InventorLossCode::ParameterGraphOpen
                        .note("")
                        .code)
                .count(),
            2
        );
        losses.clear();
        super::super::omissions::charge_unprojected(
            &ir,
            super::super::Reads {
                parameters: &reads,
                ..super::super::Reads::EMPTY
            },
            &mut losses,
        );
        assert_eq!(losses.len(), 1);
        assert!(losses.iter().all(|loss| loss.code
            == crate::loss::InventorLossCode::DesignRecordsNotStated
                .note("")
                .code));

        let (mut grounded_ir, occurrence) = document();
        project(
            &ctx,
            &mut grounded_ir,
            &mut decode_body(DecodeDepth::Design),
            &grounded(&occurrence),
        )
        .expect("grounding");
        parameters(
            &ctx,
            &mut grounded_ir,
            &reads,
            super::super::ParameterRecords::default(),
            &mut Vec::new(),
        )
        .expect("projection into existing scope");
        assert_eq!(grounded_ir.design.scopes.len(), 1);
        assert_eq!(
            grounded_ir.design.scopes[0].occurrences[&occurrence].grounded,
            Some(true)
        );
        assert_eq!(grounded_ir.design.parameters.len(), 4);
    }

    #[test]
    fn grounding_moves_to_the_owning_scope_occurrence() {
        let (mut ir, id) = document();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let mut body = decode_body(DecodeDepth::Design);
        project(&ctx, &mut ir, &mut body, &grounded(&id)).expect("projection");
        assert!(body.losses.is_empty(), "{:#?}", body.losses);
        assert_eq!(ir.design.scopes.len(), 1);
        assert_eq!(
            ir.design.scopes[0].definition,
            ir.model.product_definitions[0].id
        );
        assert_eq!(ir.design.scopes[0].occurrences[&id].grounded, Some(true));
        assert!(ir.design.scopes[0].roots.is_empty());
        assert!(ir.design.scopes[0].current.is_empty());
        assert!(ir.design.scopes[0].unproduced.is_empty());
    }

    #[test]
    fn bodies_of_spanned_embedded_definitions_are_unproduced() {
        let (mut ir, id) = document();
        let body = |key: &str| BodyId::mint(format!("inventor:brep:body#{key}")).expect("body");
        let mut embedded = ir.model.product_definitions[0].clone();
        embedded.id =
            ProductDefinitionId::mint("inventor:product:definition#embedded").expect("id");
        embedded.storage = Storage::Embedded;
        embedded.occurrences = Vec::new();
        embedded.bodies = vec![body("embedded")];
        let mut external = embedded.clone();
        external.id =
            ProductDefinitionId::mint("inventor:product:definition#external").expect("id");
        external.storage = ir.model.product_definitions[0].storage.clone();
        external.bodies = vec![body("external")];
        ir.model.product_definitions[0].bodies = vec![body("root")];
        let occurrence =
            cadmpeg_ir::products::Occurrence::new(id.clone(), embedded.id.clone(), None);
        ir.model.occurrences.push(occurrence);
        ir.model.product_definitions.push(embedded);
        ir.model.product_definitions.push(external);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        project(
            &ctx,
            &mut ir,
            &mut decode_body(DecodeDepth::Design),
            &grounded(&id),
        )
        .expect("projection");
        assert_eq!(
            ir.design.scopes[0].unproduced,
            BTreeSet::from([body("embedded"), body("root")])
        );
    }

    #[test]
    fn instance_bodies_of_the_root_definition_are_unproduced() {
        use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
        use cadmpeg_ir::products::InstanceBodies;
        let (mut ir, id) = document();
        let body = |key: &str| BodyId::mint(format!("inventor:brep:body#{key}")).expect("body");
        ir.model.product_definitions[0]
            .instance_bodies
            .push(InstanceBodies {
                occurrence: OccurrencePath(vec![PathStep {
                    occurrence: StepRef::Occurrence(id.clone()),
                    configuration: None,
                }]),
                bodies: vec![body("changed")],
            });
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        project(
            &ctx,
            &mut ir,
            &mut decode_body(DecodeDepth::Design),
            &grounded(&id),
        )
        .expect("projection");
        assert_eq!(
            ir.design.scopes[0].unproduced,
            BTreeSet::from([body("changed")])
        );
    }

    #[test]
    fn a_spanned_body_dropped_from_unproduced_fails_native_validation() {
        let (mut ir, id) = document();
        let body = |key: &str| BodyId::mint(format!("inventor:brep:body#{key}")).expect("body");
        let mut embedded = ir.model.product_definitions[0].clone();
        embedded.id =
            ProductDefinitionId::mint("inventor:product:definition#embedded").expect("id");
        embedded.storage = Storage::Embedded;
        embedded.occurrences = Vec::new();
        embedded.bodies = vec![body("embedded")];
        let grounded = grounded(&id);
        ir.model
            .occurrences
            .push(cadmpeg_ir::products::Occurrence::new(
                id,
                embedded.id.clone(),
                None,
            ));
        ir.model.product_definitions.push(embedded);
        ir.geometry.bodies.push(
            json::from_value(
                cadmpeg_core::json!({"id": "inventor:brep:body#embedded", "kind": "solid"}),
            )
            .expect("body"),
        );
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        project(
            &ctx,
            &mut ir,
            &mut decode_body(DecodeDepth::Design),
            &grounded,
        )
        .expect("projection");
        let design_errors = |ir: &CadIr| {
            cadmpeg_ir::validate::validate_neutral(ir)
                .expect("validation")
                .findings
                .into_iter()
                .filter(|finding| {
                    finding.check == cadmpeg_ir::report::check::Check::Design
                        && finding.severity == cadmpeg_ir::report::Severity::Error
                })
                .map(|finding| finding.message)
                .collect::<Vec<_>>()
        };
        assert_eq!(design_errors(&ir), Vec::<String>::new());
        assert!(crate::validate::assembly_scope_findings(&ir, &grounded).is_empty());
        ir.design.scopes[0].unproduced.remove(&body("embedded"));
        let errors = design_errors(&ir);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            errors[0].contains("belongs to no current state or unproduced set of that scope"),
            "{errors:?}"
        );
        assert_eq!(
            crate::validate::assembly_scope_findings(&ir, &grounded).len(),
            1
        );
    }

    #[test]
    fn a_geometry_decode_charges_the_undelivered_design_for_grounding_joints() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) =
            DecodeContext::from_root_bytes_at(&[], &arena, &policy, DecodeDepth::Geometry)
                .expect("context");
        let (mut ir, id) = document();
        let mut body = decode_body(DecodeDepth::Geometry);
        project(&ctx, &mut ir, &mut body, &grounded(&id)).expect("projection");
        assert!(ir.design.scopes.is_empty());
        assert_eq!(body.losses.len(), 1, "{:#?}", body.losses);
        assert_eq!(
            body.losses[0].code.to_string(),
            "decode/depth.not-delivered"
        );
        assert!(
            body.losses[0]
                .message
                .contains("the source holds design records that a geometry-depth decode"),
            "{}",
            body.losses[0].message
        );

        let (mut ir, _) = document();
        let mut body = decode_body(DecodeDepth::Geometry);
        project(&ctx, &mut ir, &mut body, &BTreeSet::new()).expect("projection");
        assert!(body.losses.is_empty(), "{:#?}", body.losses);
    }
}
