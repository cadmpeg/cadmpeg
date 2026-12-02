// SPDX-License-Identifier: Apache-2.0
//! Focused validation checks for topology.

use crate::index::identities::BorrowedIdentities;
use std::fmt;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use crate::document::CadIr;
use crate::features::boundary_fill::BoundaryFillCell;
use crate::features::datums::DatumPlaneReference;
use crate::features::direct_edit::{SplitBodyTool, SplitFaceTool};
use crate::features::extents::ExtrudeStart;
use crate::features::patterns::{PatternKind, PatternSeed, PatternTransform};
use crate::features::selections::{BodySelection, FaceSelection};
use crate::features::{Feature, FeatureSourceContent, UnresolvedFamily};
use crate::geometry::procedural_curves::ProceduralCurveDefinition;
use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use crate::geometry::{CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
use crate::report::{
    check::{Check, Finding, Ruled},
    Severity,
};
mod composite;
mod datums;
pub(super) mod graphs;
pub(super) mod nested;
pub(super) mod procedural_owners;
mod sheet_metal;

fn check_split_face_input_run(
    findings: &mut Vec<Finding>,
    subject: &str,
    method: &crate::features::surfaces::SplitFaceMethod,
) {
    if let crate::features::surfaces::SplitFaceMethod::AlongVector {
        native_inputs,
        native_input_count,
        native_inputs_complete,
        ..
    } = method
    {
        let count_matches = native_input_count.map_or_else(
            || native_inputs.is_empty() && !native_inputs_complete,
            |count| {
                u64::try_from(native_inputs.len())
                    .ok()
                    .is_some_and(|length| {
                        length <= u64::from(count)
                            && (!native_inputs_complete || length == u64::from(count))
                    })
            },
        );
        if !count_matches {
            geometry_error(
                findings,
                subject,
                crate::rule!(
                    "topology.split-face-direction-input-run-inconsistent",
                    "split-face direction input run is inconsistent"
                ),
            );
        }
    }
}

fn collect_pattern_paths<'a>(
    pattern: &'a PatternKind,
    paths: &mut Vec<&'a crate::features::profiles::PathRef>,
) {
    match pattern.definition() {
        PatternTransform::CurveDriven {
            path: Some(path), ..
        } => paths.push(path),
        PatternTransform::CurveDrivenPartial { parameters } => {
            paths.extend(parameters.path.as_ref());
        }
        PatternTransform::Composite { stages } => {
            for stage in stages {
                collect_stage_pattern_paths(&stage.pattern, paths);
            }
        }
        _ => {}
    }
}

/// A composite stage applies one transform, so its paths do not recurse.
fn collect_stage_pattern_paths<'a>(
    pattern: &'a crate::features::patterns::StagePatternKind,
    paths: &mut Vec<&'a crate::features::profiles::PathRef>,
) {
    match pattern.definition() {
        PatternTransform::CurveDriven {
            path: Some(path), ..
        } => paths.push(path),
        PatternTransform::CurveDrivenPartial { parameters } => {
            paths.extend(parameters.path.as_ref());
        }
        _ => {}
    }
}
use super::sketches::locus_entity;
use crate::index::ModelIndex;
use crate::sketches::SketchConstraintDefinitionInput as Definition;

fn non_blank_native_reference(native: &str) -> bool {
    !native.trim().is_empty()
}

fn same_feature_owner(
    left: Option<&crate::features::FeatureId>,
    right: Option<&crate::features::FeatureId>,
) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left.as_str() == right.as_str(),
        (None, None) => true,
        _ => false,
    }
}

