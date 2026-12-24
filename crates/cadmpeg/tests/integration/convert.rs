// SPDX-License-Identifier: Apache-2.0
//! Convert: destination rules, format selection, and write-back fidelity.

use cadmpeg_core::serde_erase::json;
#[cfg(feature = "sldprt")]
use cadmpeg_test_support::solids::source_less_cube;
#[cfg(any(
    feature = "creo",
    feature = "fcstd",
    feature = "iges",
    feature = "rhino",
    feature = "sldprt",
    feature = "step",
    feature = "usd"
))]
use std::fs;
#[cfg(feature = "rhino")]
use std::io::Cursor;

#[cfg(feature = "rhino")]
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::examples::unit_cube;
use predicates::prelude::predicate;
use tempfile::tempdir;

#[cfg(any(
    feature = "usd",
    feature = "step",
    feature = "iges",
    all(feature = "fcstd", feature = "rhino"),
    all(feature = "f3d", feature = "sldprt")
))]
use crate::binary_support::read_json;
use crate::binary_support::{assert_refused, cadmpeg};
#[cfg(feature = "creo")]
use crate::support::geometryless_creo;
#[cfg(feature = "step")]
use crate::support::invalid_cube;
use crate::support::{cube_fixture, fixture};

#[cfg(any(feature = "rhino", feature = "iges"))]
/// Writes a document of one point, `cadir:model:point#KEY`, to
/// `point.cadir.json` under `dir`.
fn point_fixture(dir: &std::path::Path, key: &str) -> std::path::PathBuf {
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.geometry.points.push(cadmpeg_ir::topology::Point::new(
        cadmpeg_ir::ids::PointId::mint(format!("cadir:model:point#{key}"))
            .expect("identity grammar"),
        cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0))
            .expect("a finite position is a point"),
        None,
    ));
    fixture(dir, "point.cadir.json", &ir)
}

#[cfg(feature = "usd")]
#[test]
fn usd_joint_conversion_matches_through_cadir_json() {
    let dir = tempdir().unwrap();
    for (name, extension, source) in [
        (
            "physics",
            "usda",
            include_bytes!("../../../cadmpeg-codec-usd/tests/golden/fixtures/physics_arm.usda")
                .as_slice(),
        ),
        (
            "physx",
            "usda",
            include_bytes!("../../../cadmpeg-codec-usd/tests/golden/fixtures/physx_arm.usda")
                .as_slice(),
        ),
        (
            "physics-binary",
            "usdc",
            include_bytes!(
                "../../../cadmpeg-codec-usd/tests/golden/fixtures/physics_arm_0_8_0.usdc"
            )
            .as_slice(),
        ),
    ] {
        let input = dir.path().join(format!("{name}.{extension}"));
        let saved = dir.path().join(format!("{name}.cadir.json"));
        let direct = dir.path().join(format!("{name}-direct.usda"));
        let roundtrip = dir.path().join(format!("{name}-json.usda"));
        let direct_report = dir.path().join(format!("{name}-direct-report.json"));
        let json_report = dir.path().join(format!("{name}-json-report.json"));
        fs::write(&input, source).unwrap();
        cadmpeg()
            .arg("dump")
            .arg(&input)
            .arg("-o")
            .arg(&saved)
            .assert()
            .success();
        for (from, to, report) in [
            (&input, &direct, &direct_report),
            (&saved, &roundtrip, &json_report),
        ] {
            cadmpeg()
                .arg("convert")
                .arg(from)
                .arg("-o")
                .arg(to)
                .arg("--report")
                .arg(report)
                .assert()
                .success();
        }
        assert_eq!(
            fs::read(&direct).unwrap(),
            fs::read(&roundtrip).unwrap(),
            "{name}"
        );
        let direct_report: serde_json::Value = read_json(direct_report);
        let json_report: serde_json::Value = read_json(json_report);
        assert!(
            direct_report["export"]["losses"].is_array(),
            "{direct_report}"
        );
        assert!(json_report["export"]["losses"].is_array(), "{json_report}");
        assert_eq!(
            direct_report["export"]["losses"], json_report["export"]["losses"],
            "{name}"
        );
    }
}

/// The decode and the write report the files that a layer names as the layer
/// names them, and no report states the folder that holds them.
#[cfg(feature = "usd")]
#[test]
fn usd_reports_state_no_folder_of_the_user() {
    let dir = tempdir().unwrap();
    let folder = dir.path().file_name().unwrap().to_str().unwrap().to_owned();
    let part = |looks: &str, references: &str| {
        format!(
            r#"#usda 1.0
(
    defaultPrim = "Part"
)
def Xform "Part" (
    prepend references = [{references}]
)
{{
    def Mesh "{looks}Quad" (
        prepend apiSchemas = ["MaterialBindingAPI"]
    )
    {{
        int[] faceVertexCounts = [4]
        int[] faceVertexIndices = [0, 1, 2, 3]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)]
        texCoord2f[] primvars:st = [(0, 0), (1, 0), (1, 1), (0, 1)] (
            interpolation = "vertex"
        )
        uniform token subdivisionScheme = "none"
        rel material:binding = </Part/{looks}Wood>
    }}
    def Material "{looks}Wood"
    {{
        token outputs:surface.connect = </Part/{looks}Wood/Surface.outputs:surface>
        def Shader "Surface"
        {{
            uniform token info:id = "UsdPreviewSurface"
            color3f inputs:diffuseColor.connect = </Part/{looks}Wood/Image.outputs:rgb>
            token outputs:surface
        }}
        def Shader "Image"
        {{
            uniform token info:id = "UsdUVTexture"
            asset inputs:file = @./wood.png@
            float3 outputs:rgb
        }}
    }}
}}
"#
        )
    };
    fs::create_dir(dir.path().join("lib")).unwrap();
    fs::write(
        dir.path().join("root.usda"),
        part(
            "Root",
            "@./lib/part.usda@, @./absent.usda@, @./broken.usda@",
        ),
    )
    .unwrap();
    fs::write(dir.path().join("lib/part.usda"), part("Library", "")).unwrap();
    fs::write(
        dir.path().join("broken.usda"),
        "#usda 1.0\ndef Mesh \"Open\" {",
    )
    .unwrap();
    fs::write(dir.path().join("wood.png"), "").unwrap();
    fs::write(dir.path().join("lib/wood.png"), "").unwrap();

    cadmpeg()
        .current_dir(dir.path())
        .args(["dump", "root.usda", "-o", "root.cadir.json"])
        .assert()
        .success();
    let saved: serde_json::Value = read_json(dir.path().join("root.cadir.json"));
    let ids: Vec<&str> = saved["model"]["assets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|asset| asset["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        ["usd:stage:asset#./wood.png", "usd:stage:asset#./wood.png:1"]
    );

    cadmpeg()
        .current_dir(dir.path())
        .args(["convert", "root.usda", "-o", "root.usdz"])
        .args(["--report", "report.json"])
        .assert()
        .success();
    let report = fs::read_to_string(dir.path().join("report.json")).unwrap();
    for named in ["./absent.usda (", "./broken.usda (", "./wood.png (empty)"] {
        assert!(report.contains(named), "{named}: {report}");
    }
    assert!(!report.contains(&folder), "{report}");
}

#[cfg(all(feature = "catia", feature = "step"))]
#[test]
fn convert_native_owned_sheet_preserves_shared_edge_in_step() {
    use std::io::Cursor;

    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    use cadmpeg_ir::topology::Sense;
    use cadmpeg_test_support::catia::joined_planar_sheet;

    let dir = tempdir().unwrap();
    let input = dir.path().join("joined.CATPart");
    let output = dir.path().join("joined.step");
    fs::write(&input, joined_planar_sheet(0x03, 0x01)).unwrap();
    cadmpeg()
        .arg("convert")
        .arg(&input)
        .arg("-o")
        .arg(&output)
        .assert()
        .success();

    let step = cadmpeg_codec_step::StepCodec::default()
        .decode(
            &mut Cursor::new(fs::read(output).unwrap()),
            &DecodeOptions::default(),
        )
        .expect("read the exported STEP sheet");
    let geometry = &step.ir().geometry;
    assert_eq!(geometry.faces.len(), 2);
    assert_eq!(geometry.edges.len(), 7);
    assert!(geometry
        .faces
        .iter()
        .all(|face| face.sense == Sense::Forward));
    let shared: Vec<_> = geometry
        .coedges
        .iter()
        .filter(|side| side.radial_next != side.id)
        .collect();
    let [first, second] = shared.as_slice() else {
        panic!("one edge shared by two coedges");
    };
    assert_eq!(first.edge, second.edge);
    assert_eq!(first.radial_next, second.id);
    assert_eq!(second.radial_next, first.id);
    assert_ne!(first.sense, second.sense);
}

