// SPDX-License-Identifier: Apache-2.0
//! `measure --mesh` and the face a geometry diff could not tessellate.

use std::collections::BTreeSet;
use std::path::Path;

use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::ids::{BodyId, FaceId, RegionId, ShellId, SurfaceId};
use cadmpeg_ir::topology::{Body, BodyKind, Face, FaceLoops, Region, Sense, Shell};
use cadmpeg_ir::CadIr;
use cadmpeg_tessellate::{Options, Tessellator};
use serde_json::Value;
use tempfile::TempDir;

use super::measure_json;

fn write_ir(dir: &Path, name: &str, ir: &CadIr) -> std::path::PathBuf {
    crate::support::fixture(dir, name, ir)
}

fn cube_file(dir: &TempDir) -> (CadIr, std::path::PathBuf) {
    let ir = unit_cube().expect("unit cube");
    let path = write_ir(dir.path(), "cube.cadir.json", &ir);
    (ir, path)
}

fn measure_text(args: &[&str]) -> String {
    let output = super::cadmpeg().arg("measure").args(args).output().unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn summary_counts(text: &str) -> [usize; 6] {
    let line = text
        .lines()
        .find(|line| line.starts_with("mesh: "))
        .unwrap_or_else(|| panic!("no mesh summary in {text}"));
    let numbers: Vec<usize> = line
        .split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .map(|part| part.parse().unwrap())
        .collect();
    numbers
        .try_into()
        .unwrap_or_else(|_| panic!("mesh summary {line}"))
}

fn mesh_faces(report: &Value) -> &[Value] {
    report["measure"]["mesh"]["faces"]
        .as_array()
        .unwrap_or_else(|| panic!("{report:#}"))
}

fn assert_clean_cube(report: &Value, ir: &CadIr) {
    let mesh = &report["measure"]["mesh"];
    let summary = &mesh["summary"];
    assert_eq!(summary["total_faces"], 6);
    assert_eq!(summary["meshed"], 6);
    assert_eq!(summary["exhausted"], 0);
    assert_eq!(summary["refused"], 0);
    assert!(summary["total_triangles"].as_u64().unwrap() > 0);
    assert!(summary["total_vertices"].as_u64().unwrap() > 0);
    assert_eq!(
        mesh["chord"].as_f64().unwrap().to_bits(),
        0.01_f64.to_bits()
    );
    assert_eq!(
        mesh["angle"].as_f64().unwrap().to_bits(),
        0.25_f64.to_bits()
    );
    let body = ir.geometry.bodies[0].id.as_str();
    let expected: BTreeSet<&str> = ir
        .geometry
        .faces
        .iter()
        .map(|face| face.id.as_str())
        .collect();
    let faces = mesh_faces(report);
    assert_eq!(faces.len(), 6);
    let mut reported = BTreeSet::new();
    let mut previous = "";
    for face in faces {
        assert_eq!(face["status"], "meshed");
        assert_eq!(face["body"], body);
        assert!(face["triangles"].as_u64().unwrap() > 0);
        assert!(face["vertices"].as_u64().unwrap() > 0);
        assert!(face["max_boundary_deviation"].is_number());
        assert!(face.get("reason").is_none(), "{face}");
        let id = face["face"].as_str().unwrap();
        assert!(id >= previous, "{id} is out of face order");
        previous = id;
        reported.insert(id);
    }
    assert_eq!(reported, expected);
}

fn refusal_reason(ir: &CadIr, face: &str) -> String {
    let id = &ir
        .geometry
        .faces
        .iter()
        .find(|item| item.id.as_str() == face)
        .unwrap_or_else(|| panic!("no face {face}"))
        .id;
    let mut tessellator = Tessellator::new(ir, Options::default());
    match tessellator.face(id) {
        Err(refusal) => refusal.reason().to_owned(),
        Ok(_) => panic!("face {face} meshed"),
    }
}

fn cube_with_missing_surface() -> (CadIr, String, String) {
    let mut ir = unit_cube().expect("unit cube");
    let surface = SurfaceId::compose(
        &cadmpeg_ir::identity_namespace!("synthetic", "cube", "surface"),
        99_usize,
    );
    let face = ir.geometry.faces[0].id.as_str().to_owned();
    ir.geometry.faces[0].surface = surface.clone();
    ir.finalize();
    let reason = refusal_reason(&ir, &face);
    assert_eq!(reason, format!("the surface {surface} is not in the model"));
    (ir, face, reason)
}

fn attach_refused_body(ir: &mut CadIr) -> (String, String) {
    let body = BodyId::compose(
        &cadmpeg_ir::identity_namespace!("synthetic", "other", "body"),
        1_usize,
    );
    let region = RegionId::compose(
        &cadmpeg_ir::identity_namespace!("synthetic", "other", "region"),
        1_usize,
    );
    let shell = ShellId::compose(
        &cadmpeg_ir::identity_namespace!("synthetic", "other", "shell"),
        1_usize,
    );
    let face = FaceId::compose(
        &cadmpeg_ir::identity_namespace!("synthetic", "other", "face"),
        1_usize,
    );
    let surface = SurfaceId::compose(
        &cadmpeg_ir::identity_namespace!("synthetic", "other", "surface"),
        1_usize,
    );
    ir.geometry
        .shells
        .push(Shell::new(shell.clone(), region.clone()));
    ir.geometry
        .regions
        .push(Region::new(region, body.clone(), vec![shell.clone()]));
    ir.geometry.bodies.push(Body {
        id: body.clone(),
        kind: BodyKind::Solid,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    ir.geometry.faces.push(Face {
        non_boundary_wires: Vec::new(),
        id: face.clone(),
        shell,
        surface: surface.clone(),
        sense: Sense::Forward,
        loops: FaceLoops::unspecified(Vec::new()),
        name: None,
        color: None,
        tolerance: None,
    });
    ir.model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.is_root())
        .expect("root definition")
        .bodies
        .push(body.clone());
    ir.finalize();
    let face = face.as_str().to_owned();
    let reason = refusal_reason(ir, &face);
    assert_eq!(reason, format!("the surface {surface} is not in the model"));
    (body.as_str().to_owned(), face)
}

#[test]
fn measure_mesh_reports_every_face_of_a_unit_cube() {
    let dir = tempfile::tempdir().unwrap();
    let (ir, path) = cube_file(&dir);
    let path = path.to_str().unwrap();
    let report = measure_json(&[path, "--mesh"]);
    assert_clean_cube(&report, &ir);
    let text = measure_text(&[path, "--mesh"]);
    let [faces, meshed, exhausted, refused, triangles, vertices] = summary_counts(&text);
    assert_eq!([faces, meshed, exhausted, refused], [6, 6, 0, 0]);
    assert!(triangles > 0);
    assert!(vertices > 0);
    assert!(text.contains("mesh tolerance:"));
    assert!(text.contains("rad"));
    assert!(!text.lines().any(|line| line.starts_with("mesh face ")));

    let plain = measure_json(&[path]);
    assert!(plain["measure"].get("mesh").is_none(), "{plain:#}");
    let plain_text = measure_text(&[path]);
    assert!(!plain_text.lines().any(|line| line.starts_with("mesh")));

    let diff = super::cadmpeg()
        .args(["diff", path, path, "--geometry", "--json"])
        .output()
        .unwrap();
    assert_eq!(
        diff.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&diff.stderr)
    );
    let diff: Value = cadmpeg_core::serde_erase::json::from_slice(&diff.stdout).unwrap();
    assert!(
        diff["geometry"].get("surface_diagnostics").is_none(),
        "{diff:#}"
    );
}

#[test]
fn mesh_chord_and_angle_must_be_finite_and_positive() {
    let dir = tempfile::tempdir().unwrap();
    let (_, path) = cube_file(&dir);
    let path = path.to_str().unwrap();
    let help = super::cadmpeg()
        .args(["measure", "--help"])
        .output()
        .unwrap();
    assert_eq!(help.status.code(), Some(0));
    let help = String::from_utf8(help.stdout).unwrap();
    assert!(help.contains("radians"), "{help}");

    for (flag, value) in [
        ("--chord", "0"),
        ("--chord", "-1"),
        ("--chord", "nan"),
        ("--chord", "inf"),
        ("--angle", "0"),
        ("--angle", "-0.25"),
        ("--angle", "NaN"),
        ("--angle", "infinity"),
    ] {
        let argument = format!("{flag}={value}");
        let output = super::cadmpeg()
            .args(["measure", path, "--mesh", &argument])
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(2),
            "{flag} {value}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(
            stderr.contains("not finite and greater than 0"),
            "{flag} {value}: {stderr}"
        );
    }
    for flag in ["--chord", "--angle"] {
        let output = super::cadmpeg()
            .args(["measure", path, flag, "0.5"])
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(2),
            "{flag}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains("--mesh"), "{flag}: {stderr}");
    }

    let report = measure_json(&[path, "--mesh", "--chord", "0.5", "--angle", "0.5"]);
    let mesh = &report["measure"]["mesh"];
    assert_eq!(mesh["chord"].as_f64().unwrap().to_bits(), 0.5_f64.to_bits());
    assert_eq!(mesh["angle"].as_f64().unwrap().to_bits(), 0.5_f64.to_bits());
    assert_eq!(mesh["summary"]["meshed"], 6);
    assert_eq!(mesh["summary"]["refused"], 0);
}

