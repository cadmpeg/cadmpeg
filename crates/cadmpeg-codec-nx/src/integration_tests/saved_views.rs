// SPDX-License-Identifier: Apache-2.0
//! End-to-end contract for the named views of a part.

use std::collections::BTreeSet;

use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::views::{SavedView, ViewProjection};
use cadmpeg_test_support::losses::charged_kind;

use crate::loss::NxLossCode;
use crate::test_support::{assert_valid_ir, decode_prt};

const CTC_03: &[u8] =
    include_bytes!("../../../../corpus/nist-pmi/nx/nist_ctc_03_asme1_nx1980_rc.prt");
const ASSEMBLY: &[u8] =
    include_bytes!("../../../../corpus/nist-pmi/nx/NIST mtc crada assembly.prt");

const STANDARD: [&str; 8] = [
    "Back",
    "Bottom",
    "Front",
    "Isometric",
    "Left",
    "Right",
    "Top",
    "Trimetric",
];

fn names(views: &[SavedView]) -> BTreeSet<&str> {
    let names = views.iter().map(|view| view.name.as_deref().unwrap());
    names.collect()
}

fn home(views: &[SavedView]) -> Vec<&str> {
    let home = views.iter().filter(|view| view.home);
    home.filter_map(|view| view.name.as_deref()).collect()
}

/// The direction from the target to the eye.
fn toward_viewer(view: &SavedView) -> Vector3 {
    let camera = view.camera.as_ref().unwrap();
    let (eye, target) = (camera.eye.get(), camera.target.get());
    let sight = Vector3::new(eye.x - target.x, eye.y - target.y, eye.z - target.z);
    sight.scale(1.0 / sight.norm())
}

#[test]
fn each_view_picture_of_a_part_has_a_view() {
    let result = decode_prt(CTC_03.to_vec());
    let ir = result.ir();
    assert_valid_ir(ir);
    let pictures = ir.model.assets.iter().filter_map(|asset| {
        let name = asset.name.as_ref()?.as_str();
        let name = name.strip_prefix("model-view-")?;
        name.strip_suffix(".jpg")
    });
    let views = names(&ir.model.saved_views);
    assert_eq!(views, pictures.collect());
    assert_eq!(views, STANDARD.into_iter().chain(["MBD_0"]).collect());
    assert_eq!(home(&ir.model.saved_views), ["MBD_0"]);
    let losses = &result.report().losses;
    assert!(charged_kind(losses, &NxLossCode::ViewNotTransferred.kind()).is_empty());
    assert!(charged_kind(losses, &NxLossCode::ViewLengthUnitAssumed.kind()).is_empty());
    for assumed in [
        NxLossCode::ViewProjectionAssumed,
        NxLossCode::ViewSectionAbsentAssumed,
    ] {
        assert_eq!(charged_kind(losses, &assumed.kind()).len(), 1);
    }
}

#[test]
fn each_view_of_a_part_shows_its_whole_body() {
    let result = decode_prt(CTC_03.to_vec());
    let ir = result.ir();
    assert!(!ir.geometry.points.is_empty());
    for view in &ir.model.saved_views {
        let camera = view.camera.as_ref().unwrap();
        let ViewProjection::Orthographic { height } = camera.projection else {
            panic!("a parallel projection");
        };
        let target = camera.target.get();
        for point in &ir.geometry.points {
            let at = point.position().get();
            let from = Vector3::new(at.x - target.x, at.y - target.y, at.z - target.z);
            let above = from.dot(Vector3::from(camera.up));
            assert!(above.abs() <= height.get() / 2.0, "{:?}", view.name);
        }
    }
}

#[test]
fn the_standard_views_look_along_the_axes_of_the_part() {
    let result = decode_prt(ASSEMBLY.to_vec());
    let views = &result.ir().model.saved_views;
    assert_eq!(
        names(views),
        STANDARD.into_iter().chain(["Section #1"]).collect()
    );
    assert_eq!(home(views), ["Trimetric"]);
    let losses = &result.report().losses;
    let section = NxLossCode::ViewSectionNotTransferred.kind();
    assert_eq!(charged_kind(losses, &section).len(), 1);
    for (name, viewer, up) in [
        ("Top", [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
        ("Bottom", [0.0, 0.0, -1.0], [0.0, -1.0, 0.0]),
        ("Front", [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]),
        ("Back", [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        ("Right", [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        ("Left", [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
    ] {
        let view = views.iter().find(|view| view.name.as_deref() == Some(name));
        let view = view.unwrap();
        let stated = Vector3::from(view.camera.as_ref().unwrap().up);
        for (stated, expected) in [(toward_viewer(view), viewer), (stated, up)] {
            assert!(stated.dot(expected.into()) > 1.0 - 1e-9, "{name}");
        }
    }
}
