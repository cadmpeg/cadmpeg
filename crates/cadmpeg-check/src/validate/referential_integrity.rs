// SPDX-License-Identifier: Apache-2.0
//! Registry-driven validation of every typed entity reference.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{record_finding, OwnerFindings};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::index::identities::IdentitySet;
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::schema::{ArenaRecord, EntitySchema};

fn design_identities(
    ir: &CadIr,
) -> std::collections::HashSet<&str, cadmpeg_ir::identity_hash::FastBuildHasher> {
    macro_rules! collect {
        (@arena $ids:ident, design, $field:ident) => {
            $ids.extend(ir.design.$field.iter().map(ArenaRecord::record_identity));
        };
        (@arena $ids:ident, $home:ident, $field:ident) => {};
        ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {{
            let mut ids = std::collections::HashSet::default();
            $(collect!(@arena ids, $home, $field);)*
            ids
        }};
    }
    cadmpeg_ir::document::every_arena_registry!(collect)
}

const MISSING_REFERENCE_RULES: &[&str] = &[
    "drawings.asset-unresolved",
    "physics.references-missing",
    "point_clouds.references-missing-product-definition",
    "products.representation-names-no-body-definition",
    "products.representation-names-no-feature-definition-scope",
    "products.representation-names-no-occurrence-definition",
    "referential_integrity.unresolved-typed-reference",
    "saved_views.references-missing-product-definition",
    "topology.references-missing",
];

fn is_referential_finding(finding: &Finding) -> bool {
    finding.check == Check::ReferentialIntegrity
        && finding.severity == Severity::Error
        && MISSING_REFERENCE_RULES
            .binary_search(&finding.rule.as_str())
            .is_ok()
}

pub(super) fn check_typed_references(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &CadIr,
    index: &dyn IdentitySet,
    findings: &mut Vec<Finding>,
) -> Result<(), cadmpeg_core::CodecError> {
    let states = std::cell::OnceCell::new();
    check_typed_references_with(
        ctx,
        ir,
        index,
        || states.get_or_init(|| super::design::states::States::new(ir)),
        findings,
    )
}

pub(super) fn check_typed_references_with<'s, 'a: 's>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &'a CadIr,
    index: &dyn IdentitySet,
    states: impl FnOnce() -> &'s super::design::states::States<'a>,
    findings: &mut Vec<Finding>,
) -> Result<(), cadmpeg_core::CodecError> {
    check_typed_references_impl(ctx, ir, index, None, states, findings)
}

pub(super) fn check_typed_references_sync_with<'s, 'a: 's, I: IdentitySet + Sync>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &'a CadIr,
    index: &I,
    states: impl FnOnce() -> &'s super::design::states::States<'a>,
    findings: &mut Vec<Finding>,
) -> Result<(), cadmpeg_core::CodecError> {
    check_typed_references_impl(ctx, ir, index, Some(index), states, findings)
}

const PARALLEL_ARENA_RECORDS: usize = 8_192;
const PARALLEL_CHUNK_RECORDS: usize = 2_048;