#[test]
fn mesh_body_filter_keeps_the_selected_body() {
    let dir = tempfile::tempdir().unwrap();
    let mut ir = unit_cube().expect("unit cube");
    let cube = ir.geometry.bodies[0].id.as_str().to_owned();
    let (other, refused_face) = attach_refused_body(&mut ir);
    let path = write_ir(dir.path(), "two.cadir.json", &ir);
    let path = path.to_str().unwrap();

    let all = measure_json(&[path, "--mesh"]);
    assert_eq!(all["measure"]["mesh"]["summary"]["total_faces"], 7);
    assert_eq!(all["measure"]["mesh"]["summary"]["meshed"], 6);
    assert_eq!(all["measure"]["mesh"]["summary"]["refused"], 1);
    assert_eq!(all["measure"]["mesh"]["summary"]["exhausted"], 0);

    let cube_report = measure_json(&[path, "--mesh", "--body", &cube]);
    let faces = mesh_faces(&cube_report);
    assert_eq!(faces.len(), 6);
    assert!(faces
        .iter()
        .all(|face| face["body"] == cube && face["status"] == "meshed"));

    let other_report = measure_json(&[path, "--mesh", "--body", &other]);
    let faces = mesh_faces(&other_report);
    assert_eq!(faces.len(), 1);
    assert_eq!(faces[0]["body"], other);
    assert_eq!(faces[0]["face"], refused_face);
    assert_eq!(faces[0]["status"], "refused");
    assert_eq!(faces[0]["triangles"], 0);
    assert_eq!(faces[0]["vertices"], 0);
    assert!(faces[0].get("max_boundary_deviation").is_none());
    let reason = refusal_reason(&ir, &refused_face);
    assert_eq!(faces[0]["reason"], reason);
}

