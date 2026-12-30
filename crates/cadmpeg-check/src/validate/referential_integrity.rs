// SPDX-License-Identifier: Apache-2.0
//! Registry-driven validation of every typed entity reference.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{record_finding, OwnerFindings};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::index::identities::IdentitySet;
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::schema::{ArenaRecord, EntitySchema};

type DesignSet<'a> = std::collections::HashSet<&'a str, FastBuildHasher>;
type ResolvedMap = std::collections::HashMap<
    String,
    std::collections::HashSet<String, FastBuildHasher>,
    FastBuildHasher,
>;
type SeenPairs = std::collections::HashSet<(String, String), FastBuildHasher>;

fn design_identities(ir: &CadIr) -> DesignSet<'_> {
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

const NON_TOPOLOGY_MISSING_REFERENCE_RULES: &[&str] = &[
    "drawings.asset-unresolved",
    "physics.references-missing",
    "point_clouds.references-missing-product-definition",
    "products.representation-names-no-body-definition",
    "products.representation-names-no-feature-definition-scope",
    "products.representation-names-no-occurrence-definition",
    "referential_integrity.unresolved-typed-reference",
    "saved_views.references-missing-product-definition",
];

fn is_non_topology_referential_finding(finding: &Finding) -> bool {
    finding.check == Check::ReferentialIntegrity
        && finding.severity == Severity::Error
        && NON_TOPOLOGY_MISSING_REFERENCE_RULES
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
    check_typed_references_impl(
        ctx,
        ir,
        index,
        None,
        || states.get_or_init(|| super::design::states::States::new(ir)),
        findings,
    )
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
        for (owner, arena, id, state) in state_targets {
            if let Some(held) = evaluations
                .get(&state)
                .and_then(|evaluation| states.holds_id(evaluation, &arena, &id))
            {
                if held {
                    resolved.entry(owner).or_default().insert(id);
                } else if seen.insert((owner.clone(), id.clone())) {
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
    macro_rules! arena_role {
        (regions) => {
            Some(role_of_region)
        };
        (shells) => {
            Some(role_of_shell)
        };
        (faces) => {
            Some(role_of_face)
        };
        (loops) => {
            Some(role_of_loop)
        };
        (coedges) => {
            Some(role_of_coedge)
        };
        (edges) => {
            Some(role_of_edge)
        };
        (vertices) => {
            Some(role_of_vertex)
        };
        (surfaces) => {
            Some(role_of_surface)
        };
        (curves) => {
            Some(role_of_curve)
        };
        (procedural_surfaces) => {
            Some(role_of_procedural_surface)
        };
        (procedural_curves) => {
            Some(role_of_procedural_curve)
        };
        (attributes) => {
            Some(role_of_attribute)
        };
        ($other:ident) => {
            None
        };
    }
    let mut owned = OwnerFindings::default();
    macro_rules! check_arenas {
        ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
            $(check_arena(
                ctx,
                &ir.$home.$field,
                &targets,
                arena_role!($field),
                (&mut seen, &mut owned),
                findings,
            )?;)*
        };
    }
    cadmpeg_ir::document::arena_registry!(check_arenas);
    Ok(())
}

fn role_of_region(region: &cadmpeg_ir::topology::Region, target: &str) -> Option<&'static str> {
    if region.body.as_str() == target {
        Some("body")
    } else if region.stated_shells().any(|shell| shell.as_str() == target) {
        Some("shell")
    } else {
        None
    }
}

fn role_of_shell(shell: &cadmpeg_ir::topology::Shell, target: &str) -> Option<&'static str> {
    if shell.region.as_str() == target {
        Some("region")
    } else if shell.wire_edges().any(|edge| edge.as_str() == target) {
        Some("wire edge")
    } else if shell
        .free_vertices()
        .any(|vertex| vertex.as_str() == target)
    {
        Some("free vertex")
    } else if shell.subds().any(|subd| subd.as_str() == target) {
        Some("subdivision cage")
    } else {
        None
    }
}

fn role_of_face(face: &cadmpeg_ir::topology::Face, target: &str) -> Option<&'static str> {
    if face.shell.as_str() == target {
        Some("shell")
    } else if face.surface.as_str() == target {
        Some("surface")
    } else if face.loops.stated().any(|lp| lp.as_str() == target) {
        Some("loop")
    } else {
        None
    }
}

