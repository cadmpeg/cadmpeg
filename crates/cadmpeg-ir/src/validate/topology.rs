// SPDX-License-Identifier: Apache-2.0
//! Focused validation checks for topology.

use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use crate::document::CadIr;
use crate::geometry::procedural_curves::ProceduralCurveDefinition;
use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use crate::geometry::{CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
use crate::report::{
    check::{Check, Finding},
    Severity,
};
mod composite;
pub(super) mod graphs;
pub(super) mod nested;
pub(super) mod procedural_owners;

use crate::index::ModelIndex;

const REF_PARALLEL_THRESHOLD: usize = 8192;

fn run_ref_chunks(
    total: usize,
    workers: usize,
    f: impl Fn(usize, usize, &mut Vec<Finding>) + Sync,
    findings: &mut Vec<Finding>,
) {
    if total < REF_PARALLEL_THRESHOLD || workers <= 1 {
        f(0, total, findings);
        return;
    }
    let chunk_size = (total / (workers * 2)).max(2048);
    let chunk_count = total.div_ceil(chunk_size);
    let next = AtomicUsize::new(0);
    let slots: Mutex<Vec<Option<Vec<Finding>>>> =
        Mutex::new((0..chunk_count).map(|_| None).collect());
    let helper = || loop {
        let idx = next.fetch_add(1, Ordering::Relaxed);
        if idx >= chunk_count {
            break;
        }
        let start = idx * chunk_size;
        let end = (start + chunk_size).min(total);
        let mut local = Vec::new();
        f(start, end, &mut local);
        slots
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)[idx] = Some(local);
    };
    cadmpeg_core::parallelism::join_pool(workers.min(chunk_count) - 1, &helper, helper);
    for mut chunk in slots
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .into_iter()
        .flatten()
    {
        findings.append(&mut chunk);
    }
}

fn ref_error(
    findings: &mut Vec<Finding>,
    owner: &str,
    target_kind: impl fmt::Display,
    target: &str,
) {
    super::record_finding(
        findings,
        Check::ReferentialIntegrity,
        Severity::Error,
        Some(owner),
        crate::rule!(
            "topology.references-missing",
            "references missing {target_kind} `{target}`"
        ),
    );
}

fn check_law_curves<R, V, P>(
    ctx: &DecodeContext<'_>,
    expression: &crate::geometry::laws::LawExpression<R, V, P>,
    ids: &ModelIndex<'_>,
    procedural: &crate::geometry::ProceduralSurface,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    let _depth = ctx.enter_nested("law reference depth")?;
    match expression {
        crate::geometry::laws::LawExpression::Edge { curve, .. } => {
            if ids
                .curves(curve.id.as_str(), crate::index::StandardIndex)
                .is_none()
            {
                ref_error(findings, procedural.id.as_str(), "curve", curve.id.as_str());
            }
        }
        crate::geometry::laws::LawExpression::Algebraic { operands, .. } => {
            for operand in operands {
                check_law_curves(ctx, operand, ids, procedural, findings)?;
            }
        }
        _ => {}
    }

    Ok(())
}

pub(super) fn check_tolerances(ir: &CadIr, findings: &mut Vec<Finding>) {
    if ir.tolerances.linear.get() > 1.0e6 || ir.tolerances.angular.get() > std::f64::consts::TAU {
        super::record_finding(
            findings,
            Check::Tolerances,
            Severity::Warning,
            None,
            crate::rule!(
                "topology.document-tolerance-outside-sane-canonical-range",
                "document tolerance is outside a sane canonical range"
            ),
        );
    }
}

/// In a Catmull–Clark cage every face side holds one edge use, and the edges
/// that state a knot interval state one value.
pub(super) fn check_subdivision_schemes(
    geometry: &crate::document::Topology,
    findings: &mut Vec<Finding>,
) {
    for surface in &geometry.subds {
        if surface.scheme != crate::subd::SubdScheme::CatmullClark {
            continue;
        }
        if surface
            .cage
            .faces()
            .iter()
            .any(|face| face.sides().iter().any(|side| side.edges.len() != 1))
        {
            super::record_finding(
                findings,
                Check::GeometricConsistency,
                Severity::Error,
                Some(surface.id.as_str()),
                crate::rule!(
                    "topology.catmull-clark-face-side-holds-more",
                    "Catmull-Clark face side holds more than one edge"
                ),
            );
        }
        let mut intervals = surface
            .cage
            .edges()
            .iter()
            .filter_map(crate::subd::SubdEdge::knot_interval);
        if let Some(first) = intervals.next() {
            if intervals.any(|interval| interval != first) {
                super::record_finding(
                    findings,
                    Check::GeometricConsistency,
                    Severity::Error,
                    Some(surface.id.as_str()),
                    crate::rule!(
                        "topology.catmull-clark-cage-edges-state-different",
                        "Catmull-Clark cage edges state different knot intervals"
                    ),
                );
            }
        }
    }
}

pub(super) fn check_topology_tolerances(ir: &CadIr, findings: &mut Vec<Finding>) {
    for (id, tolerance) in ir
        .geometry
        .vertices
        .iter()
        .map(|entity| (entity.id.as_str(), entity.tolerance))
        .chain(
            ir.geometry
                .edges
                .iter()
                .map(|entity| (entity.id.as_str(), entity.tolerance)),
        )
        .chain(
            ir.geometry
                .faces
                .iter()
                .map(|entity| (entity.id.as_str(), entity.tolerance)),
        )
    {
        if tolerance.is_some_and(|value| value.get() > 1.0e6) {
            super::record_finding(
                findings,
                Check::Tolerances,
                Severity::Warning,
                Some(id),
                crate::rule!(
                    "topology.topology-tolerance-outside-sane-canonical-range",
                    "topology tolerance is outside a sane canonical range"
                ),
            );
        }
    }
}

pub(super) fn check_references(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    ids: &ModelIndex<'_>,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    let doc_records = std::sync::OnceLock::new();
    check_references_with(ctx, ir, ids, &doc_records, findings)
}