#[test]
fn measure_mesh_reports_a_refused_face() {
    let dir = tempfile::tempdir().unwrap();
    let (ir, face, reason) = cube_with_missing_surface();
    let body = ir.geometry.bodies[0].id.as_str();
    let path = write_ir(dir.path(), "refused.cadir.json", &ir);
    let path = path.to_str().unwrap();
    let report = measure_json(&[path, "--mesh"]);
    let summary = &report["measure"]["mesh"]["summary"];
    assert_eq!(summary["total_faces"], 6);
    assert_eq!(summary["meshed"], 5);
    assert_eq!(summary["exhausted"], 0);
    assert_eq!(summary["refused"], 1);
    let row = mesh_faces(&report)
        .iter()
        .find(|row| row["face"] == face)
        .unwrap_or_else(|| panic!("{report:#}"));
    assert_eq!(row["body"], body);
    assert_eq!(row["status"], "refused");
    assert_eq!(row["triangles"], 0);
    assert_eq!(row["vertices"], 0);
    assert!(row.get("max_boundary_deviation").is_none());
    assert_eq!(row["reason"], reason);
    assert_eq!(
        mesh_faces(&report)
            .iter()
            .filter(|row| row["status"] == "meshed")
            .count(),
        5
    );
    let text = measure_text(&[path, "--mesh"]);
    assert!(text.contains(&format!("mesh face {face} body {body} refused: {reason}")));
}