/// Whether an occurrence body selection names a body that no definition at
/// `depth` nested occurrence levels below the occurrence's prototype owns.
/// An absent occurrence or prototype is a referential finding of its own.
fn occurrence_selection_leaves_its_prototype(
    ir: &CadIr,
    occurrence: &crate::ids::OccurrenceId,
    depth: usize,
    bodies: &[crate::ids::BodyId],
) -> bool {
    let definition = |id: &crate::ids::ProductDefinitionId| {
        ir.model
            .product_definitions
            .iter()
            .find(|row| &row.id == id)
    };
    let prototype_of = |id: &crate::ids::OccurrenceId| {
        ir.model
            .occurrences
            .iter()
            .find(|row| &row.id == id)
            .map(|row| &row.prototype)
    };
    let Some(prototype) = prototype_of(occurrence).and_then(definition) else {
        return false;
    };
    let mut level = vec![prototype];
    for _ in 0..depth {
        level = level
            .iter()
            .flat_map(|owner| &owner.occurrences)
            .filter_map(|child| prototype_of(child).and_then(definition))
            .collect();
    }
    bodies
        .iter()
        .any(|body| !level.iter().any(|owner| owner.bodies.contains(body)))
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

/// Edge geometry names edges and faces of its own input state, once per edge.
fn validate_input_edge_geometry(
    findings: &mut Vec<Finding>,
    state: &crate::features::evaluation::FeatureInputTopology,
) {
    if state.edge_geometry.is_empty() {
        return;
    }
    let edges = state
        .edges
        .iter()
        .map(crate::ids::HistoricalEdgeId::as_str)
        .collect::<std::collections::HashSet<_>>();
    let faces = state
        .faces
        .iter()
        .map(crate::ids::HistoricalFaceId::as_str)
        .collect::<std::collections::HashSet<_>>();
    let mut sampled = std::collections::HashSet::new();
    for geometry in &state.edge_geometry {
        let edge = geometry.edge.as_str();
        if !edges.contains(edge) {
            ref_error(findings, state.id.as_str(), "input-state edge", edge);
        }
        if !sampled.insert(edge) {
            super::record_finding(
                findings,
                Check::Counts,
                Severity::Error,
                Some(state.id.as_str()),
                crate::rule!(
                    "topology.input-state-edge-more-one-geometry",
                    "input-state edge `{edge}` has more than one geometry entry"
                ),
            );
        }
        for face in &geometry.faces {
            if !faces.contains(face.as_str()) {
                ref_error(
                    findings,
                    state.id.as_str(),
                    "input-state face",
                    face.as_str(),
                );
            }
        }
    }
}

/// Each owner entry of an input state names a face and a body of that state,
/// and a face has one entry.
fn validate_input_face_owners(
    findings: &mut Vec<Finding>,
    state: &crate::features::evaluation::FeatureInputTopology,
) {
    if state.face_owners.is_empty() {
        return;
    }
    let faces = state
        .faces
        .iter()
        .map(crate::ids::HistoricalFaceId::as_str)
        .collect::<std::collections::HashSet<_>>();
    let bodies = state
        .bodies
        .iter()
        .map(crate::ids::HistoricalBodyId::as_str)
        .collect::<std::collections::HashSet<_>>();
    let mut owned = std::collections::HashSet::new();
    for owner in &state.face_owners {
        let face = owner.face.as_str();
        if !faces.contains(face) {
            ref_error(findings, state.id.as_str(), "input-state face", face);
        }
        if !bodies.contains(owner.body.as_str()) {
            ref_error(
                findings,
                state.id.as_str(),
                "input-state body",
                owner.body.as_str(),
            );
        }
        if !owned.insert(face) {
            super::record_finding(
                findings,
                Check::Counts,
                Severity::Error,
                Some(state.id.as_str()),
                crate::rule!(
                    "topology.input-state-face-more-one-owner",
                    "input-state face `{face}` has more than one owner entry"
                ),
            );
        }
    }
}

/// Face geometry names faces of its own input state, once per face.
fn validate_input_face_geometry(
    findings: &mut Vec<Finding>,
    state: &crate::features::evaluation::FeatureInputTopology,
) {
    if state.face_geometry.is_empty() {
        return;
    }
    let faces = state
        .faces
        .iter()
        .map(crate::ids::HistoricalFaceId::as_str)
        .collect::<std::collections::HashSet<_>>();
    let mut sampled = std::collections::HashSet::new();
    for geometry in &state.face_geometry {
        let face = geometry.face.as_str();
        if !faces.contains(face) {
            ref_error(findings, state.id.as_str(), "input-state face", face);
        }
        if !sampled.insert(face) {
            super::record_finding(
                findings,
                Check::Counts,
                Severity::Error,
                Some(state.id.as_str()),
                crate::rule!(
                    "topology.input-state-face-more-one-geometry",
                    "input-state face `{face}` has more than one geometry entry"
                ),
            );
        }
    }
}

/// Body writers name bodies of their own input state, once per body, and
/// features of the model.
fn validate_input_body_writers<V>(
    findings: &mut Vec<Finding>,
    state: &crate::features::evaluation::FeatureInputTopology,
    features: &BorrowedIdentities<'_, V>,
) {
    if state.body_writers.is_empty() {
        return;
    }
    let bodies = state
        .bodies
        .iter()
        .map(crate::ids::HistoricalBodyId::as_str)
        .collect::<std::collections::HashSet<_>>();
    let mut written = std::collections::HashSet::new();
    for writer in &state.body_writers {
        let body = writer.body.as_str();
        if !bodies.contains(body) {
            ref_error(findings, state.id.as_str(), "input-state body", body);
        }
        if !features.contains(writer.writer.as_str()) {
            ref_error(
                findings,
                state.id.as_str(),
                "body writer feature",
                writer.writer.as_str(),
            );
        }
        if !written.insert(body) {
            super::record_finding(
                findings,
                Check::Counts,
                Severity::Error,
                Some(state.id.as_str()),
                crate::rule!(
                    "topology.input-state-body-more-one-writer",
                    "input-state body `{body}` has more than one writer entry"
                ),
            );
        }
    }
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
    let doc_records = std::cell::OnceCell::new();
    check_references_with(ctx, ir, ids, &doc_records, findings)
}

pub(super) fn check_references_with<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    ids: &ModelIndex<'_>,
    doc_records: &std::cell::OnceCell<crate::document::design_records::DesignRecords<'ir>>,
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
    for f in &ir.geometry.faces {
        if ids
            .shells(f.shell.as_str(), crate::index::StandardIndex)
            .is_none()
        {
            ref_error(findings, f.id.as_str(), "shell", f.shell.as_str());
        }
        if ids
            .surfaces(f.surface.as_str(), crate::index::StandardIndex)
            .is_none()
        {
            ref_error(findings, f.id.as_str(), "surface", f.surface.as_str());
        }
        for wire in &f.non_boundary_wires {
            if let Some(lp) = &wire.boundary_loop {
                if !f.loops.stated().any(|id| id == lp) {
                    ref_error(
                        findings,
                        f.id.as_str(),
                        "mixed wire boundary loop",
                        lp.as_str(),
                    );
                }
            }
            for use_ in &wire.edges {
                if ids
                    .edges(use_.edge.as_str(), crate::index::StandardIndex)
                    .is_none()
                {
                    ref_error(
                        findings,
                        f.id.as_str(),
                        "non-boundary edge",
                        use_.edge.as_str(),
                    );
                }
                for pcurve in &use_.pcurves {
                    if ids
                        .pcurves(pcurve.pcurve.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(
                            findings,
                            f.id.as_str(),
                            "non-boundary pcurve",
                            pcurve.pcurve.as_str(),
                        );
                    }
                }
            }
        }
        for lp in f.loops.stated() {
            if ids
                .loops(lp.as_str(), crate::index::StandardIndex)
                .is_none()
            {
                ref_error(findings, f.id.as_str(), "loop", lp.as_str());
            }
        }
    }
    for lp in &ir.geometry.loops {
        if ids
            .faces(lp.face.as_str(), crate::index::StandardIndex)
            .is_none()
        {
            ref_error(findings, lp.id.as_str(), "face", lp.face.as_str());
        }
        match &lp.boundary {
            crate::topology::LoopBoundary::Vertex { vertex, pcurves } => {
                if ids
                    .vertices(vertex.as_str(), crate::index::StandardIndex)
                    .is_none()
                {
                    ref_error(findings, lp.id.as_str(), "vertex", vertex.as_str());
                }
                for pcurve in pcurves {
                    if ids
                        .pcurves(pcurve.pcurve.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(
                            findings,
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
                        ref_error(findings, lp.id.as_str(), "coedge", ce.as_str());
                    }
                }
                for use_ in ring.vertex_uses() {
                    if ids
                        .vertices(use_.vertex.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(findings, lp.id.as_str(), "vertex", use_.vertex.as_str());
                    }
                    let after = &use_.after;
                    if ids
                        .coedges(after.as_str(), crate::index::StandardIndex)
                        .is_none()
                    {
                        ref_error(
                            findings,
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
                                findings,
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
    for ce in &ir.geometry.coedges {
        if ids
            .loops(ce.owner_loop.as_str(), crate::index::StandardIndex)
            .is_none()
        {
            ref_error(findings, ce.id.as_str(), "loop", ce.owner_loop.as_str());
        }
        if ids
            .edges(ce.edge.as_str(), crate::index::StandardIndex)
            .is_none()
        {
            ref_error(findings, ce.id.as_str(), "edge", ce.edge.as_str());
        }
        if ids
            .coedges(ce.radial_next.as_str(), crate::index::StandardIndex)
            .is_none()
        {
            ref_error(
                findings,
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
                ref_error(findings, ce.id.as_str(), "pcurve", use_.pcurve.as_str());
            }
        }
        if let Some(curve) = &ce.use_curve {
            if ids
                .curves(curve.curve.as_str(), crate::index::StandardIndex)
                .is_none()
            {
                ref_error(
                    findings,
                    ce.id.as_str(),
                    "coedge use curve",
                    curve.curve.as_str(),
                );
            }
        }
    }
    for e in &ir.geometry.edges {
        if let Some(c) = e.curve() {
            if ids
                .curves(c.as_str(), crate::index::StandardIndex)
                .is_none()
            {
                ref_error(findings, e.id.as_str(), "curve", c.as_str());
            }
        }
        if let Some(ends) = &e.ends {
            for (role, vertex) in [("vertex(start)", &ends.start), ("vertex(end)", &ends.end)] {
                if ids
                    .vertices(vertex.as_str(), crate::index::StandardIndex)
                    .is_none()
                {
                    ref_error(findings, e.id.as_str(), role, vertex.as_str());
                }
            }
        }
    }
    for v in &ir.geometry.vertices {
        if ids
            .points(v.point.as_str(), crate::index::StandardIndex)
            .is_none()
        {
            ref_error(findings, v.id.as_str(), "point", v.point.as_str());
        }
    }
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
    let features = BorrowedIdentities::build(|add| {
        for feature in &ir.model.features {
            add(feature.id.as_str(), ());
        }
    });
    let feature_ordinals = BorrowedIdentities::build(|add| {
        for feature in &ir.model.features {
            let (identity, value) = (feature.id.as_str(), feature.ordinal);
            add(identity, value);
        }
    });
    let parameters = BorrowedIdentities::build(|add| {
        for parameter in &ir.model.parameters {
            let (identity, value) = (
                parameter.id.as_str(),
                (parameter.owner.as_ref(), parameter.ordinal),
            );
            add(identity, value);
        }
    });
    let mut scoped_parameters = Vec::new();
    for parameter in &ir.model.parameters {
        if let Some(owner) = &parameter.owner {
            if !features.contains(owner.as_str()) {
                ref_error(findings, parameter.id.as_str(), "feature", owner.as_str());
            }
        }
        if scoped_parameters.iter().any(
            |previous: &&crate::features::parameters::DesignParameter| {
                same_feature_owner(previous.owner.as_ref(), parameter.owner.as_ref())
                    && (previous.name.as_str() == parameter.name.as_str())
            },
        ) {
            super::record_related_finding(
                findings,
                Check::Counts,
                Severity::Error,
                parameter.id.as_str(),
                parameter
                    .owner
                    .as_ref()
                    .map(crate::features::FeatureId::as_str)
                    .as_slice(),
                crate::rule!(
                    "topology.parameter-scope-repeats-parameter-name",
                    "parameter scope {:?} repeats parameter name `{}`",
                    parameter.owner,
                    parameter.name
                ),
            );
        }
        if scoped_parameters.iter().any(
            |previous: &&crate::features::parameters::DesignParameter| {
                same_feature_owner(previous.owner.as_ref(), parameter.owner.as_ref())
                    && previous.ordinal == parameter.ordinal
            },
        ) {
            super::record_related_finding(
                findings,
                Check::Counts,
                Severity::Error,
                parameter.id.as_str(),
                parameter
                    .owner
                    .as_ref()
                    .map(crate::features::FeatureId::as_str)
                    .as_slice(),
                crate::rule!(
                    "topology.parameter-scope-repeats-parameter-ordinal",
                    "parameter scope {:?} repeats parameter ordinal {}",
                    parameter.owner,
                    parameter.ordinal
                ),
            );
        }
        for dependency in &parameter.dependencies {
            let Some((owner, ordinal)) = parameters.get(dependency.as_str()) else {
                ref_error(
                    findings,
                    parameter.id.as_str(),
                    "parameter dependency",
                    dependency.as_str(),
                );
                continue;
            };
            let precedes = if same_feature_owner(*owner, parameter.owner.as_ref()) {
                *ordinal < parameter.ordinal
            } else {
                match (*owner, parameter.owner.as_ref()) {
                    (None, Some(_)) => true,
                    (Some(dependency_owner), Some(parameter_owner)) => feature_ordinals
                        .get(dependency_owner.as_str())
                        .zip(feature_ordinals.get(parameter_owner.as_str()))
                        .is_some_and(|(dependency_owner, parameter_owner)| {
                            dependency_owner < parameter_owner
                        }),
                    (Some(_) | None, None) => false,
                }
            };
            if !precedes {
                super::record_related_finding(
                    findings,
                    Check::ReferentialIntegrity,
                    Severity::Error,
                    parameter.id.as_str(),
                    &[dependency.as_str()],
                    crate::rule!(
                        "topology.parameter-dependency-does-not-precede-consumer",
                        "parameter dependency `{}` does not precede its consumer",
                        dependency.as_str()
                    ),
                );
            }
        }
        scoped_parameters.push(parameter);
    }
    let sketches = BorrowedIdentities::build(|add| {
        for sketch in &ir.model.sketches {
            add(sketch.id.as_str(), ());
        }
    });
    let sketch_entities = BorrowedIdentities::build(|add| {
        for entity in &ir.model.sketch_entities {
            add(entity.id().as_str(), ());
        }
    });
    let sketch_entity_owners = BorrowedIdentities::build(|add| {
        for entity in &ir.model.sketch_entities {
            let (identity, value) = (entity.id().as_str(), entity.sketch.as_str());
            add(identity, value);
        }
    });
    let parameters = BorrowedIdentities::build(|add| {
        for parameter in &ir.model.parameters {
            add(parameter.id.as_str(), ());
        }
    });
    for sketch in &ir.model.sketches {
        for entity_use in sketch.profiles.iter().flatten() {
            if !sketch_entities.contains(entity_use.entity.as_str()) {
                ref_error(
                    findings,
                    sketch.id.as_str(),
                    "sketch entity",
                    entity_use.entity.as_str(),
                );
            }
        }
    }
    for entity in &ir.model.sketch_entities {
        if !sketches.contains(entity.sketch.as_str()) {
            ref_error(
                findings,
                entity.id().as_str(),
                "sketch",
                entity.sketch.as_str(),
            );
        }
    }
    for constraint in &ir.model.sketch_constraints {
        if !sketches.contains(constraint.sketch.as_str()) {
            ref_error(
                findings,
                constraint.id.as_str(),
                "sketch",
                constraint.sketch.as_str(),
            );
        }
        let mut constraint_entities = Vec::new();
        let parameter = match constraint.definition.kind() {
            Definition::Disabled {} => None,
            Definition::Polygon { polygon } => {
                constraint_entities.extend(polygon.entities().iter());
                None
            }
            Definition::Coincident { entities }
            | Definition::SplineGroup { entities }
            | Definition::Distance {
                entities,
                parameter: _,
            }
            | Definition::Native {
                entities,
                parameter: None,
                ..
            } => {
                constraint_entities.extend(entities.iter());
                None
            }
            Definition::RectangularPattern { pattern } => {
                constraint_entities.extend(
                    pattern
                        .rows()
                        .iter()
                        .flatten()
                        .flat_map(|instance| instance.entities.iter()),
                );
                None
            }
            Definition::CircularPattern { pattern } => {
                constraint_entities.extend(
                    std::iter::once(pattern.center()).chain(
                        pattern
                            .instances()
                            .iter()
                            .flat_map(|instance| instance.entities.iter()),
                    ),
                );
                None
            }
            Definition::TextFrame { text, frame } => {
                constraint_entities.extend(std::iter::once(text).chain(frame.iter()));
                None
            }
            Definition::TextPath { text, path, .. } => {
                constraint_entities.extend([text, path]);
                None
            }
            Definition::Native {
                entities,
                parameter: Some(parameter),
                ..
            } => {
                constraint_entities.extend(entities.iter());
                Some(parameter.as_str())
            }
            Definition::Horizontal { entity }
            | Definition::Vertical { entity }
            | Definition::Fixed { entity }
            | Definition::ArcAngle { entity, .. }
            | Definition::EllipseAngle { entity, .. } => {
                constraint_entities.extend([entity]);
                None
            }
            Definition::Parallel { first, second }
            | Definition::Perpendicular { first, second }
            | Definition::Tangent { first, second }
            | Definition::Curvature { first, second }
            | Definition::Equal { first, second }
            | Definition::Concentric { first, second }
            | Definition::Coradial { first, second }
            | Definition::Collinear { first, second }
            | Definition::ProjectedCopy {
                source: first,
                result: second,
            } => {
                constraint_entities.extend([first, second]);
                None
            }
            Definition::InternalAlignment { helper, parent, .. } => {
                constraint_entities.extend([helper, parent]);
                None
            }
            Definition::Group { elements } | Definition::Text { elements, .. } => {
                constraint_entities.extend(elements.iter().map(locus_entity));
                None
            }
            Definition::CoincidentLoci { loci } => {
                constraint_entities.extend(loci.iter().map(locus_entity));
                None
            }
            Definition::SameCoordinate { relation } => {
                constraint_entities.extend([
                    locus_entity(relation.first()),
                    locus_entity(relation.second()),
                ]);
                None
            }
            Definition::TangentLoci { first, second } => {
                constraint_entities.extend([locus_entity(first), locus_entity(second)]);
                None
            }
            Definition::PointSymmetric {
                first,
                second,
                center,
            } => {
                constraint_entities.extend([
                    locus_entity(first),
                    locus_entity(second),
                    locus_entity(center),
                ]);
                None
            }
            Definition::Midpoint { point, entity } => {
                constraint_entities.extend([locus_entity(point), entity]);
                None
            }
            Definition::PointCoordinateValues { point, .. } => {
                constraint_entities.extend([locus_entity(point)]);
                None
            }
            Definition::MidpointCoordinate { first, second, .. } => {
                constraint_entities.extend([locus_entity(first), locus_entity(second)]);
                None
            }
            Definition::AtIntersection {
                point,
                first,
                second,
            } => {
                constraint_entities.extend([locus_entity(point), first, second]);
                None
            }
            Definition::Offset {
                pairs, parameter, ..
            } => {
                constraint_entities
                    .extend(pairs.iter().flat_map(|pair| [&pair.source, &pair.result]));
                parameter.as_ref().map(|parameter| parameter.id.as_str())
            }
            Definition::PointOnObject { point, entity } => {
                constraint_entities.extend([locus_entity(point), entity]);
                None
            }
            Definition::Symmetric {
                first,
                second,
                axis,
            } => {
                constraint_entities.extend([locus_entity(first), locus_entity(second), axis]);
                None
            }
            Definition::DistanceLoci {
                first,
                second,
                parameter,
            }
            | Definition::PolarDistance {
                first,
                second,
                distance_parameter: Some(parameter),
                ..
            }
            | Definition::DistanceLociValue {
                first,
                second,
                parameter: Some(parameter),
                ..
            }
            | Definition::HorizontalDistance {
                first,
                second,
                parameter,
            }
            | Definition::VerticalDistance {
                first,
                second,
                parameter,
            } => {
                constraint_entities.extend([locus_entity(first), locus_entity(second)]);
                Some(parameter.as_str())
            }
            Definition::PolarDistance {
                first,
                second,
                distance_parameter: None,
                ..
            } => {
                constraint_entities.extend([locus_entity(first), locus_entity(second)]);
                None
            }
            Definition::DistanceLociValue {
                first,
                second,
                parameter: None,
                ..
            } => {
                constraint_entities.extend([locus_entity(first), locus_entity(second)]);
                None
            }
            Definition::AngleDifference { .. } => None,
            Definition::ScalarEquality { .. } => None,
            Definition::EqualDistance { first, second } => {
                constraint_entities.extend([
                    locus_entity(&first.first),
                    locus_entity(&first.second),
                    locus_entity(&second.first),
                    locus_entity(&second.second),
                ]);
                None
            }
            Definition::RepeatedDistance {
                measurements,
                parameter,
            } => {
                constraint_entities.extend(measurements.iter().flat_map(|measurement| {
                    use crate::sketches::SketchDistanceMeasurement as Measurement;
                    let (first, second) = match measurement {
                        Measurement::Distance { first, second }
                        | Measurement::Horizontal { first, second }
                        | Measurement::Vertical { first, second } => (first, second),
                    };
                    [locus_entity(first), locus_entity(second)]
                }));
                Some(parameter.as_str())
            }
            Definition::RepeatedLength {
                entities,
                parameter,
            } => {
                constraint_entities.extend(entities.iter());
                Some(parameter.as_str())
            }
            Definition::ParallelLineSetDistance {
                first,
                second,
                parameter,
            } => {
                constraint_entities.extend(first.iter().chain(second));
                Some(parameter.as_str())
            }
            Definition::Angle {
                first,
                second,
                parameter,
            } => {
                constraint_entities.extend([first, second]);
                Some(parameter.as_str())
            }
            Definition::AngleToAxis {
                entity, parameter, ..
            } => {
                constraint_entities.extend([entity]);
                Some(parameter.as_str())
            }
            Definition::RepeatedRadius {
                entities,
                parameter,
            }
            | Definition::RepeatedDiameter {
                entities,
                parameter,
            } => {
                constraint_entities.extend(entities.iter());
                Some(parameter.as_str())
            }
            Definition::Radius { entity, parameter }
            | Definition::Diameter { entity, parameter }
            | Definition::Weight { entity, parameter } => {
                constraint_entities.extend([entity]);
                Some(parameter.as_str())
            }
            Definition::SnellsLaw {
                incident,
                refracted,
                interface,
                parameter,
            } => {
                constraint_entities.extend([
                    locus_entity(incident),
                    locus_entity(refracted),
                    interface,
                ]);
                Some(parameter.as_str())
            }
        };
        let parameter = parameter.or(match constraint.definition.kind() {
            Definition::Distance { parameter, .. } => Some(parameter.as_str()),
            _ => None,
        });
        for entity in constraint_entities {
            if !sketch_entities.contains(entity.as_str()) {
                ref_error(
                    findings,
                    constraint.id.as_str(),
                    "sketch entity",
                    entity.as_str(),
                );
            } else if match sketch_entity_owners.get(entity.as_str()) {
                Some(owner) => *owner != constraint.sketch.as_str(),
                None => true,
            } {
                super::record_related_finding(
                    findings,
                    Check::ReferentialIntegrity,
                    Severity::Error,
                    constraint.id.as_str(),
                    &[entity.as_str()],
                    crate::rule!(
                        "topology.sketch-entity-belongs-different-sketch",
                        "sketch entity `{}` belongs to a different sketch",
                        entity.as_str()
                    ),
                );
            }
        }
        if let Some(parameter) = parameter {
            if !parameters.contains(parameter) {
                ref_error(findings, constraint.id.as_str(), "parameter", parameter);
            }
        }
        if let Definition::RectangularPattern { pattern } = constraint.definition.kind() {
            for parameter in pattern.directions().iter().flat_map(|direction| {
                [
                    direction
                        .distance
                        .as_ref()
                        .map(crate::sketches::SketchPatternDistance::parameter),
                    direction.count_parameter.as_ref(),
                ]
                .into_iter()
                .flatten()
            }) {
                if !parameters.contains(parameter.as_str()) {
                    ref_error(
                        findings,
                        constraint.id.as_str(),
                        "parameter",
                        parameter.as_str(),
                    );
                }
            }
        }
        if let Definition::CircularPattern { pattern } = constraint.definition.kind() {
            for parameter in [pattern.angle_parameter(), pattern.count_parameter()]
                .into_iter()
                .flatten()
            {
                if !parameters.contains(parameter.as_str()) {
                    ref_error(
                        findings,
                        constraint.id.as_str(),
                        "parameter",
                        parameter.as_str(),
                    );
                }
            }
        }
    }
    check_feature_sketch_references(ir, &sketches, findings);
    check_feature_references(ctx, ir, ids, findings)?;
    Ok(())
}

fn check_feature_references(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    ids: &ModelIndex<'_>,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    use crate::features::direct_edit::ScaleCenter;
    use crate::features::profiles::{PathRef, PlanarProfileRef};
    use crate::features::selections::EdgeSelection;
    use crate::features::{FeatureDefinition, FeatureOperation};

    if let Err(error) = crate::document::feature_parents::validate(&[&ir.model]) {
        use crate::document::feature_parents::ParentError;
        let related = match &error {
            ParentError::TreeParents { first, second, .. }
            | ParentError::RegenerationParents { first, second, .. } => {
                vec![first.as_str(), second.as_str()]
            }
            ParentError::TreeChild { parent, .. } | ParentError::Order { parent, .. } => {
                vec![parent.as_str()]
            }
            ParentError::Repeated { .. }
            | ParentError::MissingChild { .. }
            | ParentError::MissingParent { .. } => Vec::new(),
        };
        super::record_related_finding(
            findings,
            Check::ReferentialIntegrity,
            Severity::Error,
            error.owner().as_str(),
            &related,
            crate::rule!("topology.child-parent-lists", "{error}"),
        );
    }

    let mut configuration_ordinals = std::collections::BTreeSet::new();
    let mut configuration_source_indices = std::collections::BTreeSet::new();
    let mut active_configurations = 0;
    let parameter_ids = BorrowedIdentities::build(|add| {
        for parameter in &ir.model.parameters {
            add(parameter.id.as_str(), ());
        }
    });
    let asset_ids = BorrowedIdentities::build(|add| {
        for asset in &ir.model.assets {
            add(asset.id.as_str(), ());
        }
    });
    let parameter_values = BorrowedIdentities::build(|add| {
        for parameter in &ir.model.parameters {
            let (identity, value) = (parameter.id.as_str(), parameter.value.as_ref());
            add(identity, value);
        }
    });
    let features = BorrowedIdentities::build(|add| {
        for feature in &ir.model.features {
            let (identity, value) = (feature.id.as_str(), feature.ordinal);
            add(identity, value);
        }
    });
    for configuration in &ir.model.configurations {
        active_configurations += usize::from(configuration.active);
        if !configuration_ordinals.insert(configuration.ordinal) {
            super::record_finding(
                findings,
                Check::Counts,
                Severity::Error,
                Some(configuration.id.as_str()),
                crate::rule!(
                    "topology.design-repeats-configuration-ordinal",
                    "design repeats configuration ordinal {}",
                    configuration.ordinal
                ),
            );
        }
        if let Some(source_index) = configuration.source_index {
            if !configuration_source_indices.insert(source_index) {
                super::record_finding(
                    findings,
                    Check::Counts,
                    Severity::Error,
                    Some(configuration.id.as_str()),
                    crate::rule!(
                        "topology.design-repeats-configuration-source-index",
                        "design repeats configuration source index {source_index}"
                    ),
                );
            }
        }
        for body in configuration.bodies.iter().flatten() {
            if ids
                .bodies(body.as_str(), crate::index::StandardIndex)
                .is_none()
            {
                ref_error(
                    findings,
                    configuration.id.as_str(),
                    "configuration body",
                    body.as_str(),
                );
            }
        }
        for parameter in configuration.parameter_overrides.keys() {
            if !parameter_ids.contains(parameter.as_str()) {
                ref_error(
                    findings,
                    configuration.id.as_str(),
                    "configuration parameter override",
                    parameter.as_str(),
                );
            }
        }
        let suppressed_features = BorrowedIdentities::build(|add| {
            for (feature, state) in &configuration.feature_states {
                if state.evaluation.is_suppressed() {
                    add(feature.as_str(), ());
                }
            }
        });
        if configuration.active {
            for feature in &ir.model.features {
                if suppressed_features.contains(feature.id.as_str())
                    != feature.suppressed.unwrap_or(false)
                {
                    super::record_finding(
                        findings,
                        Check::ReferentialIntegrity,
                        Severity::Error,
                        Some(configuration.id.as_str()),
                        crate::rule!(
                            "topology.active-configuration-suppression-disagrees-current-feature",
                            "active configuration suppression disagrees with current feature state"
                        ),
                    );
                }
            }
        }
        for (parameter, value) in &configuration.parameter_values {
            match parameter_values.get(parameter.as_str()) {
                None => ref_error(
                    findings,
                    configuration.id.as_str(),
                    "configuration parameter value",
                    parameter.as_str(),
                ),
                Some(baseline)
                    if baseline.is_some_and(|baseline| {
                        std::mem::discriminant(baseline) != std::mem::discriminant(value)
                    }) =>
                {
                    geometry_error(
                        findings,
                        configuration.id.as_str(),
                        crate::rule!(
                            "topology.configuration-parameter-value-invalid",
                            "configuration parameter value is invalid"
                        ),
                    );
                }
                Some(_) => {}
            }
        }
        for (feature, state) in &configuration.feature_states {
            if let crate::features::FeatureOperation::SplitFace { method, .. } =
                state.definition.operation()
            {
                check_split_face_input_run(findings, configuration.id.as_str(), method);
            }
            let feature_ordinal = features.get(feature.as_str()).copied();
            if feature_ordinal.is_none() {
                ref_error(
                    findings,
                    configuration.id.as_str(),
                    "configuration feature state",
                    feature.as_str(),
                );
            }
            for dependency in &state.dependencies {
                match features.get(dependency.as_str()) {
                    None => ref_error(
                        findings,
                        configuration.id.as_str(),
                        "configuration feature dependency",
                        dependency.as_str(),
                    ),
                    Some(dependency_ordinal)
                        if feature_ordinal.is_some_and(|feature_ordinal| {
                            *dependency_ordinal >= feature_ordinal
                        }) =>
                    {
                        super::record_related_finding(
                            findings,
                            Check::ReferentialIntegrity,
                            Severity::Error,
                            configuration.id.as_str(),
                            &[dependency.as_str(), feature.as_str()],
                            crate::rule!(
                                "topology.configuration-feature-dependency-does-not-precede",
                                "configuration feature dependency `{}` does not precede `{}`",
                                dependency.as_str(),
                                feature.as_str()
                            ),
                        );
                    }
                    Some(_) => {}
                }
            }
            for reference in regeneration_references(state.definition.operation()) {
                match features.get(reference.as_str()) {
                    None => ref_error(
                        findings,
                        configuration.id.as_str(),
                        "configuration definition feature",
                        reference.as_str(),
                    ),
                    Some(reference_ordinal)
                        if feature_ordinal.is_some_and(|feature_ordinal| {
                            *reference_ordinal >= feature_ordinal
                        }) =>
                    {
                        super::record_related_finding(
                            findings,
                            Check::ReferentialIntegrity,
                            Severity::Error,
                            configuration.id.as_str(),
                            &[reference.as_str(), feature.as_str()],
                            crate::rule!(
                                "topology.configuration-definition-feature-does-not-precede",
                                "configuration definition feature `{}` does not precede `{}`",
                                reference.as_str(),
                                feature.as_str()
                            ),
                        );
                    }
                    Some(_)
                        if !state
                            .dependencies
                            .iter()
                            .any(|dependency| dependency.as_str() == reference.as_str()) =>
                    {
                        super::record_related_finding(
                            findings,
                            Check::ReferentialIntegrity,
                            Severity::Error,
                            configuration.id.as_str(),
                            &[feature.as_str(), reference.as_str()],
                            crate::rule!("topology.configuration-feature-state-omits-referenced-feature", 
                                "configuration feature state `{}` omits referenced feature `{}` from its dependencies",
                                feature.as_str(),
                                reference.as_str()
                            ),
                        );
                    }
                    Some(_) => {}
                }
            }
            for output in state.evaluation.outputs() {
                if ids
                    .bodies(output.as_str(), crate::index::StandardIndex)
                    .is_none()
                {
                    ref_error(
                        findings,
                        configuration.id.as_str(),
                        "configuration feature output",
                        output.as_str(),
                    );
                }
            }
        }
        check_configuration_state_closure(configuration, findings);
    }
    if active_configurations > 1 {
        super::record_finding(
            findings,
            Check::Counts,
            Severity::Error,
            None,
            crate::rule!(
                "topology.design-multiple-active-configurations",
                "design has multiple active configurations"
            ),
        );
    }
    let feature_records = BorrowedIdentities::build(|add| {
        for feature in &ir.model.features {
            add(feature.id.as_str(), feature);
        }
    });
    let sketch_entities = BorrowedIdentities::build(|add| {
        for entity in &ir.model.sketch_entities {
            add(entity.id().as_str(), ());
        }
    });
    let spatial_sketch_entity_owners = BorrowedIdentities::build(|add| {
        for entity in &ir.model.spatial_sketch_entities {
            let (identity, value) = (entity.id().as_str(), entity.sketch.as_str());
            add(identity, value);
        }
    });
    let mut reported_plane_cycles = std::collections::HashSet::new();
    for feature in &ir.model.features {
        let mut path: Vec<(&str, cadmpeg_core::decode::DepthGuard<'_>)> = Vec::new();
        let mut positions = BorrowedIdentities::new();
        let mut cursor = feature.id.as_str();
        loop {
            if let Some(&cycle_start) = positions.get(cursor) {
                let mut cycle: Vec<&str> = path[cycle_start..].iter().map(|(id, _)| *id).collect();
                cycle.sort_unstable_by(Ord::cmp);
                let cycle = &cycle;
                if !reported_plane_cycles.contains(cycle) {
                    let finding = Finding {
                        rule: crate::rule_name!("topology.datum-plane-reference-cycle-contains"),
                        related: cycle
                            .iter()
                            .copied()
                            .filter(|id| *id != feature.id.as_str())
                            .map(str::to_owned)
                            .collect(),
                        check: Check::ReferentialIntegrity,
                        severity: Severity::Error,
                        message: format!(
                            "datum-plane reference cycle contains {}",
                            PlaneCyclePath(cycle)
                        ),
                        entity: Some(feature.id.as_str().to_owned()),
                    };
                    findings.push(finding);
                    reported_plane_cycles.insert(cycle.clone());
                }
                break;
            }

            positions.insert(cursor, path.len());
            let depth = ctx.enter_nested("datum-plane traversal depth")?;
            path.push((cursor, depth));

            let Some(next) = feature_records.get(cursor).and_then(|feature| {
                let FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
                    reference: Some(DatumPlaneReference::Feature { feature: reference }),
                    ..
                }) = feature.evaluation.definition()
                else {
                    return None;
                };
                Some(reference.as_str())
            }) else {
                break;
            };
            cursor = next;
        }
    }
    let parameters_by_id = BorrowedIdentities::build(|add| {
        for parameter in &ir.model.parameters {
            let (identity, value) = (parameter.id.as_str(), parameter.owner.as_ref());
            add(identity, value);
        }
    });
    let input_topologies = BorrowedIdentities::build(|add| {
        for state in &ir.model.feature_input_topologies {
            let (identity, value) = (state.id.as_str(), state);
            add(identity, value);
        }
    });
    let mut topology_owners = BorrowedIdentities::new();
    for state in &ir.model.feature_input_topologies {
        if !features.contains(state.input_of.as_str()) {
            ref_error(
                findings,
                state.id.as_str(),
                "input feature",
                state.input_of.as_str(),
            );
        }
        if !topology_owners.insert_unique(state.input_of.as_str(), ()) {
            super::record_finding(
                findings,
                Check::Counts,
                Severity::Error,
                Some(state.input_of.as_str()),
                crate::rule!(
                    "topology.feature-multiple-input-topology-states",
                    "feature has multiple input topology states"
                ),
            );
        }
        validate_input_edge_geometry(findings, state);
        validate_input_face_owners(findings, state);
        validate_input_face_geometry(findings, state);
        validate_input_body_writers(findings, state, &features);
    }
    let mut result_owners = BorrowedIdentities::new();
    for state in &ir.model.feature_result_topologies {
        if !features.contains(state.output_of.as_str()) {
            ref_error(
                findings,
                state.id.as_str(),
                "result feature",
                state.output_of.as_str(),
            );
        }
        if !result_owners.insert_unique(state.output_of.as_str(), ()) {
            super::record_finding(
                findings,
                Check::Counts,
                Severity::Error,
                Some(state.output_of.as_str()),
                crate::rule!(
                    "topology.feature-multiple-result-topology-states",
                    "feature has multiple result topology states"
                ),
            );
        }
    }
    let result_topologies_by_feature = BorrowedIdentities::build(|add| {
        for state in &ir.model.feature_result_topologies {
            let (identity, value) = (state.output_of.as_str(), state);
            add(identity, value);
        }
    });
    let mut occurrence_ids = BorrowedIdentities::new();
    occurrence_ids.extend_unique(
        ir.model
            .occurrences
            .iter()
            .map(|occurrence| occurrence.id.as_str()),
    );
    let mut product_definition_ids = BorrowedIdentities::new();
    product_definition_ids.extend_unique(
        ir.model
            .product_definitions
            .iter()
            .map(|definition| definition.id.as_str()),
    );
    let mut sketch_ids = BorrowedIdentities::new();
    sketch_ids.extend_unique(ir.model.sketches.iter().map(|sketch| sketch.id.as_str()));
    let mut spatial_sketch_ids = BorrowedIdentities::new();
    spatial_sketch_ids.extend_unique(
        ir.model
            .spatial_sketches
            .iter()
            .map(|sketch| sketch.id.as_str()),
    );
    let mut block_definition_ids = BorrowedIdentities::new();
    block_definition_ids.extend_unique(
        ir.model
            .features
            .iter()
            .filter(|candidate| {
                matches!(
                    candidate.evaluation.definition().operation(),
                    FeatureOperation::SketchBlockDefinition { .. }
                )
            })
            .map(|candidate| candidate.id.as_str()),
    );
    let file_keys = crate::validate::products::decode_set::file_keys(ir);
    let mut feature_ordinals = std::collections::BTreeSet::new();
    for feature in &ir.model.features {
        if !feature_ordinals.insert(feature.ordinal) {
            super::record_finding(
                findings,
                Check::Counts,
                Severity::Error,
                Some(feature.id.as_str()),
                crate::rule!(
                    "topology.design-repeats-feature-ordinal",
                    "design repeats feature ordinal {}",
                    feature.ordinal
                ),
            );
        }
        for dependency in &feature.dependencies {
            match features.get(dependency.as_str()) {
                None => ref_error(
                    findings,
                    feature.id.as_str(),
                    "dependency feature",
                    dependency.as_str(),
                ),
                Some(ordinal) if *ordinal >= feature.ordinal => super::record_related_finding(
                    findings,
                    Check::ReferentialIntegrity,
                    Severity::Error,
                    feature.id.as_str(),
                    &[dependency.as_str()],
                    crate::rule!(
                        "topology.dependency-feature-does-not-precede-consumer",
                        "dependency feature `{}` does not precede its consumer",
                        dependency.as_str()
                    ),
                ),
                Some(_) => {}
            }
        }
        for item in &feature.source_content {
            match item {
                FeatureSourceContent::Text(_) => {}
                FeatureSourceContent::Parameter(parameter) => {
                    match parameters_by_id.get(parameter.as_str()) {
                        None => {
                            ref_error(
                                findings,
                                feature.id.as_str(),
                                "content parameter",
                                parameter.as_str(),
                            );
                        }
                        Some(owner) if !same_feature_owner(*owner, Some(&feature.id)) => {
                            super::record_related_finding(
                                findings,
                                Check::ReferentialIntegrity,
                                Severity::Error,
                                feature.id.as_str(),
                                &[parameter.as_str()],
                                crate::rule!(
                                    "topology.content-parameter-belongs-another-feature",
                                    "content parameter `{}` belongs to another feature",
                                    parameter.as_str()
                                ),
                            );
                        }
                        Some(_) => {}
                    }
                }
                FeatureSourceContent::Feature(child) => match features.get(child.as_str()) {
                    None => ref_error(
                        findings,
                        feature.id.as_str(),
                        "content child",
                        child.as_str(),
                    ),
                    Some(ordinal) if *ordinal <= feature.ordinal => super::record_related_finding(
                        findings,
                        Check::ReferentialIntegrity,
                        Severity::Error,
                        feature.id.as_str(),
                        &[child.as_str()],
                        crate::rule!(
                            "topology.content-child-does-not-follow-parent",
                            "content child `{}` does not follow its parent",
                            child.as_str()
                        ),
                    ),
                    Some(_) => {}
                },
            }
        }
        for body in feature.evaluation.outputs() {
            if ids
                .bodies(body.as_str(), crate::index::StandardIndex)
                .is_none()
            {
                ref_error(findings, feature.id.as_str(), "output body", body.as_str());
            }
        }

        let mut paths = Vec::new();
        let mut edge_selections = Vec::new();
        let mut face_selections = Vec::new();
        let mut vertex_selections = Vec::new();
        let mut body_selections = Vec::new();
        let definition = match feature.evaluation.definition() {
            FeatureDefinition::PostProcess { operation, .. }
            | FeatureDefinition::Operation(operation) => operation,
        };
        match definition {
            FeatureOperation::Unresolved { .. }
            | FeatureOperation::Primitive { .. }
            | FeatureOperation::SheetMetalBaseFlange { .. }
            | FeatureOperation::PlanarPatch { .. } => {}
            FeatureOperation::ReferenceImage { asset, .. } => {
                if !asset_ids.contains(asset.as_str()) {
                    ref_error(
                        findings,
                        feature.id.as_str(),
                        "reference-image asset",
                        asset.as_str(),
                    );
                }
            }
            FeatureOperation::Decal { asset, faces, .. } => {
                if !asset_ids.contains(asset.as_str()) {
                    ref_error(findings, feature.id.as_str(), "decal asset", asset.as_str());
                }
                face_selections.push(faces);
            }
            FeatureOperation::Block { .. } => {}

            FeatureOperation::ExtractBody { source } => body_selections.push(source),
            FeatureOperation::FaceBlend { operands, .. } => {
                face_selections.push(operands.first_faces());
                face_selections.push(operands.second_faces());
            }
            FeatureOperation::FullRoundFillet { groups } => {
                for group in groups {
                    face_selections.push(group.center_faces());
                    for side in [group.side_one_faces(), group.side_two_faces()] {
                        if let crate::features::edge_treatments::FullRoundSideSelection::Explicit(
                            selection,
                        ) = side
                        {
                            face_selections.push(selection);
                        }
                    }
                }
            }
            FeatureOperation::SewBodies { bodies, .. } => body_selections.push(bodies),
            FeatureOperation::BaseFeature { bodies } => body_selections.push(bodies),
            FeatureOperation::MeshGenerateFaceGroups {
                source: tessellations,
                ..
            }
            | FeatureOperation::MeshCombineFaceGroups {
                source: tessellations,
            }
            | FeatureOperation::MeshImport { tessellations }
            | FeatureOperation::MeshSection {
                source: tessellations,
                ..
            }
            | FeatureOperation::MeshModify {
                source: tessellations,
                ..
            } => {
                if matches!(
                    definition,
                    FeatureOperation::MeshImport { .. }
                        | FeatureOperation::MeshGenerateFaceGroups { .. }
                        | FeatureOperation::MeshCombineFaceGroups { .. }
                        | FeatureOperation::MeshModify {
                            modification: crate::features::mesh::MeshModification::Separate { .. }
                                | crate::features::mesh::MeshModification::PlaneCut { .. },
                            ..
                        }
                ) {
                    if let crate::features::mesh::MeshSelection::Unresolved { feature: origin } =
                        tessellations
                    {
                        if !features.contains(origin.as_str()) {
                            ref_error(
                                findings,
                                feature.id.as_str(),
                                "mesh source feature",
                                origin.as_str(),
                            );
                        }
                    }
                }
                if let crate::features::mesh::MeshSelection::Tessellations(tessellations) =
                    tessellations
                {
                    for tessellation in tessellations {
                        if ids
                            .tessellations(tessellation.as_str(), crate::index::StandardIndex)
                            .is_none()
                        {
                            ref_error(
                                findings,
                                feature.id.as_str(),
                                if matches!(
                                    definition,
                                    FeatureOperation::MeshGenerateFaceGroups { .. }
                                        | FeatureOperation::MeshCombineFaceGroups { .. }
                                ) {
                                    "mesh face-group tessellation"
                                } else {
                                    "mesh source tessellation"
                                },
                                tessellation.as_str(),
                            );
                        }
                    }
                }
            }
            FeatureOperation::MeshConvert(conversion) => {
                for source in &conversion.sources {
                    if let crate::features::mesh::MeshSelection::Tessellations(tessellations) =
                        source
                    {
                        for tessellation in tessellations {
                            if ids
                                .tessellations(tessellation.as_str(), crate::index::StandardIndex)
                                .is_none()
                            {
                                ref_error(
                                    findings,
                                    feature.id.as_str(),
                                    "mesh conversion source tessellation",
                                    tessellation.as_str(),
                                );
                            }
                        }
                    }
                }
            }
            FeatureOperation::InsertBodies { .. } => {}
            FeatureOperation::InsertComponent { occurrence } => {
                if !occurrence_ids.contains(occurrence.as_str()) {
                    ref_error(
                        findings,
                        feature.id.as_str(),
                        "inserted component occurrence",
                        occurrence.as_str(),
                    );
                }
            }
            FeatureOperation::InsertComponents { components } => {
                for occurrence in components.occurrences() {
                    if !occurrence_ids.contains(occurrence.as_str()) {
                        ref_error(
                            findings,
                            feature.id.as_str(),
                            "inserted component occurrence",
                            occurrence.as_str(),
                        );
                    }
                }
            }
            FeatureOperation::ComponentTransfer {
                occurrence,
                component,
                source_owner,
                target_owner,
                source_transform,
                target_transform,
                ..
            } => {
                if let Some(occurrence) = occurrence {
                    if !occurrence_ids.contains(occurrence.as_str()) {
                        ref_error(
                            findings,
                            feature.id.as_str(),
                            "transferred component occurrence",
                            occurrence.as_str(),
                        );
                    }
                }
                for (role, definition) in [
                    ("transferred component", component),
                    ("source component owner", source_owner),
                    ("target component owner", target_owner),
                ] {
                    if let Some(definition) = definition {
                        if !product_definition_ids.contains(definition.as_str()) {
                            ref_error(findings, feature.id.as_str(), role, definition.as_str());
                        }
                    }
                }
                for transform in [source_transform, target_transform].into_iter().flatten() {
                    if !transform
                        .rows()
                        .iter()
                        .flatten()
                        .all(|value| value.is_finite())
                    {
                        super::record_finding(
                            findings,
                            Check::ReferentialIntegrity,
                            Severity::Error,
                            Some(feature.id.as_str()),
                            crate::rule!(
                                "topology.component-transfer-placement-contains-non-finite",
                                "component transfer placement contains non-finite values"
                            ),
                        );
                        break;
                    }
                }
            }
            FeatureOperation::CapturedComponentPositions { positions } => {
                for position in positions {
                    if let Some(occurrence) = &position.occurrence {
                        if !occurrence_ids.contains(occurrence.as_str()) {
                            ref_error(
                                findings,
                                feature.id.as_str(),
                                "captured component occurrence",
                                occurrence.as_str(),
                            );
                        }
                    }
                }
            }
            FeatureOperation::AssemblyJoint {} => {}
            FeatureOperation::Form(construction) => {
                check_ids(
                    findings,
                    feature.id.as_str(),
                    "Form control cage",
                    construction
                        .referenced_cages()
                        .map(super::super::ids::SubdId::as_str),
                    |identity| ids.subds(identity, crate::index::StandardIndex).is_some(),
                );
            }
            FeatureOperation::CosmeticThread { face, .. } => face_selections.push(face),
            FeatureOperation::Extrude {
                direction, start, ..
            } => {
                if let crate::features::extents::ExtrudeDirection::Explicit {
                    source:
                        Some(crate::features::extents::ExtrusionDirectionSource::Edge { reference }),
                    ..
                } = direction
                {
                    paths.push(reference);
                }
                if let ExtrudeStart::FromFace { face, .. } = start {
                    face_selections.push(face);
                }
            }
            FeatureOperation::SheetMetalContourFlange { .. } => {}
            FeatureOperation::SheetMetalUnfold { construction } => {
                face_selections.extend(construction.stationary.iter());
                face_selections.extend(construction.bends.iter());
            }
            FeatureOperation::SheetMetalRefold { construction } => {
                if let Some(source) = &construction.unfold {
                    let candidate = feature_records.get(source.as_str());
                    if !candidate.is_some_and(|candidate| {
                        matches!(
                            candidate.evaluation.definition().operation(),
                            FeatureOperation::SheetMetalUnfold { .. }
                        )
                    }) {
                        ref_error(
                            findings,
                            feature.id.as_str(),
                            "refold Unfold",
                            source.as_str(),
                        );
                    }
                    if candidate.is_some_and(|candidate| candidate.ordinal >= feature.ordinal)
                        || !feature.dependencies.contains(source)
                    {
                        geometry_error(
                            findings,
                            feature.id.as_str(),
                            crate::rule!(
                                "topology.refold-unfold-must-precede-refold-occur",
                                "refold Unfold must precede Refold and occur in its dependencies"
                            ),
                        );
                    }
                }
            }
            FeatureOperation::SheetMetalBendLines { construction } => {
                if let Some(stationary) = &construction.stationary {
                    face_selections.push(stationary);
                }
                for bend in &construction.bends {
                    if let Some(line) = &bend.line {
                        paths.push(line);
                    }
                }
            }
            FeatureOperation::SheetMetalEdgeFlange(construction) => {
                if let Some(edges) = &construction.edges {
                    edge_selections.push(edges);
                }
                if matches!(&construction.height, Some(crate::features::sheet_metal_forms::SheetMetalFlangeHeight::ToObject(target)) if matches!(&target.target, Some(crate::features::sheet_metal_forms::SheetMetalFlangeHeightTarget::Native(native)) if native.is_empty()))
                {
                    geometry_error(
                        findings,
                        feature.id.as_str(),
                        crate::rule!(
                            "topology.sheet-metal-edge-flange-height-invalid",
                            "sheet-metal edge-flange height is invalid"
                        ),
                    );
                }
            }
            FeatureOperation::SheetMetalAttachedPlate { attachment, .. }
            | FeatureOperation::SheetMetalBend { attachment, .. } => {
                edge_selections.push(attachment);
                if let FeatureOperation::SheetMetalAttachedPlate { profile, .. } = definition {
                    sheet_metal::check_profile(&feature.id, profile, ids, findings);
                    sheet_metal::check_pair(feature, &ir.model.features, findings);
                }
                if let FeatureOperation::SheetMetalBend { plate, .. } = definition {
                    let candidate = feature_records.get(plate.as_str());
                    let valid_plate = candidate.is_some_and(|candidate| {
                        matches!(
                            candidate.evaluation.definition().operation(),
                            FeatureOperation::SheetMetalAttachedPlate { .. }
                        )
                    });
                    if !valid_plate {
                        ref_error(
                            findings,
                            feature.id.as_str(),
                            "attached plate",
                            plate.as_str(),
                        );
                    }
                    if candidate.is_some_and(|candidate| candidate.ordinal >= feature.ordinal)
                        || !feature
                            .dependencies
                            .iter()
                            .any(|dependency| dependency == plate)
                    {
                        geometry_error(
                            findings,
                            feature.id.as_str(),
                            crate::rule!("topology.bend-attached-plate-must-precede-bend", "bend attached plate must precede the bend and occur in its dependencies"),
                        );
                    }
                }
            }
            FeatureOperation::SheetMetalCorner { bend, .. } => {
                let candidate = feature_records.get(bend.as_str());
                if !candidate.is_some_and(|candidate| {
                    matches!(
                        candidate.evaluation.definition().operation(),
                        FeatureOperation::SheetMetalBend { .. }
                    )
                }) {
                    ref_error(findings, feature.id.as_str(), "corner bend", bend.as_str());
                }
                if candidate.is_some_and(|candidate| candidate.ordinal >= feature.ordinal)
                    || !feature.dependencies.contains(bend)
                {
                    geometry_error(
                        findings,
                        feature.id.as_str(),
                        crate::rule!(
                            "topology.corner-bend-must-precede-corner-occur",
                            "corner bend must precede the corner and occur in its dependencies"
                        ),
                    );
                }
            }
            FeatureOperation::SheetMetalHem { edges, .. } => edge_selections.push(edges),
            FeatureOperation::Revolve { construction, .. } => {
                paths.extend(construction.axis().and_then(|axis| axis.reference.as_ref()));
                if construction
                    .extent()
                    .is_some_and(|extent| !extent.angles_within_turn())
                {
                    geometry_error(
                        findings,
                        feature.id.as_str(),
                        crate::rule!(
                            "topology.revolution-angular-travel-must-not-exceed",
                            "revolution angular travel must not exceed one turn"
                        ),
                    );
                }
            }
            FeatureOperation::Sweep {
                path,
                orientation,
                guide_rail,
                ..
            } => {
                paths.extend(path);
                if let Some(guide_rail) = guide_rail {
                    paths.push(&guide_rail.path);
                }
                if let Some(crate::features::sweeps::SweepOrientation::Auxiliary { path, .. }) =
                    orientation
                {
                    paths.push(path);
                }
                if let Some(crate::features::sweeps::SweepOrientation::GuideSurface { faces }) =
                    orientation
                {
                    face_selections.push(faces);
                }
            }
            FeatureOperation::Loft {
                sections, guidance, ..
            } => {
                for section in sections {
                    match section {
                        crate::features::profiles::LoftSection::Profile(_) => {}
                        crate::features::profiles::LoftSection::Point(
                            crate::features::profiles::LoftPointSection::Native(_),
                        ) => {}
                        crate::features::profiles::LoftSection::Point(
                            crate::features::profiles::LoftPointSection::Point(_),
                        ) => {}
                        crate::features::profiles::LoftSection::Point(
                            crate::features::profiles::LoftPointSection::Vertex(vertex),
                        ) => check_ids(
                            findings,
                            feature.id.as_str(),
                            "loft section vertex",
                            std::iter::once(vertex.as_str()),
                            |identity| {
                                ids.vertices(identity, crate::index::StandardIndex)
                                    .is_some()
                            },
                        ),
                    }
                }
                match guidance {
                    crate::features::LoftGuidance::Guides(guides) => paths.extend(guides),
                    crate::features::LoftGuidance::Centerline(centerline) => {
                        paths.push(centerline);
                    }
                }
            }
            FeatureOperation::Rib { .. } => {}
            FeatureOperation::Fillet { groups } => {
                edge_selections.extend(groups.iter().map(|group| &group.edges));
            }
            FeatureOperation::Chamfer { groups, .. } => {
                edge_selections.extend(groups.iter().map(|group| &group.edges));
            }
            FeatureOperation::Shell {
                bodies,
                removed_faces,
                ..
            } => {
                if let Some(bodies) = bodies {
                    body_selections.push(bodies);
                }
                face_selections.push(removed_faces);
            }
            FeatureOperation::OffsetShape { source, .. } => body_selections.push(source),
            FeatureOperation::Compound { members } => body_selections.push(members),
            FeatureOperation::RefineShape { source }
            | FeatureOperation::ReverseShape { source } => body_selections.push(source),
            FeatureOperation::RuledBetweenCurves { first, second, .. } => {
                paths.push(first);
                paths.push(second);
            }
            FeatureOperation::SectionShape { operands, .. } => {
                body_selections.push(operands.first());
                body_selections.push(operands.second());
            }
            FeatureOperation::MirrorShape {
                source,
                plane_reference,
                ..
            } => {
                body_selections.push(source);
                face_selections.extend(plane_reference);
            }
            FeatureOperation::Thicken { faces, result, .. } => {
                face_selections.push(faces);
                if let Some(crate::features::operation_settings::SolidFeatureResult::Boolean {
                    targets,
                    ..
                }) = result
                {
                    body_selections.push(targets);
                }
            }
            FeatureOperation::OffsetSurface { faces, .. } => {
                face_selections.push(faces);
            }
            FeatureOperation::KnitSurface { faces, .. } => {
                face_selections.push(faces);
            }
            FeatureOperation::UnstitchFaces { faces } => {
                face_selections.push(faces);
            }
            FeatureOperation::FilledSurface {
                boundary,
                support_faces,
                interior_constraints,
                ..
            } => {
                match boundary {
                    crate::features::surface_inputs::SurfaceBoundary::Edges(edges) => {
                        edge_selections.push(edges);
                    }
                    crate::features::surface_inputs::SurfaceBoundary::Path(path) => {
                        paths.push(path);
                    }
                }
                face_selections.push(support_faces);
                paths.extend(interior_constraints);
            }
            FeatureOperation::TrimSurface { faces, tool, .. } => {
                face_selections.push(faces);
                paths.push(tool);
            }
            FeatureOperation::ExtendSurface { faces, .. } => {
                face_selections.push(faces);
            }
            FeatureOperation::UntrimSurface { faces, loops, .. } => {
                face_selections.push(faces);
                if let crate::features::surfaces::UntrimLoops::Selected { edges } = loops {
                    edge_selections.push(edges);
                }
            }
            FeatureOperation::RuledSurface {
                edges,
                support_faces,
                ..
            } => {
                edge_selections.push(edges);
                face_selections.push(support_faces);
            }
            FeatureOperation::Draft {
                faces,
                anchor,
                second_side,
                ..
            } => {
                if second_side.is_some()
                    && !matches!(
                        anchor,
                        crate::features::direct_edit::DraftAnchor::NeutralPlane {
                            pull: Some(_),
                            ..
                        }
                    )
                {
                    geometry_error(
                        findings,
                        feature.id.as_str(),
                        crate::rule!(
                            "topology.two-sided-draft-no-neutral-plane",
                            "two-sided draft has no neutral-plane pull direction"
                        ),
                    );
                }
                face_selections.push(faces);
                match anchor {
                    crate::features::direct_edit::DraftAnchor::NeutralPlane { plane, .. } => {
                        face_selections.push(plane);
                    }
                    crate::features::direct_edit::DraftAnchor::PartingLine { tool, .. } => {
                        face_selections.push(tool);
                    }
                }
                if let Some(pull_plane) = anchor.pull().and_then(|pull| pull.plane.as_ref()) {
                    check_plane_feature_reference(
                        findings,
                        feature,
                        pull_plane,
                        &feature_records,
                        "draft pull plane",
                    );
                }
                if anchor
                    .pull()
                    .is_some_and(|pull| pull.plane.is_some() && pull.frame.is_some())
                {
                    geometry_error(
                        findings,
                        feature.id.as_str(),
                        crate::rule!(
                            "topology.draft-pull-states-both-datum-plane",
                            "draft pull states both a datum plane and a plane frame"
                        ),
                    );
                }
                if anchor
                    .pull()
                    .is_some_and(|pull| !pull.frame_matches_direction())
                {
                    geometry_error(
                        findings,
                        feature.id.as_str(),
                        crate::rule!(
                            "topology.draft-pull-plane-frame-normal-not",
                            "draft pull plane frame normal is not parallel to the pull direction"
                        ),
                    );
                }
            }
            FeatureOperation::BoundaryFill { tools, cells, .. } => {
                body_selections.push(tools);
                body_selections.extend(cells.iter().filter_map(|cell| match cell {
                    BoundaryFillCell::BodyRegion(body) => Some(body),
                    BoundaryFillCell::Recorded { .. } => None,
                }));
            }
            FeatureOperation::SplitBody { targets, tool, .. } => {
                body_selections.push(targets);
                match tool {
                    SplitBodyTool::Faces(faces) => face_selections.push(faces),
                    SplitBodyTool::Plane { plane } => check_plane_feature_reference(
                        findings,
                        feature,
                        plane,
                        &feature_records,
                        "split-body tool plane",
                    ),
                }
            }
            FeatureOperation::SilhouetteSplit { target, .. } => {
                body_selections.push(target);
            }
            FeatureOperation::SplitFace {
                targets,
                tool,
                method,
            } => {
                face_selections.push(targets);
                check_split_face_input_run(findings, feature.id.as_str(), method);
                match tool {
                    SplitFaceTool::Faces(faces) => face_selections.push(faces),
                    SplitFaceTool::Native(_) => {}
                    SplitFaceTool::Path(path) => paths.push(path),
                    SplitFaceTool::Plane { plane } => check_plane_feature_reference(
                        findings,
                        feature,
                        plane,
                        &feature_records,
                        "split-face tool plane",
                    ),
                    SplitFaceTool::Planes { planes } => {
                        for plane in planes {
                            check_plane_feature_reference(
                                findings,
                                feature,
                                plane,
                                &feature_records,
                                "split-face tool plane",
                            );
                        }
                    }
                }
            }
            FeatureOperation::DeleteFace { faces, .. } => {
                face_selections.push(faces);
            }
            FeatureOperation::ReplaceFace { operands } => {
                face_selections.push(operands.targets());
                face_selections.push(operands.replacements());
            }
            FeatureOperation::MoveFace { faces, .. } => {
                face_selections.push(faces);
            }
            FeatureOperation::MoveBody { bodies, .. } => {
                body_selections.push(bodies);
            }
            FeatureOperation::Dome { faces, .. } => {
                face_selections.push(faces);
            }
            FeatureOperation::Flex { .. } => {}
            FeatureOperation::Scale { bodies, center, .. } => {
                body_selections.push(bodies);
                let center_valid = center.as_ref().is_none_or(|center| match center {
                    ScaleCenter::Point(_) => true,
                    ScaleCenter::Native(reference) => !reference.is_empty(),
                    ScaleCenter::Centroid | ScaleCenter::ModelOrigin => true,
                });
                if !center_valid {
                    geometry_error(
                        findings,
                        feature.id.as_str(),
                        crate::rule!(
                            "topology.scale-transform-invalid",
                            "scale transform is invalid"
                        ),
                    );
                }
            }
            FeatureOperation::Combine { operands, .. } => {
                body_selections.push(operands.target());
                body_selections.push(operands.tools());
            }
            FeatureOperation::CutWithSurface { targets, tools, .. } => {
                body_selections.push(targets);
                face_selections.push(tools);
            }
            FeatureOperation::TrimBodies { operands, .. } => {
                body_selections.push(operands.targets());
                body_selections.push(operands.tools());
            }
            FeatureOperation::TrimBodiesAtPlane { targets, plane, .. } => {
                body_selections.push(targets);
                check_plane_feature_reference(
                    findings,
                    feature,
                    plane,
                    &feature_records,
                    "trim-bodies tool plane",
                );
            }
            FeatureOperation::DeleteBody { bodies, .. } => {
                body_selections.push(bodies);
            }
            FeatureOperation::Hole { face, .. } => face_selections.extend(face),
            FeatureOperation::Pattern { seeds, pattern } => {
                collect_pattern_paths(pattern, &mut paths);
                for seed in seeds {
                    match seed {
                        PatternSeed::Native(native) => {
                            if !non_blank_native_reference(native) {
                                ref_error(findings, feature.id.as_str(), "native seed", native);
                            }
                        }
                        PatternSeed::Feature(seed) => match features.get(seed.as_str()) {
                            None => ref_error(
                                findings,
                                feature.id.as_str(),
                                "seed feature",
                                seed.as_str(),
                            ),
                            Some(ordinal) if *ordinal >= feature.ordinal => {
                                super::record_related_finding(
                                    findings,
                                    Check::ReferentialIntegrity,
                                    Severity::Error,
                                    feature.id.as_str(),
                                    &[seed.as_str()],
                                    crate::rule!(
                                        "topology.seed-feature-does-not-precede-pattern",
                                        "seed feature `{}` does not precede its pattern",
                                        seed.as_str()
                                    ),
                                );
                            }
                            Some(_)
                                if !feature
                                    .dependencies
                                    .iter()
                                    .any(|dependency| dependency.as_str() == seed.as_str()) =>
                            {
                                super::record_related_finding(
                                    findings,
                                    Check::ReferentialIntegrity,
                                    Severity::Error,
                                    feature.id.as_str(),
                                    &[seed.as_str()],
                                    crate::rule!(
                                        "topology.pattern-omits-seed-feature-dependencies",
                                        "pattern omits seed feature `{}` from its dependencies",
                                        seed.as_str()
                                    ),
                                );
                            }
                            Some(_) => {}
                        },
                        PatternSeed::Faces(selection) => face_selections.push(selection),
                        PatternSeed::Bodies(selection) => body_selections.push(selection),
                        PatternSeed::Occurrences(occurrences) => {
                            for occurrence in occurrences {
                                if !occurrence_ids.contains(occurrence.as_str()) {
                                    ref_error(
                                        findings,
                                        feature.id.as_str(),
                                        "seed occurrence",
                                        occurrence.as_str(),
                                    );
                                }
                            }
                        }
                    }
                }
            }
            FeatureOperation::Sketch { sketch, .. } => {
                if let Some(sketch) = sketch.id() {
                    if !sketch_ids.contains(sketch.as_str()) {
                        ref_error(
                            findings,
                            feature.id.as_str(),
                            "owned sketch",
                            sketch.as_str(),
                        );
                    }
                }
            }
            FeatureOperation::SpatialSketch { sketch } => {
                if let Some(sketch) = sketch {
                    if !spatial_sketch_ids.contains(sketch.as_str()) {
                        ref_error(
                            findings,
                            feature.id.as_str(),
                            "owned spatial sketch",
                            sketch.as_str(),
                        );
                    }
                }
            }
            FeatureOperation::DatumCoordinateSystem { .. } => {}
            FeatureOperation::EquationCurve { .. } => {}

            FeatureOperation::ProjectedCurve {
                source,
                target_faces,
                ..
            } => {
                paths.push(source);
                face_selections.push(target_faces);
            }
            FeatureOperation::ProjectOnSurface {
                sources,
                support_face,
                ..
            } => {
                paths.push(sources);
                face_selections.push(support_face);
            }
            FeatureOperation::CompositeCurve { segments, .. } => {
                paths.extend(segments);
            }
            FeatureOperation::Helix { .. } => {}
            FeatureOperation::HelixNativeAxis { .. } => {}
            FeatureOperation::Coil { result, .. } => {
                use crate::features::operation_settings::SolidFeatureResult;
                if let SolidFeatureResult::Boolean { targets, .. } = result {
                    body_selections.push(targets);
                }
            }
            FeatureOperation::HelicalSweep { .. } => {}

            FeatureOperation::Binder {
                sources,
                construction,
            } => {
                for target in
                    sources
                        .iter()
                        .map(|source| &source.target)
                        .chain(match construction {
                            crate::features::binders::BinderConstruction::SubShape {
                                context,
                                ..
                            } => context.as_ref(),
                            crate::features::binders::BinderConstruction::Shape { .. } => None,
                        })
                {
                    if let crate::features::binders::BinderTarget::Feature { feature: target } =
                        target
                    {
                        match features.get(target.as_str()) {
                            None => ref_error(
                                findings,
                                feature.id.as_str(),
                                "binder target feature",
                                target.as_str(),
                            ),
                            Some(ordinal) if *ordinal >= feature.ordinal => {
                                super::record_related_finding(
                                    findings,
                                    Check::ReferentialIntegrity,
                                    Severity::Error,
                                    feature.id.as_str(),
                                    &[target.as_str()],
                                    crate::rule!(
                                        "topology.binder-target-feature-does-not-precede",
                                        "binder target feature `{}` does not precede its binder",
                                        target.as_str()
                                    ),
                                );
                            }
                            Some(_) => {}
                        }
                    }
                }
            }
            FeatureOperation::Wrap { face, .. } => {
                face_selections.push(face);
            }
            FeatureOperation::Sphere { .. } => {}
            FeatureOperation::Torus { .. } => {}
            FeatureOperation::PointGeometry { .. } => {}
            FeatureOperation::LineSegment { .. } => {}

            FeatureOperation::CircularArc { .. } => {}

            FeatureOperation::EllipticArc { .. } => {}

            FeatureOperation::Polyline { .. } => {}

            FeatureOperation::RegularPolygonCurve { .. } => {}
            FeatureOperation::FaceFromShapes { sources, .. } => {
                body_selections.push(sources);
            }
            FeatureOperation::TreeNode { children, .. } => {
                for child in children {
                    if !features.contains(child.as_str()) {
                        ref_error(findings, feature.id.as_str(), "tree child", child.as_str());
                    }
                }
            }
            FeatureOperation::DatumPlane { .. } => {}
            FeatureOperation::DatumThreePointPlane { points, .. } => {
                for point in points.iter() {
                    vertex_selections.push((point, "three-point datum-plane"));
                }
            }
            FeatureOperation::DatumAxis { axis } => datums::validate(
                ctx,
                ids,
                &file_keys,
                feature,
                axis,
                ir.tolerances.linear.get(),
                findings,
            )?,
            FeatureOperation::DatumPoint { construction, .. } => {
                let mut plane_references = Vec::new();
                if let Some(construction) = construction.as_deref() {
                    match construction {
                        crate::features::datums::DatumPointConstruction::CircleCenter { edge }
                        | crate::features::datums::DatumPointConstruction::DistanceOnEdge {
                            edge, ..
                        } => edge_selections.push(edge),
                        crate::features::datums::DatumPointConstruction::TwoEdgeIntersection { edges } => {
                            edge_selections.extend(edges);
                        }
                        crate::features::datums::DatumPointConstruction::ThreePlaneIntersection {
                            planes,
                        } => plane_references.extend(planes.iter()),
                        crate::features::datums::DatumPointConstruction::Vertex { vertex } => {
                            vertex_selections.push((vertex, "datum-point"));
                        }
                        crate::features::datums::DatumPointConstruction::SketchPoint { .. } => {}
                        crate::features::datums::DatumPointConstruction::EdgePlaneIntersection {
                            edge,
                            plane,
                        } => {
                            edge_selections.push(edge);
                            plane_references.push(plane);
                        }
                    }
                }
                for plane in plane_references {
                    match plane {
                        DatumPlaneReference::Feature { feature: reference } => {
                            match feature_records.get(reference.as_str()) {
                                None => ref_error(
                                    findings,
                                    feature.id.as_str(),
                                    "datum-point plane",
                                    reference.as_str(),
                                ),
                                Some(record)
                                    if !matches!(
                                        record.evaluation.definition().operation(),
                                        FeatureOperation::DatumPrincipalPlane { .. }
                                            | FeatureOperation::DatumPlane { .. }
                                            | FeatureOperation::Unresolved {
                                                family: UnresolvedFamily::DatumPlane
                                            }
                                            | FeatureOperation::DatumOffsetPlane { .. }
                                    ) =>
                                {
                                    geometry_error(
                                        findings,
                                        feature.id.as_str(),
                                        crate::rule!(
                                            "topology.datum-point-plane-reference-does-not",
                                            "datum-point plane reference does not name a plane"
                                        ),
                                    );
                                }
                                Some(record) if record.ordinal >= feature.ordinal => {
                                    geometry_error(
                                        findings,
                                        feature.id.as_str(),
                                        crate::rule!(
                                            "topology.datum-point-plane-does-not-precede",
                                            "datum-point plane does not precede the point"
                                        ),
                                    );
                                }
                                Some(_)
                                    if !feature.dependencies.iter().any(|dependency| {
                                        dependency.as_str() == reference.as_str()
                                    }) =>
                                {
                                    super::record_related_finding(
                                        findings,
                                        Check::ReferentialIntegrity,
                                        Severity::Error,
                                        feature.id.as_str(),
                                        &[reference.as_str()],
                                        crate::rule!("topology.datum-point-omits-plane-feature-dependencies", 
                                            "datum point omits plane feature `{}` from its dependencies",
                                            reference.as_str()
                                        ),
                                    );
                                }
                                Some(_) => {}
                            }
                        }
                        DatumPlaneReference::Face { face } => face_selections.push(face),
                        DatumPlaneReference::ResolvedPlane { .. } => {}
                    }
                }
            }
            FeatureOperation::DatumPrincipalPlane { .. }
            | FeatureOperation::SketchBlockDefinition { .. }
            | FeatureOperation::StoredGeometry {}
            | FeatureOperation::Native { .. } => {}
            FeatureOperation::SketchBlockInstance {
                block,
                placement: _,
            } => {
                if let Some(block) = block {
                    match features.get(block.as_str()) {
                        None => ref_error(
                            findings,
                            feature.id.as_str(),
                            "sketch block",
                            block.as_str(),
                        ),
                        Some(ordinal) if *ordinal >= feature.ordinal => geometry_error(
                            findings,
                            feature.id.as_str(),
                            crate::rule!(
                                "topology.sketch-block-does-not-precede-instance",
                                "sketch block does not precede its instance"
                            ),
                        ),
                        Some(_) if !block_definition_ids.contains(block.as_str()) => {
                            geometry_error(
                                findings,
                                feature.id.as_str(),
                                crate::rule!(
                                    "topology.sketch-block-target-not-block-definition",
                                    "sketch block target is not a block definition"
                                ),
                            );
                        }
                        Some(_)
                            if !feature
                                .dependencies
                                .iter()
                                .any(|dependency| dependency.as_str() == block.as_str()) =>
                        {
                            super::record_related_finding(
                                findings,
                                Check::ReferentialIntegrity,
                                Severity::Error,
                                feature.id.as_str(),
                                &[block.as_str()],
                                crate::rule!("topology.sketch-block-instance-omits-block-feature", 
                                    "sketch block instance omits block feature `{}` from its dependencies",
                                    block.as_str()
                                ),
                            );
                        }
                        Some(_) => {}
                    }
                }
            }
            FeatureOperation::DerivedGeometry { source } => match features.get(source.as_str()) {
                None => ref_error(
                    findings,
                    feature.id.as_str(),
                    "source feature",
                    source.as_str(),
                ),
                Some(ordinal) if *ordinal >= feature.ordinal => super::record_related_finding(
                    findings,
                    Check::ReferentialIntegrity,
                    Severity::Error,
                    feature.id.as_str(),
                    &[source.as_str()],
                    crate::rule!(
                        "topology.source-feature-does-not-precede-derived",
                        "source feature `{}` does not precede its derived geometry",
                        source.as_str()
                    ),
                ),
                Some(_)
                    if !feature
                        .dependencies
                        .iter()
                        .any(|dependency| dependency.as_str() == source.as_str()) =>
                {
                    super::record_related_finding(
                        findings,
                        Check::ReferentialIntegrity,
                        Severity::Error,
                        feature.id.as_str(),
                        &[source.as_str()],
                        crate::rule!(
                            "topology.derived-geometry-omits-source-feature-dependencies",
                            "derived geometry omits source feature `{}` from its dependencies",
                            source.as_str()
                        ),
                    );
                }
                Some(_) => {}
            },
            FeatureOperation::ImportedGeometry { .. } => {}
            FeatureOperation::DatumOffsetPlane { reference, .. } => {
                if let Some(reference) = reference {
                    match reference {
                        DatumPlaneReference::Feature { feature: reference } => {
                            match feature_records.get(reference.as_str()) {
                                None => {
                                    ref_error(
                                        findings,
                                        feature.id.as_str(),
                                        "reference plane",
                                        reference.as_str(),
                                    );
                                }
                                Some(record)
                                    if !matches!(
                                        record.evaluation.definition().operation(),
                                        FeatureOperation::DatumPrincipalPlane { .. }
                                            | FeatureOperation::DatumPlane { .. }
                                            | FeatureOperation::Unresolved {
                                                family: UnresolvedFamily::DatumPlane
                                            }
                                            | FeatureOperation::DatumOffsetPlane { .. }
                                    ) =>
                                {
                                    geometry_error(
                                        findings,
                                        feature.id.as_str(),
                                        crate::rule!(
                                            "topology.datum-plane-feature-reference-does-not",
                                            "datum-plane feature reference does not name a plane"
                                        ),
                                    );
                                }
                                Some(record) if record.ordinal >= feature.ordinal => {
                                    super::record_related_finding(
                                        findings,
                                        Check::ReferentialIntegrity,
                                        Severity::Error,
                                        feature.id.as_str(),
                                        &[reference.as_str()],
                                        crate::rule!("topology.reference-plane-does-not-precede-offset", 
                                            "reference plane `{}` does not precede its offset plane",
                                            reference.as_str()
                                        ),
                                    );
                                }
                                Some(_)
                                    if !feature.dependencies.iter().any(|dependency| {
                                        dependency.as_str() == reference.as_str()
                                    }) =>
                                {
                                    super::record_related_finding(
                                        findings,
                                        Check::ReferentialIntegrity,
                                        Severity::Error,
                                        feature.id.as_str(),
                                        &[reference.as_str()],
                                        crate::rule!("topology.offset-plane-omits-reference-feature-dependencies", 
                                            "offset plane omits reference feature `{}` from its dependencies",
                                            reference.as_str()
                                        ),
                                    );
                                }
                                Some(_) => {}
                            }
                        }
                        DatumPlaneReference::Face { face } => face_selections.push(face),
                        DatumPlaneReference::ResolvedPlane { .. } => {}
                    }
                }
            }
        }
        for profile in definition_profiles(definition) {
            match profile {
                PlanarProfileRef::Faces(faces) => check_ids(
                    findings,
                    feature.id.as_str(),
                    "profile face",
                    faces.iter().map(super::super::ids::FaceId::as_str),
                    |identity| ids.faces(identity, crate::index::StandardIndex).is_some(),
                ),
                PlanarProfileRef::HistoricalFaces { state, faces, .. } => {
                    check_historical_members(
                        findings,
                        &feature.id,
                        (
                            state,
                            faces.iter().map(crate::ids::HistoricalFaceId::as_str),
                        ),
                        "profile face",
                        &input_topologies,
                        |topology| {
                            topology
                                .faces
                                .iter()
                                .map(crate::ids::HistoricalFaceId::as_str)
                        },
                    );
                }
                PlanarProfileRef::Feature(producer) => match features.get(producer.as_str()) {
                    None => ref_error(
                        findings,
                        feature.id.as_str(),
                        "profile feature",
                        producer.as_str(),
                    ),
                    Some(ordinal)
                        if *ordinal >= feature.ordinal
                            || !feature
                                .dependencies
                                .iter()
                                .any(|dependency| dependency.as_str() == producer.as_str()) =>
                    {
                        geometry_error(
                            findings,
                            feature.id.as_str(),
                            crate::rule!(
                                "topology.profile-feature-not-preceding-dependency",
                                "profile feature is not a preceding dependency"
                            ),
                        );
                    }
                    Some(_) => {}
                },
                PlanarProfileRef::Generated { curves, .. }
                    if curves.iter().any(|curve| {
                        features
                            .get(curve.feature.as_str())
                            .is_none_or(|ordinal| *ordinal >= feature.ordinal)
                            || !feature
                                .dependencies
                                .iter()
                                .any(|dependency| dependency.as_str() == curve.feature.as_str())
                    }) =>
                {
                    geometry_error(
                        findings,
                        feature.id.as_str(),
                        crate::rule!(
                            "topology.generated-profile-curve-invalid",
                            "generated profile curve is invalid"
                        ),
                    );
                }
                _ => {}
            }
        }
        for path in paths {
            match path {
                PathRef::Edges(edges) => check_ids(
                    findings,
                    feature.id.as_str(),
                    "path edge",
                    edges.iter().map(super::super::ids::EdgeId::as_str),
                    |identity| ids.edges(identity, crate::index::StandardIndex).is_some(),
                ),
                PathRef::Curves(curves) => check_ids(
                    findings,
                    feature.id.as_str(),
                    "path curve",
                    curves.iter().map(super::super::ids::CurveId::as_str),
                    |identity| ids.curves(identity, crate::index::StandardIndex).is_some(),
                ),
                PathRef::SketchCurves { curves, .. } => check_ids(
                    findings,
                    feature.id.as_str(),
                    "sketch path curve",
                    curves.iter().map(crate::sketches::SketchEntityId::as_str),
                    |identity| sketch_entities.contains(identity),
                ),
                PathRef::SpatialSketchCurves { curves, .. } => check_ids(
                    findings,
                    feature.id.as_str(),
                    "spatial sketch path curve",
                    curves
                        .iter()
                        .map(crate::sketches::SpatialSketchEntityId::as_str),
                    |identity| spatial_sketch_entity_owners.contains(identity),
                ),
                PathRef::HistoricalEdges { state, edges, .. } => check_historical_members(
                    findings,
                    &feature.id,
                    (
                        state,
                        edges.iter().map(crate::ids::HistoricalEdgeId::as_str),
                    ),
                    "path edge",
                    &input_topologies,
                    |topology| {
                        topology
                            .edges
                            .iter()
                            .map(crate::ids::HistoricalEdgeId::as_str)
                    },
                ),
                PathRef::Unresolved(_)
                | PathRef::Native(_)
                | PathRef::Sketch(_)
                | PathRef::SpatialSketchSelection { .. } => {}
            }
        }
        for termination in definition_terminations(definition) {
            if let Some(FaceSelection::Faces(faces) | FaceSelection::Resolved { faces, .. }) =
                termination.face()
            {
                check_ids(
                    findings,
                    feature.id.as_str(),
                    "termination face",
                    faces.iter().map(super::super::ids::FaceId::as_str),
                    |identity| ids.faces(identity, crate::index::StandardIndex).is_some(),
                );
            }
            if let Some(FaceSelection::Faces(faces) | FaceSelection::Resolved { faces, .. }) =
                termination.shape()
            {
                check_ids(
                    findings,
                    feature.id.as_str(),
                    "termination shape face",
                    faces.iter().map(super::super::ids::FaceId::as_str),
                    |identity| ids.faces(identity, crate::index::StandardIndex).is_some(),
                );
            }
            if let Some(vertex) = termination.vertex() {
                vertex_selections.push((vertex, "termination"));
            }
        }
        for (selection, consumer) in vertex_selections {
            match selection {
                crate::features::selections::VertexSelection::Generated { vertex, .. } => {
                    if features
                        .get(vertex.feature.as_str())
                        .is_none_or(|ordinal| *ordinal >= feature.ordinal)
                        || !feature
                            .dependencies
                            .iter()
                            .any(|dependency| dependency.as_str() == vertex.feature.as_str())
                        || result_topologies_by_feature
                            .get(vertex.feature.as_str())
                            .is_some_and(|state| {
                                !state
                                    .vertices()
                                    .iter()
                                    .any(|id| id.as_str() == vertex.local_id.as_str())
                            })
                    {
                        geometry_error(
                            findings,
                            feature.id.as_str(),
                            crate::rule!(
                                "topology.generated-vertex-invalid",
                                "generated {consumer} vertex is invalid"
                            ),
                        );
                    }
                }
                crate::features::selections::VertexSelection::Historical {
                    state,
                    vertex,
                    native: _,
                } => check_historical_members(
                    findings,
                    &feature.id,
                    (state, std::iter::once(vertex.as_str())),
                    "vertex",
                    &input_topologies,
                    |topology| {
                        topology
                            .vertices
                            .iter()
                            .map(crate::ids::HistoricalVertexId::as_str)
                    },
                ),
                crate::features::selections::VertexSelection::Unresolved
                | crate::features::selections::VertexSelection::Native(_) => {}
            }
        }
        for selection in edge_selections {
            let historical = match selection {
                EdgeSelection::Historical { state, edges, .. } => Some((state, edges.as_slice())),
                EdgeSelection::HistoricalPartial { state, edges, .. } => {
                    Some((state, edges.as_slice()))
                }
                _ => None,
            };
            if let Some((state, selected)) = historical {
                check_historical_members(
                    findings,
                    &feature.id,
                    (
                        state,
                        selected.iter().map(crate::ids::HistoricalEdgeId::as_str),
                    ),
                    "edge",
                    &input_topologies,
                    |topology| {
                        topology
                            .edges
                            .iter()
                            .map(crate::ids::HistoricalEdgeId::as_str)
                    },
                );
            }
            match selection {
                EdgeSelection::Edges(edges) | EdgeSelection::Resolved { edges, .. } => check_ids(
                    findings,
                    feature.id.as_str(),
                    "selected edge",
                    edges.iter().map(super::super::ids::EdgeId::as_str),
                    |identity| ids.edges(identity, crate::index::StandardIndex).is_some(),
                ),
                EdgeSelection::Historical { .. } | EdgeSelection::HistoricalPartial { .. } => {}
                EdgeSelection::Generated { edges, .. } => {
                    if edges.iter().any(|edge| {
                        !feature
                            .dependencies
                            .iter()
                            .any(|dependency| dependency.as_str() == edge.feature.as_str())
                            || result_topologies_by_feature
                                .get(edge.feature.as_str())
                                .is_some_and(|state| {
                                    !state
                                        .edges()
                                        .iter()
                                        .any(|id| id.as_str() == edge.local_id.as_str())
                                })
                    }) {
                        geometry_error(
                            findings,
                            feature.id.as_str(),
                            crate::rule!(
                                "topology.generated-edge-selection-invalid",
                                "generated edge selection is invalid"
                            ),
                        );
                    }
                }
                EdgeSelection::All | EdgeSelection::Unresolved | EdgeSelection::Native(_) => {}
            }
        }
        for selection in face_selections {
            let historical = match selection {
                FaceSelection::Historical { state, faces, .. } => Some((state, faces.as_slice())),
                FaceSelection::HistoricalPartial { state, faces, .. } => {
                    Some((state, faces.as_slice()))
                }
                _ => None,
            };
            if let Some((state, selected)) = historical {
                check_historical_members(
                    findings,
                    &feature.id,
                    (
                        state,
                        selected.iter().map(crate::ids::HistoricalFaceId::as_str),
                    ),
                    "face",
                    &input_topologies,
                    |topology| {
                        topology
                            .faces
                            .iter()
                            .map(crate::ids::HistoricalFaceId::as_str)
                    },
                );
            }
            match selection {
                FaceSelection::Faces(faces) | FaceSelection::Resolved { faces, .. } => check_ids(
                    findings,
                    feature.id.as_str(),
                    "selected face",
                    faces.iter().map(super::super::ids::FaceId::as_str),
                    |identity| ids.faces(identity, crate::index::StandardIndex).is_some(),
                ),
                FaceSelection::Historical { .. } | FaceSelection::HistoricalPartial { .. } => {}
                FaceSelection::Generated { faces, .. } => {
                    if faces.iter().any(|face| {
                        !feature
                            .dependencies
                            .iter()
                            .any(|dependency| dependency.as_str() == face.feature.as_str())
                            || result_topologies_by_feature
                                .get(face.feature.as_str())
                                .is_some_and(|state| {
                                    !state
                                        .faces()
                                        .iter()
                                        .any(|id| id.as_str() == face.local_id.as_str())
                                })
                    }) {
                        geometry_error(
                            findings,
                            feature.id.as_str(),
                            crate::rule!(
                                "topology.generated-face-selection-invalid",
                                "generated face selection is invalid"
                            ),
                        );
                    }
                }
                FaceSelection::Unresolved | FaceSelection::Native(_) => {}
            }
        }
        for selection in body_selections {
            match selection {
                BodySelection::Bodies(bodies) | BodySelection::Resolved { bodies, .. } => {
                    check_ids(
                        findings,
                        feature.id.as_str(),
                        "selected body",
                        bodies.iter().map(super::super::ids::BodyId::as_str),
                        |identity| ids.bodies(identity, crate::index::StandardIndex).is_some(),
                    );
                }
                BodySelection::ResolvedSet { members } => {
                    check_ids(
                        findings,
                        feature.id.as_str(),
                        "selected body",
                        members.bodies().map(super::super::ids::BodyId::as_str),
                        |identity| ids.bodies(identity, crate::index::StandardIndex).is_some(),
                    );
                }
                BodySelection::Historical {
                    state,
                    bodies,
                    native: _,
                } => {
                    check_historical_members(
                        findings,
                        &feature.id,
                        (
                            state,
                            bodies.iter().map(crate::ids::HistoricalBodyId::as_str),
                        ),
                        "body",
                        &input_topologies,
                        |topology| {
                            topology
                                .bodies
                                .iter()
                                .map(crate::ids::HistoricalBodyId::as_str)
                        },
                    );
                }
                BodySelection::HistoricalSet { state, members } => {
                    check_historical_members(
                        findings,
                        &feature.id,
                        (
                            state,
                            members.bodies().map(crate::ids::HistoricalBodyId::as_str),
                        ),
                        "body",
                        &input_topologies,
                        |topology| {
                            topology
                                .bodies
                                .iter()
                                .map(crate::ids::HistoricalBodyId::as_str)
                        },
                    );
                }
                BodySelection::Generated { .. } | BodySelection::GeneratedSet { .. } => {
                    let bodies: Vec<&crate::features::selections::GeneratedBodyRef> =
                        match selection {
                            BodySelection::Generated { bodies, .. } => bodies.iter().collect(),
                            BodySelection::GeneratedSet { members } => members.bodies().collect(),
                            _ => Vec::new(),
                        };
                    if bodies.iter().any(|body| {
                        !feature
                            .dependencies
                            .iter()
                            .any(|dependency| dependency.as_str() == body.feature.as_str())
                            || result_topologies_by_feature
                                .get(body.feature.as_str())
                                .is_some_and(|state| {
                                    !state
                                        .bodies()
                                        .iter()
                                        .any(|id| id.as_str() == body.local_id.as_str())
                                })
                    }) {
                        geometry_error(
                            findings,
                            feature.id.as_str(),
                            crate::rule!(
                                "topology.generated-body-selection-invalid",
                                "generated body selection is invalid"
                            ),
                        );
                    }
                }
                BodySelection::Occurrence {
                    occurrence,
                    occurrence_path,
                    bodies,
                    ..
                } => {
                    if !occurrence_ids.contains(occurrence.as_str()) {
                        ref_error(
                            findings,
                            feature.id.as_str(),
                            "body-selection occurrence",
                            occurrence.as_str(),
                        );
                    }
                    check_ids(
                        findings,
                        feature.id.as_str(),
                        "selected body",
                        bodies.iter().map(super::super::ids::BodyId::as_str),
                        |identity| ids.bodies(identity, crate::index::StandardIndex).is_some(),
                    );
                    if occurrence_selection_leaves_its_prototype(
                        ir,
                        occurrence,
                        occurrence_path.len(),
                        bodies,
                    ) {
                        geometry_error(
                            findings,
                            feature.id.as_str(),
                            crate::rule!(
                                "topology.occurrence-body-selection-outside-prototype",
                                "occurrence body selection names a body outside its prototype"
                            ),
                        );
                    }
                }
                BodySelection::Local { .. }
                | BodySelection::NativeSet(_)
                | BodySelection::Unresolved
                | BodySelection::Native(_) => {}
            }
        }
    }
    Ok(())
}

struct PlaneCyclePath<'a, 'id>(&'a [&'id str]);

impl fmt::Display for PlaneCyclePath<'_, '_> {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, id) in self.0.iter().enumerate() {
            if index != 0 {
                output.write_str(", ")?;
            }
            write!(output, "`{id}`")?;
        }
        Ok(())
    }
}

fn check_historical_members<'a, I, F, M>(
    findings: &mut Vec<Finding>,
    feature: &crate::features::FeatureId,
    selection: (&crate::ids::FeatureInputTopologyId, I),
    kind: &str,
    states: &BorrowedIdentities<'a, &'a crate::features::evaluation::FeatureInputTopology>,
    members: F,
) where
    I: IntoIterator<Item = &'a str>,
    F: FnOnce(&'a crate::features::evaluation::FeatureInputTopology) -> M,
    M: IntoIterator<Item = &'a str>,
{
    let (state_id, selected) = selection;
    let Some(state) = states.get(state_id.as_str()) else {
        ref_error(
            findings,
            feature.as_str(),
            "feature input topology",
            state_id.as_str(),
        );
        return;
    };
    if state.input_of.as_str() != feature.as_str() {
        super::record_finding(
            findings,
            Check::ReferentialIntegrity,
            Severity::Error,
            Some(feature.as_str()),
            crate::rule!(
                "topology.historical-selection-uses-another-feature-input",
                "historical {kind} selection uses another feature's input topology"
            ),
        );
    }
    let available = BorrowedIdentities::build(|add| {
        for id in members(state) {
            add(id, ());
        }
    });
    for id in selected {
        if !available.contains(id) {
            ref_error(
                findings,
                feature.as_str(),
                format_args!("historical {kind}"),
                id,
            );
        }
    }
}

fn regeneration_references(
    definition: &crate::features::FeatureOperation,
) -> Vec<&crate::features::FeatureId> {
    let mut references = BorrowedIdentities::new();
    match definition {
        // A datum offset plane regenerates from its reference only when that
        // reference names a feature; a face-supported plane carries its frame
        // inline and is checked through the face selection instead.
        crate::features::FeatureOperation::DatumOffsetPlane {
            reference: Some(DatumPlaneReference::Feature { feature: reference }),
            ..
        } => {
            references.insert_unique(reference.as_str(), reference);
        }
        crate::features::FeatureOperation::DatumPoint {
            construction: Some(construction),
            ..
        } => {
            for reference in construction.feature_references() {
                references.insert_unique(reference.as_str(), reference);
            }
        }
        crate::features::FeatureOperation::DatumThreePointPlane { points, .. } => {
            for reference in points.iter().filter_map(|point| match point {
                crate::features::selections::VertexSelection::Generated { vertex, .. } => {
                    Some(&vertex.feature)
                }
                crate::features::selections::VertexSelection::Historical { .. }
                | crate::features::selections::VertexSelection::Native(_)
                | crate::features::selections::VertexSelection::Unresolved => None,
            }) {
                references.insert_unique(reference.as_str(), reference);
            }
        }
        crate::features::FeatureOperation::SheetMetalBend {
            plate: reference, ..
        }
        | crate::features::FeatureOperation::SheetMetalCorner {
            bend: reference, ..
        }
        | crate::features::FeatureOperation::DerivedGeometry { source: reference }
        | crate::features::FeatureOperation::SketchBlockInstance {
            block: Some(reference),
            ..
        } => {
            references.insert_unique(reference.as_str(), reference);
        }
        crate::features::FeatureOperation::Pattern { seeds, .. } => {
            for reference in seeds.iter().filter_map(|seed| match seed {
                crate::features::patterns::PatternSeed::Feature(feature) => Some(feature),
                crate::features::patterns::PatternSeed::Native(_)
                | crate::features::patterns::PatternSeed::Faces(_)
                | crate::features::patterns::PatternSeed::Bodies(_)
                | crate::features::patterns::PatternSeed::Occurrences(_) => None,
            }) {
                references.insert_unique(reference.as_str(), reference);
            }
        }
        _ => {}
    }
    for termination in definition_terminations(definition) {
        if let Some(crate::features::selections::VertexSelection::Generated { vertex, .. }) =
            termination.vertex()
        {
            references.insert_unique(vertex.feature.as_str(), &vertex.feature);
        }
    }
    for profile in definition_profiles(definition) {
        match profile {
            crate::features::profiles::PlanarProfileRef::Feature(feature) => {
                references.insert_unique(feature.as_str(), feature);
            }
            crate::features::profiles::PlanarProfileRef::Generated { curves, .. } => {
                for reference in curves.iter().map(|curve| &curve.feature) {
                    references.insert_unique(reference.as_str(), reference);
                }
            }
            _ => {}
        }
    }
    let mut ordered = (references.values()).copied().collect::<Vec<_>>();
    ordered.sort_by(|left, right| left.as_str().cmp(right.as_str()));
    ordered
}

fn definition_profiles(
    definition: &crate::features::FeatureOperation,
) -> Vec<&crate::features::profiles::PlanarProfileRef> {
    let mut profiles = Vec::new();
    match definition {
        crate::features::FeatureOperation::Extrude { profile, .. } => {
            profiles.extend(profile.planar());
        }
        crate::features::FeatureOperation::SheetMetalAttachedPlate { profile, .. }
        | crate::features::FeatureOperation::SheetMetalBaseFlange { profile, .. }
        | crate::features::FeatureOperation::Wrap { profile, .. } => profiles.push(profile),
        crate::features::FeatureOperation::SheetMetalContourFlange { construction } => {
            profiles.extend(construction.profile.as_ref());
        }
        crate::features::FeatureOperation::Revolve { construction, .. } => {
            profiles.extend(construction.profile());
        }
        crate::features::FeatureOperation::Rib { construction, .. } => {
            profiles.extend(construction.profile.as_ref());
        }
        crate::features::FeatureOperation::Sweep { shape, .. } => {
            profiles.extend(shape.referenced_profiles());
        }
        crate::features::FeatureOperation::HelicalSweep { construction, .. } => {
            profiles.push(&construction.profile);
        }
        crate::features::FeatureOperation::Loft { sections, .. } => {
            for section in sections {
                if let crate::features::profiles::LoftSection::Profile(profile) = section {
                    profiles.extend(profile.planar());
                }
            }
        }
        crate::features::FeatureOperation::Hole {
            profile: Some(profile),
            ..
        } => profiles.push(profile),
        _ => {}
    }
    profiles
}

#[derive(Clone, Copy)]
enum TerminationRef<'a> {
    Linear(&'a crate::features::extents::LinearTermination),
    Angular(&'a crate::features::extents::AngularTermination),
}

impl<'a> TerminationRef<'a> {
    fn face(self) -> Option<&'a crate::features::selections::FaceSelection> {
        match self {
            Self::Linear(crate::features::extents::LinearTermination::ToFace { face, .. })
            | Self::Angular(crate::features::extents::AngularTermination::ToFace {
                face, ..
            }) => Some(face),
            _ => None,
        }
    }

    fn shape(self) -> Option<&'a crate::features::selections::FaceSelection> {
        match self {
            Self::Linear(crate::features::extents::LinearTermination::ToShape { target })
            | Self::Angular(crate::features::extents::AngularTermination::ToShape { target }) => {
                Some(target)
            }
            _ => None,
        }
    }

    fn vertex(self) -> Option<&'a crate::features::selections::VertexSelection> {
        match self {
            Self::Linear(crate::features::extents::LinearTermination::ToVertex { vertex })
            | Self::Angular(crate::features::extents::AngularTermination::ToVertex { vertex }) => {
                Some(vertex)
            }
            _ => None,
        }
    }
}

fn definition_terminations(
    definition: &crate::features::FeatureOperation,
) -> Vec<TerminationRef<'_>> {
    let mut terminations = Vec::new();
    match definition {
        crate::features::FeatureOperation::Extrude { extent, .. } => match extent {
            crate::features::extents::ExtrudeExtent::OneSided { side }
            | crate::features::extents::ExtrudeExtent::Symmetric { side } => {
                terminations.push(TerminationRef::Linear(&side.termination));
            }
            crate::features::extents::ExtrudeExtent::TwoSided { first, second } => {
                terminations.extend([
                    TerminationRef::Linear(&first.termination),
                    TerminationRef::Linear(&second.termination),
                ]);
            }
        },
        crate::features::FeatureOperation::SheetMetalContourFlange { construction } => {
            if let Some(extent) = &construction.extent {
                match extent {
                    crate::features::extents::ExtrudeExtent::OneSided { side }
                    | crate::features::extents::ExtrudeExtent::Symmetric { side } => {
                        terminations.push(TerminationRef::Linear(&side.termination));
                    }
                    crate::features::extents::ExtrudeExtent::TwoSided { first, second } => {
                        terminations.extend([
                            TerminationRef::Linear(&first.termination),
                            TerminationRef::Linear(&second.termination),
                        ]);
                    }
                }
            }
        }
        crate::features::FeatureOperation::Revolve { construction, .. } => {
            match construction.extent() {
                Some(
                    crate::features::revolve::RevolveExtent::OneSided { termination }
                    | crate::features::revolve::RevolveExtent::Symmetric { termination },
                ) => terminations.push(TerminationRef::Angular(termination)),
                Some(crate::features::revolve::RevolveExtent::TwoSided { first, second }) => {
                    terminations.extend([
                        TerminationRef::Angular(first),
                        TerminationRef::Angular(second),
                    ]);
                }
                None => {}
            }
        }
        crate::features::FeatureOperation::Hole {
            extent: Some(extent),
            ..
        } => terminations.push(TerminationRef::Linear(extent)),
        _ => {}
    }
    terminations
}

