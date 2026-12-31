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

use super::surface_diff::{classify_mesh, faces_by_body};
use crate::digits::number;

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

pub(super) fn write_tsv(out: &mut impl Write, report: &MeshReport) -> io::Result<()> {
    crate::query::write_tsv_row(
        out,
        [
            "body",
            "face",
            "status",
            "triangles",
            "vertices",
            "max_boundary_deviation",
            "reason",
        ],
    )?;
    for face in &report.faces {
        let triangles = face.triangles.to_string();
        let vertices = face.vertices.to_string();
        let deviation = face
            .max_boundary_deviation
            .map(|value| value.to_string())
            .unwrap_or_default();
        crate::query::write_tsv_row(
            out,
            [
                face.body.as_str(),
                face.face.as_str(),
                face.status.as_str(),
                triangles.as_str(),
                vertices.as_str(),
                deviation.as_str(),
                face.reason.as_deref().unwrap_or(""),
            ],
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

fn mesh_reason(mesh: &FaceMesh, base: Option<String>) -> Option<String> {
    let mut notes: Vec<String> = base.into_iter().collect();
    if mesh.fallback_normals {
        notes.push("fallback +Z normal emitted for a vertex without incident normal".to_owned());
    }
    if mesh.sense_reversed {
        notes.push("stored face sense reversed to match declared outer loop".to_owned());
    }
    (!notes.is_empty()).then(|| notes.join("; "))
}

fn face_row(
    body: String,
    face: &FaceId,
    result: Result<FaceMesh, Refusal>,
    options: &Options,
) -> FaceMeshRow {
    let face = face.as_str().to_owned();
    let (status, base_reason) = classify_mesh(&result, options);
    match result {
        Ok(mesh) => FaceMeshRow {
            body,
            face,
            status,
            triangles: mesh.triangles.len(),
            vertices: mesh.positions.len(),
            max_boundary_deviation: Some(mesh.deviation),
            reason: mesh_reason(&mesh, base_reason),
        },
        Err(_) => FaceMeshRow {
            body,
            face,
            status,
            triangles: 0,
            vertices: 0,
            max_boundary_deviation: None,
            reason: base_reason,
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

#[cfg(test)]
mod tests {
    use super::{face_row, MeshStatus};
    use cadmpeg_ir::ids::FaceId;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_tessellate::{FaceMesh, Options};

    #[test]
    fn face_row_reports_fallback_normals_and_sense_reversal() {
        let face = FaceId::mint("test:model:face#0").unwrap();
        let mesh = FaceMesh {
            positions: vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
            ],
            normals: vec![Vector3::new(0.0, 0.0, 1.0); 3],
            triangles: vec![[0, 1, 2]],
            coedges: Vec::new(),
            deviation: 0.0,
            refinement_exhausted: false,
            fallback_normals: true,
            sense_reversed: true,
        };
        let row = face_row(
            "test:model:body#0".to_owned(),
            &face,
            Ok(mesh),
            &Options::default(),
        );
        assert_eq!(row.status, MeshStatus::Meshed);
        let reason = row.reason.expect("flags must be reported");
        assert!(reason.contains("fallback +Z normal"), "{reason}");
        assert!(reason.contains("sense reversed"), "{reason}");
    }

    #[test]
    fn write_tsv_preserves_full_deviation_precision() {
        let deviation = 1.234_567_890_123_456_e-4_f64;
        let report = super::MeshReport {
            chord: 0.01,
            angle: 0.25,
            faces: vec![super::FaceMeshRow {
                body: "test:model:body#0".to_owned(),
                face: "test:model:face#0".to_owned(),
                status: MeshStatus::Meshed,
                triangles: 1,
                vertices: 3,
                max_boundary_deviation: Some(deviation),
                reason: None,
            }],
            summary: super::MeshSummary {
                total_faces: 1,
                meshed: 1,
                exhausted: 0,
                refused: 0,
                total_triangles: 1,
                total_vertices: 3,
            },
        };
        let mut buf = Vec::new();
        super::write_tsv(&mut buf, &report).unwrap();
        let text = String::from_utf8(buf).unwrap();
        let expected = deviation.to_string();
        assert!(text.contains(&expected), "expected {expected} in:\n{text}");
    }
}