fn check_typed_references_impl<'s, 'a: 's>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &'a CadIr,
    index: &dyn IdentitySet,
    sync_index: Option<&(dyn IdentitySet + Sync)>,
    states: impl FnOnce() -> &'s super::design::states::States<'a>,
    findings: &mut Vec<Finding>,
) -> Result<(), cadmpeg_core::CodecError> {
    let design = design_identities(ir);
    let mut state_targets: Vec<(String, String, String, cadmpeg_ir::design::refs::StateRef)> =
        Vec::new();
    cadmpeg_ir::normalize::states::each_target_entity(&ir.model, |owner, entity, _, state| {
        if let (Some((arena, id)), Some(state)) = (topology_target(entity), state) {
            state_targets.push((
                owner.to_owned(),
                arena.to_owned(),
                id.to_owned(),
                state.clone(),
            ));
        }
    })
    .map_err(cadmpeg_core::CodecError::malformed)?;
    for mesh in &ir.model.tessellations {
        if let (Some(state), cadmpeg_ir::tessellation::Meshed::Body { body, faces }) =
            (&mesh.state, &mesh.of)
        {
            for (arena, id) in
                std::iter::once(("bodies", body.as_str()))
                    .chain(faces.iter().map(|face| ("faces", face.as_str())))
                    .chain(mesh.triangle_groups().iter().filter_map(|group| {
                        group.face.as_ref().map(|face| ("faces", face.as_str()))
                    }))
            {
                state_targets.push((
                    mesh.id.as_str().to_owned(),
                    arena.to_owned(),
                    id.to_owned(),
                    state.clone(),
                ));
            }
        }
    }
    let mut seen: std::collections::HashSet<_, cadmpeg_ir::identity_hash::FastBuildHasher> =
        std::collections::HashSet::default();
    state_targets.retain(|target| seen.insert(target.clone()));
    let mut resolved: std::collections::HashMap<
        String,
        std::collections::HashSet<String, cadmpeg_ir::identity_hash::FastBuildHasher>,
        cadmpeg_ir::identity_hash::FastBuildHasher,
    > = std::collections::HashMap::default();
    if !state_targets.is_empty() {
        let states = states();
        states.check_read()?;
        let mut evaluations = std::collections::HashMap::new();
        for evaluation in ir
            .design
            .evaluations
            .iter()
            .filter(|evaluation| evaluation.content.is_some())
        {
            evaluations
                .entry(cadmpeg_ir::design::refs::StateRef {
                    configuration: evaluation.configuration.clone(),
                    ..cadmpeg_ir::design::refs::StateRef::new(evaluation.of.clone())
                })
                .or_insert(evaluation.id.as_str());
        }
        for (owner, arena, id, state) in state_targets {
            if let Some(held) = evaluations
                .get(&state)
                .and_then(|evaluation| states.holds_id(evaluation, &arena, &id))
            {
                if held {
                    resolved.entry(owner).or_default().insert(id);
                } else {
                    record_finding(
                        findings,
                        Check::ReferentialIntegrity,
                        Severity::Error,
                        Some(&owner),
                        cadmpeg_ir::rule!(
                            "referential_integrity.unresolved-typed-reference",
                            "unresolved typed reference {id}"
                        ),
                    );
                }
            }
        }
    }
    for (definition, body) in ir.stored_listed_bodies() {
        if !index.contains(body.as_str()) {
            resolved
                .entry(definition.as_str().to_owned())
                .or_default()
                .insert(body.as_str().to_owned());
        }
    }
    let targets = ReferenceTargets {
        design: &design,
        resolved: &resolved,
        index,
        sync_index,
    };
    let mut owned = OwnerFindings::default();
    macro_rules! check_arenas {
        ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
            $(check_arena(
                ctx,
                &ir.$home.$field,
                &targets,
                &mut owned,
                findings,
            )?;)*
        };
    }
    cadmpeg_ir::document::arena_registry!(check_arenas);
    Ok(())
}

struct ReferenceTargets<'a> {
    design: &'a std::collections::HashSet<&'a str, cadmpeg_ir::identity_hash::FastBuildHasher>,
    resolved: &'a std::collections::HashMap<
        String,
        std::collections::HashSet<String, cadmpeg_ir::identity_hash::FastBuildHasher>,
        cadmpeg_ir::identity_hash::FastBuildHasher,
    >,
    index: &'a dyn IdentitySet,
    sync_index: Option<&'a (dyn IdentitySet + Sync)>,
}

