// SPDX-License-Identifier: Apache-2.0

use std::env;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
use cadmpeg_core::json;
#[cfg(feature = "f3d")]
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::construction::{
    ConstructionInput, InputReference, InputRole, Relation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{Operand, Planar, SketchPlane, SketchRelation};
use cadmpeg_ir::design::selection::{PickTarget, PrincipalEntity};
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_test_support::design;

pub(super) fn pad() -> cadmpeg_ir::CadIr {
    let mut ir = design::cube();
    design::push_sketch(
        &mut ir,
        "Sketch",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]),
    );
    let SketchPlane::Placed(plane) = &mut ir.design.sketches[0].plane else {
        panic!("placed XY sketch")
    };
    plane.inputs = vec![ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation: Relation::Coincident,
        }),
        reference: Some(InputReference::Picks(design::picked(
            PickTarget::Principal {
                entity: PrincipalEntity::XyPlane,
                container: None,
            },
        ))),
        value: None,
        reversed: None,
    }];
    design::push_constraint(
        &mut ir,
        "Sketch",
        "Horizontal",
        SketchRelation::<Planar>::Horizontal {
            a: Operand::Entity(design::entity_id("Sketch-0")),
            b: None,
        },
    );
    design::push_constraint(
        &mut ir,
        "Sketch",
        "Vertical",
        SketchRelation::<Planar>::Vertical {
            a: Operand::Entity(design::entity_id("Sketch-1")),
            b: None,
        },
    );
    design::push_extrusion(
        &mut ir,
        "Pad",
        "Sketch",
        cadmpeg_ir::design::options::Boolean::NewBody,
        10.0,
    );
    let depth: Dimension<Length> = design::push_length(&mut ir, "Pad", "Depth", 10.0);
    let Some(Span::Between { end, .. }) = &mut design::extrude(&mut ir, "Pad").span else {
        panic!("blind extrusion span")
    };
    **end = Limit::Amount(depth);
    ir.source = None;
    ir
}

#[cfg(feature = "f3d")]
fn fixture() -> Vec<u8> {
    let ir = pad();
    let mut bytes = Vec::new();
    cadmpeg_codec_f3d::F3dCodec
        .plan(EncodeInput::new(&ir, None))
        .expect("encode parametric F3D fixture")
        .write_to(&mut bytes)
        .expect("write parametric F3D fixture");
    bytes
}

fn freecad_cli_path() -> Option<PathBuf> {
    if let Some(value) = env::var_os("FREECAD_CLI") {
        let path = PathBuf::from(&value);
        if value.is_empty() || path.to_string_lossy().eq_ignore_ascii_case("disabled") {
            return None;
        }
        assert!(path.is_file(), "FREECAD_CLI path does not exist: {path:?}");
        return Some(path);
    }

    if let Some(path) = env::var_os("PATH") {
        if let Some(candidate) = env::split_paths(&path)
            .map(|directory| directory.join("freecadcmd"))
            .find(|candidate| candidate.is_file())
        {
            return Some(candidate);
        }
    }
    env::var_os("HOME")
        .map(PathBuf::from)
        .map(|home| home.join(".local/bin/freecadcmd"))
        .filter(|candidate| candidate.is_file())
}

fn assert_features(ir: &cadmpeg_ir::document::CadIr) {
    let pad = ir
        .design
        .features
        .iter()
        .find_map(|feature| match &feature.definition.operation {
            FeatureOperation::Extrude(sweep) => Some(sweep),
            _ => None,
        })
        .expect("typed extrusion");
    assert!(ir
        .design
        .features
        .iter()
        .any(|feature| matches!(feature.definition.operation, FeatureOperation::Sketch(_))));
    let Some(Span::Between { end, .. }) = &pad.span else {
        panic!("blind length")
    };
    let Limit::Amount(Dimension::Parameter(id)) = end.as_ref() else {
        panic!("live parameter")
    };
    assert!(ir.design.parameters.iter().any(|p| p.id == *id));
    assert!(ir
        .design
        .sketch_constraints
        .iter()
        .any(|c| matches!(c.relation, SketchRelation::Horizontal { .. })));
    assert!(ir
        .design
        .sketch_constraints
        .iter()
        .any(|c| matches!(c.relation, SketchRelation::Vertical { .. })));
}