fn role_of_loop(loop_: &cadmpeg_ir::topology::Loop, target: &str) -> Option<&'static str> {
    use cadmpeg_ir::topology::LoopBoundary;
    if loop_.face.as_str() == target {
        return Some("face");
    }
    match &loop_.boundary {
        LoopBoundary::Vertex { vertex, .. } if vertex.as_str() == target => Some("vertex"),
        LoopBoundary::Vertex { pcurves, .. }
            if pcurves.iter().any(|p| p.pcurve.as_str() == target) =>
        {
            Some("pcurve(vertex use)")
        }
        LoopBoundary::Vertex { .. } => None,
        LoopBoundary::Ring(ring) => {
            if ring
                .coedges()
                .iter()
                .any(|coedge| coedge.as_str() == target)
            {
                Some("coedge")
            } else if ring
                .vertex_uses()
                .iter()
                .any(|use_| use_.vertex.as_str() == target)
            {
                Some("vertex")
            } else if ring
                .vertex_uses()
                .iter()
                .any(|use_| use_.after.as_str() == target)
            {
                Some("coedge(vertex-use after)")
            } else if ring
                .vertex_uses()
                .iter()
                .any(|use_| use_.pcurves.iter().any(|p| p.pcurve.as_str() == target))
            {
                Some("pcurve(vertex use)")
            } else {
                None
            }
        }
    }
}

fn role_of_coedge(coedge: &cadmpeg_ir::topology::Coedge, target: &str) -> Option<&'static str> {
    if coedge.owner_loop.as_str() == target {
        Some("loop")
    } else if coedge.edge.as_str() == target {
        Some("edge")
    } else if coedge.radial_next.as_str() == target {
        Some("coedge(radial_next)")
    } else if coedge
        .use_curve
        .as_ref()
        .is_some_and(|curve| curve.curve.as_str() == target)
    {
        Some("coedge use curve")
    } else if coedge
        .pcurves
        .iter()
        .any(|use_| use_.pcurve.as_str() == target)
    {
        Some("pcurve")
    } else {
        None
    }
}

fn role_of_edge(edge: &cadmpeg_ir::topology::Edge, target: &str) -> Option<&'static str> {
    if edge.curve().is_some_and(|curve| curve.as_str() == target) {
        Some("curve")
    } else if edge
        .ends
        .as_ref()
        .is_some_and(|ends| ends.start.as_str() == target)
    {
        Some("vertex(start)")
    } else if edge
        .ends
        .as_ref()
        .is_some_and(|ends| ends.end.as_str() == target)
    {
        Some("vertex(end)")
    } else {
        None
    }
}

fn role_of_vertex(vertex: &cadmpeg_ir::topology::Vertex, target: &str) -> Option<&'static str> {
    (vertex.point.as_str() == target).then_some("point")
}

fn role_of_surface(surface: &cadmpeg_ir::geometry::Surface, target: &str) -> Option<&'static str> {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    match &surface.geometry {
        SurfaceGeometry::Procedural { construction, .. } if construction.as_str() == target => {
            Some("procedural surface construction")
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
            record: Some(record),
        }) if record.as_str() == target => Some("unknown record"),
        SurfaceGeometry::Procedural { .. } | SurfaceGeometry::Solved(_) => None,
    }
}

fn role_of_curve(curve: &cadmpeg_ir::geometry::Curve, target: &str) -> Option<&'static str> {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    match &curve.geometry {
        CurveGeometry::Procedural { construction, .. } if construction.as_str() == target => {
            Some("procedural curve construction")
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. })
            if segments
                .iter()
                .any(|segment| segment.curve.as_str() == target) =>
        {
            Some("curve")
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Unknown {
            record: Some(record),
        }) if record.as_str() == target => Some("unknown record"),
        CurveGeometry::Procedural { .. } | CurveGeometry::Solved(_) => None,
    }
}

fn role_of_procedural_surface(
    procedural: &cadmpeg_ir::geometry::ProceduralSurface,
    target: &str,
) -> Option<&'static str> {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    match procedural.definition() {
        ProceduralSurfaceDefinition::Unknown {
            record: Some(record),
            ..
        } if record.as_str() == target => Some("unknown record"),
        ProceduralSurfaceDefinition::CurveBounded {
            boundary_pcurves, ..
        } if boundary_pcurves
            .iter()
            .any(|pcurve| pcurve.as_str() == target) =>
        {
            Some("pcurve boundary")
        }
        _ if target.contains(":surface#") => Some("surface"),
        _ if target.contains(":curve#") => Some("curve"),
        _ if target.contains(":pcurve#") => Some("pcurve boundary"),
        _ => None,
    }
}

