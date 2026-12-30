// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::options::{Boolean, Targets};

use crate::body_records::DesignBody;
use crate::feature_list::{feature_id, Kind, Listed};
use crate::test_support::{decode, extent_document, Member2d, ProfileFrame, Slot, Slots};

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
        let decoded = crate::test_support::decode(bytes);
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
        crate::body_targets::project(
            &listed,
            None,
            &crate::body_records::BodyRecords::default(),
            true,
            &mut ir,
            &mut Vec::new(),
        );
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
    let decoded = decode(bytes);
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
        body: Some(1),
        creator: Some(creator),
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
        crate::body_targets::project(
            &listed,
            record.as_ref(),
            &crate::body_records::BodyRecords::default(),
            true,
            &mut ir,
            &mut losses,
        );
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
    let decoded = decode(bytes);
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
    listed[3].suppressed = None;
    assert_eq!(unrecorded(&listed), (vec![false; 5], 0));
    listed[3] = entry(3, "JMBodyStateToggleAssocFunction");
    assert_eq!(unrecorded(&listed), (vec![false; 5], 0));
    listed[3] = entry(3, "JMProtrusionFunction");
    listed[0] = entry(0, "JMCutoutFunction");
    assert_eq!(unrecorded(&listed), (vec![false; 5], 0));
}

#[test]
fn part_copy_targets_follow_the_final_body_count_and_the_creator_record() {
    use crate::loss::SolidEdgeLossCode;
    use crate::test_support::{dressup_document, Dress, HoleProps};

    let cut = decode(extent_document(
        "JMCutoutFunction",
        &ProfileFrame {
            origin: [0.0; 3],
            normal: [0.0, 0.0, 1.0],
            x_axis: [1.0, 0.0, 0.0],
        },
        &crate::test_support::square(),
        Slots {
            kind: Slot::Double(13.0),
            side: Slot::Double(1.0),
            third: Slot::Double(0.01),
            angle: Slot::Empty,
        },
    ));
    let hole = decode(dressup_document(
        "JMHoleFunction",
        Some((
            &ProfileFrame {
                origin: [0.0; 3],
                normal: [0.0, 0.0, 1.0],
                x_axis: [1.0, 0.0, 0.0],
            },
            &[Member2d::Hole([0.0; 2])],
        )),
        &[
            (
                96,
                Dress::Props(HoleProps {
                    kind: 0,
                    diameter: 0.005,
                    head_diameter: 0.0,
                    head_depth: 0.0,
                    sink_degrees: 0.0,
                    depth: 0.01,
                    thread_depth: 0.0,
                    thread: None,
                    tap_drill: None,
                }),
            ),
            (208, Dress::Value(Slot::Double(13.0))),
            (236, Dress::Value(Slot::Double(1.0))),
        ],
    ));
    assert!(matches!(
        hole.ir().design.features[0].definition.operation,
        FeatureOperation::Hole(_)
    ));
    let copy = "JMPartCopyFunction";
    let cut_name = "JMCutoutFunction";
    let join = "JMProtrusionFunction";
    let hole_name = "JMHoleFunction";
    for (names, suppressed, creator, expected, assumed) in [
        (
            [copy, cut_name, cut_name, hole_name],
            None,
            None,
            [false, true, true, true],
            false,
        ),
        (
            [copy, cut_name, join, hole_name],
            None,
            None,
            [false, false, false, true],
            false,
        ),
        (
            [copy, cut_name, join, hole_name],
            None,
            Some(0),
            [false, true, true, true],
            true,
        ),
        (
            [copy, cut_name, join, hole_name],
            None,
            Some(1),
            [false, false, false, true],
            false,
        ),
        (
            [copy, cut_name, copy, hole_name],
            None,
            Some(0),
            [false, false, false, true],
            false,
        ),
        (
            [copy, cut_name, copy, hole_name],
            Some(2),
            Some(0),
            [false, true, false, true],
            false,
        ),
        (
            [copy, cut_name, cut_name, hole_name],
            Some(0),
            Some(0),
            [false; 4],
            false,
        ),
    ] {
        let listed: Vec<_> = names
            .iter()
            .enumerate()
            .map(|(i, name)| Listed {
                object: u32::try_from(i).unwrap(),
                kind: Kind::Function(Some((*name).to_owned())),
                suppressed: Some(suppressed == Some(i)),
            })
            .collect();
        let record = creator.map(|creator| DesignBody {
            body: None,
            creator: Some(creator),
            features: (0..4).collect(),
        });
        let mut ir = cut.ir().clone();
        ir.design.features = listed
            .iter()
            .zip(names)
            .map(|(entry, name)| {
                let template = if name == hole_name {
                    &hole.ir().design.features[0]
                } else {
                    &cut.ir().design.features[0]
                };
                let mut feature = template.clone();
                feature.id = feature_id(entry.object);
                if name == copy {
                    feature.definition.operation = FeatureOperation::native(
                        cadmpeg_ir::design::names::CodecName::new(
                            &cadmpeg_ir::codec_id!("solidedge"),
                            "copy",
                        )
                        .unwrap(),
                    );
                } else if let Some(output) = feature.definition.operation.solid_output_mut() {
                    output.boolean = crate::extents::output(name == cut_name).boolean;
                }
                feature
            })
            .collect();
        let mut losses = Vec::new();
        crate::body_targets::project(
            &listed,
            record.as_ref(),
            &crate::body_records::BodyRecords::default(),
            true,
            &mut ir,
            &mut losses,
        );
        let all: Vec<_> =
            ir.design
                .features
                .iter()
                .map(|feature| {
                    let targets =
                        match &feature.definition.operation {
                            FeatureOperation::Hole(op) => op.targets.as_ref(),
                            operation => operation.solid_output().and_then(|output| match &output
                                .boolean
                            {
                                Some(Boolean::Apply { targets, .. }) => targets.as_ref(),
                                _ => None,
                            }),
                        };
                    matches!(targets, Some(Targets::All))
                })
                .collect();
        assert_eq!(all, expected, "{names:?} {creator:?} {suppressed:?}");
        assert_eq!(
            losses
                .iter()
                .any(|loss| loss.code
                    == SolidEdgeLossCode::FeatureBooleanTargetAssumed.note("").code),
            assumed
        );
    }
}

mod cutouts;