pub(super) fn check_references_with<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    ids: &ModelIndex<'_>,
    doc_records: &std::sync::OnceLock<crate::document::design_records::DesignRecords<'ir>>,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    for l in &ir.geometry.regions {
        if ids
            .bodies(l.body.as_str(), crate::index::StandardIndex)
            .is_none()
        {
            ref_error(findings, l.id.as_str(), "body", l.body.as_str());
        }
        for s in l.stated_shells() {
            if ids
                .shells(s.as_str(), crate::index::StandardIndex)
                .is_none()
            {
                ref_error(findings, l.id.as_str(), "shell", s.as_str());
            }
        }
    }
    for s in &ir.geometry.shells {
        if ids
            .regions(s.region.as_str(), crate::index::StandardIndex)
            .is_none()
        {
            ref_error(findings, s.id.as_str(), "region", s.region.as_str());
        }
        for e in s.wire_edges() {
            if ids.edges(e.as_str(), crate::index::StandardIndex).is_none() {
                ref_error(findings, s.id.as_str(), "wire edge", e.as_str());
            }
        }
        for v in s.free_vertices() {
            if ids
                .vertices(v.as_str(), crate::index::StandardIndex)
                .is_none()
            {
                ref_error(findings, s.id.as_str(), "free vertex", v.as_str());
            }
        }
        for c in s.subds() {
            if ids.subds(c.as_str(), crate::index::StandardIndex).is_none() {
                ref_error(findings, s.id.as_str(), "subdivision cage", c.as_str());
            }
        }
    }
    let workers = cadmpeg_core::parallelism();
    run_ref_chunks(
        ir.geometry.faces.len(),
        workers,
        |start, end, out| {
            for f in &ir.geometry.faces[start..end] {
                if ids
                    .shells(f.shell.as_str(), crate::index::StandardIndex)
                    .is_none()
                {
                    ref_error(out, f.id.as_str(), "shell", f.shell.as_str());
                }
                if ids
                    .surfaces(f.surface.as_str(), crate::index::StandardIndex)
                    .is_none()
                {
                    ref_error(out, f.id.as_str(), "surface", f.surface.as_str());
                }
                for lp in f.loops.stated() {
                    if ids
                        .loops(lp.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(out, f.id.as_str(), "loop", lp.as_str());
                    }
                }
            }
        },
        findings,
    );
    run_ref_chunks(
        ir.geometry.loops.len(),
        workers,
        |start, end, out| {
            for lp in &ir.geometry.loops[start..end] {
                if ids
                    .faces(lp.face.as_str(), crate::index::StandardIndex)
                    .is_none()
                {
                    ref_error(out, lp.id.as_str(), "face", lp.face.as_str());
                }
                match &lp.boundary {
                    crate::topology::LoopBoundary::Vertex { vertex, pcurves } => {
                        if ids
                            .vertices(vertex.as_str(), crate::index::StandardIndex)
                            .is_none()
                        {
                            ref_error(out, lp.id.as_str(), "vertex", vertex.as_str());
                        }
                        for pcurve in pcurves {
                            if ids
                                .pcurves(pcurve.pcurve.as_str(), crate::index::StandardIndex)
                                .is_none()
                            {
                                ref_error(
                                    out,
                                    lp.id.as_str(),
                                    "pcurve(vertex use)",
                                    pcurve.pcurve.as_str(),
                                );
                            }
                        }
                    }
                    crate::topology::LoopBoundary::Ring(ring) => {
                        for ce in ring.coedges() {
                            if ids
                                .coedges(ce.as_str(), crate::index::StandardIndex)
                                .is_none()
                            {
                                ref_error(out, lp.id.as_str(), "coedge", ce.as_str());
                            }
                        }
                        for use_ in ring.vertex_uses() {
                            if ids
                                .vertices(use_.vertex.as_str(), crate::index::StandardIndex)
                                .is_none()
                            {
                                ref_error(out, lp.id.as_str(), "vertex", use_.vertex.as_str());
                            }
                            let after = &use_.after;
                            if ids
                                .coedges(after.as_str(), crate::index::StandardIndex)
                                .is_none()
                            {
                                ref_error(
                                    out,
                                    lp.id.as_str(),
                                    "coedge(vertex-use after)",
                                    after.as_str(),
                                );
                            }
                            for pcurve in &use_.pcurves {
                                if ids
                                    .pcurves(pcurve.pcurve.as_str(), crate::index::StandardIndex)
                                    .is_none()
                                {
                                    ref_error(
                                        out,
                                        lp.id.as_str(),
                                        "pcurve(vertex use)",
                                        pcurve.pcurve.as_str(),
                                    );
                                }
                            }
                        }
                    }
                }
            }
        },
        findings,
    );
    run_ref_chunks(
        ir.geometry.coedges.len(),
        workers,
        |start, end, out| {
            for ce in &ir.geometry.coedges[start..end] {
                if ids
                    .loops(ce.owner_loop.as_str(), crate::index::StandardIndex)
                    .is_none()
                {
                    ref_error(out, ce.id.as_str(), "loop", ce.owner_loop.as_str());
                }
                if ids
                    .edges(ce.edge.as_str(), crate::index::StandardIndex)
                    .is_none()
                {
                    ref_error(out, ce.id.as_str(), "edge", ce.edge.as_str());
                }
                if ids
                    .coedges(ce.radial_next.as_str(), crate::index::StandardIndex)
                    .is_none()
                {
                    ref_error(
                        out,
                        ce.id.as_str(),
                        "coedge(radial_next)",
                        ce.radial_next.as_str(),
                    );
                }
                for use_ in &ce.pcurves {
                    if ids
                        .pcurves(use_.pcurve.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(out, ce.id.as_str(), "pcurve", use_.pcurve.as_str());
                    }
                }
                if let Some(curve) = &ce.use_curve {
                    if ids
                        .curves(curve.curve.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(
                            out,
                            ce.id.as_str(),
                            "coedge use curve",
                            curve.curve.as_str(),
                        );
                    }
                }
            }
        },
        findings,
    );
    run_ref_chunks(
        ir.geometry.edges.len(),
        workers,
        |start, end, out| {
            for e in &ir.geometry.edges[start..end] {
                if let Some(c) = e.curve() {
                    if ids
                        .curves(c.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(out, e.id.as_str(), "curve", c.as_str());
                    }
                }
                if let Some(ends) = &e.ends {
                    for (role, vertex) in
                        [("vertex(start)", &ends.start), ("vertex(end)", &ends.end)]
                    {
                        if ids
                            .vertices(vertex.as_str(), crate::index::StandardIndex)
                            .is_none()
                        {
                            ref_error(out, e.id.as_str(), role, vertex.as_str());
                        }
                    }
                }
            }
        },
        findings,
    );
    run_ref_chunks(
        ir.geometry.vertices.len(),
        workers,
        |start, end, out| {
            for v in &ir.geometry.vertices[start..end] {
                if ids
                    .points(v.point.as_str(), crate::index::StandardIndex)
                    .is_none()
                {
                    ref_error(out, v.id.as_str(), "point", v.point.as_str());
                }
            }
        },
        findings,
    );
    for binding in &ir.model.appearance_bindings {
        use crate::appearance::AppearanceTarget;

        let owner = || format!("appearance-binding:{}", binding.appearance.as_str());
        if ids
            .appearances(binding.appearance.as_str(), crate::index::StandardIndex)
            .is_none()
        {
            ref_error(
                findings,
                &owner(),
                "appearance",
                binding.appearance.as_str(),
            );
        }
        // A target that names a state resolves in that state's records, which
        // the typed-reference check resolves.
        if binding.target.state.is_some() {
            continue;
        }
        match &binding.target.entity {
            AppearanceTarget::Body(body)
                if ids
                    .bodies(body.as_str(), crate::index::StandardIndex)
                    .is_none() =>
            {
                ref_error(findings, &owner(), "body", body.as_str());
            }
            AppearanceTarget::Face(face)
                if ids
                    .faces(face.as_str(), crate::index::StandardIndex)
                    .is_none() =>
            {
                ref_error(findings, &owner(), "face", face.as_str());
            }
            AppearanceTarget::Edge(edge)
                if ids
                    .edges(edge.as_str(), crate::index::StandardIndex)
                    .is_none() =>
            {
                ref_error(findings, &owner(), "edge", edge.as_str());
            }
            AppearanceTarget::Vertex(vertex)
                if ids
                    .vertices(vertex.as_str(), crate::index::StandardIndex)
                    .is_none() =>
            {
                ref_error(findings, &owner(), "vertex", vertex.as_str());
            }
            AppearanceTarget::Surface(surface)
                if ids
                    .surfaces(surface.as_str(), crate::index::StandardIndex)
                    .is_none() =>
            {
                ref_error(findings, &owner(), "surface", surface.as_str());
            }
            AppearanceTarget::Curve(curve)
                if ids
                    .curves(curve.as_str(), crate::index::StandardIndex)
                    .is_none() =>
            {
                ref_error(findings, &owner(), "curve", curve.as_str());
            }
            AppearanceTarget::Point(point)
                if ids
                    .points(point.as_str(), crate::index::StandardIndex)
                    .is_none() =>
            {
                ref_error(findings, &owner(), "point", point.as_str());
            }
            AppearanceTarget::Tessellation(tessellation)
                if ids
                    .tessellations(tessellation.as_str(), crate::index::StandardIndex)
                    .is_none() =>
            {
                ref_error(findings, &owner(), "tessellation", tessellation.as_str());
            }
            AppearanceTarget::TriangleGroup {
                tessellation,
                group,
            } => match ids.tessellations(tessellation.as_str(), crate::index::StandardIndex) {
                None => ref_error(findings, &owner(), "tessellation", tessellation.as_str()),
                Some(mesh)
                    if !mesh
                        .triangle_groups()
                        .iter()
                        .any(|candidate| candidate.source_id.as_deref() == Some(group)) =>
                {
                    ref_error(findings, &owner(), "triangle group", group);
                }
                Some(_) => {}
            },
            _ => {}
        }
    }
    if !ir.model.attributes.is_empty() {
        let records =
            doc_records.get_or_init(|| crate::document::design_records::DesignRecords::of(ir));
        for attribute in &ir.model.attributes {
            use crate::attributes::{AttributeTarget, AttributeValue};

            let owner = attribute.id.as_str();
            for value in attribute.values.iter().flatten() {
                if let AttributeValue::Parameter(id) = value {
                    if !records.holds_parameter(id) {
                        ref_error(findings, owner, "parameter", id.as_str());
                    }
                }
            }
            if attribute.target.state.is_some() {
                continue;
            }
            match &attribute.target.entity {
                AttributeTarget::Document => {}
                AttributeTarget::Configuration(id) if !records.holds_configuration(id) => {
                    ref_error(findings, owner, "configuration", id.as_str());
                }
                AttributeTarget::Body(id)
                    if ids
                        .bodies(id.as_str(), crate::index::StandardIndex)
                        .is_none() =>
                {
                    ref_error(findings, owner, "body", id.as_str());
                }
                AttributeTarget::Face(id)
                    if ids
                        .faces(id.as_str(), crate::index::StandardIndex)
                        .is_none() =>
                {
                    ref_error(findings, owner, "face", id.as_str());
                }
                AttributeTarget::Coedge(id)
                    if ids
                        .coedges(id.as_str(), crate::index::StandardIndex)
                        .is_none() =>
                {
                    ref_error(findings, owner, "coedge", id.as_str());
                }
                AttributeTarget::Edge(id)
                    if ids
                        .edges(id.as_str(), crate::index::StandardIndex)
                        .is_none() =>
                {
                    ref_error(findings, owner, "edge", id.as_str());
                }
                AttributeTarget::Vertex(id)
                    if ids
                        .vertices(id.as_str(), crate::index::StandardIndex)
                        .is_none() =>
                {
                    ref_error(findings, owner, "vertex", id.as_str());
                }
                _ => {}
            }
        }
    }
    for s in &ir.geometry.surfaces {
        match &s.geometry {
            SurfaceGeometry::Procedural { construction, .. } => {
                if ids
                    .procedural_surfaces(construction.as_str(), crate::index::StandardIndex)
                    .is_none()
                {
                    ref_error(
                        findings,
                        s.id.as_str(),
                        "procedural surface construction",
                        construction.as_str(),
                    );
                }
            }
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: Some(u) })
                if !ids.contains(u.as_str(), crate::index::StandardIndex) =>
            {
                ref_error(findings, s.id.as_str(), "unknown record", u.as_str());
            }
            SurfaceGeometry::Solved(_) => {}
        }
    }
    for curve in &ir.geometry.curves {
        match &curve.geometry {
            CurveGeometry::Procedural { construction, .. } => {
                if ids
                    .procedural_curves(construction.as_str(), crate::index::StandardIndex)
                    .is_none()
                {
                    ref_error(
                        findings,
                        curve.id.as_str(),
                        "procedural curve construction",
                        construction.as_str(),
                    );
                }
            }
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown {
                record: Some(unknown),
            }) => {
                if !ids.contains(unknown.as_str(), crate::index::StandardIndex) {
                    ref_error(
                        findings,
                        curve.id.as_str(),
                        "unknown record",
                        unknown.as_str(),
                    );
                }
            }
            CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. }) => {
                for segment in segments {
                    if ids
                        .curves(segment.curve.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(findings, curve.id.as_str(), "curve", segment.curve.as_str());
                    }
                }
            }
            CurveGeometry::Solved(_) => {}
        }
    }
    composite::check(ctx, ir, findings)?;
    for procedural in &ir.geometry.procedural_surfaces {
        match procedural.definition() {
            ProceduralSurfaceDefinition::Exact(..) => {}
            ProceduralSurfaceDefinition::Compound(definition_payload) => {
                let components = definition_payload.components();

                for component in components {
                    if ids
                        .surfaces(component.component.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(
                            findings,
                            procedural.id.as_str(),
                            "surface",
                            component.component.as_str(),
                        );
                    }
                }
            }
            ProceduralSurfaceDefinition::SubSurface(definition_payload) => {
                let support = definition_payload.support();
                {
                    if ids
                        .surfaces(support.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(
                            findings,
                            procedural.id.as_str(),
                            "surface",
                            support.as_str(),
                        );
                    }
                }
            }
            ProceduralSurfaceDefinition::Replica {
                source: support, ..
            } => {
                if ids
                    .surfaces(support.as_str(), crate::index::StandardIndex)
                    .is_none()
                {
                    ref_error(
                        findings,
                        procedural.id.as_str(),
                        "surface",
                        support.as_str(),
                    );
                }
            }
            ProceduralSurfaceDefinition::Taper(definition_payload) => {
                let support = definition_payload.support();
                let reference = definition_payload.reference();
                {
                    if ids
                        .surfaces(support.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(
                            findings,
                            procedural.id.as_str(),
                            "surface",
                            support.as_str(),
                        );
                    }
                    if ids
                        .curves(reference.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(
                            findings,
                            procedural.id.as_str(),
                            "curve",
                            reference.as_str(),
                        );
                    }
                }
            }
            ProceduralSurfaceDefinition::Loft(definition_payload) => {
                let sections = definition_payload.sections();

                for entry in sections.iter().flat_map(|section| &section.entries) {
                    for curve in entry
                        .path
                        .path
                        .iter()
                        .map(|curve| &curve.id)
                        .chain(entry.path.auxiliaries.iter())
                        .chain(entry.profile.iter().map(|member| &member.profile.id))
                    {
                        if ids
                            .curves(curve.as_str(), crate::index::StandardIndex)
                            .is_none()
                        {
                            ref_error(findings, procedural.id.as_str(), "curve", curve.as_str());
                        }
                    }
                    for member in &entry.profile {
                        if let Some(surface) = member.form.surface() {
                            if ids
                                .surfaces(surface.as_str(), crate::index::StandardIndex)
                                .is_none()
                            {
                                ref_error(
                                    findings,
                                    procedural.id.as_str(),
                                    "surface",
                                    surface.as_str(),
                                );
                            }
                        }
                    }
                }
            }
            ProceduralSurfaceDefinition::CompoundLoft(definition_payload) => {
                let construction = definition_payload.construction();

                let check_curve = |curve: &crate::ids::CurveId, findings: &mut Vec<Finding>| {
                    if ids
                        .curves(curve.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(findings, procedural.id.as_str(), "curve", curve.as_str());
                    }
                };
                let mut scales = (construction.scales.as_slice().iter()).collect::<Vec<_>>();
                match &construction.tail {
                    crate::geometry::lofts::CompoundLoftTail::Six { scale, curve, .. } => {
                        scales.push(scale.as_ref());
                        check_curve(curve, findings);
                    }
                    crate::geometry::lofts::CompoundLoftTail::Seven {
                        first_scale,
                        second_scale,
                        ..
                    } => {
                        scales.extend(first_scale.iter().map(Box::as_ref));
                        scales.push(second_scale.as_ref());
                    }
                    crate::geometry::lofts::CompoundLoftTail::Zero { direction, .. } => {
                        if let crate::geometry::lofts::CompoundLoftDirection::Curve {
                            curve, ..
                        } = direction
                        {
                            check_curve(curve, findings);
                        }
                    }
                }
                for scale in scales {
                    check_curve(&scale.path, findings);
                    for curve in &scale.auxiliaries {
                        check_curve(curve, findings);
                    }
                    for member in &scale.members {
                        check_curve(&member.curve, findings);
                        let surface = &member.data.surface;
                        if ids
                            .surfaces(surface.as_str(), crate::index::StandardIndex)
                            .is_none()
                        {
                            ref_error(
                                findings,
                                procedural.id.as_str(),
                                "surface",
                                surface.as_str(),
                            );
                        }
                    }
                }
            }
            ProceduralSurfaceDefinition::ScaledCompoundLoft(definition_payload) => {
                let construction = definition_payload.construction();

                let check_curve = |curve: &crate::ids::CurveId, findings: &mut Vec<Finding>| {
                    if ids
                        .curves(curve.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(findings, procedural.id.as_str(), "curve", curve.as_str());
                    }
                };
                let mut scales = (construction.scales.as_slice().iter()).collect::<Vec<_>>();
                match &construction.branch {
                    crate::geometry::lofts::ScaledCompoundLoftBranch::ExtendedVector {
                        first_scale,
                        second_scale,
                        ..
                    } => {
                        scales.extend(first_scale.iter().map(Box::as_ref));
                        scales.push(second_scale.as_ref());
                    }
                    crate::geometry::lofts::ScaledCompoundLoftBranch::ExtendedCurve {
                        scale,
                        curve,
                        ..
                    } => {
                        scales.extend(scale.iter().map(Box::as_ref));
                        check_curve(curve, findings);
                    }
                    crate::geometry::lofts::ScaledCompoundLoftBranch::Direct {
                        direction, ..
                    } => {
                        if let crate::geometry::lofts::CompoundLoftDirection::Curve {
                            curve, ..
                        } = direction
                        {
                            check_curve(curve, findings);
                        }
                    }
                }
                check_curve(&construction.tail_curve, findings);
                for scale in scales {
                    check_curve(&scale.path, findings);
                    for curve in &scale.auxiliaries {
                        check_curve(curve, findings);
                    }
                    for member in &scale.members {
                        check_curve(&member.curve, findings);
                        let surface = &member.data.surface;
                        if ids
                            .surfaces(surface.as_str(), crate::index::StandardIndex)
                            .is_none()
                        {
                            ref_error(
                                findings,
                                procedural.id.as_str(),
                                "surface",
                                surface.as_str(),
                            );
                        }
                    }
                }
            }
            ProceduralSurfaceDefinition::Skin(definition_payload) => {
                let construction = definition_payload.construction();
                let check_curve = |curve: &crate::ids::CurveId, findings: &mut Vec<Finding>| {
                    if ids
                        .curves(curve.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(findings, procedural.id.as_str(), "curve", curve.as_str());
                    }
                };
                match &construction.layout {
                    crate::geometry::skin_surfaces::SkinSurfaceLayout::Profiles {
                        profiles,
                        path,
                        ..
                    } => {
                        check_curve(path, findings);
                        for profile in profiles {
                            check_curve(&profile.curve, findings);
                            let surface = &profile.data.surface;
                            if ids
                                .surfaces(surface.as_str(), crate::index::StandardIndex)
                                .is_none()
                            {
                                ref_error(
                                    findings,
                                    procedural.id.as_str(),
                                    "surface",
                                    surface.as_str(),
                                );
                            }
                        }
                    }
                    crate::geometry::skin_surfaces::SkinSurfaceLayout::Compact {
                        curve,
                        secondary_curve,
                        ..
                    } => {
                        check_curve(curve, findings);
                        check_curve(secondary_curve, findings);
                    }
                }
                check_curve(&construction.parameter_curve, findings);
                for variable in construction.formula.variables() {
                    check_law_curves(ctx, variable, ids, procedural, findings)?;
                }
            }
            ProceduralSurfaceDefinition::Law(definition_payload) => {
                let construction = definition_payload.construction();
                for formula in
                    std::iter::once(&construction.primary).chain(&construction.additional)
                {
                    for variable in formula.variables() {
                        check_law_curves(ctx, variable, ids, procedural, findings)?;
                    }
                }
            }
            ProceduralSurfaceDefinition::Net(definition_payload) => {
                let construction = definition_payload.construction();

                for entry in construction
                    .sections
                    .iter()
                    .flat_map(|section| &section.entries)
                {
                    for curve in entry
                        .path
                        .path
                        .iter()
                        .map(|curve| &curve.id)
                        .chain(entry.path.auxiliaries.iter())
                        .chain(entry.profile.iter().map(|member| &member.profile.id))
                    {
                        if ids
                            .curves(curve.as_str(), crate::index::StandardIndex)
                            .is_none()
                        {
                            ref_error(findings, procedural.id.as_str(), "curve", curve.as_str());
                        }
                    }
                    for member in &entry.profile {
                        if let Some(surface) = member.form.surface() {
                            if ids
                                .surfaces(surface.as_str(), crate::index::StandardIndex)
                                .is_none()
                            {
                                ref_error(
                                    findings,
                                    procedural.id.as_str(),
                                    "surface",
                                    surface.as_str(),
                                );
                            }
                        }
                    }
                }
                for formula in construction.formulas.iter() {
                    for variable in formula.variables() {
                        check_law_curves(ctx, variable, ids, procedural, findings)?;
                    }
                }
            }
            ProceduralSurfaceDefinition::G2Blend(definition_payload) => {
                let construction = definition_payload.construction();

                for surface in [&construction.first.surface, &construction.second.surface]
                    .into_iter()
                    .chain(std::iter::once(&construction.second_exact_surface))
                {
                    if ids
                        .surfaces(surface.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(
                            findings,
                            procedural.id.as_str(),
                            "surface",
                            surface.as_str(),
                        );
                    }
                }
                if let crate::geometry::blends::G2BlendFirstShape::Full {
                    support: Some(support),
                } = &construction.first_shape
                {
                    if ids
                        .surfaces(support.surface.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(
                            findings,
                            procedural.id.as_str(),
                            "surface",
                            support.surface.as_str(),
                        );
                    }
                }
                for curve in [
                    &construction.first.curve,
                    &construction.second.curve,
                    &construction.center_curve,
                ] {
                    if ids
                        .curves(curve.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(findings, procedural.id.as_str(), "curve", curve.as_str());
                    }
                }
            }
            ProceduralSurfaceDefinition::VariableBlend(definition_payload) => {
                let construction = definition_payload.construction();

                for side in &construction.sides {
                    if let Some(surface) = &side.surface {
                        if ids
                            .surfaces(surface.surface.as_str(), crate::index::StandardIndex)
                            .is_none()
                        {
                            ref_error(
                                findings,
                                procedural.id.as_str(),
                                "surface",
                                surface.surface.as_str(),
                            );
                        }
                    }
                    if let Some(curve) = &side.curve {
                        if ids
                            .curves(curve.curve.as_str(), crate::index::StandardIndex)
                            .is_none()
                        {
                            ref_error(
                                findings,
                                procedural.id.as_str(),
                                "curve",
                                curve.curve.as_str(),
                            );
                        }
                    }
                }
                for curve in [
                    Some(&construction.slice),
                    construction
                        .secondary_curve
                        .as_ref()
                        .map(|curve| &curve.curve),
                    construction.post_curve.as_ref(),
                ]
                .into_iter()
                .flatten()
                {
                    if ids
                        .curves(curve.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(findings, procedural.id.as_str(), "curve", curve.as_str());
                    }
                }
            }
            ProceduralSurfaceDefinition::RevisionCompoundLoft { construction } => {
                for member in construction.base_profile().iter().chain(
                    construction
                        .entries()
                        .iter()
                        .flat_map(|entry| &entry.profile),
                ) {
                    if ids
                        .curves(member.profile.id.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(
                            findings,
                            procedural.id.as_str(),
                            "curve",
                            member.profile.id.as_str(),
                        );
                    }
                    if let Some(surface) = member.form.surface() {
                        if ids
                            .surfaces(surface.as_str(), crate::index::StandardIndex)
                            .is_none()
                        {
                            ref_error(
                                findings,
                                procedural.id.as_str(),
                                "surface",
                                surface.as_str(),
                            );
                        }
                    }
                }

                for curve in std::iter::once(construction.base_path())
                    .chain(construction.entries().iter().map(|entry| &entry.path))
                    .flat_map(|path| {
                        path.path
                            .iter()
                            .map(|curve| &curve.id)
                            .chain(path.auxiliaries.iter())
                    })
                    .chain(match construction.direction() {
                        crate::geometry::lofts::CompoundLoftDirection::Vector { .. } => None,
                        crate::geometry::lofts::CompoundLoftDirection::Curve { curve, .. } => {
                            Some(curve)
                        }
                    })
                    .chain(construction.tail().curve())
                {
                    if ids
                        .curves(curve.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(findings, procedural.id.as_str(), "curve", curve.as_str());
                    }
                }
            }
            ProceduralSurfaceDefinition::RevisionG2Blend { construction } => {
                for side in construction.sides() {
                    if let Some(surface) = &side.surface {
                        if ids
                            .surfaces(surface.surface.as_str(), crate::index::StandardIndex)
                            .is_none()
                        {
                            ref_error(
                                findings,
                                procedural.id.as_str(),
                                "surface",
                                surface.surface.as_str(),
                            );
                        }
                    }
                    if let Some(curve) = &side.curve {
                        if ids
                            .curves(curve.curve.as_str(), crate::index::StandardIndex)
                            .is_none()
                        {
                            ref_error(
                                findings,
                                procedural.id.as_str(),
                                "curve",
                                curve.curve.as_str(),
                            );
                        }
                    }
                }
                if ids
                    .curves(construction.center().as_str(), crate::index::StandardIndex)
                    .is_none()
                {
                    ref_error(
                        findings,
                        procedural.id.as_str(),
                        "curve",
                        construction.center().as_str(),
                    );
                }
            }
            ProceduralSurfaceDefinition::VertexBlend(definition_payload) => {
                let construction = definition_payload.construction();

                for boundary in &construction.boundaries {
                    match &boundary.geometry {
                        crate::geometry::blends::VertexBlendBoundaryGeometry::Circle {
                            curve,
                            ..
                        }
                        | crate::geometry::blends::VertexBlendBoundaryGeometry::Plane {
                            curve,
                            ..
                        } => {
                            if ids
                                .curves(curve.as_str(), crate::index::StandardIndex)
                                .is_none()
                            {
                                ref_error(
                                    findings,
                                    procedural.id.as_str(),
                                    "curve",
                                    curve.as_str(),
                                );
                            }
                        }
                        crate::geometry::blends::VertexBlendBoundaryGeometry::Pcurve {
                            surface,
                            ..
                        } => {
                            if ids
                                .surfaces(surface.as_str(), crate::index::StandardIndex)
                                .is_none()
                            {
                                ref_error(
                                    findings,
                                    procedural.id.as_str(),
                                    "surface",
                                    surface.as_str(),
                                );
                            }
                        }
                        crate::geometry::blends::VertexBlendBoundaryGeometry::Degenerate {
                            ..
                        } => {}
                    }
                }
            }
            ProceduralSurfaceDefinition::Extrusion(definition_payload) => {
                let directrix = definition_payload.directrix();
                {
                    if ids
                        .curves(directrix.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(
                            findings,
                            procedural.id.as_str(),
                            "curve",
                            directrix.as_str(),
                        );
                    }
                }
            }
            ProceduralSurfaceDefinition::LinearSweep(definition_payload) => {
                let directrix = definition_payload.directrix();
                if ids
                    .curves(directrix.as_str(), crate::index::StandardIndex)
                    .is_none()
                {
                    ref_error(
                        findings,
                        procedural.id.as_str(),
                        "curve",
                        directrix.as_str(),
                    );
                }
            }
            ProceduralSurfaceDefinition::Revolution(definition_payload) => {
                let directrix = definition_payload.directrix();
                {
                    if ids
                        .curves(directrix.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(
                            findings,
                            procedural.id.as_str(),
                            "curve",
                            directrix.as_str(),
                        );
                    }
                }
            }
            ProceduralSurfaceDefinition::AxisRevolution(definition_payload) => {
                let directrix = definition_payload.directrix();
                if ids
                    .curves(directrix.as_str(), crate::index::StandardIndex)
                    .is_none()
                {
                    ref_error(
                        findings,
                        procedural.id.as_str(),
                        "curve",
                        directrix.as_str(),
                    );
                }
            }
            ProceduralSurfaceDefinition::Sweep(definition_payload) => {
                let profile = definition_payload.profile();
                let spine = definition_payload.spine();
                let native = definition_payload.native();
                for curve in [profile, spine] {
                    if ids
                        .curves(curve.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(findings, procedural.id.as_str(), "curve", curve.as_str());
                    }
                }
                if let Some(native) = native {
                    let formulas = match &native.layout {
                        crate::geometry::sweep_surfaces::SweepSurfaceLayout::ProfileFirst {
                            formulas,
                            ..
                        } => (formulas.iter()).collect::<Vec<_>>(),
                        crate::geometry::sweep_surfaces::SweepSurfaceLayout::ExplicitFormula {
                            formula,
                            ..
                        } => ([formula]).into_iter().collect::<Vec<_>>(),
                        crate::geometry::sweep_surfaces::SweepSurfaceLayout::ExplicitGuide {
                            guide_curve,
                            ..
                        } => {
                            if ids
                                .curves(guide_curve.as_str(), crate::index::StandardIndex)
                                .is_none()
                            {
                                ref_error(
                                    findings,
                                    procedural.id.as_str(),
                                    "curve",
                                    guide_curve.as_str(),
                                );
                            }
                            Vec::new()
                        }
                        crate::geometry::sweep_surfaces::SweepSurfaceLayout::ExplicitSurface {
                            support_surface,
                            auxiliary_curve,
                            ..
                        } => {
                            if ids
                                .surfaces(support_surface.as_str(), crate::index::StandardIndex)
                                .is_none()
                            {
                                ref_error(
                                    findings,
                                    procedural.id.as_str(),
                                    "surface",
                                    support_surface.as_str(),
                                );
                            }
                            if let Some(curve) = auxiliary_curve {
                                if ids
                                    .curves(curve.as_str(), crate::index::StandardIndex)
                                    .is_none()
                                {
                                    ref_error(
                                        findings,
                                        procedural.id.as_str(),
                                        "curve",
                                        curve.as_str(),
                                    );
                                }
                            }
                            Vec::new()
                        }
                        crate::geometry::sweep_surfaces::SweepSurfaceLayout::LawDriven {
                            first_law,
                            second_law,
                            formula,
                            ..
                        } => {
                            check_law_curves(ctx, first_law, ids, procedural, findings)?;
                            check_law_curves(ctx, second_law, ids, procedural, findings)?;
                            ([formula]).into_iter().collect::<Vec<_>>()
                        }
                    };
                    for formula in formulas {
                        for variable in formula.variables() {
                            check_law_curves(ctx, variable, ids, procedural, findings)?;
                        }
                    }
                }
            }
            ProceduralSurfaceDefinition::Offset(definition_payload) => {
                let support = definition_payload.support();
                {
                    if ids
                        .surfaces(support.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(
                            findings,
                            procedural.id.as_str(),
                            "surface",
                            support.as_str(),
                        );
                    }
                }
            }
            ProceduralSurfaceDefinition::Subset(definition_payload) => {
                let support = definition_payload.support();
                {
                    if ids
                        .surfaces(support.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(
                            findings,
                            procedural.id.as_str(),
                            "surface",
                            support.as_str(),
                        );
                    }
                }
            }
            ProceduralSurfaceDefinition::ParallelOffset(definition_payload) => {
                let support = definition_payload.support();
                {
                    if ids
                        .surfaces(support.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(
                            findings,
                            procedural.id.as_str(),
                            "surface",
                            support.as_str(),
                        );
                    }
                }
            }
            ProceduralSurfaceDefinition::Ruled { first, second, .. } => {
                for curve in [first, second] {
                    if ids
                        .curves(curve.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(findings, procedural.id.as_str(), "curve", curve.as_str());
                    }
                }
            }
            ProceduralSurfaceDefinition::Sum(definition_payload) => {
                for curve in [definition_payload.first(), definition_payload.second()] {
                    if ids
                        .curves(curve.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(findings, procedural.id.as_str(), "curve", curve.as_str());
                    }
                }
            }
            ProceduralSurfaceDefinition::Blend(definition_payload) => {
                let supports = definition_payload.supports();
                let spine = definition_payload.spine();
                let native = definition_payload.native();

                for support in supports.iter().flatten() {
                    if ids
                        .surfaces(support.surface.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(
                            findings,
                            procedural.id.as_str(),
                            "surface",
                            support.surface.as_str(),
                        );
                    }
                }
                if let Some(spine) = spine {
                    if ids
                        .curves(spine.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(findings, procedural.id.as_str(), "curve", spine.as_str());
                    }
                }
                if let Some(native) = native {
                    let check_curve = |curve: &crate::ids::CurveId, findings: &mut Vec<Finding>| {
                        if ids
                            .curves(curve.as_str(), crate::index::StandardIndex)
                            .is_none()
                        {
                            ref_error(findings, procedural.id.as_str(), "curve", curve.as_str());
                        }
                    };
                    let check_surface =
                        |surface: &crate::ids::SurfaceId, findings: &mut Vec<Finding>| {
                            if ids
                                .surfaces(surface.as_str(), crate::index::StandardIndex)
                                .is_none()
                            {
                                ref_error(
                                    findings,
                                    procedural.id.as_str(),
                                    "surface",
                                    surface.as_str(),
                                );
                            }
                        };
                    check_curve(&native.slice, findings);
                    for side in &native.sides {
                        if let Some(curve) = &side.curve {
                            check_curve(&curve.curve, findings);
                        }
                        if let Some(surface) = &side.surface {
                            check_surface(&surface.surface, findings);
                        }
                    }
                    if let Some(side) = &native.third {
                        check_curve(&side.curve, findings);
                        check_surface(&side.surface, findings);
                    }
                }
            }
            ProceduralSurfaceDefinition::Unknown {
                record: Some(record),
                ..
            } => {
                if !ids.contains(record.as_str(), crate::index::StandardIndex) {
                    ref_error(
                        findings,
                        procedural.id.as_str(),
                        "unknown record",
                        record.as_str(),
                    );
                }
            }
            ProceduralSurfaceDefinition::RevisionSkin { construction } => {
                let check_curve = |curve: &crate::ids::CurveId, findings: &mut Vec<Finding>| {
                    if ids
                        .curves(curve.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(findings, procedural.id.as_str(), "curve", curve.as_str());
                    }
                };
                for entry in &construction.entries {
                    for member in &entry.members {
                        check_curve(&member.curve, findings);
                    }
                    if let Some(path) = &entry.path {
                        check_curve(path, findings);
                    }
                    for curve in &entry.auxiliaries {
                        check_curve(curve, findings);
                    }
                }
            }
            ProceduralSurfaceDefinition::RollingBallJet(_)
            | ProceduralSurfaceDefinition::Helix { .. }
            | ProceduralSurfaceDefinition::TSpline { .. }
            | ProceduralSurfaceDefinition::DegenerateTorus { .. }
            | ProceduralSurfaceDefinition::Unknown { record: None, .. } => {}
            ProceduralSurfaceDefinition::CurveBounded {
                support,
                boundaries,
                boundary_pcurves,
                ..
            } => {
                if ids
                    .surfaces(support.as_str(), crate::index::StandardIndex)
                    .is_none()
                {
                    ref_error(
                        findings,
                        procedural.id.as_str(),
                        "surface",
                        support.as_str(),
                    );
                }
                for boundary in boundaries {
                    if ids
                        .curves(boundary.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(findings, procedural.id.as_str(), "curve", boundary.as_str());
                    }
                }
                for pcurve in boundary_pcurves {
                    if ids
                        .pcurves(pcurve.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(
                            findings,
                            procedural.id.as_str(),
                            "pcurve boundary",
                            pcurve.as_str(),
                        );
                    }
                }
            }
            ProceduralSurfaceDefinition::Deformable(definition_payload) => {
                let construction = definition_payload.construction();

                if ids
                    .surfaces(construction.support.as_str(), crate::index::StandardIndex)
                    .is_none()
                {
                    ref_error(
                        findings,
                        procedural.id.as_str(),
                        "surface",
                        construction.support.as_str(),
                    );
                }
                if let crate::geometry::deformable_surfaces::DeformableSurfaceData::SurfaceCurve {
                    surface,
                    curve,
                    ..
                }
                | crate::geometry::deformable_surfaces::DeformableSurfaceData::Full {
                    surface,
                    curve,
                    ..
                } = &construction.data
                {
                    if ids
                        .surfaces(surface.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(
                            findings,
                            procedural.id.as_str(),
                            "surface",
                            surface.as_str(),
                        );
                    }
                    if ids
                        .curves(curve.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(findings, procedural.id.as_str(), "curve", curve.as_str());
                    }
                }
            }
        }
    }
    for procedural in &ir.geometry.procedural_curves {
        match procedural.definition() {
            ProceduralCurveDefinition::Exact { .. } | ProceduralCurveDefinition::Helix(_) => {}
            ProceduralCurveDefinition::Law {
                context,
                primary,
                additional,
                ..
            } => {
                fn check<R, V, P>(
                    ctx: &DecodeContext<'_>,
                    expression: &crate::geometry::laws::LawExpression<R, V, P>,
                    ids: &ModelIndex<'_>,
                    procedural: &crate::geometry::ProceduralCurve,
                    findings: &mut Vec<Finding>,
                ) -> Result<(), CodecError> {
                    let _depth = ctx.enter_nested("law reference depth")?;
                    match expression {
                        crate::geometry::laws::LawExpression::Edge { curve, .. } => {
                            if ids
                                .curves(curve.id.as_str(), crate::index::StandardIndex)
                                .is_none()
                            {
                                ref_error(
                                    findings,
                                    procedural.id.as_str(),
                                    "curve",
                                    curve.id.as_str(),
                                );
                            }
                        }
                        crate::geometry::laws::LawExpression::Algebraic { operands, .. } => {
                            for operand in operands {
                                check(ctx, operand, ids, procedural, findings)?;
                            }
                        }
                        _ => {}
                    }

                    Ok(())
                }
                for side in context.sides() {
                    if let Some(surface) = &side.surface {
                        if ids
                            .surfaces(surface.as_str(), crate::index::StandardIndex)
                            .is_none()
                        {
                            ref_error(
                                findings,
                                procedural.id.as_str(),
                                "surface",
                                surface.as_str(),
                            );
                        }
                    }
                }
                for formula in std::iter::once(primary).chain(additional) {
                    for variable in formula.formula().variables() {
                        check(ctx, variable, ids, procedural, findings)?;
                    }
                }
            }
            ProceduralCurveDefinition::Compound(compound) => {
                let components = compound.components();

                for component in components {
                    if ids
                        .curves(component.component.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(
                            findings,
                            procedural.id.as_str(),
                            "curve",
                            component.component.as_str(),
                        );
                    }
                }
            }
            ProceduralCurveDefinition::Intersection { context, .. } => {
                for side in context.sides() {
                    if let Some(surface) = &side.surface {
                        if ids
                            .surfaces(surface.as_str(), crate::index::StandardIndex)
                            .is_none()
                        {
                            ref_error(
                                findings,
                                procedural.id.as_str(),
                                "surface",
                                surface.as_str(),
                            );
                        }
                    }
                }
            }
            ProceduralCurveDefinition::TolerantIntersection {
                construction: intersection,
                ..
            } => {
                let supports = intersection.supports();

                for surface in supports {
                    if ids
                        .surfaces(surface.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(
                            findings,
                            procedural.id.as_str(),
                            "surface",
                            surface.as_str(),
                        );
                    }
                }
            }
            ProceduralCurveDefinition::ThreeSurfaceIntersection(definition_payload) => {
                let context = definition_payload.context();
                let third = definition_payload.third();

                for side in context.sides().iter().chain(std::iter::once(third)) {
                    if let Some(surface) = &side.surface {
                        if ids
                            .surfaces(surface.as_str(), crate::index::StandardIndex)
                            .is_none()
                        {
                            ref_error(
                                findings,
                                procedural.id.as_str(),
                                "surface",
                                surface.as_str(),
                            );
                        }
                    }
                }
            }
            ProceduralCurveDefinition::SurfaceCurve { family, .. } => {
                for side in family.context().sides() {
                    if let Some(surface) = &side.surface {
                        if ids
                            .surfaces(surface.as_str(), crate::index::StandardIndex)
                            .is_none()
                        {
                            ref_error(
                                findings,
                                procedural.id.as_str(),
                                "surface",
                                surface.as_str(),
                            );
                        }
                    }
                }
            }
            ProceduralCurveDefinition::Silhouette(definition_payload) => {
                let context = definition_payload.context();
                let cast_surface = definition_payload.cast_surface();
                if ids
                    .surfaces(cast_surface.as_str(), crate::index::StandardIndex)
                    .is_none()
                {
                    ref_error(
                        findings,
                        procedural.id.as_str(),
                        "surface",
                        cast_surface.as_str(),
                    );
                }
                for side in context.sides() {
                    if let Some(surface) = &side.surface {
                        if ids
                            .surfaces(surface.as_str(), crate::index::StandardIndex)
                            .is_none()
                        {
                            ref_error(
                                findings,
                                procedural.id.as_str(),
                                "surface",
                                surface.as_str(),
                            );
                        }
                    }
                }
            }
            ProceduralCurveDefinition::SurfaceOffset(definition_payload) => {
                let context = definition_payload.context();
                let base = definition_payload.base();
                {
                    if ids
                        .curves(base.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(findings, procedural.id.as_str(), "curve", base.as_str());
                    }
                    for side in context.sides() {
                        if let Some(surface) = &side.surface {
                            if ids
                                .surfaces(surface.as_str(), crate::index::StandardIndex)
                                .is_none()
                            {
                                ref_error(
                                    findings,
                                    procedural.id.as_str(),
                                    "surface",
                                    surface.as_str(),
                                );
                            }
                        }
                    }
                }
            }
            ProceduralCurveDefinition::Spring(definition_payload) => {
                for side in definition_payload.support_context().sides() {
                    if let Some(surface) = &side.surface {
                        if ids
                            .surfaces(surface.as_str(), crate::index::StandardIndex)
                            .is_none()
                        {
                            ref_error(
                                findings,
                                procedural.id.as_str(),
                                "surface",
                                surface.as_str(),
                            );
                        }
                    }
                }
            }
            ProceduralCurveDefinition::Deformable(definition_payload) => {
                let context = definition_payload.context();
                let source = definition_payload.source();
                {
                    if let crate::geometry::procedural_curves::DeformableCurveSource::Curve {
                        curve,
                    } = source
                    {
                        if ids
                            .curves(curve.as_str(), crate::index::StandardIndex)
                            .is_none()
                        {
                            ref_error(findings, procedural.id.as_str(), "curve", curve.as_str());
                        }
                    }
                    for side in context.sides() {
                        if let Some(surface) = &side.surface {
                            if ids
                                .surfaces(surface.as_str(), crate::index::StandardIndex)
                                .is_none()
                            {
                                ref_error(
                                    findings,
                                    procedural.id.as_str(),
                                    "surface",
                                    surface.as_str(),
                                );
                            }
                        }
                    }
                }
            }
            ProceduralCurveDefinition::Projection(definition_payload) => {
                let context = definition_payload.context();
                let source = definition_payload.source();

                if ids
                    .curves(source.as_str(), crate::index::StandardIndex)
                    .is_none()
                {
                    ref_error(findings, procedural.id.as_str(), "curve", source.as_str());
                }
                for side in context.sides() {
                    if let Some(surface) = &side.surface {
                        if ids
                            .surfaces(surface.as_str(), crate::index::StandardIndex)
                            .is_none()
                        {
                            ref_error(
                                findings,
                                procedural.id.as_str(),
                                "surface",
                                surface.as_str(),
                            );
                        }
                    }
                }
            }
            ProceduralCurveDefinition::Offset(definition_payload) => {
                let source = definition_payload.source();
                let side = definition_payload.side();
                let range = definition_payload.range();
                {
                    if ids
                        .curves(source.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(findings, procedural.id.as_str(), "curve", source.as_str());
                    }
                    if let crate::geometry::curve_offsets::OffsetSide::Direction {
                        support: Some(support),
                        ..
                    } = side
                    {
                        if ids
                            .surfaces(support.as_str(), crate::index::StandardIndex)
                            .is_none()
                        {
                            ref_error(
                                findings,
                                procedural.id.as_str(),
                                "surface",
                                support.as_str(),
                            );
                        }
                    }
                    if let Some(crate::geometry::curve_offsets::CurveOffsetRange::Variable {
                        distance_law:
                            crate::geometry::curve_offsets::CurveOffsetDistanceLaw::Coordinate {
                                function,
                                ..
                            },
                        ..
                    }) = range
                    {
                        if ids
                            .curves(function.as_str(), crate::index::StandardIndex)
                            .is_none()
                        {
                            ref_error(findings, procedural.id.as_str(), "curve", function.as_str());
                        }
                    }
                }
            }
            ProceduralCurveDefinition::SpatialOffset(definition_payload) => {
                let source = definition_payload.source();
                {
                    if ids
                        .curves(source.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(findings, procedural.id.as_str(), "curve", source.as_str());
                    }
                }
            }
            ProceduralCurveDefinition::TwoSidedOffset(definition_payload) => {
                let context = definition_payload.context();
                {
                    for side in context.sides() {
                        if let Some(surface) = &side.surface {
                            if ids
                                .surfaces(surface.as_str(), crate::index::StandardIndex)
                                .is_none()
                            {
                                ref_error(
                                    findings,
                                    procedural.id.as_str(),
                                    "surface",
                                    surface.as_str(),
                                );
                            }
                        }
                    }
                }
            }
            ProceduralCurveDefinition::VectorOffset(definition_payload) => {
                let source = definition_payload.source();
                {
                    if ids
                        .curves(source.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(findings, procedural.id.as_str(), "curve", source.as_str());
                    }
                }
            }
            ProceduralCurveDefinition::Replica { source, .. } => {
                if ids
                    .curves(source.as_str(), crate::index::StandardIndex)
                    .is_none()
                {
                    ref_error(findings, procedural.id.as_str(), "curve", source.as_str());
                }
            }
            ProceduralCurveDefinition::Subset(definition_payload) => {
                let source = definition_payload.source();
                {
                    if ids
                        .curves(source.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(findings, procedural.id.as_str(), "curve", source.as_str());
                    }
                }
            }
            ProceduralCurveDefinition::BlendSpine { blend_surface } => {
                if let Some(surface) = blend_surface {
                    if ids
                        .surfaces(surface.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(
                            findings,
                            procedural.id.as_str(),
                            "surface",
                            surface.as_str(),
                        );
                    }
                }
            }
            ProceduralCurveDefinition::Unknown {
                native_kind: _,
                record: Some(record),
                ..
            } => {
                if !ids.contains(record.as_str(), crate::index::StandardIndex) {
                    ref_error(
                        findings,
                        procedural.id.as_str(),
                        "unknown record",
                        record.as_str(),
                    );
                }
            }
            ProceduralCurveDefinition::Unknown {
                native_kind: _,
                record: None,
                ..
            } => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
