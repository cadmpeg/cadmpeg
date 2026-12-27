// SPDX-License-Identifier: Apache-2.0
//! A face with no carrier marks its shell.

use crate::test_support::test_archive::decode_shape;

#[test]
fn a_face_without_surface_or_mesh_marks_its_shell() {
    let brep = |second: &str| {
        format!(
            "CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 0
Curves 5
1 0 0 0 1 0 0
1 1 0 0 -0.7071067811865476 0.7071067811865476 0
1 0 1 0 0 -1 0
1 1 0 0 0 1 0
1 1 1 0 -1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 1
1 0 0 0 0 0 1 1 0 0 0 1 0
Triangulations 0
TShapes 15
Ve 0.001 0 0 0 0 0 1001000 *
Ve 0.001 1 0 0 0 0 1001000 *
Ve 0.001 0 1 0 0 0 1001000 *
Ve 0.001 1 1 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 0 1001000 +15 0 -14 0 *
Ed 0.001 1 1 0 1 2 0 0 1.4142135623730951 0 1001000 +14 0 -13 0 *
Ed 0.001 1 1 0 1 3 0 0 1 0 1001000 +13 0 -15 0 *
Ed 0.001 1 1 0 1 4 0 0 1 0 1001000 +14 0 -12 0 *
Ed 0.001 1 1 0 1 5 0 0 1 0 1001000 +12 0 -13 0 *
Wi 1001000 +11 0 +10 0 +9 0 *
Wi 1001000 +8 0 +7 0 -10 0 *
Fa 0 0.001 1 0 1001000 +6 0 *
Fa 0 0.001 {second} 0 1001000 +5 0 *
Fa 0 0.001 0 0 1001000 *
Sh 1001000 +4 0 +3 0 +2 0 *
+1 0 *"
        )
    };
    let code = crate::loss::FreecadLossCode::TopologyFaceSurfaceUnstated
        .note("")
        .code;
    for (second, faces, marks, lost) in [
        (
            "0",
            1,
            vec![true, true],
            vec!["face shape 13 ", "face shape 14 "],
        ),
        ("1", 2, vec![false, true], vec!["face shape 14 "]),
    ] {
        let result = decode_shape(brep(second).as_bytes()).expect("the shape keeps its faces");
        let geometry = &result.ir().geometry;
        assert_eq!(geometry.faces.len(), faces, "{second}");
        let marked: Vec<_> = geometry
            .shells
            .iter()
            .map(|shell| shell.unstated == Some(cadmpeg_ir::topology::Unstated::Members))
            .collect();
        assert_eq!(marked, marks, "{second}");
        let losses: Vec<_> = result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == code)
            .collect();
        assert_eq!(losses.len(), lost.len(), "{losses:?}");
        for (loss, shape) in losses.iter().zip(lost) {
            assert!(loss.message.contains(shape), "{losses:?}");
        }
        let errors: Vec<_> = cadmpeg_check::validate::validate_neutral(result.ir())
            .expect("validate the neutral model")
            .findings
            .into_iter()
            .filter(|finding| finding.severity == cadmpeg_ir::report::Severity::Error)
            .filter(|finding| finding.check != cadmpeg_ir::report::check::Check::Identity)
            .collect();
        assert!(errors.is_empty(), "{errors:#?}");
    }
}

#[test]
fn a_shell_of_which_no_face_has_a_carrier_leaves_the_other_shells() {
    for beside in ["2", "4"] {
        let brep = format!(
            "CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 0
Curves 3
1 0 0 0 1 0 0
1 1 0 0 -0.7071067811865476 0.7071067811865476 0
1 0 1 0 0 -1 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 1
1 0 0 0 0 0 1 1 0 0 0 1 0
Triangulations 0
TShapes 12
Ve 0.001 0 0 0 0 0 1001000 *
Ve 0.001 1 0 0 0 0 1001000 *
Ve 0.001 0 1 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 0 1001000 +12 0 -11 0 *
Ed 0.001 1 1 0 1 2 0 0 1.4142135623730951 0 1001000 +11 0 -10 0 *
Ed 0.001 1 1 0 1 3 0 0 1 0 1001000 +10 0 -12 0 *
Wi 1001000 +9 0 +8 0 +7 0 *
Fa 0 0.001 1 0 1001000 +6 0 *
Fa 0 0.001 0 0 1001000 *
Sh 1001000 +5 0 *
Sh 1001000 +4 0 *
Co 1001000 +3 0 +{beside} 0 *
+1 0 *"
        );
        let result = decode_shape(brep.as_bytes()).expect("the shape keeps its good shell");
        let geometry = &result.ir().geometry;
        assert_eq!(geometry.faces.len(), 1, "{beside}");
        let unstated: Vec<_> = geometry.shells.iter().map(|shell| shell.unstated).collect();
        assert_eq!(
            unstated,
            [None, Some(cadmpeg_ir::topology::Unstated::Members)],
            "{beside}"
        );
        let code = crate::loss::FreecadLossCode::TopologyFaceSurfaceUnstated
            .note("")
            .code;
        let charged = result.report().losses.iter();
        assert_eq!(charged.filter(|loss| loss.code == code).count(), 1);
    }
}
