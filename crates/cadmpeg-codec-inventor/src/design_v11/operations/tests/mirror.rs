// SPDX-License-Identifier: Apache-2.0

use super::*;

const PLANE: &str = "inventor:pmdc:plane#synthetic";

/// A mirror of features states its plane as a mirror of bodies does.
#[test]
fn mirrored_features_keep_the_plane_record() {
    let FeatureOperation::Pattern(value) = admit(&operation::Operation::Pattern {
        seeds: vec![operation::Seed::Feature(feature_id(
            "inventor:design:feature#seed",
        ))],
        law: operation::PatternLaw::Mirror(plane()),
    }) else {
        panic!("pattern");
    };
    assert_plane(&value.layout);
}

pub(super) fn plane() -> operation::MirrorPlane {
    operation::MirrorPlane {
        origin: point(1.0, 2.0, 3.0),
        normal: unit(0.0, 1.0, 0.0),
        record: PLANE.to_owned(),
    }
}

pub(super) fn assert_plane(layout: &PatternLayout) {
    let PatternLayout::Mirror(mirror) = layout else {
        panic!("mirror");
    };
    let resolved = mirror.plane.resolved.as_ref().expect("plane");
    assert_eq!(resolved.origin, point(1.0, 2.0, 3.0));
    assert_eq!(resolved.normal, unit(0.0, 1.0, 0.0));
    let record = selections::named(PLANE, None).expect("plane record");
    assert_eq!(
        mirror.plane.inputs,
        [
            cadmpeg_ir::design::construction::ConstructionInput::coincident(
                selections::selection(vec![record]).expect("selection")
            )
        ]
    );
}