fn check_configuration_state_closure(
    configuration: &crate::features::parameters::DesignConfiguration,
    findings: &mut Vec<Finding>,
) {
    if configuration.feature_states.is_empty() {
        return;
    }
    let states = BorrowedIdentities::build(|add| {
        for (feature, state) in &configuration.feature_states {
            add(feature.as_str(), state);
        }
    });
    let mut closure = BorrowedIdentities::new();
    let mut pending = Vec::new();
    for (feature, state) in &configuration.feature_states {
        if !state.evaluation.is_suppressed() && closure.insert_unique(feature.as_str(), ()) {
            pending.push(feature.as_str());
        }
    }
    while let Some(feature) = pending.pop() {
        let Some(state) = states.get(feature) else {
            continue;
        };
        for dependency in &state.dependencies {
            match states.get(dependency.as_str()) {
                None => {}
                Some(dependency_state) if dependency_state.evaluation.is_suppressed() => {
                    super::record_related_finding(
                        findings,
                        Check::ReferentialIntegrity,
                        Severity::Error,
                        configuration.id.as_str(),
                        &[dependency.as_str()],
                        crate::rule!(
                            "topology.configuration-state-closure-uses-suppressed-dependency",
                            "configuration state closure uses suppressed dependency state `{}`",
                            dependency.as_str()
                        ),
                    );
                }
                Some(_) if closure.insert_unique(dependency.as_str(), ()) => {
                    pending.push(dependency.as_str());
                }
                Some(_) => {}
            }
        }
    }
}

