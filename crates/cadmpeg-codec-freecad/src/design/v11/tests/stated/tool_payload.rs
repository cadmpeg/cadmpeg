// SPDX-License-Identifier: Apache-2.0
//! The tool payload of a Body feature that makes a new body.

use super::*;

fn body_with_tool_payload(kind: &str, controls: &str, joined: bool) -> CadIr {
    use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
    use std::io::{Cursor, Read};

    let cube = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut bytes = Vec::new();
    crate::FcstdCodec
        .plan(EncodeInput::new(&cube, None))
        .unwrap()
        .write_to(&mut bytes)
        .unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut brep = Vec::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).unwrap();
        if entry.name().unwrap().ends_with(".brp") {
            entry.read_to_end(&mut brep).unwrap();
            break;
        }
    }
    assert!(!brep.is_empty());
    let shape = |name, file| {
        property(name, "PartShape", &format!("<Part file=\"{file}\"/>"))
            .replace("App::PropertyPartShape", "Part::PropertyPartShape")
    };
    let body = [
        link_list_property(
            "Group",
            if joined {
                &["Sketch", "Path", "Other", "Seed", "Solid"]
            } else {
                &["Sketch", "Path", "Other", "Solid"]
            },
        ),
        link("Tip", "Solid"),
        shape("Shape", "Shape.brp"),
    ]
    .concat();
    let solid = [
        controls.to_owned(),
        link("BaseFeature", if joined { "Seed" } else { "" }),
        shape("Shape", "Shape.brp"),
        shape("AddSubShape", "Tool.brp"),
    ]
    .concat();
    let seed = [box_sizes(), shape("Shape", "Shape.brp")].concat();
    let mut objects = vec![
        SKETCH,
        ("Path", "Sketcher::SketchObject", ""),
        ("Other", "Sketcher::SketchObject", ""),
        ("Body", "PartDesign::Body", body.as_str()),
        ("Solid", kind, solid.as_str()),
    ];
    if joined {
        objects.push(("Seed", "PartDesign::AdditiveBox", &seed));
    }
    let ir = document_with(&objects, &[("Shape.brp", &brep), ("Tool.brp", &brep)]);
    let entries = ir
        .native
        .namespace_any("fcstd")
        .unwrap()
        .arena_as::<crate::native::EntryRecord<'_>>("entries")
        .unwrap();
    let tool = entries
        .iter()
        .find(|entry| entry.name() == "Tool.brp")
        .unwrap();
    assert_eq!(tool.byte_len(), u64::try_from(brep.len()).unwrap());
    let findings = cadmpeg_ir::validate_neutral(&ir).unwrap().findings;
    assert!(findings.is_empty(), "{findings:#?}");
    ir
}

#[test]
fn a_new_body_helix_keeps_its_tool_payload_native() {
    let ir = body_with_tool_payload("PartDesign::AdditiveHelix", &helix(0, 10.0, ""), false);
    assert_eq!(
        operation(&ir, "Solid")["value"]["output"]["boolean"]["kind"],
        json!("new_body")
    );
    assert!(!ir.design.evaluations.iter().any(|evaluation| matches!(
        &evaluation.of, cadmpeg_ir::design::refs::Evaluated::Tool(id) if id == &feature(&ir, "Solid").id
    )));
}

#[test]
fn a_new_body_pipe_keeps_its_tool_payload_native() {
    let ir = body_with_tool_payload("PartDesign::AdditivePipe", &pipe(0), false);
    assert_eq!(
        operation(&ir, "Solid")["value"]["output"]["boolean"]["kind"],
        json!("new_body")
    );
    assert!(!ir.design.evaluations.iter().any(|evaluation| matches!(
        &evaluation.of, cadmpeg_ir::design::refs::Evaluated::Tool(id) if id == &feature(&ir, "Solid").id
    )));
}

#[test]
fn a_joined_helix_keeps_its_tool_evaluation() {
    let ir = body_with_tool_payload("PartDesign::AdditiveHelix", &helix(0, 10.0, ""), true);
    assert!(ir.design.evaluations.iter().any(|evaluation| matches!(
        &evaluation.of, cadmpeg_ir::design::refs::Evaluated::Tool(id) if id == &feature(&ir, "Solid").id
    )));
}
