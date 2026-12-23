// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::options::{Boolean, Targets};

use crate::body_records::DesignBody;
use crate::features::{feature_id, Kind, Listed};
use crate::test_support::{extent_document, Member2d, ProfileFrame, Slot, Slots};
use crate::SolidEdgeCodec;

#[test]
fn join_and_cut_targets_use_the_shared_input_body_proof() {
    for cut in [false, true] {
        let function = if cut {
            "JMCutoutFunction"
        } else {
            "JMProtrusionFunction"
        };
        let bytes = extent_document(
            function,
            &ProfileFrame {
                origin: [0.0; 3],
                normal: [0.0, 0.0, 1.0],
                x_axis: [1.0, 0.0, 0.0],
            },
            &[
                Member2d::Line([0.0, 0.0, 0.01, 0.0]),
                Member2d::Line([0.01, 0.0, 0.01, 0.01]),
                Member2d::Line([0.01, 0.01, 0.0, 0.01]),
                Member2d::Line([0.0, 0.01, 0.0, 0.0]),
            ],
            Slots {
                kind: Slot::Double(13.0),
                side: Slot::Double(1.0),
                third: Slot::Double(0.01),
                angle: Slot::Empty,
            },
        );
        let decoded = SolidEdgeCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap();
        let mut ir = decoded.ir().clone();
        let feature = &mut ir.design.features[0];
        feature.id = feature_id(1);
        let FeatureOperation::Extrude(op) = &mut feature.definition.operation else {
            panic!("expected extrusion");
        };
        op.output = crate::extents::output(cut);
        let listed = [
            Listed {
                object: 0,
                kind: Kind::Function(Some("JMProtrusionFunction".to_owned())),
                suppressed: Some(false),
            },
            Listed {
                object: 1,
                kind: Kind::Function(Some(function.to_owned())),
                suppressed: Some(false),
            },
        ];
        crate::body_targets::project(&listed, None, &mut ir, &mut Vec::new());
        let FeatureOperation::Extrude(op) = &ir.design.features[0].definition.operation else {
            panic!("expected extrusion");
        };
        assert!(matches!(
            op.output.boolean,
            Some(Boolean::Apply {
                targets: Some(Targets::All),
                ..
            })
        ));
    }
}

#[test]
fn the_sole_body_record_states_the_target_of_a_listed_cut_between_patterns() {
    let cut = feature_id(2);
    let bytes = extent_document(
        "JMCutoutFunction",
        &ProfileFrame {
            origin: [0.0; 3],
            normal: [0.0, 0.0, 1.0],
            x_axis: [1.0, 0.0, 0.0],
        },
        &[
            Member2d::Line([0.0, 0.0, 0.01, 0.0]),
            Member2d::Line([0.01, 0.0, 0.01, 0.01]),
            Member2d::Line([0.01, 0.01, 0.0, 0.01]),
            Member2d::Line([0.0, 0.01, 0.0, 0.0]),
        ],
        Slots {
            kind: Slot::Double(13.0),
            side: Slot::Double(1.0),
            third: Slot::Double(0.01),
            angle: Slot::Empty,
        },
    );
    let decoded = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let entry = |object, kind| Listed {
        object,
        kind,
        suppressed: Some(false),
    };
    let function = |name: &str| Kind::Function(Some(name.to_owned()));
    let listed = [
        entry(0, function("JMProtrusionFunction")),
        entry(1, Kind::Group),
        entry(2, function("JMCutoutFunction")),
        entry(3, Kind::Group),
    ];
    let record = |creator, features: &[u32]| DesignBody {
        creator,
        features: features.iter().copied().collect(),
    };
    let created_by = |name: &str| {
        let mut listed = listed.to_vec();
        listed[0] = entry(0, function(name));
        listed
    };
    let tab = created_by("JMBaseTabFunction");
    let second_tab = [&tab[..], &[entry(4, function("JMBaseTabFunction"))]].concat();
    for (record, listed, stated) in [
        (Some(record(0, &[0, 2])), listed.to_vec(), true),
        (Some(record(0, &[0, 2])), tab.clone(), true),
        (
            Some(record(0, &[0, 2])),
            created_by("JMBaseContourFlangeFunction"),
            true,
        ),
        (Some(record(1, &[0, 2])), tab, false),
        (Some(record(0, &[0, 2])), second_tab, false),
        (None, listed.to_vec(), false),
        (Some(record(0, &[0])), listed.to_vec(), false),
        (Some(record(1, &[0, 2])), listed.to_vec(), false),
        (
            Some(record(0, &[0, 2])),
            [
                &listed[..],
                &[entry(4, function("JMBodyStateToggleAssocFunction"))],
            ]
            .concat(),
            false,
        ),
    ] {
        let mut ir = decoded.ir().clone();
        let feature = &mut ir.design.features[0];
        feature.id = cut.clone();
        let FeatureOperation::Extrude(op) = &mut feature.definition.operation else {
            panic!("expected extrusion");
        };
        op.output = crate::extents::output(true);
        let mut losses = Vec::new();
        crate::body_targets::project(&listed, record.as_ref(), &mut ir, &mut losses);
        let FeatureOperation::Extrude(op) = &ir.design.features[0].definition.operation else {
            panic!("expected extrusion");
        };
        assert_eq!(
            matches!(
                op.output.boolean,
                Some(Boolean::Apply {
                    targets: Some(Targets::All),
                    ..
                })
            ),
            stated
        );
        assert_eq!(losses.len(), usize::from(stated));
    }
}