fn check_plane_feature_reference(
    findings: &mut Vec<Finding>,
    feature: &Feature,
    reference: &crate::features::FeatureId,
    feature_records: &BorrowedIdentities<'_, &Feature>,
    reference_kind: &str,
) {
    match feature_records.get(reference.as_str()) {
        None => ref_error(
            findings,
            feature.id.as_str(),
            reference_kind,
            reference.as_str(),
        ),
        Some(record)
            if !matches!(
                record.evaluation.definition().operation(),
                crate::features::FeatureOperation::DatumPrincipalPlane { .. }
                    | crate::features::FeatureOperation::DatumPlane { .. }
                    | crate::features::FeatureOperation::Unresolved {
                        family: crate::features::UnresolvedFamily::DatumPlane
                    }
                    | crate::features::FeatureOperation::DatumOffsetPlane { .. }
            ) =>
        {
            geometry_error(
                findings,
                feature.id.as_str(),
                crate::rule!(
                    "topology.feature-reference-does-not-name-datum",
                    "feature reference does not name a datum plane"
                ),
            );
        }
        Some(record) if record.ordinal >= feature.ordinal => super::record_related_finding(
            findings,
            Check::ReferentialIntegrity,
            Severity::Error,
            feature.id.as_str(),
            &[reference.as_str()],
            crate::rule!(
                "topology.does-not-precede-consuming-feature",
                "{reference_kind} `{}` does not precede its consuming feature",
                reference.as_str()
            ),
        ),
        Some(_)
            if !feature
                .dependencies
                .iter()
                .any(|dependency| dependency.as_str() == reference.as_str()) =>
        {
            super::record_related_finding(
                findings,
                Check::ReferentialIntegrity,
                Severity::Error,
                feature.id.as_str(),
                &[reference.as_str()],
                crate::rule!(
                    "topology.feature-omits-dependency",
                    "feature omits {reference_kind} dependency `{}`",
                    reference.as_str()
                ),
            );
        }
        Some(_) => {}
    }
}

