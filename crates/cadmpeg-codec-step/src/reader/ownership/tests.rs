// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::SourceGeometryRole;

use crate::test_support::exchange::decode_source;

#[test]
fn failed_face_keeps_source_supports_without_exporting_them_as_roots() {
    let source = include_str!("../../../tests/fixtures/ap214_sheet.p21");
    let source = source
        .lines()
        .filter(|line| !(50..=57).any(|id| line.starts_with(&format!("#{id}="))))
        .collect::<Vec<_>>()
        .join("\n")
        .replace("#7,#57,", "#7,#16,");
    let changed = source.replace("ADVANCED_FACE('',(#26)", "ADVANCED_FACE('',()");
    assert_ne!(changed, source);
    let decoded = decode_source(changed);
    assert!(decoded.ir().geometry.faces.is_empty());
    assert_eq!(decoded.ir().geometry.surfaces.len(), 1);
    for source in decoded
        .ir()
        .geometry
        .surfaces
        .iter()
        .filter_map(|s| s.source_object.as_ref())
        .chain(
            decoded
                .ir()
                .geometry
                .curves
                .iter()
                .filter_map(|c| c.source_object.as_ref()),
        )
        .chain(
            decoded
                .ir()
                .geometry
                .points
                .iter()
                .filter_map(|p| p.source_object.as_ref()),
        )
    {
        assert_eq!(source.geometry_role, Some(SourceGeometryRole::Support));
    }
    let mut output = Vec::new();
    let report = crate::export::write_step(
        decoded.ir(),
        &mut output,
        crate::StepSchema::Ap242Edition3,
        &crate::StepWriteOptions::default(),
    )
    .unwrap();
    assert!(!std::str::from_utf8(&output)
        .unwrap()
        .contains("GEOMETRIC_SET("));
    assert!(!std::str::from_utf8(&output)
        .unwrap()
        .contains("GEOMETRIC_CURVE_SET("));
    assert!(report
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::StepLossCode::GeometryCarrierNotWritten.kind()));
}

#[test]
fn an_explicit_source_geometry_root_remains_independent_of_a_failed_face() {
    let source = include_str!("../../../tests/fixtures/ap214_sheet.p21");
    let changed = source
        .replace("ADVANCED_FACE('',(#26)", "ADVANCED_FACE('',()")
        .replace(
            "ENDSEC;\nEND-ISO",
            "#90=GEOMETRIC_SET('',(#28));\nENDSEC;\nEND-ISO",
        );
    assert!(changed.contains("#90="));
    let decoded = decode_source(changed);
    assert!(decoded.ir().geometry.faces.is_empty());
    assert_eq!(
        decoded.ir().geometry.surfaces[0]
            .source_object
            .as_ref()
            .unwrap()
            .geometry_role,
        Some(SourceGeometryRole::Independent)
    );
    let mut output = Vec::new();
    crate::export::write_step(
        decoded.ir(),
        &mut output,
        crate::StepSchema::Ap242Edition3,
        &crate::StepWriteOptions::default(),
    )
    .unwrap();
    assert!(std::str::from_utf8(&output)
        .unwrap()
        .contains("GEOMETRIC_SET("));
}

#[test]
fn free_curve_in_a_geometric_set_gets_independent_role() {
    let decoded = crate::test_support::exchange::decode_inline(
        "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
         #2=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\n\
         #3=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2)) REPRESENTATION_CONTEXT('model','3D'));\n\
         #4=CARTESIAN_POINT('',(0.,0.,0.));\n\
         #5=DIRECTION('',(1.,0.,0.));\n\
         #6=VECTOR('',#5,1.);\n\
         #7=LINE('free',#4,#6);\n\
         #8=GEOMETRIC_SET('set',(#7));\n\
         #9=SHAPE_REPRESENTATION('shape',(#8),#3);",
    );
    let curve = decoded
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id.as_str() == "step:data:curve#7")
        .expect("free curve");
    assert_eq!(
        curve.source_object.as_ref().and_then(|s| s.geometry_role),
        Some(SourceGeometryRole::Independent)
    );
}