#[cfg(feature = "fcstd")]
#[test]
fn validation_budgets_follow_loaded_native_and_cadir_input_sizes() {
    use std::fmt::Write as _;
    use std::io::{Read, Write};
    let dir = tempdir().unwrap();
    let input = dir.path().join("naming-metadata.FCStd");
    let mut source = zip::ZipArchive::new(std::io::Cursor::new(include_bytes!(
        "../../../../corpus/freecad_fcstd/fixtures/geometry_topology.FCStd"
    )))
    .unwrap();
    let mut writer = zip::ZipWriter::new(fs::File::create(&input).unwrap());
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for index in 0..source.len() {
        let mut entry = source.by_index(index).unwrap();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        if entry.name().expect("entry name") == "Document.xml" {
            let text = std::str::from_utf8(&bytes).unwrap();
            assert!(text.contains("<Properties Count=\"17\""));
            let mut extra = String::new();
            for number in 0..1000 {
                writeln!(
                    extra,
                    "<Property name=\"Stress{number}\" type=\"App::PropertyString\"><StringHasher count=\"0\"/></Property>"
                )
                .expect("writing metadata into a String succeeds");
            }
            bytes = text
                .replacen("<Properties Count=\"17\"", "<Properties Count=\"1017\"", 1)
                .replacen("</Properties>", &format!("{extra}</Properties>"), 1)
                .into_bytes();
        }
        writer
            .start_file(entry.name().expect("entry name"), options)
            .unwrap();
        writer.write_all(&bytes).unwrap();
    }
    writer.finish().unwrap();

    cadmpeg()
        .args(["check", input.to_str().unwrap()])
        .assert()
        .success();
    let output = dir.path().join("naming-metadata.cadir.json");
    cadmpeg()
        .args([
            "convert",
            input.to_str().unwrap(),
            "--to",
            "cadir",
            "-o",
            output.to_str().unwrap(),
        ])
        .assert()
        .success();
    cadmpeg()
        .args(["check", output.to_str().unwrap()])
        .assert()
        .success();
    fs::remove_file(cadmpeg_ir::decode_sidecar_path(&output).unwrap()).unwrap();
    cadmpeg()
        .args(["check", output.to_str().unwrap()])
        .assert()
        .success();
}