fn geometry_error(findings: &mut Vec<Finding>, entity: &str, message: Ruled<'_>) {
    super::record_finding(
        findings,
        Check::GeometricConsistency,
        Severity::Error,
        Some(entity),
        message,
    );
}

fn check_ids<'a>(
    findings: &mut Vec<Finding>,
    owner: &str,
    kind: &str,
    values: impl Iterator<Item = &'a str>,
    valid: impl Fn(&str) -> bool,
) {
    for value in values {
        if !valid(value) {
            ref_error(findings, owner, kind, value);
        }
    }
}

#[derive(Clone, Copy)]
enum ProfileReference<'a> {
    Planar(&'a crate::features::profiles::PlanarProfileRef),
    SpatialSketchProfiles {
        sketch: &'a crate::sketches::SpatialSketchId,
        profiles: &'a [u32],
    },
    SpatialSketchSelection {
        sketch: &'a crate::sketches::SpatialSketchId,
    },
}

impl<'a> From<&'a crate::features::profiles::ProfileRef> for ProfileReference<'a> {
    fn from(profile: &'a crate::features::profiles::ProfileRef) -> Self {
        match profile {
            crate::features::profiles::ProfileRef::Planar(profile) => Self::Planar(profile),
            crate::features::profiles::ProfileRef::SpatialSketchProfiles { sketch, profiles } => {
                Self::SpatialSketchProfiles { sketch, profiles }
            }
            crate::features::profiles::ProfileRef::SpatialSketchSelection { sketch, .. } => {
                Self::SpatialSketchSelection { sketch }
            }
        }
    }
}