fn check_entity_slice<T: EntitySchema>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    entities: &[T],
    targets: &ReferenceTargets<'_>,
    owned: &mut OwnerFindings,
    findings: &mut Vec<Finding>,
) -> Result<(), cadmpeg_core::CodecError> {
    for entity in entities {
        let owner = entity.identity();
        let walk = entity.visit_references(ctx, &mut |target| {
            if targets.design.contains(target) {
                return Ok(());
            }
            if targets
                .resolved
                .get(owner)
                .is_some_and(|ids| ids.contains(target))
            {
                return Ok(());
            }
            if targets.index.contains(target) {
                return Ok(());
            }
            if owned.names(findings, owner, target, is_referential_finding) {
                return Ok(());
            }
            record_finding(
                findings,
                Check::ReferentialIntegrity,
                Severity::Error,
                Some(owner),
                cadmpeg_ir::rule!(
                    "referential_integrity.unresolved-typed-reference",
                    "unresolved typed reference {target}"
                ),
            );
            Ok(())
        });
        match walk {
            Ok(()) => {}
            Err(error @ cadmpeg_core::CodecError::ResourceLimit(_)) => return Err(error),
            Err(error) => record_finding(
                findings,
                Check::ReferentialIntegrity,
                Severity::Error,
                Some(owner),
                cadmpeg_ir::rule!(
                    "referential_integrity.entity-schema-cannot-state-typed-references",
                    "entity schema cannot state its typed references: {error}"
                ),
            ),
        }
    }
    Ok(())
}

fn check_arena<T: EntitySchema + Sync>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    entities: &[T],
    targets: &ReferenceTargets<'_>,
    owned: &mut OwnerFindings,
    findings: &mut Vec<Finding>,
) -> Result<(), cadmpeg_core::CodecError> {
    check_arena_threshold(
        ctx,
        entities,
        targets,
        owned,
        findings,
        PARALLEL_ARENA_RECORDS,
        PARALLEL_CHUNK_RECORDS,
    )
}

fn check_arena_threshold<T: EntitySchema + Sync>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    entities: &[T],
    targets: &ReferenceTargets<'_>,
    owned: &mut OwnerFindings,
    findings: &mut Vec<Finding>,
    parallel_threshold: usize,
    chunk_records: usize,
) -> Result<(), cadmpeg_core::CodecError> {
    let workers = cadmpeg_core::parallelism();
    let Some(par_index) = targets
        .sync_index
        .filter(|_| entities.len() >= parallel_threshold && workers >= 2)
    else {
        return check_entity_slice(ctx, entities, targets, owned, findings);
    };
    let chunk_size = chunk_records.max(1);
    let chunks: Vec<&[T]> = entities.chunks(chunk_size).collect();
    if chunks.len() < 2 {
        return check_entity_slice(ctx, entities, targets, owned, findings);
    }
    let checked = ctx.fork_prefix(workers, &chunks, |fork_ctx, &chunk| {
        let mut local_owned = OwnerFindings::default();
        let mut local_findings = Vec::new();
        let mut chunk_entries: Vec<(Option<String>, Finding)> = Vec::new();
        for entity in chunk {
            let owner = entity.identity();
            let walk = entity.visit_references(fork_ctx, &mut |target| {
                if targets.design.contains(target) {
                    return Ok(());
                }
                if targets
                    .resolved
                    .get(owner)
                    .is_some_and(|ids| ids.contains(target))
                {
                    return Ok(());
                }
                if par_index.contains(target) {
                    return Ok(());
                }
                if local_owned.names(&local_findings, owner, target, is_referential_finding) {
                    return Ok(());
                }
                record_finding(
                    &mut local_findings,
                    Check::ReferentialIntegrity,
                    Severity::Error,
                    Some(owner),
                    cadmpeg_ir::rule!(
                        "referential_integrity.unresolved-typed-reference",
                        "unresolved typed reference {target}"
                    ),
                );
                if let Some(finding) = local_findings.last().cloned() {
                    chunk_entries.push((Some(target.to_owned()), finding));
                }
                Ok(())
            });
            match walk {
                Ok(()) => {}
                Err(cadmpeg_core::CodecError::ResourceLimit(_)) => return None,
                Err(error) => {
                    record_finding(
                        &mut local_findings,
                        Check::ReferentialIntegrity,
                        Severity::Error,
                        Some(owner),
                        cadmpeg_ir::rule!(
                            "referential_integrity.entity-schema-cannot-state-typed-references",
                            "entity schema cannot state its typed references: {error}"
                        ),
                    );
                    if let Some(finding) = local_findings.last().cloned() {
                        chunk_entries.push((None, finding));
                    }
                }
            }
        }
        Some(chunk_entries)
    });
    let committed = checked.len();
    for (target, finding) in checked.into_iter().flatten() {
        if let (Some(target), Some(owner)) = (&target, &finding.entity) {
            if owned.names(findings, owner, target, is_referential_finding) {
                continue;
            }
        }
        findings.push(finding);
    }
    if committed < chunks.len() {
        let Some(start) = committed.checked_mul(chunk_size) else {
            return Err(cadmpeg_core::CodecError::malformed(
                "referential integrity chunk offset overflow",
            ));
        };
        return check_entity_slice(
            ctx,
            &entities[start.min(entities.len())..],
            targets,
            owned,
            findings,
        );
    }
    Ok(())
}

