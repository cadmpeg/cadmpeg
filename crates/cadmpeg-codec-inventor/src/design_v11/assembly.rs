// SPDX-License-Identifier: Apache-2.0
//! Occurrence grounding from the assembly state reader.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_core::decode::{ArenaClass, DecodeContext, DecodeDepth};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::DecodeBody;
use cadmpeg_ir::design::scope::{DesignScope, OccurrenceDesign};
use cadmpeg_ir::ids::{BodyId, OccurrenceId};
use cadmpeg_ir::CadIr;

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

/// State user parameters of the root assembly when their entire dependency
/// closure is also made of user parameters. Feature-owned parameters wait for
/// their feature; a user parameter depending on one waits with it.
pub(crate) fn parameters(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    reads: &[crate::design::ReadParameter],
    records: super::ParameterRecords<'_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    let mut ordered = reads
        .iter()
        .filter(|parameter| parameter.owner.is_none())
        .collect::<Vec<_>>();
    ordered.sort_by_key(|parameter| (parameter.closure_ordinal, &parameter.id));
    let mut admitted = HashSet::new();
    let mut selected = Vec::new();
    for parameter in ordered {
        if parameter
            .dependencies
            .iter()
            .all(|id| admitted.contains(id))
        {
            admitted.insert(parameter.id.clone());
            selected.push(parameter.clone());
        }
    }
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
    super::parameters::project(ctx, ir, &selected, records)?;
    super::omissions::parameter_order(ir, &selected, losses);
    Ok(())
}

/// The design scope of the root assembly definition whose occurrences `grounded`
/// names: those occurrences with their grounding, and as unproduced bodies the
/// bodies of the definitions the scope spans (§5.1), which no member produces
/// (§6.7). No grounded occurrence: no scope.
pub(crate) fn scope(
    ir: &CadIr,
    grounded: &BTreeSet<OccurrenceId>,
) -> Result<Option<DesignScope>, CodecError> {
    scope_for(ir, grounded, false)
}

fn scope_for(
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
        .flat_map(|definition| definition.bodies.iter().cloned())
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
    fn assembly_user_parameters_keep_their_dependency_closed_values() {
        use crate::design::{PmDcUnitDimension, ReadParameter};
        use cadmpeg_ir::design::expr::Expression;
        use cadmpeg_ir::design::parameter::ParameterDefinition;
        use cadmpeg_ir::features::{FeatureId, ParameterId};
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
        let mut owned = read("owned", "3 mm", 0);
        owned.owner = Some(FeatureId::mint("inventor:design:feature#owner").expect("feature"));
        let mut blocked = read("blocked", "owned", 2);
        blocked.dependencies.push(owned.id.clone());
        let mut ir = crate::test_support::root_part_ir();
        ir.model.product_definitions[0].kind =
            Some(cadmpeg_ir::products::ProductDefinitionKind::Assembly);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let mut losses = Vec::new();
        let reads = vec![blocked, dependent.clone(), owned, first.clone()];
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
        assert_eq!(ir.design.parameters.len(), 2);
        let errors = cadmpeg_ir::validate::validate_neutral(&ir, Vec::new())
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
            cadmpeg_ir::design::dimension::RefTarget::Parameter(first.id)
        );
        assert_eq!(losses.len(), 2);
        losses.clear();
        super::super::omissions::charge_unprojected(
            &ir,
            super::super::Reads {
                parameters: &reads,
                ..super::super::Reads::EMPTY
            },
            &mut losses,
        );
        assert_eq!(losses.len(), 2);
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
        assert_eq!(grounded_ir.design.parameters.len(), 2);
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
            cadmpeg_ir::validate::validate_neutral(ir, Vec::new())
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
