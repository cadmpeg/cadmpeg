// SPDX-License-Identifier: Apache-2.0
//! Per-face tessellation diagnostics for `measure --mesh`.

use std::collections::BTreeSet;
use std::io::{self, Write};

use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::CadIr;
use cadmpeg_measure::report::MeasureReport;
use cadmpeg_measure::Selection;
use cadmpeg_tessellate::{FaceMesh, Options, Refusal, Tessellator};
use serde::Serialize;

use super::render::number;
use super::surface_diff::{exhaustion_reason, faces_by_body};

/// `meshed`, `exhausted`, or `refused`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum MeshStatus {
    /// The face mesh meets the chord and angle limits.
    Meshed,
    /// Refinement stopped before the chord or angle limits were verified.
    Exhausted,
    /// The face has no mesh.
    Refused,
}

impl MeshStatus {
    /// The JSON and text spelling.
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Meshed => "meshed",
            Self::Exhausted => "exhausted",
            Self::Refused => "refused",
        }
    }
}

/// One face in `measure.mesh.faces`.
#[derive(Debug, Clone, Serialize)]
struct FaceMeshRow {
    body: String,
    face: String,
    status: MeshStatus,
    triangles: usize,
    vertices: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_boundary_deviation: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
}

/// Counts in `measure.mesh.summary`.
#[derive(Debug, Clone, Serialize)]
struct MeshSummary {
    total_faces: usize,
    meshed: usize,
    exhausted: usize,
    refused: usize,
    total_triangles: usize,
    total_vertices: usize,
}

/// The `mesh` member of a measure report.
#[derive(Debug, Clone, Serialize)]
pub(super) struct MeshReport {
    /// Chord deviation, in model length units.
    pub(super) chord: f64,
    /// Angular tolerance, in radians.
    pub(super) angle: f64,
    faces: Vec<FaceMeshRow>,
    summary: MeshSummary,
}

/// Tessellate the bodies in scope.
///
/// `--body` limits the scope. `--occurrence` limits it to that occurrence's
/// bodies. `--instances` limits it to the bodies the pass placed. A face,
/// edge, or surface selector does not drop a body.
pub(super) fn diagnose(
    ir: &CadIr,
    selection: &Selection,
    report: &MeasureReport,
    chord: Option<f64>,
    angle: Option<f64>,
) -> MeshReport {
    let options = mesh_options(chord, angle);
    let allowed = scope_ids(ir, selection, report);
    let mut work: Vec<(String, &FaceId)> = Vec::new();
    for (id, faces) in faces_by_body(ir) {
        if allowed.as_ref().is_some_and(|ids| !ids.contains(id)) {
            continue;
        }
        for face in faces {
            work.push((id.to_owned(), face));
        }
    }
    work.sort_by(|left, right| {
        left.0
            .cmp(&right.0)
            .then_with(|| left.1.as_str().cmp(right.1.as_str()))
    });
    let face_ids: Vec<&FaceId> = work.iter().map(|(_, face)| *face).collect();
    let mut tessellator = Tessellator::new(ir, options);
    let results = tessellator.faces(&face_ids);
    let faces: Vec<FaceMeshRow> = work
        .into_iter()
        .zip(results)
        .map(|((body, face), result)| face_row(body, face, result, &options))
        .collect();
    let summary = summarize(&faces);
    MeshReport {
        chord: options.chord,
        angle: options.angle,
        faces,
        summary,
    }
}

/// The text section: the summary, the tolerances, and each face that did not mesh.
pub(super) fn write_text(out: &mut impl Write, report: &MeshReport) -> io::Result<()> {
    let summary = &report.summary;
    writeln!(
        out,
        "mesh: faces {}, meshed {}, exhausted {}, refused {}, triangles {}, vertices {}",
        summary.total_faces,
        summary.meshed,
        summary.exhausted,
        summary.refused,
        summary.total_triangles,
        summary.total_vertices,
    )?;
    writeln!(
        out,
        "mesh tolerance: chord {}, angle {} rad",
        number(report.chord),
        number(report.angle),
    )?;
    for face in &report.faces {
        let Some(reason) = face.reason.as_deref() else {
            continue;
        };
        writeln!(
            out,
            "mesh face {} body {} {}: {reason}",
            face.face,
            face.body,
            face.status.as_str(),
        )?;
    }
    Ok(())
}