#[test]
fn convert_stdout_contains_only_json_artifact() {
    let dir = tempdir().unwrap();
    let input = cube_fixture(dir.path(), "cube.cadir.json");
    let output = cadmpeg()
        .args(["convert", input.to_str().unwrap(), "-f", "json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    json::from_slice::<serde_json::Value>(&output.stdout).unwrap();
    assert!(String::from_utf8_lossy(&output.stderr).contains("check: OK"));
}

#[cfg(all(feature = "f3d", feature = "sldprt", feature = "step"))]
#[test]
fn curveless_faces_keep_their_source_vertices_as_points() {
    let dir = tempdir().unwrap();
    let cases: [(&str, &[u8], f64); 2] = [
        (
            "topology.f3d",
            include_bytes!("../../../cadmpeg-codec-f3d/tests/golden/fixtures/topology_base.f3d"),
            10.0,
        ),
        (
            "planar.sldprt",
            include_bytes!("../../../cadmpeg-codec-sldprt/tests/golden/fixtures/authored_complete_planar.sldprt"),
            1000.0,
        ),
    ];
    for (name, bytes, extent) in cases {
        let input = dir.path().join(name);
        let output = dir.path().join(format!("{name}.step"));
        let report = dir.path().join(format!("{name}.report.json"));
        let decoded = dir.path().join(format!("{name}.cadir.json"));
        fs::write(&input, bytes).unwrap();
        cadmpeg()
            .args([
                "convert",
                input.to_str().unwrap(),
                "-o",
                output.to_str().unwrap(),
                "--report",
                report.to_str().unwrap(),
            ])
            .assert()
            .success();
        let report: serde_json::Value = read_json(report);
        assert_eq!(report["status"], "ok");
        assert!(report["export"]["losses"]
            .as_array()
            .unwrap()
            .iter()
            .any(|loss| loss["code"]["value"]["code"] == "topology.region-vertices-recovered"));
        cadmpeg()
            .args([
                "dump",
                output.to_str().unwrap(),
                "-o",
                decoded.to_str().unwrap(),
            ])
            .assert()
            .success();
        let decoded: serde_json::Value = read_json(decoded);
        let points = decoded["geometry"]["points"].as_array().unwrap();
        assert_eq!(points.len(), 3, "{name}");
        assert!(points.iter().any(|point| point["position"]["x"] == extent));
        assert!(points.iter().any(|point| point["position"]["y"] == extent));
        assert!(decoded["geometry"]["faces"].as_array().unwrap().is_empty());
    }
}

#[cfg(all(feature = "f3d", feature = "step"))]
#[test]
fn pcurves_recover_edges_even_when_the_face_cannot_be_written() {
    let dir = tempdir().unwrap();
    for (name, bytes) in [
        (
            "inline.f3d",
            include_bytes!("../../../cadmpeg-codec-f3d/tests/golden/fixtures/pcurve_inline.f3d")
                .as_slice(),
        ),
        (
            "rational.f3d",
            include_bytes!("../../../cadmpeg-codec-f3d/tests/golden/fixtures/pcurve_rational.f3d")
                .as_slice(),
        ),
    ] {
        let input = dir.path().join(name);
        let output = dir.path().join(format!("{name}.step"));
        let report = dir.path().join(format!("{name}.json"));
        fs::write(&input, bytes).unwrap();
        cadmpeg()
            .args([
                "convert",
                input.to_str().unwrap(),
                "-o",
                output.to_str().unwrap(),
                "--report",
                report.to_str().unwrap(),
            ])
            .assert()
            .success();
        let report: serde_json::Value = read_json(report);
        let losses = report["export"]["losses"].as_array().unwrap();
        assert_eq!(
            losses
                .iter()
                .filter(|loss| loss["code"]["value"]["code"] == "topology.edge-no-3d-curve")
                .count(),
            2
        );
        assert!(losses
            .iter()
            .any(|loss| loss["code"]["value"]["code"] == "topology.region-edges-recovered"));
        let text = fs::read_to_string(output).unwrap();
        assert!(text.contains("EDGE_BASED_WIREFRAME_MODEL("));
        assert!(text.contains("EDGE_CURVE("));
    }
}

/// Sphere poles, a cone apex, and Rhino singular trims are edges with no 3D
/// curve whose pcurves stay at their one vertex. STEP writes every face of
/// these sources without those edges and reports no loss for them.
#[cfg(all(feature = "fcstd", feature = "rhino"))]
#[test]
fn step_conversion_leaves_collapsed_curveless_edges_out_without_a_loss() {
    let dir = tempdir().unwrap();
    let sources: [(&str, &[u8]); 3] = [
        (
            "geometry_topology.FCStd",
            include_bytes!("../../../../corpus/freecad_fcstd/fixtures/geometry_topology.FCStd"),
        ),
        (
            "binary_exact_shape.FCStd",
            include_bytes!("../../../../corpus/freecad_fcstd/fixtures/binary_exact_shape.FCStd"),
        ),
        (
            "brep_singular_seam.3dm",
            include_bytes!(
                "../../../cadmpeg-codec-rhino/tests/golden/fixtures/brep_singular_seam.3dm"
            ),
        ),
    ];
    for (name, bytes) in sources {
        let input = dir.path().join(name);
        fs::write(&input, bytes).unwrap();
        let output = dir.path().join(format!("{name}.step"));
        let report = dir.path().join(format!("{name}.json"));
        cadmpeg()
            .args([
                "convert",
                input.to_str().unwrap(),
                "-o",
                output.to_str().unwrap(),
                "--report",
                report.to_str().unwrap(),
            ])
            .assert()
            .success();
        let report: serde_json::Value = read_json(&report);
        let codes: Vec<&str> = report["export"]["losses"]
            .as_array()
            .unwrap()
            .iter()
            .map(|loss| loss["code"]["value"]["code"].as_str().unwrap())
            .collect();
        for code in [
            "topology.edge-no-3d-curve",
            "geometry.curveless-edge-omitted",
        ] {
            assert!(!codes.contains(&code), "{name}: {codes:?}");
        }
        let faces = report["check_report"]["entity_counts"]["faces"]
            .as_u64()
            .unwrap();
        assert!(faces > 0, "{name}");
        let text = fs::read_to_string(&output).unwrap();
        assert_eq!(
            u64::try_from(text.matches("ADVANCED_FACE(").count()).unwrap(),
            faces,
            "{name}"
        );
    }
}

/// A sheet of one face, 10 mm by 10 mm, on the extrusion of a spline that no
/// edge uses.
#[cfg(all(feature = "sldprt", feature = "step"))]
const EXTRUDED_SHEET: &str = "\
ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''),'2;1');
FILE_NAME('','',(''),(''),'','','');
FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));
ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=CARTESIAN_POINT('',(3.,4.,0.));
#3=CARTESIAN_POINT('',(6.,-4.,0.));
#4=CARTESIAN_POINT('',(10.,0.,0.));
#5=CARTESIAN_POINT('',(0.,0.,10.));
#6=CARTESIAN_POINT('',(3.,4.,10.));
#7=CARTESIAN_POINT('',(6.,-4.,10.));
#8=CARTESIAN_POINT('',(10.,0.,10.));
#9=CARTESIAN_POINT('',(0.,0.,-5.));
#10=CARTESIAN_POINT('',(3.,4.,-5.));
#11=CARTESIAN_POINT('',(6.,-4.,-5.));
#12=CARTESIAN_POINT('',(10.,0.,-5.));
#13=B_SPLINE_CURVE_WITH_KNOTS('',3,(#1,#2,#3,#4),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.);
#14=B_SPLINE_CURVE_WITH_KNOTS('',3,(#5,#6,#7,#8),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.);
#15=B_SPLINE_CURVE_WITH_KNOTS('',3,(#9,#10,#11,#12),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.);
#16=DIRECTION('',(0.,0.,1.));
#17=VECTOR('',#16,1.);
#18=SURFACE_OF_LINEAR_EXTRUSION('',#15,#17);
#19=LINE('',#1,#17);
#20=LINE('',#4,#17);
#21=VERTEX_POINT('',#1);
#22=VERTEX_POINT('',#4);
#23=VERTEX_POINT('',#5);
#24=VERTEX_POINT('',#8);
#25=EDGE_CURVE('',#21,#22,#13,.T.);
#26=EDGE_CURVE('',#22,#24,#20,.T.);
#27=EDGE_CURVE('',#23,#24,#14,.T.);
#28=EDGE_CURVE('',#21,#23,#19,.T.);
#29=ORIENTED_EDGE('',*,*,#25,.T.);
#30=ORIENTED_EDGE('',*,*,#26,.T.);
#31=ORIENTED_EDGE('',*,*,#27,.F.);
#32=ORIENTED_EDGE('',*,*,#28,.F.);
#33=EDGE_LOOP('',(#29,#30,#31,#32));
#34=FACE_OUTER_BOUND('',#33,.T.);
#35=ADVANCED_FACE('',(#34),#18,.T.);
#36=OPEN_SHELL('',(#35));
#37=SHELL_BASED_SURFACE_MODEL('sheet',(#36));
#38=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#39=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));
#40=(NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT());
#41=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-5),#38,'distance_accuracy_value','');
#42=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#41)) \
GLOBAL_UNIT_ASSIGNED_CONTEXT((#38,#39,#40)) REPRESENTATION_CONTEXT('',''));
#43=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#37),#42);
#44=APPLICATION_CONTEXT('mechanical design');
#45=PRODUCT_CONTEXT('',#44,'mechanical');
#46=PRODUCT('part','part','',(#45));
#47=PRODUCT_DEFINITION_FORMATION('','',#46);
#48=PRODUCT_DEFINITION_CONTEXT('part definition',#44,'design');
#49=PRODUCT_DEFINITION('design','',#47,#48);
#50=PRODUCT_DEFINITION_SHAPE('','',#49);
#51=SHAPE_DEFINITION_REPRESENTATION(#50,#43);
ENDSEC;
END-ISO-10303-21;
";

#[cfg(all(feature = "sldprt", feature = "step"))]
#[test]
fn a_step_sheet_on_an_extruded_surface_keeps_its_body_in_sldprt() {
    let dir = tempdir().unwrap();
    let [input, output, report, decoded] = [
        "sheet.step",
        "sheet.sldprt",
        "report.json",
        "sheet.cadir.json",
    ]
    .map(|name| dir.path().join(name));
    fs::write(&input, EXTRUDED_SHEET).unwrap();
    cadmpeg()
        .args([
            "convert",
            input.to_str().unwrap(),
            "-o",
            output.to_str().unwrap(),
            "--report",
            report.to_str().unwrap(),
        ])
        .assert()
        .success();
    cadmpeg()
        .args([
            "dump",
            output.to_str().unwrap(),
            "-o",
            decoded.to_str().unwrap(),
        ])
        .assert()
        .success();
    let report: serde_json::Value = read_json(report);
    let decoded: serde_json::Value = read_json(decoded);
    for arena in ["bodies", "faces", "procedural_surfaces"] {
        assert_eq!(
            decoded["geometry"][arena].as_array().map(Vec::len),
            Some(1),
            "{arena}: {:#}",
            report["export"]["losses"]
        );
    }
}

/// The decode report line names the depth the codec delivered. A codec with
/// no geometry-depth cut delivers `design` for STEP's geometry request, with
/// or without `--full-decode`, which excludes `--container-only`.
#[cfg(all(feature = "creo", feature = "step"))]
#[test]
fn convert_reports_the_delivered_depth() {
    let dir = tempdir().unwrap();
    let input = geometryless_creo(dir.path(), "empty.prt");
    for extra in [None, Some("--full-decode")] {
        let mut args = vec!["convert", input.to_str().unwrap(), "-f", "step"];
        args.extend(extra);
        cadmpeg()
            .args(args)
            .assert()
            .success()
            .stderr(predicate::str::contains(
                "depth=design, geometry_transferred=false",
            ));
    }
    assert_refused(
        &[
            "convert",
            input.to_str().unwrap(),
            "-f",
            "step",
            "--full-decode",
            "--container-only",
        ],
        &["cannot be used with"],
    );
}

/// A `FreeCAD` part converted to STEP decodes at geometry depth by default and
/// writes the same bytes as a `--full-decode` conversion.
#[cfg(all(feature = "fcstd", feature = "step"))]
#[test]
fn a_geometry_depth_step_conversion_writes_the_full_decode_bytes() {
    assert_geometry_depth_step_writes_the_full_decode_bytes(
        "design_history.FCStd",
        include_bytes!("../../../../corpus/freecad_fcstd/fixtures/design_history.FCStd"),
    );
}

/// An F3D design converted to STEP decodes at geometry depth by default and
/// writes the same bytes as a `--full-decode` conversion.
#[cfg(all(feature = "f3d", feature = "step"))]
#[test]
fn an_f3d_geometry_depth_step_conversion_writes_the_full_decode_bytes() {
    assert_geometry_depth_step_writes_the_full_decode_bytes(
        "design_sketch_constraints.f3d",
        include_bytes!(
            "../../../cadmpeg-codec-f3d/tests/golden/fixtures/design_sketch_constraints.f3d"
        ),
    );
}

#[cfg(all(feature = "fcstd", feature = "step"))]
#[test]
fn only_the_default_step_conversion_skips_foreign_native_checks() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("part.FCStd");
    fs::write(
        &input,
        include_bytes!("../../../../corpus/freecad_fcstd/fixtures/design_history.FCStd"),
    )
    .unwrap();
    for (name, flags) in [
        ("default", &[][..]),
        ("full", &["--full-decode"][..]),
        ("strict", &["--reject-errors"][..]),
        (
            "strict-container",
            &["--reject-errors", "--container-only"][..],
        ),
    ] {
        let path = dir.path().join(format!("{name}.json"));
        cadmpeg()
            .arg("convert")
            .arg(&input)
            .args(["-f", "step", "--report"])
            .arg(&path)
            .args(flags)
            .assert()
            .success();
        let report: serde_json::Value = read_json(&path);
        let check = &report["check_report"];
        assert!(check.is_object());
        if name == "default" {
            assert_eq!(
                check["coverage"]["skipped_native"],
                cadmpeg_core::json!(["fcstd"])
            );
            let output = cadmpeg()
                .args(["query", "summary"])
                .arg(&path)
                .assert()
                .success()
                .get_output()
                .stdout
                .clone();
            let summary = String::from_utf8(output).unwrap();
            assert!(
                summary.contains("check_skipped_native\tfcstd\n"),
                "{summary}"
            );
            assert!(
                summary.contains("check_excluded_classes\tdesign,process\n"),
                "{summary}"
            );
        } else {
            assert_eq!(report["decode_report"]["transfer"]["kind"], "design");
            assert!(check.get("coverage").is_none(), "{check}");
        }
    }
}

/// A loss policy judges the whole source, so every `--reject-lossy` scope
/// decodes at full depth. A geometry-depth decode of this part holds none of
/// its design history, so STEP export would report none of it lost.
#[cfg(all(feature = "fcstd", feature = "step"))]
#[test]
fn reject_lossy_judges_the_design_history_a_geometry_decode_skips() {
    let dir = tempdir().unwrap();
    let input = dir.path().join("design_history.FCStd");
    fs::write(
        &input,
        include_bytes!("../../../../corpus/freecad_fcstd/fixtures/design_history.FCStd"),
    )
    .unwrap();
    let report = dir.path().join("report.json");
    cadmpeg()
        .args([
            "convert",
            input.to_str().unwrap(),
            "-f",
            "step",
            "--reject-lossy=export",
            "--report",
            report.to_str().unwrap(),
        ])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("the write's strictness refuses"));
    let report: serde_json::Value = read_json(&report);
    assert_eq!(report["refusal"]["code"], "strict_export_rejected");
    assert_eq!(report["decode_report"]["transfer"]["kind"], "design");
    assert!(
        report["export"]["losses"]
            .as_array()
            .unwrap()
            .iter()
            .any(|loss| loss["message"]
                .as_str()
                .unwrap()
                .contains("parametric/design record(s) were not represented in STEP")),
        "{report:#}"
    );
}