fn topology_target(entity: &serde_json::Value) -> Option<(&str, &str)> {
    let kind = entity.get("kind")?.as_str()?;
    let arena = match kind {
        "body" => "bodies",
        "region" => "regions",
        "shell" => "shells",
        "face" => "faces",
        "loop" => "loops",
        "coedge" => "coedges",
        "edge" => "edges",
        "vertex" => "vertices",
        "point" => "points",
        "surface" => "surfaces",
        "curve" => "curves",
        "subd" => "subds",
        "pcurve" => "pcurves",
        "procedural_surface" => "procedural_surfaces",
        "procedural_curve" => "procedural_curves",
        _ => "",
    };
    if !arena.is_empty() {
        return Some((
            arena,
            entity
                .get("value")
                .and_then(serde_json::Value::as_str)
                .or_else(|| entity.get(kind).and_then(serde_json::Value::as_str))?,
        ));
    }
    if kind == "record" {
        let value = entity.get("value")?;
        let arena = value.get("arena")?.as_str()?;
        if matches!(
            arena,
            "bodies"
                | "regions"
                | "shells"
                | "faces"
                | "loops"
                | "coedges"
                | "edges"
                | "vertices"
                | "points"
                | "surfaces"
                | "curves"
                | "subds"
                | "pcurves"
                | "procedural_surfaces"
                | "procedural_curves"
        ) {
            return Some((arena, value.get("id")?.as_str()?));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::check_typed_references;
    use cadmpeg_ir::assets::AssetId;
    use cadmpeg_ir::examples::unit_cube;
    use cadmpeg_ir::index::ModelIndex;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::report::check::Check;
    use cadmpeg_ir::report::Severity;
    use cadmpeg_ir::tessellation::{Tessellation, TessellationMesh, TessellationTextureAssignment};

    #[test]
    fn model_target_is_checked_against_its_named_state() {
        use cadmpeg_ir::appearance::{AppearanceBinding, AppearanceTarget};
        use cadmpeg_ir::design::evaluation::{
            Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
        };
        use cadmpeg_ir::design::refs::{Evaluated, StateRef};
        use cadmpeg_ir::pmi::{
            PmiAnnotation, PmiDefinition, PmiDimension, PmiDimensionKind, PmiTarget,
        };
        use cadmpeg_ir::references::InstanceTarget;

        let mut ir = unit_cube().unwrap();
        let geometry = ir.geometry.clone();
        let body = geometry.bodies[0].id.clone();
        let of = Evaluated::Tool("test:state:feature#1".try_into().unwrap());
        ir.design.evaluations.push(Evaluation {
            content: Some(StateContent {
                base: StateBase::Empty,
                delta: StateDelta {
                    records: geometry.clone(),
                    ..StateDelta::default()
                },
            }),
            ..Evaluation::new(
                "test:state:evaluation#1".try_into().unwrap(),
                "test:state:product#1".try_into().unwrap(),
                of.clone(),
                EvaluationStatus::Current,
            )
        });
        let binding = AppearanceBinding {
            id: "test:state:appearance-binding#1".try_into().unwrap(),
            target: InstanceTarget {
                entity: AppearanceTarget::Body(body.clone()),
                path: None,
                state: Some(StateRef::new(of)),
            },
            appearance: "test:state:appearance#1".try_into().unwrap(),
            precedence: None,
            source_entity_id: None,
            visible: None,
            channels: std::collections::BTreeMap::default(),
            native_ref: None,
        };
        let owner = binding.id.to_string();
        ir.model.appearance_bindings.push(binding);
        ir.geometry = cadmpeg_ir::brep::Topology::default();
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let mut findings = Vec::new();
        check_typed_references(&ctx, &ir, &ModelIndex::build(&ir), &mut findings).unwrap();
        assert!(
            !findings
                .iter()
                .any(|finding| finding.entity.as_deref() == Some(owner.as_str())
                    && finding.message.contains(body.as_str())),
            "{findings:?}"
        );

        findings.clear();
        crate::validate::topology::check_references(
            &ctx,
            &ir,
            &ModelIndex::build(&ir),
            &mut findings,
        )
        .unwrap();
        assert!(
            !findings
                .iter()
                .any(|finding| finding.message.contains(body.as_str())),
            "{findings:?}"
        );

        ir.geometry = geometry;
        ir.design.evaluations[0]
            .content
            .as_mut()
            .unwrap()
            .delta
            .records = cadmpeg_ir::brep::Topology::default();
        findings.clear();
        check_typed_references(&ctx, &ir, &ModelIndex::build(&ir), &mut findings).unwrap();
        assert!(findings.iter().any(|finding| {
            finding.rule.as_str() == "referential_integrity.unresolved-typed-reference"
                && finding.entity.as_deref() == Some(owner.as_str())
                && finding.message.contains(body.as_str())
        }));

        let target = InstanceTarget {
            entity: PmiTarget::Body { body: body.clone() },
            path: None,
            state: ir.model.appearance_bindings[0].target.state.clone(),
        };
        let annotation = PmiAnnotation::new(
            "test:state:pmi#1".try_into().unwrap(),
            vec![target.clone(), target],
            PmiDefinition::Dimension(PmiDimension::new(PmiDimensionKind::Size)),
        );
        let annotation_id = annotation.id.to_string();
        ir.model.pmi.push(annotation);
        findings.clear();
        check_typed_references(&ctx, &ir, &ModelIndex::build(&ir), &mut findings).unwrap();
        assert_eq!(
            findings
                .iter()
                .filter(|finding| {
                    finding.rule.as_str() == "referential_integrity.unresolved-typed-reference"
                        && finding.entity.as_deref() == Some(annotation_id.as_str())
                        && finding.message.contains(body.as_str())
                })
                .count(),
            1
        );
    }

    #[test]
    fn unresolved_asset_reference_is_reported() {
        let missing = AssetId::mint("synthetic:test:asset#missing").expect("valid identity");
        let tessellation = Tessellation::new(
            cadmpeg_ir::ids::TessellationId::mint("synthetic:test:tessellation#textured")
                .expect("valid identity"),
            TessellationMesh::List {
                vertices: vec![
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(1.0, 0.0, 0.0),
                    Point3::new(0.0, 1.0, 0.0),
                ],
                triangles: vec![[0, 1, 2]],
            },
            Vec::new(),
        )
        .expect("valid tessellation")
        .with_texture_assignments(vec![TessellationTextureAssignment {
            triangles: vec![0],
            ..TessellationTextureAssignment::new(missing.clone())
        }])
        .expect("valid local texture assignment");
        let owner = tessellation.id.clone();
        let mut ir = unit_cube().expect("valid unit cube fixture");
        ir.model.tessellations.push(tessellation);
        let mut findings = Vec::new();
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let index = ModelIndex::build(&ir);
        let identities = cadmpeg_ir::index::identities::BorrowedIdentities::build(|add| {
            for id in index.identities(cadmpeg_ir::index::StandardIndex) {
                add(id, ());
            }
        });
        check_typed_references(&ctx, &ir, &identities, &mut findings).unwrap();
        assert!(findings.iter().any(|finding| {
            finding.check == Check::ReferentialIntegrity
                && finding.severity == Severity::Error
                && finding.entity.as_deref() == Some(owner.as_str())
                && finding.message == format!("unresolved typed reference {missing}")
        }));
    }

    #[test]
    fn a_missing_target_whose_identity_begins_or_ends_another_one_is_reported() {
        let mut ir = cadmpeg_ir::CadIr::empty();
        let listed = [
            "atest:model:shell#1",
            "test:model:shell#1.5",
            "test:model:shell#10",
            "test:model:shell#1",
        ];
        ir.geometry.regions.push(cadmpeg_ir::topology::Region::new(
            "test:model:region#owner".try_into().unwrap(),
            "test:model:body#owner".try_into().unwrap(),
            listed.iter().map(|id| (*id).try_into().unwrap()).collect(),
        ));
        let identities = cadmpeg_ir::index::identities::BorrowedIdentities::<()>::new();
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let mut findings = Vec::new();
        check_typed_references(&ctx, &ir, &identities, &mut findings).unwrap();
        for target in listed {
            assert!(
                findings
                    .iter()
                    .any(|finding| finding.message.ends_with(&format!(" {target}"))),
                "{target}: {findings:?}"
            );
        }
    }

    #[test]
    fn non_missing_referential_finding_does_not_suppress_unresolved_typed_reference() {
        let mut ir = cadmpeg_ir::CadIr::empty();
        let owner = "test:model:region#owner";
        let missing = "test:model:shell#missing";
        ir.geometry.regions.push(cadmpeg_ir::topology::Region::new(
            owner.try_into().unwrap(),
            "test:model:body#owner".try_into().unwrap(),
            vec![missing.try_into().unwrap()],
        ));
        let identities = cadmpeg_ir::index::identities::BorrowedIdentities::<()>::new();
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let mut findings = Vec::new();
        crate::validate::record_finding(
            &mut findings,
            Check::ReferentialIntegrity,
            Severity::Error,
            Some(owner),
            cadmpeg_ir::rule!(
                "referential_integrity.entity-schema-cannot-state-typed-references",
                "entity schema cannot state its typed references: {missing}"
            ),
        );
        check_typed_references(&ctx, &ir, &identities, &mut findings).unwrap();
        assert!(
            findings.iter().any(|finding| {
                finding.rule.as_str() == "referential_integrity.unresolved-typed-reference"
                    && finding.entity.as_deref() == Some(owner)
                    && finding.message == format!("unresolved typed reference {missing}")
            }),
            "dangling reference was suppressed by unrelated Check::ReferentialIntegrity error: {findings:?}"
        );
    }

    #[test]
    fn a_message_names_an_identity_between_punctuation() {
        use crate::validate::message_names;
        let id = "test:model:face#1";
        for named in [
            id.to_owned(),
            format!("face `{id}`"),
            format!("missing coedge-pcurves reference '{id}'"),
            format!("two faces ({id}), {id}."),
            format!("{id}'s loops"),
        ] {
            assert!(message_names(&named, id), "{named}");
        }
        for other in [format!("{id}0"), format!("{id}.5"), format!("a{id}")] {
            assert!(!message_names(&other, id), "{other}");
        }
    }

    #[test]
    fn typed_reference_validation_propagates_depth_refusal() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
        use cadmpeg_core::CodecError;
        let mut ir = cadmpeg_ir::CadIr::empty();
        ir.geometry.vertices.push(cadmpeg_ir::topology::Vertex::new(
            "test:model:vertex#owner".try_into().unwrap(),
            "test:model:point#missing".try_into().unwrap(),
        ));
        let identities = cadmpeg_ir::index::identities::BorrowedIdentities::<()>::new();
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_recursion_depth = 0;
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let mut findings = Vec::new();
        let Err(CodecError::ResourceLimit(limit)) =
            check_typed_references(&ctx, &ir, &identities, &mut findings)
        else {
            panic!("typed reference validation must refuse");
        };
        assert_eq!(limit.dimension, ResourceDimension::RecursionDepth);
        assert!(findings.is_empty());
        assert!(
            matches!(ctx.finish_session(), Err(CodecError::ResourceLimit(original)) if original == limit)
        );
    }

    #[test]
    fn typed_reference_validation_borrows_targets_and_keeps_duplicate_suppression() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        let mut ir = cadmpeg_ir::CadIr::empty();
        let target = "test:model:body#missing";
        let owner = "test:model:product#owner";
        ir.model
            .product_definitions
            .push(cadmpeg_ir::products::ProductDefinition {
                id: owner.try_into().unwrap(),
                kind: Some(cadmpeg_ir::products::ProductDefinitionKind::Part),
                source_name: Some("test:model:name#plain".into()),
                label: None,
                description: None,
                part_number: None,
                title: None,
                bom_properties: std::collections::BTreeMap::new(),
                generated_from: None,
                bodies: vec![target.try_into().unwrap(), target.try_into().unwrap()],
                native_ref: None,
                storage: cadmpeg_ir::products::Storage::Embedded,
                occurrences: Vec::new(),
                instance_bodies: Vec::new(),
                representations: None,
                default_representation: None,
                units: None,
                general_tolerance: None,
                unstated: None,
                active: None,
            });
        let identities = cadmpeg_ir::index::identities::BorrowedIdentities::<()>::new();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let mut findings = Vec::new();
        check_typed_references(&ctx, &ir, &identities, &mut findings).unwrap();
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].check, Check::ReferentialIntegrity);
        assert_eq!(findings[0].severity, Severity::Error);
        assert_eq!(findings[0].entity.as_deref(), Some(owner));
        assert_eq!(
            findings[0].message,
            format!("unresolved typed reference {target}")
        );
        check_typed_references(&ctx, &ir, &identities, &mut findings).unwrap();
        assert_eq!(findings.len(), 1);
        ctx.finish_session().unwrap();
    }

    #[test]
    fn parallel_referential_integrity_matches_serial_order() {
        use super::{check_arena_threshold, OwnerFindings, ReferenceTargets};
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
        use cadmpeg_core::CodecError;
        use std::collections::{HashMap, HashSet};

        let vertices: Vec<cadmpeg_ir::topology::Vertex> = (0..256_u32)
            .map(|i| {
                let point = if i % 17 == 0 {
                    format!("test:model:point#missing_{}", i % 5)
                } else {
                    format!("test:model:point#ok_{i}")
                };
                let vertex_id = format!("test:model:vertex#v{}", i % 64);
                cadmpeg_ir::topology::Vertex::new(
                    vertex_id.as_str().try_into().unwrap(),
                    point.try_into().unwrap(),
                )
            })
            .collect();
        let identities = cadmpeg_ir::index::identities::BorrowedIdentities::build(|add| {
            for (i, vertex) in vertices.iter().enumerate() {
                if i % 17 != 0 {
                    add(vertex.point.as_str(), ());
                }
            }
        });
        let design = HashSet::default();
        let resolved = HashMap::default();
        let targets_s = ReferenceTargets {
            design: &design,
            resolved: &resolved,
            index: &identities,
            sync_index: None,
        };
        let targets_p = ReferenceTargets {
            design: &design,
            resolved: &resolved,
            index: &identities,
            sync_index: Some(&identities),
        };

        for max_depth in [16_u64, 0] {
            let arena_s = DecodeArena::new();
            let mut policy = DecodePolicy::service();
            policy.limits.max_recursion_depth = max_depth;
            let (ctx_s, _) = DecodeContext::from_root_bytes(&[], &arena_s, &policy).unwrap();
            let mut owned_s = OwnerFindings::default();
            let mut findings_s = Vec::new();
            let res_s = check_arena_threshold(
                &ctx_s,
                &vertices,
                &targets_s,
                &mut owned_s,
                &mut findings_s,
                usize::MAX,
                32,
            );

            let arena_p = DecodeArena::new();
            let (ctx_p, _) = DecodeContext::from_root_bytes(&[], &arena_p, &policy).unwrap();
            let mut owned_p = OwnerFindings::default();
            let mut findings_p = Vec::new();
            let res_p = check_arena_threshold(
                &ctx_p,
                &vertices,
                &targets_p,
                &mut owned_p,
                &mut findings_p,
                64,
                32,
            );

            assert_eq!(findings_s, findings_p);
            assert_eq!(format!("{res_s:?}"), format!("{res_p:?}"));
            if max_depth == 0 {
                assert!(matches!(
                    res_p,
                    Err(CodecError::ResourceLimit(limit))
                        if limit.dimension == ResourceDimension::RecursionDepth
                ));
            } else {
                res_p.unwrap();
                assert!(!findings_p.is_empty());
            }
        }
    }
}
