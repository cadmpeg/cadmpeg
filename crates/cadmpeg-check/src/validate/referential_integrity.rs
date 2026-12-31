// SPDX-License-Identifier: Apache-2.0
//! Registry-driven validation of every typed entity reference.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{record_finding, record_missing};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::schema::rewrite::typed::ReferenceKind;
use cadmpeg_ir::schema::{ArenaRecord, EntityKind, EntitySchema};

pub(crate) type SeenPairs =
    std::collections::HashSet<(String, String, ReferenceKind), FastBuildHasher>;
type ResolvedMap = std::collections::HashMap<
    String,
    std::collections::HashSet<(String, ReferenceKind), FastBuildHasher>,
    FastBuildHasher,
>;

#[derive(Default)]
struct DesignSet<'a> {
    by_kind: std::collections::HashSet<(&'a str, EntityKind), FastBuildHasher>,
    any: std::collections::HashSet<&'a str, FastBuildHasher>,
}

impl DesignSet<'_> {
    fn contains(&self, id: &str, kind: ReferenceKind) -> bool {
        match kind {
            ReferenceKind::Arena(arena) => self.by_kind.contains(&(id, arena)),
            ReferenceKind::Any => self.any.contains(id),
            ReferenceKind::Native | ReferenceKind::Local => false,
        }
    }
}

fn design_identities(ir: &CadIr) -> DesignSet<'_> {
    macro_rules! collect {
        (@arena $ids:ident, design, $field:ident, $ty:ty) => {
            for record in &ir.design.$field {
                let id = record.record_identity();
                $ids.by_kind.insert((id, <$ty as ArenaRecord>::KIND));
                $ids.any.insert(id);
            }
        };
        (@arena $ids:ident, $home:ident, $field:ident, $ty:ty) => {};
        ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {{
            let mut ids = DesignSet::default();
            $(collect!(@arena ids, $home, $field, $ty);)*
            ids
        }};
    }
    cadmpeg_ir::document::every_arena_registry!(collect)
}

const fn is_topology_owner(kind: EntityKind) -> bool {
    matches!(
        kind,
        EntityKind::Body
            | EntityKind::Region
            | EntityKind::Shell
            | EntityKind::Face
            | EntityKind::Loop
            | EntityKind::Coedge
            | EntityKind::Edge
            | EntityKind::Vertex
            | EntityKind::Point
            | EntityKind::Surface
            | EntityKind::Curve
            | EntityKind::SubdSurface
            | EntityKind::Pcurve
            | EntityKind::ProceduralSurface
            | EntityKind::ProceduralCurve
            | EntityKind::Appearance
            | EntityKind::SourceAttribute
    )
}

pub(super) fn check_typed_references<'a>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &'a CadIr,
    index: &ModelIndex<'a>,
    findings: &mut Vec<Finding>,
) -> Result<(), cadmpeg_core::CodecError> {
    let states = std::cell::OnceCell::new();
    check_typed_references_impl(
        ctx,
        ir,
        index,
        false,
        || states.get_or_init(|| super::design::states::States::new(ir)),
        findings,
    )
}

pub(super) fn check_typed_references_sync_with<'s, 'a: 's>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &'a CadIr,
    index: &ModelIndex<'a>,
    states: impl FnOnce() -> &'s super::design::states::States<'a>,
    findings: &mut Vec<Finding>,
) -> Result<(), cadmpeg_core::CodecError> {
    check_typed_references_impl(ctx, ir, index, true, states, findings)
}

const PARALLEL_ARENA_RECORDS: usize = 8_192;
const PARALLEL_CHUNK_RECORDS: usize = 2_048;

fn check_typed_references_impl<'s, 'a: 's>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &'a CadIr,
    index: &ModelIndex<'a>,
    allow_parallel: bool,
    states: impl FnOnce() -> &'s super::design::states::States<'a>,
    findings: &mut Vec<Finding>,
) -> Result<(), cadmpeg_core::CodecError> {
    let design = design_identities(ir);
    let mut state_targets: Vec<(
        String,
        EntityKind,
        &'static str,
        String,
        cadmpeg_ir::design::refs::StateRef,
    )> = Vec::new();
    cadmpeg_ir::normalize::states::each_target_entity(&ir.model, |owner, entity, _, state| {
        if let (Some((kind, arena, id)), Some(state)) = (topology_target(entity), state) {
            state_targets.push((owner.to_owned(), kind, arena, id.to_owned(), state.clone()));
        }
    })
    .map_err(cadmpeg_core::CodecError::malformed)?;
    for mesh in &ir.model.tessellations {
        if let (Some(state), cadmpeg_ir::tessellation::Meshed::Body { body, faces }) =
            (&mesh.state, &mesh.of)
        {
            for (kind, arena, id) in std::iter::once((EntityKind::Body, "bodies", body.as_str()))
                .chain(
                    faces
                        .iter()
                        .map(|face| (EntityKind::Face, "faces", face.as_str())),
                )
                .chain(mesh.triangle_groups().iter().filter_map(|group| {
                    group
                        .face
                        .as_ref()
                        .map(|face| (EntityKind::Face, "faces", face.as_str()))
                }))
            {
                state_targets.push((
                    mesh.id.as_str().to_owned(),
                    kind,
                    arena,
                    id.to_owned(),
                    state.clone(),
                ));
            }
        }
    }
    let mut seen_states: std::collections::HashSet<_, FastBuildHasher> =
        std::collections::HashSet::default();
    state_targets.retain(|target| seen_states.insert(target.clone()));
    let mut resolved: ResolvedMap = std::collections::HashMap::default();
    let mut seen: SeenPairs = std::collections::HashSet::default();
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
        for (owner, kind, arena, id, state) in state_targets {
            if let Some(held) = evaluations
                .get(&state)
                .and_then(|evaluation| states.holds_id(evaluation, arena, &id))
            {
                let ref_kind = ReferenceKind::Arena(kind);
                if held {
                    resolved.entry(owner).or_default().insert((id, ref_kind));
                } else if seen.insert((owner.clone(), id.clone(), ref_kind)) {
                    emit_missing(findings, &owner, &id, ref_kind, false);
                }
            }
        }
    }
    for (definition, body) in ir.stored_listed_bodies() {
        let ref_kind = ReferenceKind::Arena(EntityKind::Body);
        if !index.contains_reference(body.as_str(), ref_kind) {
            resolved
                .entry(definition.as_str().to_owned())
                .or_default()
                .insert((body.as_str().to_owned(), ref_kind));
        }
    }
    let mut prior_missing: std::collections::HashMap<
        String,
        std::collections::HashSet<String, FastBuildHasher>,
        FastBuildHasher,
    > = std::collections::HashMap::default();
    for finding in findings.iter() {
        if finding.check == Check::ReferentialIntegrity {
            if let (Some(entity), Some(missing)) = (&finding.entity, &finding.missing) {
                prior_missing
                    .entry(entity.clone())
                    .or_default()
                    .insert(missing.clone());
            }
        }
    }
    let targets = ReferenceTargets {
        design: &design,
        resolved: &resolved,
        prior_missing: &prior_missing,
        index,
        allow_parallel,
    };
    macro_rules! check_arenas {
        ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
            $(check_arena(
                ctx,
                &ir.$home.$field,
                &targets,
                &mut seen,
                findings,
            )?;)*
        };
    }
    cadmpeg_ir::document::arena_registry!(check_arenas);
    Ok(())
}