#[cfg(all(feature = "step", any(feature = "fcstd", feature = "f3d")))]
fn assert_geometry_depth_step_writes_the_full_decode_bytes(name: &str, bytes: &[u8]) {
    let dir = tempdir().unwrap();
    let input = dir.path().join(name);
    fs::write(&input, bytes).unwrap();
    let mut written = Vec::new();
    for (extra, depth) in [(None, "geometry"), (Some("--full-decode"), "design")] {
        let output = dir.path().join(format!("{depth}.step"));
        let mut args = vec![
            "convert",
            input.to_str().unwrap(),
            "-o",
            output.to_str().unwrap(),
        ];
        args.extend(extra);
        cadmpeg()
            .args(args)
            .assert()
            .success()
            .stderr(predicate::str::contains(format!("depth={depth},")));
        written.push(fs::read(&output).unwrap());
    }
    assert!(
        written[0] == written[1],
        "the geometry-depth STEP differs from the full-decode STEP"
    );
}

/// `--to` names the schema, in both spellings the grammar admits.
///
/// `step:ap242-e3` is the registry id; `ap242e3` is the catalog alias. The
/// alias is usable bare when the output extension names the format and after a
/// format prefix. Every spelling must reach the same `FILE_SCHEMA`.
#[cfg(feature = "step")]
#[test]
fn step_artifact_starts_with_step_header() {
    let dir = tempdir().unwrap();
    let input = fixture(dir.path(), "cube.json", &{
        let mut cube = unit_cube().expect("unit cube fixture is admitted");
        cadmpeg_ir::examples::add_document_root(&mut cube);
        cube
    });

    let output = cadmpeg()
        .args([
            "convert",
            input.to_str().unwrap(),
            "--to",
            "step:ap242-e3",
            "--reject-lossy=export",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stdout.starts_with(b"ISO-10303-21"));
    assert!(String::from_utf8_lossy(&output.stdout)
        .contains("AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 4 1 4 }"));
    assert!(!String::from_utf8_lossy(&output.stdout).contains("check:"));

    let aliased = dir.path().join("cube.step");
    cadmpeg()
        .args([
            "convert",
            input.to_str().unwrap(),
            "-o",
            aliased.to_str().unwrap(),
            "--to",
            "ap242e3",
        ])
        .assert()
        .success();
    assert!(String::from_utf8_lossy(&fs::read(&aliased).unwrap())
        .contains("AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 4 1 4 }"));

    let colon_aliased = dir.path().join("cube-colon-alias.step");
    cadmpeg()
        .args([
            "convert",
            input.to_str().unwrap(),
            "-o",
            colon_aliased.to_str().unwrap(),
            "--to",
            "step:ap242e3",
        ])
        .assert()
        .success();
    assert!(String::from_utf8_lossy(&fs::read(&colon_aliased).unwrap())
        .contains("AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 4 1 4 }"));
}

#[cfg(feature = "sldprt")]
#[test]
fn source_less_sldprt_writes_a_synthesized_native_envelope() {
    let dir = tempdir().unwrap();
    let input = fixture(dir.path(), "cube.cadir.json", &source_less_cube());
    let output = dir.path().join("cube.sldprt");
    cadmpeg()
        .args([
            "convert",
            input.to_str().unwrap(),
            "-f",
            "sldprt",
            "-o",
            output.to_str().unwrap(),
        ])
        .assert()
        .success();
    let written = fs::read(&output).unwrap();
    assert_ne!(&written[..4], &[0; 4], "file_id is nonzero");
    assert_eq!(&written[4..8], &[0, 0, 0, 4]);
}

#[cfg(feature = "rhino")]
#[test]
fn source_less_ir_exports_to_decodable_rhino() {
    let dir = tempdir().unwrap();
    let input = point_fixture(dir.path(), "cli");
    let output = dir.path().join("point.3dm");
    cadmpeg()
        .args([
            "convert",
            input.to_str().unwrap(),
            "-o",
            output.to_str().unwrap(),
        ])
        .assert()
        .success();

    let decoded = cadmpeg_codec_rhino::RhinoCodec
        .decode(
            &mut Cursor::new(fs::read(output).unwrap()),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_eq!(decoded.ir().geometry.points.len(), 1);
    assert_eq!(
        decoded.ir().geometry.points[0].position().get(),
        cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0)
    );
}

/// The Rhino archive version is a dialect of `--to`, in every spelling.
///
/// `rhino:archive-60` is the registry id, `3dm:archive-60` reaches the same row
/// through the format alias. `60` is the catalog alias, usable bare because
/// the output path names the format or after either format spelling.
#[cfg(feature = "rhino")]
#[test]
fn rhino_output_version_is_selected_explicitly() {
    let dir = tempdir().unwrap();
    let input = point_fixture(dir.path(), "version");
    for (index, spelling) in [
        "rhino:archive-60",
        "3dm:archive-60",
        "rhino:60",
        "3dm:60",
        "60",
        "50",
    ]
    .into_iter()
    .enumerate()
    {
        let output = dir.path().join(format!("point-{index}.3dm"));
        cadmpeg()
            .args([
                "convert",
                input.to_str().unwrap(),
                "-o",
                output.to_str().unwrap(),
                "--to",
                spelling,
            ])
            .assert()
            .success();
        assert_eq!(
            &fs::read(output).unwrap()[24..32],
            if spelling == "50" {
                b"      50"
            } else {
                b"      60"
            },
            "{spelling}"
        );
    }
}

#[cfg(feature = "step")]
#[test]
fn convert_writes_and_reports_check_errors_unless_rejected() {
    use predicates::prelude::PredicateBooleanExt;
    let dir = tempdir().unwrap();
    let invalid = invalid_cube();
    let face = invalid.geometry.faces[0].id.to_string();
    let input = fixture(dir.path(), "invalid.json", &invalid);
    cadmpeg()
        .args(["check", input.to_str().unwrap()])
        .assert()
        .code(1);

    let written = dir.path().join("written.step");
    let written_report = dir.path().join("written-report.json");
    cadmpeg()
        .args([
            "convert",
            input.to_str().unwrap(),
            "-f",
            "step",
            "-o",
            written.to_str().unwrap(),
            "--report",
            written_report.to_str().unwrap(),
        ])
        .assert()
        .code(0)
        .stderr(
            predicate::str::contains("check: FAILED")
                .and(predicate::str::contains("output writes")),
        );
    assert!(written.exists());
    let value: serde_json::Value = read_json(&written_report);
    assert!(value["refusal"].is_null(), "{value:#}");
    assert!(
        value["check_report"]["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| finding["severity"] == "error" && finding["entity"] == face.as_str()),
        "{value:#}"
    );

    let refused = dir.path().join("refused.step");
    let refused_report = dir.path().join("refused-report.json");
    cadmpeg()
        .args([
            "convert",
            input.to_str().unwrap(),
            "-f",
            "step",
            "-o",
            refused.to_str().unwrap(),
            "--report",
            refused_report.to_str().unwrap(),
            "--reject-errors",
        ])
        .assert()
        .code(1)
        .stderr(predicate::str::contains(
            "the write's strictness refuses export:record.invalid",
        ));
    assert!(!refused.exists());
    let value: serde_json::Value = read_json(&refused_report);
    assert_eq!(value["refusal"]["code"], "strict_export_rejected");
    assert_eq!(value["refusal"]["stage"], "export");
}

#[cfg(feature = "step")]
#[test]
fn output_cannot_replace_input_and_success_is_atomic() {
    let dir = tempdir().unwrap();
    let input = cube_fixture(dir.path(), "cube.json");
    let original = fs::read(&input).unwrap();
    assert_refused(
        &[
            "convert",
            input.to_str().unwrap(),
            "-f",
            "json",
            "-o",
            input.to_str().unwrap(),
        ],
        &["refusing to overwrite input"],
    );
    assert_eq!(fs::read(&input).unwrap(), original);

    let output = dir.path().join("inferred.step");
    cadmpeg()
        .args([
            "convert",
            input.to_str().unwrap(),
            "-o",
            output.to_str().unwrap(),
        ])
        .assert()
        .success();
    assert!(output.exists());
    assert!(!output.with_extension("tmp").exists());
}

#[test]
fn format_is_required_when_stdout_has_no_extension() {
    let dir = tempdir().unwrap();
    let input = cube_fixture(dir.path(), "cube.json");
    assert_refused(
        &["convert", input.to_str().unwrap()],
        &["cannot infer format from the output path; pass --to FORMAT"],
    );
}

#[cfg(feature = "step")]
#[test]
fn existing_output_requires_force() {
    let dir = tempdir().unwrap();
    let input = cube_fixture(dir.path(), "cube.cadir.json");
    let output = dir.path().join("cube.step");
    fs::write(&output, b"keep").unwrap();

    assert_refused(
        &[
            "convert",
            input.to_str().unwrap(),
            "-f",
            "step",
            "-o",
            output.to_str().unwrap(),
        ],
        &["pass --force to overwrite"],
    );
    assert_eq!(fs::read(&output).unwrap(), b"keep");

    cadmpeg()
        .args([
            "convert",
            input.to_str().unwrap(),
            "-f",
            "step",
            "-o",
            output.to_str().unwrap(),
            "--force",
        ])
        .assert()
        .success();
    assert!(fs::read(&output).unwrap().starts_with(b"ISO-10303-21"));
}

#[cfg(all(feature = "iges", feature = "step"))]
#[test]
fn existing_output_is_refused_before_decode() {
    use predicates::prelude::PredicateBooleanExt;
    let dir = tempdir().unwrap();
    let input = dir.path().join("malformed.igs");
    let output = dir.path().join("existing.step");
    fs::write(&input, b"not an IGES file").unwrap();
    fs::write(&output, b"keep").unwrap();

    cadmpeg()
        .args([
            "convert",
            input.to_str().unwrap(),
            "--input-format",
            "iges",
            "-o",
            output.to_str().unwrap(),
        ])
        .assert()
        .code(2)
        .stderr(
            predicate::str::contains("pass --force to overwrite")
                .and(predicate::str::contains("decode failed").not()),
        );
    assert_eq!(fs::read(output).unwrap(), b"keep");
}

#[cfg(feature = "step")]
#[test]
fn input_named_tmp_survives_convert_and_temp_names_do_not_collide() {
    let dir = tempdir().unwrap();
    let input = cube_fixture(dir.path(), "part.tmp");
    let original = fs::read(&input).unwrap();
    let cadir = dir.path().join("part.cadir.json");
    let step = dir.path().join("part.step");

    for (format, output) in [("cadir", &cadir), ("step", &step)] {
        cadmpeg()
            .args([
                "convert",
                input.to_str().unwrap(),
                "-f",
                format,
                "-o",
                output.to_str().unwrap(),
            ])
            .assert()
            .success();
    }

    assert_eq!(fs::read(&input).unwrap(), original);
    assert!(cadir.exists());
    assert!(step.exists());
    assert_eq!(
        fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp"))
            .count(),
        1
    );
}

/// A dump to standard output stages nothing in the temporary directory, so
/// a reader that closes the pipe early, which ends the process on SIGPIPE,
/// leaves no file behind.
#[cfg(unix)]
#[test]
fn a_dump_to_a_closed_pipe_leaves_no_temporary_file() {
    use std::process::{Command as ProcessCommand, Stdio};

    let dir = tempdir().unwrap();
    let temporary = tempdir().unwrap();
    let cube = cube_fixture(dir.path(), "cube.json");
    let mut child = ProcessCommand::new(assert_cmd::cargo::cargo_bin("cadmpeg"))
        .args(["dump", cube.to_str().unwrap()])
        .env("TMPDIR", temporary.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    child.wait().unwrap();
    let left: Vec<_> = std::fs::read_dir(temporary.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert!(left.is_empty(), "left in the temporary directory: {left:?}");
}

#[cfg(feature = "creo")]
#[test]
fn cadir_extension_is_inferred_and_decode_output_matches_stdout() {
    let dir = tempdir().unwrap();
    let cube = cube_fixture(dir.path(), "cube.json");
    let inferred = dir.path().join("part.cadir");
    cadmpeg()
        .args([
            "convert",
            cube.to_str().unwrap(),
            "-o",
            inferred.to_str().unwrap(),
        ])
        .assert()
        .success();
    json::from_slice::<serde_json::Value>(&fs::read(&inferred).unwrap()).unwrap();

    let native = geometryless_creo(dir.path(), "empty.prt");
    let stdout = cadmpeg()
        .args(["dump", native.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(stdout.status.success());
    assert!(String::from_utf8_lossy(&stdout.stderr)
        .contains("stdout cannot carry its decode-fidelity sidecar"));
    let output = dir.path().join("empty.cadir.json");
    cadmpeg()
        .args([
            "dump",
            native.to_str().unwrap(),
            "-o",
            output.to_str().unwrap(),
        ])
        .assert()
        .success();
    assert_eq!(stdout.stdout, fs::read(&output).unwrap());
    let sidecar_path = cadmpeg_ir::decode_sidecar_path(&output).unwrap();
    let sidecar = cadmpeg_ir::DecodeSidecar::read(
        &fs::read_to_string(&sidecar_path).expect("decode writes fidelity sidecar"),
    )
    .map(|(sidecar, _)| sidecar)
    .unwrap();
    assert!(sidecar.matches(&fs::read(&output).unwrap()));

    let neutral_sidecar = cadmpeg_ir::decode_sidecar_path(&inferred).unwrap();
    fs::write(&neutral_sidecar, "stale").unwrap();
    cadmpeg()
        .args([
            "convert",
            cube.to_str().unwrap(),
            "-o",
            inferred.to_str().unwrap(),
            "--force",
        ])
        .assert()
        .success();
    assert!(!neutral_sidecar.exists());
}

#[cfg(all(feature = "f3d", feature = "sldprt"))]
#[test]
fn a_write_to_another_format_names_the_solidworks_application_element() {
    let keywords: &[u8] = br#"<Keywords Name="Part"><Application Name="Simulation"><Keyword Name="Analysis type">Static</Keyword></Application><Feature id="1" Name="Sketch1" Type="ProfileFeature"/></Keywords>"#;
    let length = u16::try_from(keywords.len()).unwrap();
    let mut stored = vec![1];
    stored.extend(length.to_le_bytes());
    stored.extend((!length).to_le_bytes());
    stored.extend(keywords);
    let name = b"swXmlContents/KeyWords"
        .iter()
        .map(|byte| byte.rotate_left(4))
        .collect::<Vec<_>>();
    let mut source = 1_u32.to_le_bytes().to_vec();
    source.extend(4_u32.to_be_bytes());
    source.extend([0x14, 0x00, 0x06, 0x00, 0x08, 0x00]);
    for word in [
        0x42,
        crc32fast::hash(keywords),
        u32::try_from(stored.len()).unwrap(),
        u32::from(length),
        u32::try_from(name.len()).unwrap(),
    ] {
        source.extend(word.to_le_bytes());
    }
    source.extend(name);
    source.extend(stored);

    let dir = tempdir().unwrap();
    let input = dir.path().join("history.sldprt");
    let output = dir.path().join("history.f3d");
    let report = dir.path().join("history.report.json");
    fs::write(&input, source).unwrap();
    cadmpeg()
        .args([
            "convert",
            input.to_str().unwrap(),
            "-o",
            output.to_str().unwrap(),
            "--report",
            report.to_str().unwrap(),
        ])
        .assert()
        .success();
    let report: serde_json::Value = read_json(report);
    let named = report["decode_report"]["losses"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|loss| loss["code"]["value"]["code"] == "history.application-not-transferred")
        .map(|loss| loss["message"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(named.len(), 1, "{report}");
    assert!(
        named[0].contains(r#"Application element "Simulation""#)
            && named[0].contains("a write to another format omits it"),
        "{}",
        named[0]
    );
}

#[cfg(all(feature = "f3d", feature = "sldprt"))]
#[test]
fn fidelity_sidecar_replays_native_bytes_and_missing_sidecar_refuses_prewrite() {
    let dir = tempdir().unwrap();
    for format in ["f3d", "sldprt"] {
        let native = dir.path().join(format!("source.{format}"));
        if format == "sldprt" {
            fs::write(
                &native,
                include_bytes!("../../../cadmpeg-codec-sldprt/tests/golden/fixtures/authored_complete_planar.sldprt"),
            ).unwrap();
        } else {
            let cube = fixture(
                dir.path(),
                &format!("cube-{format}.cadir.json"),
                &unit_cube().expect("unit cube fixture is admitted"),
            );
            cadmpeg()
                .args([
                    "convert",
                    cube.to_str().unwrap(),
                    "-o",
                    native.to_str().unwrap(),
                ])
                .assert()
                .success();
        }

        let persisted = dir.path().join(format!("decoded-{format}.cadir.json"));
        cadmpeg()
            .args([
                "dump",
                native.to_str().unwrap(),
                "-o",
                persisted.to_str().unwrap(),
            ])
            .assert()
            .success();
        let sidecar = cadmpeg_ir::decode_sidecar_path(&persisted).unwrap();
        assert!(sidecar.exists());
        // The sidecar annotates no record of the arenas the document omits,
        // so the read document checks as the decode does.
        cadmpeg()
            .args(["check", persisted.to_str().unwrap()])
            .assert()
            .success();

        let replay = dir.path().join(format!("replay.{format}"));
        cadmpeg()
            .args([
                "convert",
                persisted.to_str().unwrap(),
                "-o",
                replay.to_str().unwrap(),
            ])
            .assert()
            .success();
        assert_eq!(fs::read(&native).unwrap(), fs::read(&replay).unwrap());

        fs::remove_file(sidecar).unwrap();
        let refused = dir.path().join(format!("refused.{format}"));
        let refused_command = cadmpeg()
            .args([
                "convert",
                persisted.to_str().unwrap(),
                "-o",
                refused.to_str().unwrap(),
                "--reject-lossy",
            ])
            .assert();
        // Without its sidecar, each document writes a lossy synthesis, which
        // `--reject-lossy` refuses before the write.
        refused_command
            .failure()
            .stderr(predicate::str::contains("the write's strictness refuses"));
        assert!(!refused.exists());
    }
}

#[test]
fn cadir_format_name_and_json_alias_both_work() {
    let dir = tempdir().unwrap();
    let input = cube_fixture(dir.path(), "cube.json");
    for format in ["cadir", "json"] {
        cadmpeg()
            .args(["convert", input.to_str().unwrap(), "-f", format])
            .assert()
            .success()
            .stdout(predicate::str::starts_with("{"));
    }
}

#[cfg(feature = "step")]
#[test]
fn explicit_format_warns_when_known_extension_disagrees() {
    let dir = tempdir().unwrap();
    let input = cube_fixture(dir.path(), "cube.json");
    let output = dir.path().join("cube.cadir.json");
    cadmpeg()
        .args([
            "convert",
            input.to_str().unwrap(),
            "-f",
            "step",
            "-o",
            output.to_str().unwrap(),
        ])
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "explicit format step disagrees with output extension format cadir",
        ));
}

#[cfg(all(feature = "rhino", feature = "sldprt", feature = "step"))]
#[test]
fn convert_refuses_binary_output_to_stdout() {
    let dir = tempdir().unwrap();
    let ir = unit_cube().expect("unit cube fixture is admitted");
    let model = fixture(dir.path(), "cube.cadir.json", &ir);
    let path = model.to_str().unwrap();

    assert_refused(
        &["convert", path, "--format", "sldprt"],
        &[
            "refusing to write binary sldprt",
            "--input-format sldprt",
            "--binary-stdout",
        ],
    );

    // With -o the write succeeds (Rhino is the binary writer that accepts a
    // source-less IR; the guard question is the destination, not the codec).
    let point = point_fixture(dir.path(), "guard");
    let out = dir.path().join("point.3dm");
    cadmpeg()
        .args([
            "convert",
            point.to_str().unwrap(),
            "--format",
            "rhino",
            "-o",
            out.to_str().unwrap(),
        ])
        .assert()
        .success();
    let written = fs::read(&out).unwrap();
    assert!(written.starts_with(b"3D Geometry File Format"));

    let streamed = cadmpeg()
        .args([
            "convert",
            point.to_str().unwrap(),
            "--format",
            "rhino",
            "--binary-stdout",
        ])
        .output()
        .unwrap();
    assert!(streamed.status.success());
    assert!(streamed.stdout.starts_with(b"3D Geometry File Format"));

    // Text formats to stdout stay untouched by the guard.
    cadmpeg()
        .args(["convert", path, "--format", "step"])
        .assert()
        .success()
        .stdout(predicate::str::starts_with("ISO-10303-21;"));
}

#[cfg(feature = "step")]
#[test]
fn from_and_to_aliases_match_input_format_and_format() {
    let dir = tempdir().unwrap();
    let ir = unit_cube().expect("unit cube fixture is admitted");
    let model = fixture(dir.path(), "cube.cadir.json", &ir);
    let path = model.to_str().unwrap();

    let long = cadmpeg()
        .args([
            "convert",
            path,
            "--input-format",
            "cadir",
            "--format",
            "step",
        ])
        .output()
        .unwrap();
    let aliased = cadmpeg()
        .args(["convert", path, "--from", "cadir", "--to", "step"])
        .output()
        .unwrap();
    assert!(long.status.success());
    assert!(aliased.status.success());
    assert_eq!(long.stdout, aliased.stdout);
}

/// `convert in.igs -o out.igs` on a file that is not the writer's newest
/// version keeps the bytes it was handed.
///
/// The command line builds no target for a same-format conversion, so the
/// encoder is asked to inherit, and the resolved dialect is the source's. Under
/// the old CLI-side default the file came back as 5.3 and the replay was
/// silently dropped, which is the round trip a user's own tool could no longer
/// open. The explicit target is still the escape, and it produces different
/// bytes, which is what proves the first conversion preserved rather than
/// happening to agree.
#[test]
#[cfg(feature = "iges")]
fn a_same_format_convert_replays_a_non_default_iges_version() {
    let dir = tempdir().unwrap();
    let input = point_fixture(dir.path(), "iges");
    let original = dir.path().join("v51.igs");
    cadmpeg()
        .args([
            "convert",
            input.to_str().unwrap(),
            "-o",
            original.to_str().unwrap(),
            "--to",
            "5.1",
        ])
        .assert()
        .success();
    let original_bytes = fs::read(&original).unwrap();

    let inherited = dir.path().join("inherited.igs");
    cadmpeg()
        .args([
            "convert",
            original.to_str().unwrap(),
            "-o",
            inherited.to_str().unwrap(),
        ])
        .assert()
        .success();
    assert_eq!(fs::read(&inherited).unwrap(), original_bytes);

    let upgraded = dir.path().join("upgraded.igs");
    cadmpeg()
        .args([
            "convert",
            original.to_str().unwrap(),
            "-o",
            upgraded.to_str().unwrap(),
            "--to",
            "5.3",
        ])
        .assert()
        .success();
    assert_ne!(fs::read(&upgraded).unwrap(), original_bytes);
}

#[test]
#[cfg(feature = "iges")]
fn newer_sidecar_report_keeps_source_replay_and_survives_rewrite() {
    let dir = tempdir().unwrap();
    let input = fixture(dir.path(), "cube.cadir.json", &unit_cube().unwrap());
    let native = dir.path().join("source.igs");
    cadmpeg()
        .args([
            "convert",
            input.to_str().unwrap(),
            "-o",
            native.to_str().unwrap(),
        ])
        .assert()
        .success();
    let document = dir.path().join("decoded.cadir.json");
    cadmpeg()
        .args([
            "dump",
            native.to_str().unwrap(),
            "-o",
            document.to_str().unwrap(),
        ])
        .assert()
        .success();
    let sidecar = cadmpeg_ir::decode_sidecar_path(&document).unwrap();
    let mut value: serde_json::Value = read_json(&sidecar);
    value["report"]["losses"] = cadmpeg_core::json!([{ "code": {"kind": "future_loss"}, "severity": "warning", "message": "future" }]);
    value["future"] = cadmpeg_core::json!(true);
    let report = value["report"].clone();
    fs::write(&sidecar, value.to_string()).unwrap();
    let replay = dir.path().join("replay.igs");
    cadmpeg()
        .args([
            "convert",
            document.to_str().unwrap(),
            "-o",
            replay.to_str().unwrap(),
        ])
        .assert()
        .success();
    assert_eq!(fs::read(native).unwrap(), fs::read(replay).unwrap());
    let rewritten = dir.path().join("rewritten.cadir.json");
    cadmpeg()
        .args([
            "dump",
            document.to_str().unwrap(),
            "-o",
            rewritten.to_str().unwrap(),
        ])
        .assert()
        .success();
    let rewritten_sidecar: serde_json::Value =
        json::from_slice(&fs::read(cadmpeg_ir::decode_sidecar_path(&rewritten).unwrap()).unwrap())
            .unwrap();
    assert_eq!(rewritten_sidecar["report"], report);
    assert!(rewritten_sidecar.get("future").is_none());
}

#[test]
fn unread_sidecar_fidelity_keeps_the_decode_report_on_rewrite() {
    let dir = tempdir().unwrap();
    let document = fixture(dir.path(), "document.cadir.json", &unit_cube().unwrap());
    let bytes = std::fs::read(&document).unwrap();
    let report = cadmpeg_ir::report::decode::DecodeReport::of_cadir_read(
        Vec::new(),
        cadmpeg_core::decode::DecodeDepth::Design,
    );
    let sidecar = cadmpeg_ir::DecodeSidecar::bind_sha256(
        cadmpeg_ir::hash::digest::Sha256Digest::digest(&bytes),
        report,
        cadmpeg_ir::SourceFidelity::new(cadmpeg_ir::hash::digest::Sha256Digest::digest(b"source")),
    );
    let mut wire = json::to_value(sidecar).unwrap();
    wire["fidelity"]["future"] = cadmpeg_core::json!(true);
    let report = wire["report"].clone();
    let sidecar_path = cadmpeg_ir::decode_sidecar_path(&document).unwrap();
    std::fs::write(&sidecar_path, wire.to_string()).unwrap();
    cadmpeg()
        .args(["query", "fidelity", sidecar_path.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("unread"));
    let rewritten = dir.path().join("rewritten.cadir.json");
    cadmpeg()
        .args([
            "dump",
            document.to_str().unwrap(),
            "-o",
            rewritten.to_str().unwrap(),
        ])
        .assert()
        .success()
        .stderr(predicate::str::contains("sidecar.fidelity-unread"));
    let saved: serde_json::Value = json::from_slice(
        &std::fs::read(cadmpeg_ir::decode_sidecar_path(&rewritten).unwrap()).unwrap(),
    )
    .unwrap();
    assert_eq!(saved["report"], report);
    assert!(saved["fidelity"].get("future").is_none());
    let rejected = dir.path().join("rejected.cadir.json");
    cadmpeg()
        .args([
            "convert",
            document.to_str().unwrap(),
            "-o",
            rejected.to_str().unwrap(),
            "--reject-lossy=decode",
            "--reject-lossy-floor=warning",
        ])
        .assert()
        .failure();
    assert!(!rejected.exists());
}

#[test]
#[cfg(feature = "iges")]
fn source_replay_does_not_report_cadir_read_stubs_as_carried() {
    let dir = tempdir().unwrap();
    let input = fixture(dir.path(), "cube.cadir.json", &unit_cube().unwrap());
    let source = dir.path().join("source.igs");
    cadmpeg()
        .args([
            "convert",
            input.to_str().unwrap(),
            "-o",
            source.to_str().unwrap(),
        ])
        .assert()
        .success();
    let document = dir.path().join("decoded.cadir.json");
    cadmpeg()
        .args([
            "dump",
            source.to_str().unwrap(),
            "-o",
            document.to_str().unwrap(),
        ])
        .assert()
        .success();
    let mut wire: serde_json::Value = read_json(&document);
    wire["geometry"]["points"]
        .as_array_mut()
        .unwrap()
        .push(cadmpeg_core::json!({"id": "test:model:point#future", "future_position": [1, 2, 3]}));
    let text = wire.to_string();
    fs::write(&document, &text).unwrap();
    let read =
        cadmpeg_ir::CadIr::read(text.as_bytes(), &cadmpeg_ir::ReadOptions::default()).unwrap();
    let (ir, _, _) = read.without_sidecar();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let ctx = cadmpeg_core::decode::DecodeContext::new(
        &arena,
        &policy,
        cadmpeg_core::decode::DecodeDepth::Design,
    );
    let digest = cadmpeg_ir::hash::content_digest(&ctx, &ir).unwrap();
    let sidecar = cadmpeg_ir::decode_sidecar_path(&document).unwrap();
    let mut metadata: serde_json::Value = read_json(&sidecar);
    metadata["ir_sha256"] = json::to_value(cadmpeg_ir::hash::digest::Sha256Digest::digest(
        text.as_bytes(),
    ))
    .unwrap();
    metadata["fidelity"]["content_digest"] = json::to_value(digest).unwrap();
    fs::write(&sidecar, metadata.to_string()).unwrap();
    let output = dir.path().join("replay.igs");
    let report = dir.path().join("report.json");
    cadmpeg()
        .args([
            "convert",
            document.to_str().unwrap(),
            "-o",
            output.to_str().unwrap(),
            "--report",
            report.to_str().unwrap(),
        ])
        .assert()
        .success();
    assert_eq!(fs::read(source).unwrap(), fs::read(output).unwrap());
    let report: serde_json::Value = read_json(report);
    assert_eq!(report["export"]["write_path"]["kind"], "verbatim_replay");
    for loss in report["export"]["losses"].as_array().unwrap() {
        if loss["code"]["value"]["code"] == "source.carried" {
            assert!(!loss["message"].as_str().unwrap().contains("cadir:record:"));
        }
    }
    let rewritten = dir.path().join("rewritten.cadir.json");
    let rewrite_report = dir.path().join("rewrite-report.json");
    cadmpeg()
        .args([
            "convert",
            document.to_str().unwrap(),
            "-o",
            rewritten.to_str().unwrap(),
            "--report",
            rewrite_report.to_str().unwrap(),
        ])
        .assert()
        .success();
    let report: serde_json::Value = read_json(rewrite_report);
    assert!(report["export"]["losses"]
        .as_array()
        .unwrap()
        .iter()
        .any(|loss| loss["code"]["value"]["code"] == "source.dropped"
            && loss["message"]
                .as_str()
                .unwrap()
                .contains("test:model:point#future")));
    let saved: serde_json::Value =
        json::from_slice(&fs::read(cadmpeg_ir::decode_sidecar_path(&rewritten).unwrap()).unwrap())
            .unwrap();
    assert!(!saved["fidelity"]["retained_records"]
        .as_object()
        .unwrap()
        .keys()
        .any(|id| id.starts_with("cadir:record:")));
}

#[test]
#[cfg(feature = "iges")]
fn a_same_format_synthesis_prints_why_the_patch_was_declined_once() {
    let dir = tempdir().unwrap();
    let input = point_fixture(dir.path(), "declined");
    let original = dir.path().join("v51.igs");
    cadmpeg()
        .args([
            "convert",
            input.to_str().unwrap(),
            "-o",
            original.to_str().unwrap(),
            "--to",
            "5.1",
        ])
        .assert()
        .success();
    let upgraded = dir.path().join("upgraded.igs");
    let report = dir.path().join("upgraded.report.json");
    let stderr = cadmpeg()
        .args([
            "convert",
            original.to_str().unwrap(),
            "-o",
            upgraded.to_str().unwrap(),
            "--to",
            "5.3",
            "--report",
            report.to_str().unwrap(),
        ])
        .assert()
        .success()
        .get_output()
        .stderr
        .clone();
    let stderr = String::from_utf8(stderr).unwrap();
    let report: serde_json::Value = read_json(report);
    let reason = report["export"]["synthesis_cause"]["reason"]
        .as_str()
        .unwrap_or_else(|| panic!("a patch-declined reason: {report}"));
    assert_eq!(stderr.matches(reason).count(), 1, "{stderr}");
}

/// A `--to` that names only a format states no dialect, so a same-format
/// conversion still inherits.
///
/// `--to` is the same flag as `-f`/`--format`, and `-f iges` has always said
/// which kind of file to write, not which dialect of it. Reading a bare format
/// as its catalog default would make `convert old.igs -o new.igs -f iges`
/// silently rewrite the version while the identical command without `-f`
/// preserved it — the defect the identity default exists to close, back
/// through the spelling most users reach for. Naming the dialect is still the
/// escape.
#[test]
#[cfg(feature = "iges")]
fn a_to_that_names_only_the_format_still_inherits() {
    let dir = tempdir().unwrap();
    let input = point_fixture(dir.path(), "bare");
    let original = dir.path().join("v51.igs");
    cadmpeg()
        .args([
            "convert",
            input.to_str().unwrap(),
            "-o",
            original.to_str().unwrap(),
            "--to",
            "iges:5.1-fixed-ascii",
        ])
        .assert()
        .success();
    let original_bytes = fs::read(&original).unwrap();

    for spelling in ["iges", "igs"] {
        let inherited = dir.path().join(format!("inherited-{spelling}.igs"));
        cadmpeg()
            .args([
                "convert",
                original.to_str().unwrap(),
                "-o",
                inherited.to_str().unwrap(),
                "--to",
                spelling,
            ])
            .assert()
            .success();
        assert_eq!(fs::read(&inherited).unwrap(), original_bytes, "{spelling}");
    }
}

/// A rewrite leaves the read's diagnostic text and stub out of its output.
#[test]
fn a_cadir_rewrite_omits_the_read_stub_and_its_retained_text() {
    let dir = tempdir().unwrap();
    let mut value = json::to_value(unit_cube().expect("unit cube fixture is admitted")).unwrap();
    let point = value["geometry"]["points"][0].as_object_mut().unwrap();
    point.remove("position");
    point.insert("future_position".into(), cadmpeg_core::json!([0, 0, 0]));
    let input = dir.path().join("given-up.cadir.json");
    std::fs::write(&input, value.to_string()).unwrap();
    let retained = |output: &std::path::Path| -> Vec<Vec<u8>> {
        let sidecar = cadmpeg_ir::DecodeSidecar::read(
            &std::fs::read_to_string(cadmpeg_ir::decode_sidecar_path(output).unwrap())
                .expect("the write keeps a sidecar"),
        )
        .map(|(sidecar, _)| sidecar)
        .unwrap();
        assert!(sidecar.matches(&std::fs::read(output).unwrap()));
        sidecar
            .fidelity
            .as_ref()
            .unwrap()
            .retained_records()
            .values()
            .filter_map(|record| record.data().map(<[u8]>::to_vec))
            .collect()
    };
    let write = |command: &str, from: &std::path::Path, name: &str| {
        let output = dir.path().join(name);
        cadmpeg()
            .args([
                command,
                from.to_str().unwrap(),
                "-o",
                output.to_str().unwrap(),
            ])
            .assert()
            .success();
        output
    };
    let converted = write("convert", &input, "converted.cadir.json");
    assert!(retained(&converted).is_empty());
    let dumped = write("dump", &input, "dumped.cadir.json");
    assert!(retained(&dumped).is_empty());
    let again = write("convert", &converted, "again.cadir.json");
    assert!(retained(&again).is_empty());
    std::fs::write(
        cadmpeg_ir::decode_sidecar_path(&input).unwrap(),
        "{\"edited\": true}",
    )
    .unwrap();
    let rewritten = write("convert", &input, "rewritten.cadir.json");
    let sidecar =
        std::fs::read_to_string(cadmpeg_ir::decode_sidecar_path(&rewritten).unwrap()).unwrap();
    assert!(!sidecar.contains("sidecar.stale"));
    let written: serde_json::Value = json::from_slice(&std::fs::read(converted).unwrap()).unwrap();
    assert!(written
        .pointer("/native/cadir/unknowns")
        .is_none_or(|value| value.as_array().is_some_and(Vec::is_empty)));
}

/// A USD layer is written the same with one worker thread as with several.
#[cfg(feature = "usd")]
#[test]
fn the_worker_count_does_not_change_a_written_usd_layer() {
    let dir = tempdir().unwrap();
    #[allow(unused_mut)]
    let mut inputs = vec![
        (
            "cylinder.usda",
            include_bytes!(
                "../../../cadmpeg-codec-usd/tests/golden/fixtures/brep_array_cylinder.usda"
            )
            .as_slice(),
        ),
        (
            "patch.usda",
            include_bytes!("../../../cadmpeg-codec-usd/tests/golden/fixtures/nurbs_patch.usda")
                .as_slice(),
        ),
    ];
    #[cfg(feature = "f3d")]
    inputs.push((
        "spline.f3d",
        include_bytes!("../../../cadmpeg-codec-f3d/tests/golden/fixtures/cyl_spline_surface.f3d")
            .as_slice(),
    ));
    for (name, bytes) in inputs {
        let input = dir.path().join(name);
        fs::write(&input, bytes).unwrap();
        for (target, extension) in [("usd:usda", "usda"), ("usd:usdc-0.8.0", "usdc")] {
            let written: Vec<Vec<u8>> = ["1", "8"]
                .into_iter()
                .map(|threads| {
                    let output = dir.path().join(format!("{name}.{threads}.{extension}"));
                    cadmpeg()
                        .env("CADMPEG_THREADS", threads)
                        .args([
                            "convert",
                            input.to_str().unwrap(),
                            "--to",
                            target,
                            "-o",
                            output.to_str().unwrap(),
                        ])
                        .assert()
                        .success();
                    fs::read(output).unwrap()
                })
                .collect();
            assert!(!written[0].is_empty(), "{name} {target}");
            assert!(written[0] == written[1], "{name} {target}");
        }
    }
}