/// Which of the Boolean features take all bodies in an older document that
/// stores no body record, and the number of charged losses. Feature `n` of the
/// result has object `n` in `listed`.
fn unrecorded(listed: &[Listed]) -> (Vec<bool>, usize) {
    let bytes = extent_document(
        "JMCutoutFunction",
        &ProfileFrame {
            origin: [0.0; 3],
            normal: [0.0, 0.0, 1.0],
            x_axis: [1.0, 0.0, 0.0],
        },
        &[
            Member2d::Line([0.0, 0.0, 0.01, 0.0]),
            Member2d::Line([0.01, 0.0, 0.01, 0.01]),
            Member2d::Line([0.01, 0.01, 0.0, 0.01]),
            Member2d::Line([0.0, 0.01, 0.0, 0.0]),
        ],
        Slots {
            kind: Slot::Double(13.0),
            side: Slot::Double(1.0),
            third: Slot::Double(0.01),
            angle: Slot::Empty,
        },
    );
    let decoded = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let mut ir = decoded.ir().clone();
    let mut template = ir.design.features.remove(0);
    let FeatureOperation::Extrude(op) = &mut template.definition.operation else {
        panic!("expected extrusion");
    };
    op.output = crate::extents::output(true);
    ir.design.features = listed
        .iter()
        .map(|entry| {
            let mut feature = template.clone();
            feature.id = feature_id(entry.object);
            feature
        })
        .collect();
    let mut losses = Vec::new();
    crate::body_targets::unrecorded::project(listed, &mut ir, &mut losses);
    let all = ir
        .design
        .features
        .iter()
        .map(|feature| {
            let FeatureOperation::Extrude(op) = &feature.definition.operation else {
                panic!("expected extrusion");
            };
            matches!(
                op.output.boolean,
                Some(Boolean::Apply {
                    targets: Some(Targets::All),
                    ..
                })
            )
        })
        .collect();
    (all, losses.len())
}

#[test]
fn an_older_part_without_records_takes_its_one_body_by_assumption() {
    let entry = |object, name: &str| Listed {
        object,
        kind: Kind::Function(Some(name.to_owned())),
        suppressed: Some(false),
    };
    let mut listed = vec![
        entry(0, "JMBaseContourFlangeFunction"),
        entry(1, "JMCutoutFunction"),
        entry(2, "JMProtrusionFunction"),
        entry(3, "JMProtrusionFunction"),
        entry(4, "JMCutoutFunction"),
    ];
    assert_eq!(
        unrecorded(&listed),
        (vec![false, true, true, true, true], 1)
    );
    listed[3].suppressed = Some(true);
    assert_eq!(
        unrecorded(&listed),
        (vec![false, true, true, false, true], 1)
    );
    // The suppressed state of a feature does not read.
    listed[3].suppressed = None;
    assert_eq!(unrecorded(&listed), (vec![false; 5], 0));
    // A feature has an unread effect on bodies.
    listed[3] = entry(3, "JMBodyStateToggleAssocFunction");
    assert_eq!(unrecorded(&listed), (vec![false; 5], 0));
    // The first feature that can change a body creates none.
    listed[3] = entry(3, "JMProtrusionFunction");
    listed[0] = entry(0, "JMCutoutFunction");
    assert_eq!(unrecorded(&listed), (vec![false; 5], 0));
}
