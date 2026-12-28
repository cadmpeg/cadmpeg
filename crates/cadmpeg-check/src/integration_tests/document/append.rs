// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::document::Model;
use cadmpeg_ir::native::Native;

#[test]
fn actual_admission_rejects_duplicate_identity_without_changing_the_document() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let before = ir.clone();
    let geometry = Topology {
        points: vec![ir.geometry.points[0].clone()],
        ..Topology::default()
    };
    let result = ir.try_append(geometry, Model::default(), Native::default(), |combined| {
        let report = crate::validate::admit::admit(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            combined,
            crate::validate::admit::DRAFT_CORE,
        )
        .expect("admit the model");
        if report.is_ok() {
            Ok(Ok(()))
        } else {
            Ok(Err(report))
        }
    });
    assert!(result.unwrap().is_err());
    assert_eq!(ir, before);
}
