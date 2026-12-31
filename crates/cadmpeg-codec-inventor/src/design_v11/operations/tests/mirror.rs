// SPDX-License-Identifier: Apache-2.0

use super::*;

const PLANE: &str = "inventor:pmdc:plane#synthetic";

pub(super) fn plane() -> operation::MirrorPlane {
    operation::MirrorPlane {
        origin: point(1.0, 2.0, 3.0),
        normal: unit(0.0, 1.0, 0.0),
        record: PLANE.to_owned(),
        supplier: None,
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

#[test]
fn supplying_work_plane_emits_datum_pick_target() {
    let supplier: cadmpeg_ir::design::ids::FeatureId = "inventor:design:feature#work-plane"
        .try_into()
        .expect("feature id");
    let mut mirror_plane = plane();
    mirror_plane.supplier = Some(supplier.clone());
    let pattern = super::super::body::patterns::from_record(
        &[operation::Seed::Feature(
            "inventor:design:feature#base".try_into().expect("id"),
        )],
        &operation::PatternLaw::Mirror(mirror_plane),
    )
    .expect("mirror");
    let PatternLayout::Mirror(mirror) = pattern.layout else {
        panic!("mirror");
    };
    assert_eq!(
        mirror.plane.inputs,
        [
            cadmpeg_ir::design::construction::ConstructionInput::coincident(
                selections::selection(vec![cadmpeg_ir::design::selection::Picked::new(
                    cadmpeg_ir::design::selection::PickTarget::Datum {
                        feature: supplier,
                        part: None,
                    }
                )])
                .expect("selection")
            )
        ]
    );
}