/// The TSV table: one row per face in scope.
pub(super) fn write_tsv(out: &mut impl Write, report: &MeshReport) -> io::Result<()> {
    writeln!(
        out,
        "body\tface\tstatus\ttriangles\tvertices\tmax_boundary_deviation\treason"
    )?;
    for face in &report.faces {
        writeln!(
            out,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}",
            crate::query::cell(&face.body),
            crate::query::cell(&face.face),
            face.status.as_str(),
            face.triangles,
            face.vertices,
            face.max_boundary_deviation.map(number).unwrap_or_default(),
            face.reason
                .as_deref()
                .map(crate::query::cell)
                .unwrap_or_default(),
        )?;
    }
    Ok(())
}

fn mesh_options(chord: Option<f64>, angle: Option<f64>) -> Options {
    let defaults = Options::default();
    Options {
        chord: chord.unwrap_or(defaults.chord),
        angle: angle.unwrap_or(defaults.angle),
        ..defaults
    }
}

/// `None` means every body. An empty set means the pass placed no body.
fn scope_ids(
    ir: &CadIr,
    selection: &Selection,
    report: &MeasureReport,
) -> Option<BTreeSet<String>> {
    let mut allowed = None;
    if !selection.bodies.is_empty() {
        tighten(
            &mut allowed,
            selection
                .bodies
                .iter()
                .map(|id| id.as_str().to_owned())
                .collect(),
        );
    }
    if let Some(occurrence) = report.occurrence() {
        tighten(&mut allowed, occurrence.bodies().iter().cloned().collect());
    }
    if selection.instances {
        let placed = cadmpeg_measure::placed_instance_bodies(ir)
            .into_iter()
            .map(|id| id.as_str().to_owned())
            .collect();
        tighten(&mut allowed, placed);
    }
    allowed
}

fn tighten(allowed: &mut Option<BTreeSet<String>>, ids: BTreeSet<String>) {
    match allowed {
        None => *allowed = Some(ids),
        Some(set) => set.retain(|id| ids.contains(id)),
    }
}

fn face_row(
    body: String,
    face: &FaceId,
    result: Result<FaceMesh, Refusal>,
    options: &Options,
) -> FaceMeshRow {
    let face = face.as_str().to_owned();
    match result {
        Ok(mesh) if mesh.refinement_exhausted => FaceMeshRow {
            body,
            face,
            status: MeshStatus::Exhausted,
            triangles: mesh.triangles.len(),
            vertices: mesh.positions.len(),
            max_boundary_deviation: Some(mesh.deviation),
            reason: Some(exhaustion_reason(&mesh, options)),
        },
        Ok(mesh) => FaceMeshRow {
            body,
            face,
            status: MeshStatus::Meshed,
            triangles: mesh.triangles.len(),
            vertices: mesh.positions.len(),
            max_boundary_deviation: Some(mesh.deviation),
            reason: None,
        },
        Err(refusal) => FaceMeshRow {
            body,
            face,
            status: MeshStatus::Refused,
            triangles: 0,
            vertices: 0,
            max_boundary_deviation: None,
            reason: Some(refusal.reason().to_owned()),
        },
    }
}

fn summarize(faces: &[FaceMeshRow]) -> MeshSummary {
    let mut meshed = 0;
    let mut exhausted = 0;
    let mut refused = 0;
    let mut total_triangles = 0;
    let mut total_vertices = 0;
    for face in faces {
        total_triangles += face.triangles;
        total_vertices += face.vertices;
        match face.status {
            MeshStatus::Meshed => meshed += 1,
            MeshStatus::Exhausted => exhausted += 1,
            MeshStatus::Refused => refused += 1,
        }
    }
    MeshSummary {
        total_faces: faces.len(),
        meshed,
        exhausted,
        refused,
        total_triangles,
        total_vertices,
    }
}