#[cfg(feature = "f3d")]
#[test]
fn f3d_parametric_extrusion_converts_to_freecad() {
    let f3d = fixture();
    let decoded = cadmpeg_codec_f3d::F3dCodec
        .decode(
            &mut Cursor::new(f3d),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .expect("decode parametric F3D fixture");
    let source = decoded.ir();
    assert_eq!(source.geometry.bodies.len(), 1);
    assert_features(source);
    let mut defining_points = source
        .design
        .sketch_entities
        .iter()
        .filter(|e| !e.roles.is_empty())
        .peekable();
    assert!(defining_points.peek().is_some());
    assert!(defining_points.all(|e| e.native_options.is_empty()));

    let mut fcstd = Vec::new();
    let export = cadmpeg_codec_freecad::FcstdCodec
        .plan(EncodeInput::new(source, None).with_target(TargetRequest::Explicit("fcstd:schema-4")))
        .expect("plan parametric FreeCAD export")
        .write_to(&mut fcstd)
        .expect("write parametric FreeCAD export");
    assert!(matches!(
        export.write_path(),
        cadmpeg_ir::report::export::WritePath::Synthesized { .. }
    ));

    assert!(export.losses.iter().any(|note| {
        note.code.namespace() == "fcstd"
            && note.code.local_code() == "writer.plane-assumed"
            && note.message.contains(source.design.sketches[0].id.as_str())
    }));

    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("f3d.FCStd");
    fs::write(&output, fcstd).expect("write temporary FCStd archive");
    verify_pad(&output);
}

pub(super) fn verify_pad(output: &Path) {
    let fcstd = fs::read(output).unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(&fcstd)).unwrap();
    for index in 0..archive.len() {
        let file = archive.by_index(index).unwrap();
        let name = file.name().unwrap().to_ascii_lowercase();
        assert!(
            ![".brp", ".brep", ".bin"]
                .iter()
                .any(|ext| name.ends_with(ext)),
            "{name}"
        );
    }
    let redecoded = cadmpeg_codec_freecad::FcstdCodec
        .decode(
            &mut Cursor::new(&fcstd),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .expect("decode synthesized FreeCAD document");
    let arena = DecodeArena::new();
    let (context, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("native validation context");
    let findings = cadmpeg_codec_freecad::FcstdCodec
        .validate_native(&context, redecoded.ir(), Some(redecoded.source_fidelity()))
        .expect("native validation");
    assert!(findings.is_empty(), "{findings:#?}");
    assert_features(redecoded.ir());
    assert!(redecoded.ir().geometry.bodies.is_empty());
    assert_eq!(redecoded.ir().design.spreadsheets.len(), 1);

    let Some(cli) = freecad_cli_path() else {
        eprintln!("FreeCAD unavailable; checked only the decoded history");
        return;
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let expectations_path = output.with_extension("json");
    let expectations = json!({
        "shapes": {
            "Body": {
                "solids": 1,
                "faces": 6,
                "volume": 1000.0,
                "bounds": [0.0, 0.0, 0.0, 10.0, 10.0, 10.0],
                "center_of_mass": [5.0, 5.0, 5.0]
            }
        },
        "dependencies": {
            "Pad": ["Sketch", "Parameters"]
        },
        "edit": {
            "sheet": "Parameters",
            "alias": "p_1",
            "before": "=10 mm",
            "value": "=20 mm",
            "after": {
                "shapes": {
                    "Body": {
                        "solids": 1,
                        "faces": 6,
                        "volume": 2000.0,
                        "bounds": [0.0, 0.0, 0.0, 10.0, 10.0, 20.0],
                        "center_of_mass": [5.0, 5.0, 10.0]
                    }
                },
                "dependencies": {
                    "Pad": ["Sketch", "Parameters"]
                }
            },
            "dependent_object": "Pad",
            "dependent_property": "Length",
            "dependent_expression": "Parameters.p_1"
        }
    });
    fs::write(
        &expectations_path,
        serde_json::to_vec_pretty(&expectations).expect("serialize expectations"),
    )
    .expect("write FreeCAD expectations");
    let status = Command::new("python3")
        .arg(root.join("scripts/verify-freecad-parametric.py"))
        .arg("--cli")
        .arg(cli)
        .arg("--input")
        .arg(output)
        .arg("--expectations")
        .arg(&expectations_path)
        .status()
        .expect("run FreeCAD parametric verifier");
    assert!(status.success(), "FreeCAD parametric verifier failed");
}