fn check_feature_sketch_references(
    ir: &CadIr,
    sketches: &BorrowedIdentities<'_>,
    findings: &mut Vec<Finding>,
) {
    use crate::features::datums::SketchPointSelection;
    use crate::features::profiles::{PathRef, PlanarProfileRef};
    use crate::features::{FeatureDefinition, FeatureOperation};

    let spatial_sketches = BorrowedIdentities::build(|add| {
        for sketch in &ir.model.spatial_sketches {
            add(sketch.id.as_str(), ());
        }
    });
    let sketch_entity_owners = BorrowedIdentities::build(|add| {
        for entity in &ir.model.sketch_entities {
            let (identity, value) = (entity.id().as_str(), entity.sketch.as_str());
            add(identity, value);
        }
    });
    let spatial_sketch_entity_owners = BorrowedIdentities::build(|add| {
        for entity in &ir.model.spatial_sketch_entities {
            let (identity, value) = (entity.id().as_str(), entity.sketch.as_str());
            add(identity, value);
        }
    });
    // Every (entity, sketch) pair, so a repeated entity id matches any of
    // its owners.
    let sketch_entity_memberships: std::collections::HashSet<(&str, &str)> = ir
        .model
        .sketch_entities
        .iter()
        .map(|entity| (entity.id().as_str(), entity.sketch.as_str()))
        .collect();
    let sketch_points: std::collections::HashSet<(&str, &str)> = ir
        .model
        .sketch_entities
        .iter()
        .filter(|entity| {
            matches!(
                entity.geometry.definition(),
                crate::sketches::SketchGeometryDefinition::Point { .. }
            )
        })
        .map(|entity| (entity.id().as_str(), entity.sketch.as_str()))
        .collect();
    let spatial_sketch_points: std::collections::HashSet<(&str, &str)> = ir
        .model
        .spatial_sketch_entities
        .iter()
        .filter(|entity| {
            matches!(
                entity.geometry.definition(),
                crate::sketches::SpatialSketchGeometryDefinition::Point { .. }
            )
        })
        .map(|entity| (entity.id().as_str(), entity.sketch.as_str()))
        .collect();
    // The first sketch with an identity states its profile count.
    let mut sketch_profile_counts = BorrowedIdentities::new();
    for sketch in &ir.model.sketches {
        sketch_profile_counts.insert_unique(sketch.id.as_str(), sketch.profiles.len());
    }
    let mut spatial_sketch_profile_counts = BorrowedIdentities::new();
    for sketch in &ir.model.spatial_sketches {
        spatial_sketch_profile_counts.insert_unique(sketch.id.as_str(), sketch.profiles.len());
    }
    let mut owners = BorrowedIdentities::new();
    for feature in &ir.model.features {
        let sketch = match feature.evaluation.definition() {
            FeatureDefinition::Operation(FeatureOperation::Sketch {
                sketch: crate::features::SketchFeatureBinding::Planar(Some(sketch)),
                ..
            }) => sketch.as_str(),
            FeatureDefinition::Operation(FeatureOperation::SpatialSketch {
                sketch: Some(sketch),
            }) => sketch.as_str(),
            _ => continue,
        };
        if owners
            .insert(sketch, (feature.id.as_str(), feature.ordinal))
            .is_some()
        {
            super::record_related_finding(
                findings,
                Check::ReferentialIntegrity,
                Severity::Error,
                feature.id.as_str(),
                &[sketch],
                crate::rule!(
                    "topology.sketch-multiple-owning-features",
                    "sketch `{sketch}` has multiple owning features"
                ),
            );
        }
    }

    for feature in &ir.model.features {
        let FeatureDefinition::Operation(FeatureOperation::DatumPoint {
            construction: Some(construction),
            ..
        }) = feature.evaluation.definition()
        else {
            continue;
        };
        let crate::features::datums::DatumPointConstruction::SketchPoint { point } =
            construction.as_ref()
        else {
            continue;
        };
        let valid = match point {
            SketchPointSelection::Planar {
                sketch,
                point,
                native,
            } => {
                non_blank_native_reference(native)
                    && sketches.contains(sketch.as_str())
                    && sketch_entity_owners
                        .get(point.as_str())
                        .is_some_and(|owner| *owner == sketch.as_str())
                    && sketch_points.contains(&(point.as_str(), sketch.as_str()))
            }
            SketchPointSelection::Spatial {
                sketch,
                point,
                native,
            } => {
                non_blank_native_reference(native)
                    && spatial_sketches.contains(sketch.as_str())
                    && spatial_sketch_entity_owners
                        .get(point.as_str())
                        .is_some_and(|owner| *owner == sketch.as_str())
                    && spatial_sketch_points.contains(&(point.as_str(), sketch.as_str()))
            }
            SketchPointSelection::Native(native) => non_blank_native_reference(native),
            SketchPointSelection::Unresolved => true,
        };
        if !valid {
            geometry_error(
                findings,
                feature.id.as_str(),
                crate::rule!(
                    "topology.datum-point-sketch-point-selection-invalid",
                    "datum-point sketch-point selection is invalid"
                ),
            );
        }
        let sketch_id = match point {
            SketchPointSelection::Planar { sketch, .. } => Some(sketch.as_str()),
            SketchPointSelection::Spatial { sketch, .. } => Some(sketch.as_str()),
            SketchPointSelection::Native(_) | SketchPointSelection::Unresolved => None,
        };
        if let Some(sketch_id) = sketch_id {
            if let Some((owner, ordinal)) = owners.get(sketch_id) {
                if *ordinal >= feature.ordinal {
                    super::record_related_finding(
                        findings,
                        Check::ReferentialIntegrity,
                        Severity::Error,
                        feature.id.as_str(),
                        &[owner],
                        crate::rule!(
                            "topology.sketch-owner-does-not-precede-datum",
                            "sketch owner `{owner}` does not precede its datum-point consumer"
                        ),
                    );
                }
            }
        }
    }

    for feature in &ir.model.features {
        let mut profiles = Vec::new();
        let mut paths = Vec::new();
        let definition = match feature.evaluation.definition() {
            FeatureDefinition::PostProcess { operation, .. }
            | FeatureDefinition::Operation(operation) => operation,
        };
        match definition {
            FeatureOperation::Extrude { profile, .. } => {
                profiles.push(ProfileReference::from(profile));
            }
            FeatureOperation::SheetMetalAttachedPlate { profile, .. }
            | FeatureOperation::SheetMetalBaseFlange { profile, .. } => {
                profiles.push(ProfileReference::Planar(profile));
            }
            FeatureOperation::SheetMetalContourFlange { construction } => {
                profiles.extend(construction.profile.as_ref().map(ProfileReference::Planar));
            }
            FeatureOperation::Rib { construction, .. } => {
                profiles.extend(construction.profile.as_ref().map(ProfileReference::Planar));
            }
            FeatureOperation::Revolve { construction, .. } => {
                profiles.extend(construction.profile().map(ProfileReference::Planar));
                paths.extend(construction.axis().and_then(|axis| axis.reference.as_ref()));
            }
            FeatureOperation::Sweep {
                shape,
                path,
                guide_rail,
                ..
            } => {
                profiles.extend(shape.referenced_profiles().map(ProfileReference::Planar));
                paths.extend(path);
                if let Some(guide_rail) = guide_rail {
                    paths.push(&guide_rail.path);
                }
            }
            FeatureOperation::HelicalSweep { construction, .. } => {
                profiles.push(ProfileReference::Planar(&construction.profile));
            }
            FeatureOperation::Loft {
                sections, guidance, ..
            } => {
                for section in sections {
                    if let crate::features::profiles::LoftSection::Profile(profile) = section {
                        profiles.push(ProfileReference::from(profile));
                    }
                }
                match guidance {
                    crate::features::LoftGuidance::Guides(guides) => paths.extend(guides),
                    crate::features::LoftGuidance::Centerline(centerline) => {
                        paths.push(centerline);
                    }
                }
            }
            FeatureOperation::Pattern { pattern, .. } => {
                collect_pattern_paths(pattern, &mut paths);
            }
            _ => {}
        }
        for profile in profiles {
            let (sketch, sketch_kind, defined_sketches) = match profile {
                ProfileReference::SpatialSketchProfiles { sketch, .. }
                | ProfileReference::SpatialSketchSelection { sketch, .. } => {
                    (sketch.as_str(), "spatial sketch", &spatial_sketches)
                }
                ProfileReference::Planar(
                    PlanarProfileRef::Sketch(sketch)
                    | PlanarProfileRef::SketchProfiles { sketch, .. }
                    | PlanarProfileRef::SketchRegions { sketch, .. }
                    | PlanarProfileRef::SketchEntities { sketch, .. }
                    | PlanarProfileRef::SketchSelection { sketch, .. },
                ) => (sketch.as_str(), "sketch", sketches),
                ProfileReference::Planar(_) => continue,
            };
            if !defined_sketches.contains(sketch) {
                ref_error(
                    findings,
                    feature.id.as_str(),
                    format_args!("{sketch_kind} profile"),
                    sketch,
                );
            } else if let Some((owner, ordinal)) = owners.get(sketch) {
                if *ordinal >= feature.ordinal {
                    super::record_related_finding(
                        findings,
                        Check::ReferentialIntegrity,
                        Severity::Error,
                        feature.id.as_str(),
                        &[owner],
                        crate::rule!(
                            "topology.owner-does-not-precede-profile-consumer",
                            "{sketch_kind} owner `{owner}` does not precede its profile consumer"
                        ),
                    );
                }
            }
            match profile {
                ProfileReference::SpatialSketchProfiles { sketch, profiles } => {
                    let profile_count = spatial_sketch_profile_counts
                        .get(sketch.as_str())
                        .copied()
                        .unwrap_or(0);
                    if profiles
                        .iter()
                        .any(|index| cadmpeg_core::decode::index_from_u32(*index) >= profile_count)
                    {
                        geometry_error(
                            findings,
                            feature.id.as_str(),
                            crate::rule!("topology.spatial-sketch-profile-indices-empty-repeated", "spatial sketch profile indices are empty, repeated, or out of range"),
                        );
                    }
                }
                ProfileReference::Planar(PlanarProfileRef::SketchProfiles { sketch, profiles }) => {
                    let sketch_profile_count = sketch_profile_counts
                        .get(sketch.as_str())
                        .copied()
                        .unwrap_or(0);
                    if profiles.iter().any(|index| {
                        cadmpeg_core::decode::index_from_u32(*index) >= sketch_profile_count
                    }) {
                        geometry_error(
                            findings,
                            feature.id.as_str(),
                            crate::rule!(
                                "topology.sketch-profile-indices-empty-repeated-out",
                                "sketch profile indices are empty, repeated, or out of range"
                            ),
                        );
                    }
                }
                ProfileReference::Planar(PlanarProfileRef::SketchRegions { sketch, regions }) => {
                    let sketch_profile_count = sketch_profile_counts
                        .get(sketch.as_str())
                        .copied()
                        .unwrap_or(0);
                    let invalid = regions.iter().any(|region| match region {
                        crate::features::profiles::SketchProfileRegion::Loops { loops } => {
                            cadmpeg_core::decode::index_from_u32(loops.outer())
                                >= sketch_profile_count
                                || loops.holes().iter().any(|index| {
                                    cadmpeg_core::decode::index_from_u32(*index)
                                        >= sketch_profile_count
                                })
                        }
                        crate::features::profiles::SketchProfileRegion::Trimmed {
                            outer_boundary,
                            hole_boundaries,
                        } => {
                            let valid_ring =
                                |ring: &[crate::features::profiles::SketchProfileBoundaryUse]| {
                                    ring.iter().all(|use_| {
                                        sketch_entity_memberships
                                            .contains(&(use_.entity.as_str(), sketch.as_str()))
                                    })
                                };
                            !valid_ring(outer_boundary)
                                || hole_boundaries.iter().any(|ring| !valid_ring(ring))
                        }
                    });
                    if invalid {
                        geometry_error(
                            findings,
                            feature.id.as_str(),
                            crate::rule!("topology.sketch-regions-empty-repeated-invalid-out", "sketch regions have empty, repeated, invalid, or out-of-range boundaries"),
                        );
                    }
                }
                ProfileReference::Planar(PlanarProfileRef::SketchEntities { sketch, entities }) => {
                    if entities.iter().any(|entity| {
                        sketch_entity_owners
                            .get(entity.as_str())
                            .is_none_or(|owner| *owner != sketch.as_str())
                    }) {
                        geometry_error(
                            findings,
                            feature.id.as_str(),
                            crate::rule!("topology.sketch-profile-entities-empty-repeated-missing", "sketch profile entities are empty, repeated, missing, or owned by another sketch"),
                        );
                    }
                }
                ProfileReference::Planar(
                    PlanarProfileRef::Native(_)
                    | PlanarProfileRef::Unresolved(_)
                    | PlanarProfileRef::Feature(_)
                    | PlanarProfileRef::Generated { .. }
                    | PlanarProfileRef::Sketch(_)
                    | PlanarProfileRef::SketchSelection { .. }
                    | PlanarProfileRef::HistoricalFaces { .. }
                    | PlanarProfileRef::Faces(_),
                )
                | ProfileReference::SpatialSketchSelection { .. } => {}
            }
        }
        for path in paths {
            if let PathRef::SketchCurves { sketch, curves } = path {
                let invalid = curves.iter().any(|curve| {
                    sketch_entity_owners
                        .get(curve.as_str())
                        .is_none_or(|owner| *owner != sketch.as_str())
                });
                if invalid {
                    geometry_error(
                        findings,
                        feature.id.as_str(),
                        crate::rule!(
                            "topology.sketch-path-curves-empty-repeated-owned",
                            "sketch path curves are empty, repeated, or owned by another sketch"
                        ),
                    );
                }
            }
            let (sketch, known_sketches, description) = match path {
                PathRef::Sketch(sketch) => (sketch.as_str(), sketches, "sketch path"),
                PathRef::SketchCurves { sketch, .. } => {
                    (sketch.as_str(), sketches, "sketch curve path")
                }
                PathRef::SpatialSketchCurves { sketch, curves } => {
                    let invalid = curves.iter().any(|curve| {
                        spatial_sketch_entity_owners
                            .get(curve.as_str())
                            .is_none_or(|owner| *owner != sketch.as_str())
                    });
                    if invalid {
                        geometry_error(
                            findings,
                            feature.id.as_str(),
                            crate::rule!("topology.spatial-sketch-path-curves-empty-repeated", "spatial sketch path curves are empty, repeated, missing, or owned by another sketch"),
                        );
                    }
                    (
                        sketch.as_str(),
                        &spatial_sketches,
                        "spatial sketch curve path",
                    )
                }
                PathRef::SpatialSketchSelection { sketch, .. } => {
                    (sketch.as_str(), &spatial_sketches, "spatial sketch path")
                }
                _ => continue,
            };
            if !known_sketches.contains(sketch) {
                ref_error(findings, feature.id.as_str(), description, sketch);
            } else if let Some((owner, ordinal)) = owners.get(sketch) {
                if *ordinal >= feature.ordinal {
                    super::record_related_finding(
                        findings,
                        Check::ReferentialIntegrity,
                        Severity::Error,
                        feature.id.as_str(),
                        &[owner],
                        crate::rule!(
                            "topology.sketch-owner-does-not-precede-path",
                            "sketch owner `{owner}` does not precede its path consumer"
                        ),
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