type PriorMissing = std::collections::HashMap<
    String,
    std::collections::HashSet<String, FastBuildHasher>,
    FastBuildHasher,
>;

struct ReferenceTargets<'t, 'a> {
    design: &'t DesignSet<'a>,
    resolved: &'t ResolvedMap,
    prior_missing: &'t PriorMissing,
    index: &'t ModelIndex<'a>,
    allow_parallel: bool,
}

impl ReferenceTargets<'_, '_> {
    fn resolves(&self, owner: &str, target: &str, kind: ReferenceKind) -> bool {
        self.prior_missing
            .get(owner)
            .is_some_and(|ids| ids.contains(target))
            || self.design.contains(target, kind)
            || self
                .resolved
                .get(owner)
                .is_some_and(|ids| ids.iter().any(|(id, k)| id == target && *k == kind))
            || self.index.contains_reference(target, kind)
    }
}

fn emit_missing(
    findings: &mut Vec<Finding>,
    owner: &str,
    target: &str,
    kind: ReferenceKind,
    topology_owner: bool,
) {
    match (topology_owner, kind.label()) {
        (true, Some(noun)) => record_missing(
            findings,
            Check::ReferentialIntegrity,
            owner,
            target,
            cadmpeg_ir::rule!(
                "topology.references-missing",
                "references missing {noun} `{target}`"
            ),
        ),
        (false, Some(noun)) => record_missing(
            findings,
            Check::ReferentialIntegrity,
            owner,
            target,
            cadmpeg_ir::rule!(
                "referential_integrity.unresolved-typed-reference",
                "references missing {noun} `{target}`"
            ),
        ),
        (_, None) => record_missing(
            findings,
            Check::ReferentialIntegrity,
            owner,
            target,
            cadmpeg_ir::rule!(
                "referential_integrity.unresolved-typed-reference",
                "unresolved typed reference {target}"
            ),
        ),
    }
}

pub(crate) fn check_entity<T: EntitySchema>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    entity: &T,
    resolves: &impl Fn(&str, &str, ReferenceKind) -> bool,
    topology_owner: bool,
    seen: &mut SeenPairs,
    mut on_finding: impl FnMut(Option<(String, ReferenceKind)>, Finding),
) -> Result<(), cadmpeg_core::CodecError> {
    let owner = entity.identity();
    let mut local = Vec::new();
    let walk = EntitySchema::visit_typed_references(entity, ctx, &mut |target, kind| {
        if resolves(owner, target, kind) {
            return Ok(());
        }
        if !seen.insert((owner.to_owned(), target.to_owned(), kind)) {
            return Ok(());
        }
        emit_missing(&mut local, owner, target, kind, topology_owner);
        if let Some(finding) = local.pop() {
            on_finding(Some((target.to_owned(), kind)), finding);
        }
        Ok(())
    });
    match walk {
        Ok(()) => Ok(()),
        Err(error @ cadmpeg_core::CodecError::ResourceLimit(_)) => Err(error),
        Err(error) => {
            record_finding(
                &mut local,
                Check::ReferentialIntegrity,
                Severity::Error,
                Some(owner),
                cadmpeg_ir::rule!(
                    "referential_integrity.entity-schema-cannot-state-typed-references",
                    "entity schema cannot state its typed references: {error}"
                ),
            );
            if let Some(finding) = local.pop() {
                on_finding(None, finding);
            }
            Ok(())
        }
    }
}

fn check_entity_slice<T: EntitySchema>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    entities: &[T],
    targets: &ReferenceTargets<'_, '_>,
    seen: &mut SeenPairs,
    findings: &mut Vec<Finding>,
) -> Result<(), cadmpeg_core::CodecError> {
    let topology_owner = is_topology_owner(T::KIND);
    let resolves =
        |owner: &str, target: &str, kind: ReferenceKind| targets.resolves(owner, target, kind);
    for entity in entities {
        check_entity(
            ctx,
            entity,
            &resolves,
            topology_owner,
            seen,
            |_, finding| findings.push(finding),
        )?;
    }
    Ok(())
}

fn check_arena<T: EntitySchema + Sync>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    entities: &[T],
    targets: &ReferenceTargets<'_, '_>,
    seen: &mut SeenPairs,
    findings: &mut Vec<Finding>,
) -> Result<(), cadmpeg_core::CodecError> {
    check_arena_threshold(
        ctx,
        entities,
        targets,
        seen,
        findings,
        (PARALLEL_ARENA_RECORDS, PARALLEL_CHUNK_RECORDS),
    )
}