#[test]
fn geometry_diff_names_a_refused_face() {
    let dir = tempfile::tempdir().unwrap();
    let (ir, face, reason) = cube_with_missing_surface();
    let body = ir
        .geometry
        .bodies
        .iter()
        .find(|item| item.kind == BodyKind::Solid)
        .unwrap()
        .id
        .as_str()
        .to_owned();
    let path = write_ir(dir.path(), "refused.cadir.json", &ir);
    let path = path.to_str().unwrap();
    let output = super::cadmpeg()
        .args(["diff", path, path, "--geometry", "--json"])
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = cadmpeg_core::serde_erase::json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&output.stderr)));
    let diagnostics = report["geometry"]["surface_diagnostics"]
        .as_array()
        .unwrap_or_else(|| panic!("{report:#}"));
    let rows: Vec<&Value> = diagnostics
        .iter()
        .filter(|row| row["face"] == face && row["status"] == "refused" && row["reason"] == reason)
        .collect();
    assert_eq!(rows.len(), 2, "{diagnostics:#?}");
    let mut sides: Vec<&str> = rows
        .iter()
        .map(|row| row["side"].as_str().unwrap())
        .collect();
    sides.sort_unstable();
    assert_eq!(sides, ["a", "b"]);
    assert!(rows.iter().all(|row| row["a"] == body && row["b"] == body));
    assert!(report["geometry"]["comparison"]["inconclusive_causes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|cause| cause == "compare.surface-unverified"));

    let text = super::cadmpeg()
        .args(["diff", path, path, "--geometry"])
        .output()
        .unwrap();
    assert_eq!(text.status.code(), Some(1));
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(text.contains(&format!("surface a {body} face {face} refused: {reason}")));
    assert!(text.contains(&format!("surface b {body} face {face} refused: {reason}")));
}

#[test]
fn mesh_instances_scope_is_unaffected_by_edge_or_face_selectors() {
    use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
    use cadmpeg_ir::products::{ExternalDocument, Occurrence, ProductDefinition, Storage};

    let dir = tempfile::tempdir().unwrap();
    let mut ir = unit_cube().expect("unit cube");
    let cube_body = ir.geometry.bodies[0].id.clone();
    let cube_face = ir.geometry.faces[0].id.as_str().to_owned();
    let (other_body_str, _) = attach_refused_body(&mut ir);
    let other_body = BodyId::try_from(other_body_str).unwrap();

    let root_id = ProductDefinitionId::try_from("test:mesh:pd#root".to_owned()).unwrap();
    let part_a_id = ProductDefinitionId::try_from("test:mesh:pd#part_a".to_owned()).unwrap();
    let part_b_id = ProductDefinitionId::try_from("test:mesh:pd#part_b".to_owned()).unwrap();
    let occ_a_id = OccurrenceId::try_from("test:mesh:occ#a".to_owned()).unwrap();
    let occ_b_id = OccurrenceId::try_from("test:mesh:occ#b".to_owned()).unwrap();

    let mut part_a = ProductDefinition::new(part_a_id.clone(), Storage::Embedded);
    part_a.bodies.push(cube_body);
    let mut part_b = ProductDefinition::new(part_b_id.clone(), Storage::Embedded);
    part_b.bodies.push(other_body);
    let mut root = ProductDefinition::root(root_id, ExternalDocument::default());
    root.occurrences = vec![occ_a_id.clone(), occ_b_id.clone()];

    let occ_a = Occurrence::new(occ_a_id, part_a_id, None);
    let mut occ_b = Occurrence::new(occ_b_id, part_b_id, None);
    occ_b.suppressed = Some(true);

    ir.model.product_definitions = vec![root, part_a, part_b];
    ir.model.occurrences = vec![occ_a, occ_b];
    ir.finalize();

    let suppressed_path = write_ir(dir.path(), "asm_suppressed.cadir.json", &ir);
    let suppressed_path = suppressed_path.to_str().unwrap();

    for extra in [
        &[][..],
        &["--edges"][..],
        &["--faces", "--kind", "sphere"][..],
    ] {
        let mut args = vec![suppressed_path, "--instances", "--mesh"];
        args.extend_from_slice(extra);
        let report = measure_json(&args);
        assert_eq!(
            report["measure"]["mesh"]["summary"]["total_faces"], 6,
            "extra={extra:?}: {report:#}"
        );
        assert_eq!(
            report["measure"]["mesh"]["summary"]["refused"], 0,
            "extra={extra:?}: {report:#}"
        );
    }

    ir.model.occurrences[1].suppressed = Some(false);
    ir.finalize();
    let both_path = write_ir(dir.path(), "asm_both.cadir.json", &ir);
    let both_path = both_path.to_str().unwrap();

    let face_report = measure_json(&[both_path, "--instances", "--face", &cube_face, "--mesh"]);
    assert_eq!(
        face_report["measure"]["mesh"]["summary"]["total_faces"], 7,
        "{face_report:#}"
    );
    assert_eq!(face_report["measure"]["mesh"]["summary"]["refused"], 1);
}

/// The box has six plane faces; `--mesh --tsv` prints one row per face.
#[cfg(feature = "step")]
#[test]
fn mesh_tsv_prints_one_row_per_face() {
    let path =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../corpus/alibre/box.stp");
    let text = measure_text(&[path.to_str().unwrap(), "--mesh", "--tsv"]);
    let mut lines = text.lines();
    assert_eq!(
        lines.next(),
        Some("body\tface\tstatus\ttriangles\tvertices\tmax_boundary_deviation\treason")
    );
    let rows: Vec<Vec<&str>> = lines.map(|line| line.split('\t').collect()).collect();
    assert_eq!(rows.len(), 6, "{text}");
    let faces: BTreeSet<&str> = rows.iter().map(|row| row[1]).collect();
    assert_eq!(faces.len(), 6);
    for row in &rows {
        assert_eq!(row.len(), 7, "{row:?}");
        assert_eq!(row[2], "meshed");
        assert!(row[3].parse::<usize>().unwrap() >= 2);
        assert_eq!(row[6], "");
    }
}