fn role_of_procedural_curve(
    procedural: &cadmpeg_ir::geometry::ProceduralCurve,
    target: &str,
) -> Option<&'static str> {
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    match procedural.definition() {
        ProceduralCurveDefinition::Unknown {
            record: Some(record),
            ..
        } if record.as_str() == target => Some("unknown record"),
        _ if target.contains(":surface#") => Some("surface"),
        _ if target.contains(":curve#") => Some("curve"),
        _ => None,
    }
}

fn role_of_attribute(
    attribute: &cadmpeg_ir::attributes::SourceAttribute,
    target: &str,
) -> Option<&'static str> {
    use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
    if attribute
        .values
        .iter()
        .flatten()
        .any(|value| matches!(value, AttributeValue::Parameter(id) if id.as_str() == target))
    {
        return Some("parameter");
    }
    match &attribute.target.entity {
        AttributeTarget::Configuration(id) if id.as_str() == target => Some("configuration"),
        AttributeTarget::Body(id) if id.as_str() == target => Some("body"),
        AttributeTarget::Face(id) if id.as_str() == target => Some("face"),
        AttributeTarget::Coedge(id) if id.as_str() == target => Some("coedge"),
        AttributeTarget::Edge(id) if id.as_str() == target => Some("edge"),
        AttributeTarget::Vertex(id) if id.as_str() == target => Some("vertex"),
        _ => None,
    }
}

struct ReferenceTargets<'a> {
    design: &'a DesignSet<'a>,
    resolved: &'a ResolvedMap,
    index: &'a dyn IdentitySet,
    sync_index: Option<&'a (dyn IdentitySet + Sync)>,
}

type RoleFn<T> = Option<fn(&T, &str) -> Option<&'static str>>;

fn emit_missing<T>(
    findings: &mut Vec<Finding>,
    entity: &T,
    owner: &str,
    target: &str,
    role: RoleFn<T>,
) {
    match role.and_then(|role_of| role_of(entity, target)) {
        Some(target_kind) => {
            record_finding(
                findings,
                Check::ReferentialIntegrity,
                Severity::Error,
                Some(owner),
                cadmpeg_ir::rule!(
                    "topology.references-missing",
                    "references missing {target_kind} `{target}`"
                ),
            );
        }
        None => {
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
        }
    }
}