fn check_arena_threshold<T: EntitySchema + Sync>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    entities: &[T],
    targets: &ReferenceTargets<'_, '_>,
    seen: &mut SeenPairs,
    findings: &mut Vec<Finding>,
    (parallel_threshold, chunk_records): (usize, usize),
) -> Result<(), cadmpeg_core::CodecError> {
    let workers = cadmpeg_core::parallelism();
    if !targets.allow_parallel || entities.len() < parallel_threshold || workers < 2 {
        return check_entity_slice(ctx, entities, targets, seen, findings);
    }
    let chunk_size = chunk_records.max(1);
    let chunks: Vec<&[T]> = entities.chunks(chunk_size).collect();
    if chunks.len() < 2 {
        return check_entity_slice(ctx, entities, targets, seen, findings);
    }
    let topology_owner = is_topology_owner(T::KIND);
    let resolves =
        |owner: &str, target: &str, kind: ReferenceKind| targets.resolves(owner, target, kind);
    let checked = ctx.fork_prefix(workers, &chunks, |fork_ctx, &chunk| {
        let mut local_seen = SeenPairs::default();
        let mut chunk_entries: Vec<(Option<(String, ReferenceKind)>, Finding)> = Vec::new();
        for entity in chunk {
            if check_entity(
                fork_ctx,
                entity,
                &resolves,
                topology_owner,
                &mut local_seen,
                |key, finding| chunk_entries.push((key, finding)),
            )
            .is_err()
            {
                return None;
            }
        }
        Some(chunk_entries)
    });
    let committed = checked.len();
    for (key, finding) in checked.into_iter().flatten() {
        if let (Some((target, kind)), Some(owner)) = (key, &finding.entity) {
            if !seen.insert((owner.clone(), target, kind)) {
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
            seen,
            findings,
        );
    }
    Ok(())
}

fn topology_target(entity: &serde_json::Value) -> Option<(EntityKind, &'static str, &str)> {
    let kind_name = entity.get("kind")?.as_str()?;
    let target_kind = |name: &str| -> Option<(EntityKind, &'static str)> {
        match name {
            "body" | "bodies" => Some((EntityKind::Body, "bodies")),
            "region" | "regions" => Some((EntityKind::Region, "regions")),
            "shell" | "shells" => Some((EntityKind::Shell, "shells")),
            "face" | "faces" => Some((EntityKind::Face, "faces")),
            "loop" | "loops" => Some((EntityKind::Loop, "loops")),
            "coedge" | "coedges" => Some((EntityKind::Coedge, "coedges")),
            "edge" | "edges" => Some((EntityKind::Edge, "edges")),
            "vertex" | "vertices" => Some((EntityKind::Vertex, "vertices")),
            "point" | "points" => Some((EntityKind::Point, "points")),
            "surface" | "surfaces" => Some((EntityKind::Surface, "surfaces")),
            "curve" | "curves" => Some((EntityKind::Curve, "curves")),
            "subd" | "subds" => Some((EntityKind::SubdSurface, "subds")),
            "pcurve" | "pcurves" => Some((EntityKind::Pcurve, "pcurves")),
            "procedural_surface" | "procedural_surfaces" => {
                Some((EntityKind::ProceduralSurface, "procedural_surfaces"))
            }
            "procedural_curve" | "procedural_curves" => {
                Some((EntityKind::ProceduralCurve, "procedural_curves"))
            }
            _ => None,
        }
    };
    if let Some((kind, arena)) = target_kind(kind_name) {
        return Some((
            kind,
            arena,
            entity
                .get("value")
                .and_then(serde_json::Value::as_str)
                .or_else(|| entity.get(kind_name).and_then(serde_json::Value::as_str))?,
        ));
    }
    if kind_name == "record" {
        let value = entity.get("value")?;
        let arena_name = value.get("arena")?.as_str()?;
        let (kind, arena) = target_kind(arena_name)?;
        return Some((kind, arena, value.get("id")?.as_str()?));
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
        check_typed_references(&ctx, &ir, &ModelIndex::build(&ir), &mut findings).unwrap();
        assert!(findings.iter().any(|finding| {
            finding.check == Check::ReferentialIntegrity
                && finding.severity == Severity::Error
                && finding.entity.as_deref() == Some(owner.as_str())
                && finding.message == format!("references missing asset `{missing}`")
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
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let mut findings = Vec::new();
        check_typed_references(&ctx, &ir, &ModelIndex::build(&ir), &mut findings).unwrap();
        for target in listed {
            assert!(
                findings.iter().any(|finding| {
                    finding.rule.as_str() == "topology.references-missing"
                        && finding.message == format!("references missing shell `{target}`")
                }),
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
        check_typed_references(&ctx, &ir, &ModelIndex::build(&ir), &mut findings).unwrap();
        assert!(
            findings.iter().any(|finding| {
                finding.rule.as_str() == "topology.references-missing"
                    && finding.entity.as_deref() == Some(owner)
                    && finding.message == format!("references missing shell `{missing}`")
            }),
            "dangling reference was suppressed by unrelated Check::ReferentialIntegrity error: {findings:?}"
        );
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
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_recursion_depth = 0;
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let mut findings = Vec::new();
        let Err(CodecError::ResourceLimit(limit)) =
            check_typed_references(&ctx, &ir, &ModelIndex::build(&ir), &mut findings)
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
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let mut findings = Vec::new();
        check_typed_references(&ctx, &ir, &ModelIndex::build(&ir), &mut findings).unwrap();
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].check, Check::ReferentialIntegrity);
        assert_eq!(findings[0].severity, Severity::Error);
        assert_eq!(findings[0].entity.as_deref(), Some(owner));
        assert_eq!(
            findings[0].message,
            format!("references missing body `{target}`")
        );
        ctx.finish_session().unwrap();
    }

    #[test]
    fn parallel_referential_integrity_matches_serial_order() {
        use super::{check_arena_threshold, DesignSet, ReferenceTargets, SeenPairs};
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
        use cadmpeg_core::CodecError;
        use std::collections::HashMap;

        let mut ir = cadmpeg_ir::CadIr::empty();
        for i in 0..256_u32 {
            let point = if i % 17 == 0 {
                format!("test:model:point#missing_{}", i % 5)
            } else {
                let id = format!("test:model:point#ok_{i}");
                ir.geometry.points.push(cadmpeg_ir::topology::Point::new(
                    id.as_str().try_into().unwrap(),
                    cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
                    None,
                ));
                id
            };
            let vertex_id = format!("test:model:vertex#v{}", i % 64);
            ir.geometry.vertices.push(cadmpeg_ir::topology::Vertex::new(
                vertex_id.as_str().try_into().unwrap(),
                point.try_into().unwrap(),
            ));
        }
        let index = ModelIndex::build(&ir);
        let design = DesignSet::default();
        let resolved = HashMap::default();
        let prior_missing = HashMap::default();
        let targets_s = ReferenceTargets {
            design: &design,
            resolved: &resolved,
            prior_missing: &prior_missing,
            index: &index,
            allow_parallel: false,
        };
        let targets_p = ReferenceTargets {
            design: &design,
            resolved: &resolved,
            prior_missing: &prior_missing,
            index: &index,
            allow_parallel: true,
        };

        for max_depth in [16_u64, 0] {
            let arena_s = DecodeArena::new();
            let mut policy = DecodePolicy::service();
            policy.limits.max_recursion_depth = max_depth;
            let (ctx_s, _) = DecodeContext::from_root_bytes(&[], &arena_s, &policy).unwrap();
            let mut seen_s = SeenPairs::default();
            let mut findings_s = Vec::new();
            let res_s = check_arena_threshold(
                &ctx_s,
                &ir.geometry.vertices,
                &targets_s,
                &mut seen_s,
                &mut findings_s,
                (usize::MAX, 32),
            );

            let arena_p = DecodeArena::new();
            let (ctx_p, _) = DecodeContext::from_root_bytes(&[], &arena_p, &policy).unwrap();
            let mut seen_p = SeenPairs::default();
            let mut findings_p = Vec::new();
            let res_p = check_arena_threshold(
                &ctx_p,
                &ir.geometry.vertices,
                &targets_p,
                &mut seen_p,
                &mut findings_p,
                (64, 32),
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

    #[test]
    fn missing_topology_reference_emits_one_finding_serial_and_parallel() {
        use super::{check_arena_threshold, DesignSet, ReferenceTargets, SeenPairs};
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        use cadmpeg_ir::ids::EdgeId;
        use std::collections::HashMap;

        let mut ir = unit_cube().expect("valid unit cube fixture");
        let missing = EdgeId::mint("test:model:edge#missing-wire").expect("valid identity");
        ir.geometry.shells[0].add_wire_edge(missing.clone());

        let report = crate::validate::validate_neutral(&ir).expect("validate the neutral model");
        let matching: Vec<_> = report
            .findings
            .iter()
            .filter(|finding| finding.message.contains(missing.as_str()))
            .collect();
        assert_eq!(matching.len(), 1, "{matching:#?}");
        assert_eq!(matching[0].rule.as_str(), "topology.references-missing");
        assert_eq!(matching[0].check, Check::ReferentialIntegrity);

        let index = ModelIndex::build(&ir);
        let design = DesignSet::default();
        let resolved = HashMap::default();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let mut findings_s = Vec::new();
        let mut findings_p = Vec::new();
        let prior_missing = super::PriorMissing::default();
        check_arena_threshold(
            &ctx,
            &ir.geometry.shells,
            &ReferenceTargets {
                design: &design,
                resolved: &resolved,
                prior_missing: &prior_missing,
                index: &index,
                allow_parallel: false,
            },
            &mut SeenPairs::default(),
            &mut findings_s,
            (usize::MAX, 1),
        )
        .unwrap();
        check_arena_threshold(
            &ctx,
            &ir.geometry.shells,
            &ReferenceTargets {
                design: &design,
                resolved: &resolved,
                prior_missing: &prior_missing,
                index: &index,
                allow_parallel: true,
            },
            &mut SeenPairs::default(),
            &mut findings_p,
            (1, 1),
        )
        .unwrap();
        assert_eq!(findings_s.len(), 1, "{findings_s:#?}");
        assert_eq!(findings_s, findings_p);
        assert_eq!(findings_s[0].rule.as_str(), "topology.references-missing");
    }

    #[test]
    fn wrong_kind_target_and_self_reference_report_topology_references_missing() {
        use cadmpeg_ir::ids::{SurfaceId, VertexId};

        let ctx = cadmpeg_core::decode::test_support::service_decode_context();

        // Edge end naming a face.
        let mut ir = unit_cube().expect("valid unit cube fixture");
        let face_id = ir.geometry.faces[0].id.clone();
        ir.geometry.edges[0].ends.as_mut().unwrap().start =
            VertexId::mint(face_id.as_str()).unwrap();
        let mut findings = Vec::new();
        check_typed_references(&ctx, &ir, &ModelIndex::build(&ir), &mut findings).unwrap();
        assert_eq!(findings.len(), 1, "{findings:#?}");
        assert_eq!(findings[0].rule.as_str(), "topology.references-missing");
        assert_eq!(
            findings[0].message,
            format!("references missing vertex `{face_id}`")
        );

        // Face surface naming a curve.
        let mut ir = unit_cube().expect("valid unit cube fixture");
        let curve_id = ir.geometry.curves[0].id.clone();
        ir.geometry.faces[0].surface = SurfaceId::mint(curve_id.as_str()).unwrap();
        findings.clear();
        check_typed_references(&ctx, &ir, &ModelIndex::build(&ir), &mut findings).unwrap();
        assert_eq!(findings.len(), 1, "{findings:#?}");
        assert_eq!(findings[0].rule.as_str(), "topology.references-missing");
        assert_eq!(
            findings[0].message,
            format!("references missing surface `{curve_id}`")
        );

        // Face surface naming its own face id (wrong-kind self-reference).
        let mut ir = unit_cube().expect("valid unit cube fixture");
        let own_face = ir.geometry.faces[0].id.clone();
        ir.geometry.faces[0].surface = SurfaceId::mint(own_face.as_str()).unwrap();
        findings.clear();
        check_typed_references(&ctx, &ir, &ModelIndex::build(&ir), &mut findings).unwrap();
        assert_eq!(findings.len(), 1, "{findings:#?}");
        assert_eq!(findings[0].rule.as_str(), "topology.references-missing");
        assert_eq!(
            findings[0].message,
            format!("references missing surface `{own_face}`")
        );
    }

    #[test]
    fn procedural_curve_naming_unusual_missing_curve_id_reports_curve() {
        use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
        use cadmpeg_ir::geometry::ProceduralCurve;
        use cadmpeg_ir::ids::{CurveId, ProceduralCurveId};

        let mut ir = unit_cube().expect("valid unit cube fixture");
        let missing = CurveId::mint("catia:consolidated:line-profile-curve#1").unwrap();
        let owner = ProceduralCurveId::mint("catia:consolidated:offset-curve#1").unwrap();
        let offset = serde_json::from_str(&format!(
            r#"{{"source":"{missing}","distance":1.0,"side":{{"kind":"plane_normal","normal":[0.0,0.0,1.0]}}}}"#
        ))
        .expect("valid offset curve construction");
        ir.geometry.procedural_curves.push(ProceduralCurve::new(
            owner.clone(),
            ProceduralCurveDefinition::Offset(offset),
        ));
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let mut findings = Vec::new();
        check_typed_references(&ctx, &ir, &ModelIndex::build(&ir), &mut findings).unwrap();
        assert_eq!(findings.len(), 1, "{findings:#?}");
        assert_eq!(findings[0].entity.as_deref(), Some(owner.as_str()));
        assert_eq!(findings[0].rule.as_str(), "topology.references-missing");
        assert_eq!(
            findings[0].message,
            format!("references missing curve `{missing}`")
        );
    }

    #[test]
    fn every_topology_and_geometry_reference_field_catches_missing_and_wrong_kind() {
        use cadmpeg_ir::geometry::{
            CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
        };
        use cadmpeg_ir::ids::{
            BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId,
            ProceduralCurveId, ProceduralSurfaceId, RegionId, ShellId, SurfaceId, UnknownId,
            VertexId,
        };
        use cadmpeg_ir::topology::{CoedgeUseCurve, LoopBoundary, PcurveUse};

        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let base = unit_cube().expect("valid unit cube fixture");
        let wrong_body = base.geometry.bodies[0].id.as_str();
        let wrong_face = base.geometry.faces[0].id.as_str();
        let missing = "test:mut:kind#missing";

        let check_one = |ir: &cadmpeg_ir::CadIr, owner: &str, expected_noun: &str, target: &str| {
            let mut findings = Vec::new();
            check_typed_references(&ctx, ir, &ModelIndex::build(ir), &mut findings).unwrap();
            let matching: Vec<_> = findings
                .iter()
                .filter(|f| {
                    f.entity.as_deref() == Some(owner)
                        && f.rule.as_str() == "topology.references-missing"
                        && f.message == format!("references missing {expected_noun} `{target}`")
                })
                .collect();
            assert_eq!(
                matching.len(),
                1,
                "owner={owner} noun={expected_noun} target={target}: {findings:#?}"
            );
        };

        macro_rules! mutate_field {
            ($label:expr, $target_noun:expr, $owner:expr, $wrong:expr, |$ir:ident, $val:ident| $assign:expr) => {{
                let mut $ir = base.clone();
                let $val = missing;
                $assign;
                check_one(&$ir, $owner, $target_noun, missing);

                let mut $ir = base.clone();
                let $val = $wrong;
                $assign;
                check_one(&$ir, $owner, $target_noun, $wrong);
            }};
        }

        // Region
        let r_owner = base.geometry.regions[0].id.to_string();
        mutate_field!("region.body", "body", &r_owner, wrong_face, |ir, v| {
            ir.geometry.regions[0].body = BodyId::mint(v).unwrap();
        });
        mutate_field!("region.shells", "shell", &r_owner, wrong_body, |ir, v| {
            ir.geometry.regions[0].set_shells(vec![ShellId::mint(v).unwrap()]);
        });
        // Shell
        let s_owner = base.geometry.shells[0].id.to_string();
        mutate_field!("shell.region", "region", &s_owner, wrong_body, |ir, v| {
            ir.geometry.shells[0].region = RegionId::mint(v).unwrap();
        });
        mutate_field!("shell.wire_edge", "edge", &s_owner, wrong_body, |ir, v| {
            ir.geometry.shells[0].add_wire_edge(EdgeId::mint(v).unwrap());
        });
        mutate_field!(
            "shell.free_vertex",
            "vertex",
            &s_owner,
            wrong_body,
            |ir, v| {
                ir.geometry.shells[0].add_free_vertex(VertexId::mint(v).unwrap());
            }
        );
        // Face
        let f_owner = base.geometry.faces[0].id.to_string();
        mutate_field!("face.shell", "shell", &f_owner, wrong_body, |ir, v| {
            ir.geometry.faces[0].shell = ShellId::mint(v).unwrap();
        });
        mutate_field!("face.surface", "surface", &f_owner, wrong_body, |ir, v| {
            ir.geometry.faces[0].surface = SurfaceId::mint(v).unwrap();
        });
        mutate_field!("face.loops", "loop", &f_owner, wrong_body, |ir, v| {
            ir.geometry.faces[0].loops =
                cadmpeg_ir::topology::FaceLoops::unspecified(vec![LoopId::mint(v).unwrap()]);
        });
        // Loop
        let l_owner = base.geometry.loops[0].id.to_string();
        mutate_field!("loop.face", "face", &l_owner, wrong_body, |ir, v| {
            ir.geometry.loops[0].face = FaceId::mint(v).unwrap();
        });
        mutate_field!("loop.coedge", "coedge", &l_owner, wrong_body, |ir, v| {
            if let LoopBoundary::Ring(ring) = &mut ir.geometry.loops[0].boundary {
                let mut coedges = ring.coedges().to_vec();
                coedges[0] = CoedgeId::mint(v).unwrap();
                *ring = cadmpeg_ir::topology::LoopRing::new(coedges, Vec::new()).unwrap();
            }
        });
        // Coedge
        let c_owner = base.geometry.coedges[0].id.to_string();
        mutate_field!(
            "coedge.owner_loop",
            "loop",
            &c_owner,
            wrong_body,
            |ir, v| {
                ir.geometry.coedges[0].owner_loop = LoopId::mint(v).unwrap();
            }
        );
        mutate_field!("coedge.edge", "edge", &c_owner, wrong_body, |ir, v| {
            ir.geometry.coedges[0].edge = EdgeId::mint(v).unwrap();
        });
        mutate_field!(
            "coedge.radial_next",
            "coedge",
            &c_owner,
            wrong_body,
            |ir, v| {
                ir.geometry.coedges[0].radial_next = CoedgeId::mint(v).unwrap();
            }
        );
        mutate_field!(
            "coedge.use_curve",
            "curve",
            &c_owner,
            wrong_body,
            |ir, v| {
                ir.geometry.coedges[0].use_curve = Some(CoedgeUseCurve {
                    curve: CurveId::mint(v).unwrap(),
                    parameter_range: cadmpeg_ir::scalar::ParameterInterval::new([0.0, 1.0])
                        .unwrap(),
                });
            }
        );
        mutate_field!("coedge.pcurves", "pcurve", &c_owner, wrong_body, |ir, v| {
            ir.geometry.coedges[0].pcurves = vec![PcurveUse::new(PcurveId::mint(v).unwrap())];
        });
        // Edge
        let e_owner = base.geometry.edges[0].id.to_string();
        mutate_field!("edge.start", "vertex", &e_owner, wrong_body, |ir, v| {
            ir.geometry.edges[0].ends.as_mut().unwrap().start = VertexId::mint(v).unwrap();
        });
        mutate_field!("edge.end", "vertex", &e_owner, wrong_body, |ir, v| {
            ir.geometry.edges[0].ends.as_mut().unwrap().end = VertexId::mint(v).unwrap();
        });
        mutate_field!("edge.curve", "curve", &e_owner, wrong_body, |ir, v| {
            let curve_id = CurveId::mint(v).unwrap();
            ir.geometry.edges[0].set_curve(Some(curve_id)).unwrap();
        });
        // Vertex
        let v_owner = base.geometry.vertices[0].id.to_string();
        mutate_field!("vertex.point", "point", &v_owner, wrong_body, |ir, v| {
            ir.geometry.vertices[0].point = PointId::mint(v).unwrap();
        });
        // Surface
        let surf_owner = base.geometry.surfaces[0].id.to_string();
        mutate_field!(
            "surface.procedural",
            "procedural surface construction",
            &surf_owner,
            wrong_body,
            |ir, v| {
                ir.geometry.surfaces[0].geometry = SurfaceGeometry::Procedural {
                    construction: ProceduralSurfaceId::mint(v).unwrap(),
                    cache: None,
                };
            }
        );
        mutate_field!(
            "surface.unknown_record",
            "unknown record",
            &surf_owner,
            wrong_body,
            |ir, v| {
                ir.geometry.surfaces[0].geometry =
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                        record: Some(UnknownId::mint(v).unwrap()),
                    });
            }
        );
        // Curve
        let crv_owner = base.geometry.curves[0].id.to_string();
        mutate_field!(
            "curve.procedural",
            "procedural curve construction",
            &crv_owner,
            wrong_body,
            |ir, v| {
                ir.geometry.curves[0].geometry = CurveGeometry::Procedural {
                    construction: ProceduralCurveId::mint(v).unwrap(),
                    cache: None,
                };
            }
        );
        mutate_field!(
            "curve.unknown_record",
            "unknown record",
            &crv_owner,
            wrong_body,
            |ir, v| {
                ir.geometry.curves[0].geometry =
                    CurveGeometry::Solved(SolvedCurveGeometry::Unknown {
                        record: Some(UnknownId::mint(v).unwrap()),
                    });
            }
        );
    }

    #[test]
    fn each_removed_domain_existence_check_is_reported_once_by_typed_walk() {
        use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
        use cadmpeg_ir::assets::AssetId;
        use cadmpeg_ir::attributes::{AttributeTarget, SourceAttribute};
        use cadmpeg_ir::design::ids::{FeatureId, ParameterId, SketchId};
        use cadmpeg_ir::document::CadIr;
        use cadmpeg_ir::ids::{
            AppearanceId, AttributeId, BodyId, CurveId, DrawingId, EdgeId, FaceId, LayerId, LoopId,
            OccurrenceId, PmiId, PointCloudId, PointId, ProductDefinitionId, RegionId, ShellId,
            SubdId, SurfaceId, TessellationId, VertexId,
        };
        use cadmpeg_ir::math::Point3;
        use cadmpeg_ir::pmi::{
            PmiAnnotation, PmiDefinition, PmiDimension, PmiDimensionKind, PmiTarget,
        };
        use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
        use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
        use cadmpeg_ir::references::InstanceTarget;
        use cadmpeg_ir::tessellation::{
            Meshed, Tessellation, TessellationMesh, TessellationTextureAssignment,
        };
        use cadmpeg_ir::transform::Transform;

        let check_once = |label: &str, owner: &str, missing: &str, edit: fn(&mut CadIr, &str)| {
            let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
            edit(&mut ir, missing);
            ir.finalize();
            let report = crate::validate::validate_neutral(&ir).unwrap();
            let matching: Vec<_> = report
                .findings
                .iter()
                .filter(|finding| {
                    finding.missing.as_deref() == Some(missing)
                        && finding.entity.as_deref() == Some(owner)
                })
                .map(|finding| finding.rule.as_str())
                .collect();
            assert_eq!(
                matching,
                ["referential_integrity.unresolved-typed-reference"],
                "{label}: expected exactly one typed-walk finding, got {:?}",
                report.findings
            );
            assert!(
                report.findings.iter().all(|finding| !matches!(
                    finding.rule.as_str(),
                    "presentation.unresolved-presentation-layer-parent"
                        | "presentation.unresolved-presentation-layer-item"
                        | "appearance_attributes.references-missing"
                        | "pmi.unresolved-pmi-target"
                        | "products.invalid-product-body-reference"
                        | "geometry_payloads.references-missing-tessellation-texture-asset"
                )),
                "{label}: removed rule still fired: {:?}",
                report.findings
            );
        };

        let layer = "test:model:layer#1";
        let add_layer = |ir: &mut CadIr, parent: Option<&str>, item: Option<PresentationItem>| {
            let mut record = PresentationLayer::new(LayerId::mint(layer).unwrap(), "L".into());
            record.parent = parent.map(|id| LayerId::mint(id).unwrap());
            if let Some(item) = item {
                record.items.insert(InstanceTarget::new(item));
            }
            ir.model.presentation_layers.push(record);
        };
        check_once(
            "layer.parent",
            layer,
            "test:model:layer#missing",
            |ir, id| {
                let mut record = PresentationLayer::new(
                    LayerId::mint("test:model:layer#1").unwrap(),
                    "L".into(),
                );
                record.parent = Some(LayerId::mint(id).unwrap());
                ir.model.presentation_layers.push(record);
            },
        );
        type Case<T> = (&'static str, &'static str, fn(&str) -> T);
        let layer_items: &[Case<PresentationItem>] = &[
            ("layer.body", "test:model:body#missing", |id| {
                PresentationItem::Body {
                    body: BodyId::mint(id).unwrap(),
                }
            }),
            ("layer.face", "test:model:face#missing", |id| {
                PresentationItem::Face {
                    face: FaceId::mint(id).unwrap(),
                }
            }),
            ("layer.edge", "test:model:edge#missing", |id| {
                PresentationItem::Edge {
                    edge: EdgeId::mint(id).unwrap(),
                }
            }),
            ("layer.vertex", "test:model:vertex#missing", |id| {
                PresentationItem::Vertex {
                    vertex: VertexId::mint(id).unwrap(),
                }
            }),
            ("layer.point", "test:model:point#missing", |id| {
                PresentationItem::Point {
                    point: PointId::mint(id).unwrap(),
                }
            }),
            ("layer.curve", "test:model:curve#missing", |id| {
                PresentationItem::Curve {
                    curve: CurveId::mint(id).unwrap(),
                }
            }),
            ("layer.surface", "test:model:surface#missing", |id| {
                PresentationItem::Surface {
                    surface: SurfaceId::mint(id).unwrap(),
                }
            }),
            ("layer.product", "test:model:product#missing", |id| {
                PresentationItem::Product {
                    product: ProductDefinitionId::mint(id).unwrap(),
                }
            }),
            ("layer.occurrence", "test:model:occurrence#missing", |id| {
                PresentationItem::Occurrence {
                    occurrence: OccurrenceId::mint(id).unwrap(),
                }
            }),
            ("layer.pmi", "test:model:pmi#missing", |id| {
                PresentationItem::Pmi {
                    annotation: PmiId::mint(id).unwrap(),
                }
            }),
            (
                "layer.tessellation",
                "test:model:tessellation#missing",
                |id| PresentationItem::Tessellation {
                    tessellation: TessellationId::mint(id).unwrap(),
                },
            ),
            (
                "layer.point_cloud",
                "test:model:point-cloud#missing",
                |id| PresentationItem::PointCloud {
                    point_cloud: PointCloudId::mint(id).unwrap(),
                },
            ),
        ];
        for &(label, missing, make_item) in layer_items {
            let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
            add_layer(&mut ir, None, Some(make_item(missing)));
            ir.finalize();
            let report = crate::validate::validate_neutral(&ir).unwrap();
            let rules: Vec<_> = report
                .findings
                .iter()
                .filter(|finding| {
                    finding.missing.as_deref() == Some(missing)
                        && finding.entity.as_deref() == Some(layer)
                })
                .map(|finding| finding.rule.as_str())
                .collect();
            assert_eq!(
                rules,
                ["referential_integrity.unresolved-typed-reference"],
                "{label}: {rules:?}"
            );
        }

        let binding = "test:model:appearance-binding#1";
        let add_binding = |ir: &mut CadIr, target: AppearanceTarget| {
            let appearance_id = AppearanceId::mint("test:model:appearance#1").unwrap();
            ir.model.appearances.push(Appearance {
                id: appearance_id.clone(),
                name: None,
                asset_guid: None,
                library_id: None,
                visual_guid: None,
                physical_token: None,
                schema: None,
                category: None,
                base_color: None,
                properties: std::collections::BTreeMap::new(),
                textures: Vec::new(),
            });
            ir.model.appearance_bindings.push(AppearanceBinding {
                id: binding.try_into().unwrap(),
                target: target.into(),
                appearance: appearance_id,
                precedence: None,
                source_entity_id: None,
                visible: None,
                channels: std::collections::BTreeMap::new(),
                native_ref: None,
            });
        };
        let appearance_targets: &[Case<AppearanceTarget>] = &[
            (
                "appearance.occurrence",
                "test:model:occurrence#missing",
                |id| AppearanceTarget::Occurrence(OccurrenceId::mint(id).unwrap()),
            ),
            (
                "appearance.definition",
                "test:model:product#missing",
                |id| AppearanceTarget::Definition(ProductDefinitionId::mint(id).unwrap()),
            ),
        ];
        for &(label, missing, make_target) in appearance_targets {
            let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
            add_binding(&mut ir, make_target(missing));
            ir.finalize();
            let report = crate::validate::validate_neutral(&ir).unwrap();
            let rules: Vec<_> = report
                .findings
                .iter()
                .filter(|finding| {
                    finding.missing.as_deref() == Some(missing)
                        && finding.entity.as_deref() == Some(binding)
                })
                .map(|finding| finding.rule.as_str())
                .collect();
            assert_eq!(
                rules,
                ["referential_integrity.unresolved-typed-reference"],
                "{label}: {rules:?}"
            );
        }

        let attribute = "test:model:attribute#1";
        let attribute_targets: &[Case<AttributeTarget>] = &[
            ("attr.shell", "test:model:shell#missing", |id| {
                AttributeTarget::Shell(ShellId::mint(id).unwrap())
            }),
            ("attr.loop", "test:model:loop#missing", |id| {
                AttributeTarget::Loop(LoopId::mint(id).unwrap())
            }),
            ("attr.region", "test:model:region#missing", |id| {
                AttributeTarget::Region(RegionId::mint(id).unwrap())
            }),
            ("attr.surface", "test:model:surface#missing", |id| {
                AttributeTarget::Surface(SurfaceId::mint(id).unwrap())
            }),
            ("attr.curve", "test:model:curve#missing", |id| {
                AttributeTarget::Curve(CurveId::mint(id).unwrap())
            }),
            ("attr.point", "test:model:point#missing", |id| {
                AttributeTarget::Point(PointId::mint(id).unwrap())
            }),
            (
                "attr.tessellation",
                "test:model:tessellation#missing",
                |id| AttributeTarget::Tessellation(TessellationId::mint(id).unwrap()),
            ),
            ("attr.feature", "test:design:feature#missing", |id| {
                AttributeTarget::Feature(FeatureId::mint(id).unwrap())
            }),
            ("attr.sketch", "test:design:sketch#missing", |id| {
                AttributeTarget::Sketch(SketchId::mint(id).unwrap())
            }),
            ("attr.parameter", "test:design:parameter#missing", |id| {
                AttributeTarget::Parameter(ParameterId::mint(id).unwrap())
            }),
            ("attr.product", "test:model:product#missing", |id| {
                AttributeTarget::ProductDefinition(ProductDefinitionId::mint(id).unwrap())
            }),
            ("attr.occurrence", "test:model:occurrence#missing", |id| {
                AttributeTarget::Occurrence(OccurrenceId::mint(id).unwrap())
            }),
            ("attr.pmi", "test:model:pmi#missing", |id| {
                AttributeTarget::Pmi(PmiId::mint(id).unwrap())
            }),
            ("attr.drawing", "test:model:drawing#missing", |id| {
                AttributeTarget::Drawing(DrawingId::mint(id).unwrap())
            }),
        ];
        for &(label, missing, make_target) in attribute_targets {
            let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
            ir.model.attributes.push(SourceAttribute::new(
                AttributeId::mint(attribute).unwrap(),
                make_target(missing).into(),
                "prop".into(),
            ));
            ir.finalize();
            let report = crate::validate::validate_neutral(&ir).unwrap();
            let rules: Vec<_> = report
                .findings
                .iter()
                .filter(|finding| {
                    finding.missing.as_deref() == Some(missing)
                        && finding.entity.as_deref() == Some(attribute)
                })
                .map(|finding| finding.rule.as_str())
                .collect();
            assert_eq!(rules, ["topology.references-missing"], "{label}: {rules:?}");
        }

        let pmi = "test:model:pmi#1";
        let pmi_targets: &[Case<PmiTarget>] = &[
            ("pmi.body", "test:model:body#missing", |id| {
                PmiTarget::Body {
                    body: BodyId::mint(id).unwrap(),
                }
            }),
            ("pmi.face", "test:model:face#missing", |id| {
                PmiTarget::Face {
                    face: FaceId::mint(id).unwrap(),
                }
            }),
            ("pmi.edge", "test:model:edge#missing", |id| {
                PmiTarget::Edge {
                    edge: EdgeId::mint(id).unwrap(),
                }
            }),
            ("pmi.vertex", "test:model:vertex#missing", |id| {
                PmiTarget::Vertex {
                    vertex: VertexId::mint(id).unwrap(),
                }
            }),
            ("pmi.point", "test:model:point#missing", |id| {
                PmiTarget::Point {
                    point: PointId::mint(id).unwrap(),
                }
            }),
            ("pmi.curve", "test:model:curve#missing", |id| {
                PmiTarget::Curve {
                    curve: CurveId::mint(id).unwrap(),
                }
            }),
            ("pmi.product", "test:model:product#missing", |id| {
                PmiTarget::Product {
                    product: ProductDefinitionId::mint(id).unwrap(),
                }
            }),
            ("pmi.occurrence", "test:model:occurrence#missing", |id| {
                PmiTarget::Occurrence {
                    occurrence: OccurrenceId::mint(id).unwrap(),
                }
            }),
            ("pmi.surface", "test:model:surface#missing", |id| {
                PmiTarget::Surface {
                    surface: SurfaceId::mint(id).unwrap(),
                }
            }),
            ("pmi.subd", "test:model:subd#missing", |id| {
                PmiTarget::Subd {
                    subd: SubdId::mint(id).unwrap(),
                }
            }),
            (
                "pmi.tessellation",
                "test:model:tessellation#missing",
                |id| PmiTarget::Tessellation {
                    tessellation: TessellationId::mint(id).unwrap(),
                },
            ),
            ("pmi.annotation", "test:model:pmi#missing", |id| {
                PmiTarget::Annotation {
                    annotation: PmiId::mint(id).unwrap(),
                }
            }),
            ("pmi.feature", "test:design:feature#missing", |id| {
                PmiTarget::Feature {
                    feature: FeatureId::mint(id).unwrap(),
                }
            }),
        ];
        for &(label, missing, make_target) in pmi_targets {
            let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
            ir.model.pmi.push(PmiAnnotation::new(
                PmiId::mint(pmi).unwrap(),
                vec![InstanceTarget::new(make_target(missing))],
                PmiDefinition::Dimension(PmiDimension::new(PmiDimensionKind::Size)),
            ));
            ir.finalize();
            let report = crate::validate::validate_neutral(&ir).unwrap();
            let rules: Vec<_> = report
                .findings
                .iter()
                .filter(|finding| {
                    finding.missing.as_deref() == Some(missing)
                        && finding.entity.as_deref() == Some(pmi)
                })
                .map(|finding| finding.rule.as_str())
                .collect();
            assert_eq!(
                rules,
                ["referential_integrity.unresolved-typed-reference"],
                "{label}: {rules:?}"
            );
        }

        check_once(
            "product.body",
            "test:model:product#1",
            "test:model:body#missing",
            |ir, id| {
                let mut def = ProductDefinition::new(
                    ProductDefinitionId::mint("test:model:product#1").unwrap(),
                    Storage::Embedded,
                );
                def.bodies.push(BodyId::mint(id).unwrap());
                ir.model.product_definitions.push(def);
            },
        );
        check_once(
            "product.occurrence",
            "test:model:product#1",
            "test:model:occurrence#missing",
            |ir, id| {
                let mut def = ProductDefinition::new(
                    ProductDefinitionId::mint("test:model:product#1").unwrap(),
                    Storage::Embedded,
                );
                def.occurrences.push(OccurrenceId::mint(id).unwrap());
                ir.model.product_definitions.push(def);
            },
        );
        check_once(
            "occurrence.prototype",
            "test:model:occurrence#1",
            "test:model:product#missing",
            |ir, id| {
                ir.model.occurrences.push(Occurrence::new(
                    OccurrenceId::mint("test:model:occurrence#1").unwrap(),
                    ProductDefinitionId::mint(id).unwrap(),
                    Some(Transform::identity()),
                ));
            },
        );
        check_once(
            "tessellation.texture",
            "test:model:tessellation#1",
            "test:model:asset#missing",
            |ir, id| {
                let body = ir.geometry.bodies[0].id.clone();
                let mut mesh = Tessellation::new(
                    TessellationId::mint("test:model:tessellation#1").unwrap(),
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
                .unwrap()
                .with_texture_assignments(vec![TessellationTextureAssignment {
                    triangles: vec![0],
                    ..TessellationTextureAssignment::new(AssetId::mint(id).unwrap())
                }])
                .unwrap();
                mesh.of = Meshed::Body {
                    body,
                    faces: Vec::new(),
                };
                ir.model.tessellations.push(mesh);
            },
        );
    }
}