fn check_entity<T: EntitySchema>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    entity: &T,
    (design, resolved): (&DesignSet<'_>, &ResolvedMap),
    index: &dyn IdentitySet,
    role: RoleFn<T>,
    seen: &mut SeenPairs,
    mut on_finding: impl FnMut(Option<String>, Finding),
) -> Result<(), cadmpeg_core::CodecError> {
    let owner = entity.identity();
    let mut local = Vec::new();
    let walk = entity.visit_references(ctx, &mut |target| {
        if design.contains(target)
            || resolved.get(owner).is_some_and(|ids| ids.contains(target))
            || index.contains(target)
        {
            return Ok(());
        }
        if !seen.insert((owner.to_owned(), target.to_owned())) {
            return Ok(());
        }
        emit_missing(&mut local, entity, owner, target, role);
        if let Some(finding) = local.pop() {
            on_finding(Some(target.to_owned()), finding);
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
    targets: &ReferenceTargets<'_>,
    role: RoleFn<T>,
    (seen, owned): (&mut SeenPairs, &mut OwnerFindings),
    findings: &mut Vec<Finding>,
) -> Result<(), cadmpeg_core::CodecError> {
    for entity in entities {
        check_entity(
            ctx,
            entity,
            (targets.design, targets.resolved),
            targets.index,
            role,
            seen,
            |target, finding| {
                if role.is_none() {
                    if let (Some(target), Some(owner)) = (&target, &finding.entity) {
                        if owned.names(findings, owner, target, is_non_topology_referential_finding)
                        {
                            return;
                        }
                    }
                }
                findings.push(finding);
            },
        )?;
    }
    Ok(())
}

fn check_arena<T: EntitySchema + Sync>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    entities: &[T],
    targets: &ReferenceTargets<'_>,
    role: RoleFn<T>,
    state: (&mut SeenPairs, &mut OwnerFindings),
    findings: &mut Vec<Finding>,
) -> Result<(), cadmpeg_core::CodecError> {
    check_arena_threshold(
        ctx,
        entities,
        targets,
        role,
        state,
        findings,
        (PARALLEL_ARENA_RECORDS, PARALLEL_CHUNK_RECORDS),
    )
}

fn check_arena_threshold<T: EntitySchema + Sync>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    entities: &[T],
    targets: &ReferenceTargets<'_>,
    role: RoleFn<T>,
    (seen, owned): (&mut SeenPairs, &mut OwnerFindings),
    findings: &mut Vec<Finding>,
    (parallel_threshold, chunk_records): (usize, usize),
) -> Result<(), cadmpeg_core::CodecError> {
    let workers = cadmpeg_core::parallelism();
    let Some(par_index) = targets
        .sync_index
        .filter(|_| entities.len() >= parallel_threshold && workers >= 2)
    else {
        return check_entity_slice(ctx, entities, targets, role, (seen, owned), findings);
    };
    let chunk_size = chunk_records.max(1);
    let chunks: Vec<&[T]> = entities.chunks(chunk_size).collect();
    if chunks.len() < 2 {
        return check_entity_slice(ctx, entities, targets, role, (seen, owned), findings);
    }
    let design = targets.design;
    let resolved = targets.resolved;
    let checked = ctx.fork_prefix(workers, &chunks, |fork_ctx, &chunk| {
        let mut local_seen = SeenPairs::default();
        let mut chunk_entries: Vec<(Option<String>, Finding)> = Vec::new();
        for entity in chunk {
            if check_entity(
                fork_ctx,
                entity,
                (design, resolved),
                par_index,
                role,
                &mut local_seen,
                |target, finding| chunk_entries.push((target, finding)),
            )
            .is_err()
            {
                return None;
            }
        }
        Some(chunk_entries)
    });
    let committed = checked.len();
    for (target, finding) in checked.into_iter().flatten() {
        if let (Some(target), Some(owner)) = (target, &finding.entity) {
            if role.is_none()
                && owned.names(
                    findings,
                    owner,
                    &target,
                    is_non_topology_referential_finding,
                )
            {
                continue;
            }
            if !seen.insert((owner.clone(), target)) {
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
            role,
            (seen, owned),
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
                finding.rule.as_str() == "topology.references-missing"
                    && finding.entity.as_deref() == Some(owner)
                    && finding.message == format!("references missing shell `{missing}`")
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
        use super::{check_arena_threshold, role_of_vertex, ReferenceTargets, SeenPairs};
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
            let mut seen_s = SeenPairs::default();
            let mut owned_s = crate::validate::OwnerFindings::default();
            let mut findings_s = Vec::new();
            let res_s = check_arena_threshold(
                &ctx_s,
                &vertices,
                &targets_s,
                Some(role_of_vertex),
                (&mut seen_s, &mut owned_s),
                &mut findings_s,
                (usize::MAX, 32),
            );

            let arena_p = DecodeArena::new();
            let (ctx_p, _) = DecodeContext::from_root_bytes(&[], &arena_p, &policy).unwrap();
            let mut seen_p = SeenPairs::default();
            let mut owned_p = crate::validate::OwnerFindings::default();
            let mut findings_p = Vec::new();
            let res_p = check_arena_threshold(
                &ctx_p,
                &vertices,
                &targets_p,
                Some(role_of_vertex),
                (&mut seen_p, &mut owned_p),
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
        use super::{check_arena_threshold, role_of_shell, ReferenceTargets, SeenPairs};
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        use cadmpeg_ir::ids::EdgeId;
        use std::collections::{HashMap, HashSet};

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
        let identities = cadmpeg_ir::index::identities::BorrowedIdentities::build(|add| {
            for id in index.identities(cadmpeg_ir::index::StandardIndex) {
                add(id, ());
            }
        });
        let design = HashSet::default();
        let resolved = HashMap::default();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let mut findings_s = Vec::new();
        let mut findings_p = Vec::new();
        check_arena_threshold(
            &ctx,
            &ir.geometry.shells,
            &ReferenceTargets {
                design: &design,
                resolved: &resolved,
                index: &identities,
                sync_index: None,
            },
            Some(role_of_shell),
            (
                &mut SeenPairs::default(),
                &mut crate::validate::OwnerFindings::default(),
            ),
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
                index: &identities,
                sync_index: Some(&identities),
            },
            Some(role_of_shell),
            (
                &mut SeenPairs::default(),
                &mut crate::validate::OwnerFindings::default(),
            ),
            &mut findings_p,
            (1, 1),
        )
        .unwrap();
        assert_eq!(findings_s.len(), 1, "{findings_s:#?}");
        assert_eq!(findings_s, findings_p);
        assert_eq!(findings_s[0].rule.as_str(), "topology.references-missing");
    }
}
