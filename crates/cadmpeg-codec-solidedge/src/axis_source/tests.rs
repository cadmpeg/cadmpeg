// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use std::f64::consts::FRAC_PI_2;

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::construction::{ConstructionInput, InputReference, Relation, Subject};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::ops::swept::Revolve;
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picked, Picks, PrincipalEntity};
use cadmpeg_ir::math::Vector3;

use super::AxisSource;
use crate::feature_list::sketch_id;
use crate::test_support::axis_source::{
    AxisDocument, AxisRecord, Extra, FIRST_MEMBER, FIRST_OBJECT, HELIX, REVOLVE,
};
use crate::test_support::{decode, design_errors, messages, Member2d, ProfileFrame, EXTENT_SET};

const EPS_VALUE: f64 = 1e-9;
const EPS_MM: f64 = 1e-6;
const UNREAD: &str = "feature.axis-source-unread";
const RELATIONS_UNREAD: &str = "sketch.relations-unread";
const OLDER_TAG: &str = "sketch.proxy-tag-assumed";

const UP: [f64; 3] = [0.0, 0.0, 1.0];
const DOWN: [f64; 3] = [0.0, 0.0, -1.0];
/// A sketch line on the model z axis, which runs up, in a sketch on [`XZ`].
const AXIS_LINE: [f64; 4] = [0.0, 0.001, 0.0, 0.013];

const XY: ProfileFrame = ProfileFrame {
    origin: [0.0, 0.0, 0.0],
    normal: [0.0, 0.0, 1.0],
    x_axis: [1.0, 0.0, 0.0],
};
/// The y axis of this frame is the model z axis.
const XZ: ProfileFrame = ProfileFrame {
    origin: [0.0, 0.0, 0.0],
    normal: [0.0, -1.0, 0.0],
    x_axis: [1.0, 0.0, 0.0],
};

/// A line 10 mm from the model z axis in a sketch on [`XZ`].
fn bar() -> Member2d {
    Member2d::Line([0.01, 0.0, 0.01, 0.02])
}

fn revolution(axis: AxisRecord, members: &[Member2d], objects: &[Extra]) -> DecodeResult {
    decode(
        AxisDocument {
            function: REVOLVE,
            frame: &XZ,
            members,
            axis,
            objects,
            selector: 13.0,
            older: false,
        }
        .bytes(),
    )
}

fn operation(result: &DecodeResult) -> &FeatureOperation {
    &result.ir().design.features[0].definition.operation
}

fn revolve_of(result: &DecodeResult) -> &Revolve {
    match operation(result) {
        FeatureOperation::Revolve(revolve) => revolve,
        other => panic!("expected a revolve, found {other:?}"),
    }
}

fn inputs(result: &DecodeResult) -> &[ConstructionInput] {
    match operation(result) {
        FeatureOperation::Revolve(revolve) => &revolve.axis.as_ref().unwrap().inputs,
        FeatureOperation::HelicalSweep(sweep) => &sweep.helix.placement.inputs,
        other => panic!("expected a revolve or a helix, found {other:?}"),
    }
}

/// The one pick of an input that puts `subject` on it, and whether the input is
/// reversed.
fn pick(input: &ConstructionInput, subject: Subject) -> (&Picked, bool) {
    let role = input.role.as_ref().unwrap();
    assert_eq!(role.subject, subject);
    assert_eq!(role.relation, Relation::Coincident);
    let Some(InputReference::Picks(selection)) = &input.reference else {
        panic!("expected picks, found {:?}", input.reference);
    };
    assert_eq!(selection.at, Anchor::Input);
    let Picks::Named(picks) = &selection.picks else {
        panic!("expected named picks, found {:?}", selection.picks);
    };
    let [picked] = picks.as_slice() else {
        panic!("expected one pick, found {picks:?}");
    };
    assert_ne!(input.reversed, Some(false));
    (picked, input.reversed == Some(true))
}

fn only_input(result: &DecodeResult) -> &ConstructionInput {
    let [input] = inputs(result) else {
        panic!("expected one input, found {:?}", inputs(result));
    };
    input
}

/// The ends in millimetres of the sketch line `id`.
fn ends(result: &DecodeResult, id: &SketchEntityId) -> [f64; 4] {
    let entities = &result.ir().design.sketch_entities;
    let entity = entities.iter().find(|entity| &entity.id == id).unwrap();
    let Some(PlanarCurve::Line { start, end }) = entity.definition.solved_curve() else {
        panic!("expected a line, found {:?}", entity.definition);
    };
    let (start, end) = (start.get(), end.get());
    [start.u, start.v, end.u, end.v]
}

fn assert_follows_line(result: &DecodeResult, subject: Subject, reversed: bool, line: [f64; 4]) {
    let (picked, against) = pick(only_input(result), subject);
    let PickTarget::SketchEntity(id) = &picked.target else {
        panic!("expected a sketch entity, found {:?}", picked.target);
    };
    for (found, metres) in ends(result, id).into_iter().zip(line) {
        assert!((found - metres * 1000.0).abs() <= EPS_VALUE);
    }
    assert_eq!(against, reversed);
}

/// The stored axis is `direction` through the origin, and the turn carries the
/// profile against the profile normal.
fn assert_axis_and_turn(result: &DecodeResult, direction: [f64; 3]) {
    let revolve = revolve_of(result);
    let axis = revolve
        .axis
        .as_ref()
        .and_then(|axis| axis.resolved.as_ref())
        .unwrap();
    let off = Vector3::from(axis.direction) - Vector3::from(direction);
    assert!(off.norm() <= EPS_VALUE);
    let origin = axis.origin.get();
    assert!(Vector3::new(origin.x, origin.y, origin.z).norm() <= EPS_VALUE);
    let Some(Span::Between { end, .. }) = &revolve.span else {
        panic!("expected a one-sided span, found {:?}", revolve.span);
    };
    let Limit::Amount(Dimension::Literal(angle)) = &**end else {
        panic!("expected a literal angle, found {end:?}");
    };
    let expected = if direction[2] > 0.0 {
        -FRAC_PI_2
    } else {
        FRAC_PI_2
    };
    assert!((angle.get() - expected).abs() <= EPS_VALUE);
}

fn assert_unread_source(result: &DecodeResult) {
    assert!(inputs(result).is_empty());
    assert_eq!(messages(result, UNREAD).len(), 1);
    assert_axis_and_turn(result, UP);
    assert_eq!(design_errors(result), Vec::<String>::new());
}

fn assert_read_source(result: &DecodeResult) {
    assert_eq!(messages(result, UNREAD).len(), 0);
    assert_eq!(messages(result, RELATIONS_UNREAD).len(), 0);
    assert_eq!(design_errors(result), Vec::<String>::new());
}

#[test]
fn a_record_names_its_source_at_both_block_starts() {
    for (len, start) in [(560, 244), (660, 253), (680, 253)] {
        let record = AxisRecord {
            len,
            blocks: vec![(start, 0x1234)],
            ..AxisRecord::naming(0, UP)
        };
        assert_eq!(
            AxisSource::of_record(&record.bytes()),
            AxisSource::Object(0x1234)
        );
    }
}

#[test]
fn a_short_record_names_no_source() {
    for len in [183, 187, 203] {
        let record = AxisRecord {
            len,
            blocks: Vec::new(),
            ..AxisRecord::naming(0, UP)
        };
        assert_eq!(AxisSource::of_record(&record.bytes()), AxisSource::Unnamed);
    }
}

#[test]
fn a_block_that_is_cut_off_repeated_or_changed_does_not_read() {
    let bytes = AxisRecord::naming(200, UP).bytes();
    let unread = |bytes: &[u8]| matches!(AxisSource::of_record(bytes), AxisSource::Unread(_));
    assert!(!unread(&bytes[..244 + 48]));
    assert!(unread(&bytes[..244 + 47]));
    for changed in [16, 20, 28, 44] {
        let mut bytes = bytes.clone();
        bytes[244 + changed] ^= 1;
        assert!(unread(&bytes), "byte {changed}");
    }
    let twice = AxisRecord {
        blocks: vec![(244, 200), (400, 200)],
        ..AxisRecord::naming(0, UP)
    };
    assert!(unread(&twice.bytes()));
}

#[test]
fn a_revolve_axis_follows_its_sketch_line_in_both_directions() {
    let [u0, v0, u1, v1] = AXIS_LINE;
    let back = [u1, v1, u0, v0];
    for (len, start) in [(560, 244), (670, 253)] {
        for (direction, line, reversed) in [
            (UP, AXIS_LINE, false),
            (DOWN, AXIS_LINE, true),
            (UP, back, true),
            (DOWN, back, false),
        ] {
            let axis = AxisRecord {
                len,
                blocks: vec![(start, FIRST_MEMBER + 1)],
                ..AxisRecord::naming(0, direction)
            };
            let result = revolution(axis, &[bar(), Member2d::Line(line)], &[]);
            assert_follows_line(&result, Subject::Whole, reversed, line);
            assert_axis_and_turn(&result, direction);
            assert_read_source(&result);
        }
    }
}

#[test]
fn older_class_names_give_the_same_input() {
    let document = |source| AxisDocument {
        function: REVOLVE,
        frame: &XZ,
        members: &[],
        axis: AxisRecord::naming(source, DOWN),
        objects: &[],
        selector: 13.0,
        older: true,
    };
    let members = [bar(), Member2d::Line(AXIS_LINE)];
    let line = AxisDocument {
        members: &members,
        ..document(FIRST_MEMBER + 1)
    };
    let result = decode(line.bytes());
    assert_follows_line(&result, Subject::Whole, true, AXIS_LINE);
    assert_read_source(&result);

    let members = [bar(), Member2d::Shared(FIRST_OBJECT)];
    let objects = [Extra::EdgeProxy {
        line: AXIS_LINE,
        lines: 1,
    }];
    let edge = AxisDocument {
        members: &members,
        objects: &objects,
        ..document(FIRST_OBJECT)
    };
    let result = decode(edge.bytes());
    let (picked, reversed) = pick(only_input(&result), Subject::Whole);
    assert_eq!(picked.target, PickTarget::Native { within: None });
    assert!(reversed);
    assert_read_source(&result);
}

#[test]
fn a_line_that_is_not_on_the_stored_axis_is_no_input() {
    for line in [
        // Parallel to the axis.
        [0.002, 0.0, 0.002, 0.01],
        // Through a point of the axis.
        [0.0, 0.0, 0.002, 0.01],
        // Square to the axis.
        [0.0, 0.0, 0.01, 0.0],
    ] {
        let axis = AxisRecord::naming(FIRST_MEMBER + 1, UP);
        let result = revolution(axis, &[bar(), Member2d::Line(line)], &[]);
        assert_unread_source(&result);
    }
}

#[test]
fn a_short_axis_keeps_its_value_and_charges_nothing() {
    let axis = AxisRecord {
        len: 187,
        blocks: Vec::new(),
        ..AxisRecord::naming(0, UP)
    };
    let result = revolution(axis, &[bar(), Member2d::Line(AXIS_LINE)], &[]);
    assert!(inputs(&result).is_empty());
    assert_axis_and_turn(&result, UP);
    assert_read_source(&result);
}

#[test]
fn a_source_that_is_no_line_of_the_sketch_is_no_input() {
    let named = |source| AxisRecord::naming(source, UP);
    for (axis, objects) in [
        // No object.
        (named(0), vec![]),
        (named(FIRST_OBJECT), vec![]),
        // Another class.
        (named(FIRST_OBJECT), vec![Extra::Circle([0.0, 0.0, 0.004])]),
        // A line that the sketch does not list.
        (named(FIRST_OBJECT), vec![Extra::Line(AXIS_LINE)]),
        // Two source blocks.
        (
            AxisRecord {
                blocks: vec![(244, FIRST_MEMBER + 1), (400, FIRST_MEMBER + 1)],
                ..named(0)
            },
            vec![],
        ),
    ] {
        let result = revolution(axis, &[bar(), Member2d::Line(AXIS_LINE)], &objects);
        assert_unread_source(&result);
    }
}

#[test]
fn a_plane_through_the_sketch_origin_gives_the_sketch_axis() {
    let own_axis = PickTarget::SketchFrame {
        sketch: sketch_id(EXTENT_SET + 1),
        entity: PrincipalEntity::YAxis,
    };
    // The source slots of a proxy with the tag of an older save are not known,
    // so its plane does not resolve and the pick is native.
    for (last, target, older) in [
        (0x00, own_axis, 0),
        (0x01, PickTarget::Native { within: None }, 1),
    ] {
        for (direction, against) in [(UP, false), (DOWN, true)] {
            let axis = AxisRecord::naming(FIRST_OBJECT, direction);
            let result = revolution(
                axis,
                &[bar(), Member2d::Shared(FIRST_OBJECT)],
                &[
                    Extra::PlaneProxy {
                        line: AXIS_LINE,
                        plane: FIRST_OBJECT + 1,
                        last,
                    },
                    Extra::Plane([0.0; 3], [1.0, 0.0, 0.0]),
                ],
            );
            let (picked, reversed) = pick(only_input(&result), Subject::Whole);
            assert_eq!(picked.target, target);
            assert_eq!(reversed, against);
            assert_axis_and_turn(&result, direction);
            assert_read_source(&result);
            assert_eq!(messages(&result, OLDER_TAG).len(), older);
        }
    }
}

#[test]
fn a_plane_beside_the_sketch_origin_gives_the_line_of_two_planes() {
    // The model z axis is at u = -5 mm in this sketch.
    let frame = ProfileFrame {
        origin: [0.005, 0.0, 0.0],
        ..XZ
    };
    let line = [-0.005, 0.0, -0.005, 0.02];
    let document = AxisDocument {
        function: REVOLVE,
        frame: &frame,
        members: &[bar(), Member2d::Shared(FIRST_OBJECT)],
        axis: AxisRecord::naming(FIRST_OBJECT, UP),
        objects: &[
            Extra::PlaneProxy {
                line,
                plane: FIRST_OBJECT + 1,
                last: 0x00,
            },
            Extra::Plane([0.0; 3], [1.0, 0.0, 0.0]),
        ],
        selector: 13.0,
        older: false,
    };
    let result = decode(document.bytes());
    let targets: Vec<_> = inputs(&result)
        .iter()
        .map(|input| pick(input, Subject::Whole))
        .map(|(picked, reversed)| (picked.target.clone(), reversed))
        .collect();
    assert_eq!(
        targets,
        [
            (
                PickTarget::Principal {
                    entity: PrincipalEntity::YzPlane,
                    container: None,
                },
                false,
            ),
            (
                PickTarget::SketchFrame {
                    sketch: sketch_id(EXTENT_SET + 1),
                    entity: PrincipalEntity::XyPlane,
                },
                false,
            ),
        ]
    );
    assert_axis_and_turn(&result, UP);
    assert_read_source(&result);
}

#[test]
fn a_plane_or_a_sketch_axis_that_misses_the_stored_axis_is_no_input() {
    // The proxy line is on the stored axis. The plane of the proxy is 5 um from
    // it in the first case. In the second case the sketch origin is 0.5 um from
    // the plane, and thus the y axis of the sketch is 0.5 um from the axis.
    for (origin, offset, at) in [(0.005, 5e-6, -0.004_995), (5e-7, 0.0, -5e-7)] {
        let frame = ProfileFrame {
            origin: [origin, 0.0, 0.0],
            ..XZ
        };
        let document = AxisDocument {
            function: REVOLVE,
            frame: &frame,
            members: &[bar(), Member2d::Shared(FIRST_OBJECT)],
            axis: AxisRecord {
                point: [offset, 0.0, 0.0],
                ..AxisRecord::naming(FIRST_OBJECT, UP)
            },
            objects: &[
                Extra::PlaneProxy {
                    line: [at, 0.0, at, 0.02],
                    plane: FIRST_OBJECT + 1,
                    last: 0x00,
                },
                Extra::Plane([0.0; 3], [1.0, 0.0, 0.0]),
            ],
            selector: 13.0,
            older: false,
        };
        let result = decode(document.bytes());
        assert!(inputs(&result).is_empty());
        assert!(revolve_of(&result)
            .axis
            .as_ref()
            .is_some_and(|axis| axis.resolved.is_some()));
        assert_eq!(messages(&result, UNREAD).len(), 1);
        assert_eq!(design_errors(&result), Vec::<String>::new());
    }
}

#[test]
fn a_model_edge_keeps_its_line_as_witness() {
    for (direction, against) in [(UP, false), (DOWN, true)] {
        let result = revolution(
            AxisRecord::naming(FIRST_OBJECT, direction),
            &[bar(), Member2d::Shared(FIRST_OBJECT)],
            &[Extra::EdgeProxy {
                line: AXIS_LINE,
                lines: 1,
            }],
        );
        let (picked, reversed) = pick(only_input(&result), Subject::Whole);
        assert_eq!(picked.target, PickTarget::Native { within: None });
        let ends = picked.witness.as_ref().unwrap().endpoints.unwrap();
        for (end, height) in ends.into_iter().zip([1.0, 13.0]) {
            let end = end.get();
            assert!(Vector3::new(end.x, end.y, end.z - height).norm() <= EPS_MM);
        }
        assert_eq!(reversed, against);
        assert_axis_and_turn(&result, direction);
        assert_read_source(&result);
    }
}

#[test]
fn a_proxy_source_without_one_line_on_the_axis_is_no_input() {
    for extra in [
        Extra::EdgeProxy {
            line: AXIS_LINE,
            lines: 0,
        },
        Extra::EdgeProxy {
            line: AXIS_LINE,
            lines: 2,
        },
        Extra::EdgeProxy {
            line: [0.002, 0.0, 0.002, 0.01],
            lines: 1,
        },
    ] {
        let result = revolution(
            AxisRecord::naming(FIRST_OBJECT, UP),
            &[bar(), Member2d::Shared(FIRST_OBJECT)],
            &[extra],
        );
        assert_unread_source(&result);
        assert_eq!(messages(&result, RELATIONS_UNREAD).len(), 0);
    }
}

#[test]
fn a_listed_proxy_that_no_read_axis_names_stays_unread() {
    let edge = Extra::EdgeProxy {
        line: AXIS_LINE,
        lines: 1,
    };
    // The axis names the first of two listed proxies.
    let members = [
        bar(),
        Member2d::Shared(FIRST_OBJECT),
        Member2d::Shared(FIRST_OBJECT + 1),
    ];
    let axis = AxisRecord::naming(FIRST_OBJECT, UP);
    let result = revolution(axis.clone(), &members, &[edge, edge]);
    assert_eq!(inputs(&result).len(), 1);
    assert_eq!(messages(&result, RELATIONS_UNREAD).len(), 1);

    // The extent kind 99 is of no revolve, so the step does not read.
    let document = AxisDocument {
        function: REVOLVE,
        frame: &XZ,
        members: &members[..2],
        axis,
        objects: &[edge],
        selector: 99.0,
        older: false,
    };
    let result = decode(document.bytes());
    assert!(!matches!(operation(&result), FeatureOperation::Revolve(_)));
    assert_eq!(messages(&result, UNREAD).len(), 0);
    assert_eq!(messages(&result, RELATIONS_UNREAD).len(), 1);
}

#[test]
fn a_helix_axis_follows_its_source_from_both_ends() {
    let along_y = [0.0, 1.0, 0.0];
    let against_y = [0.0, -1.0, 0.0];
    let line = [0.0, 0.0, 0.0, 0.02];
    let section = Member2d::Circle([0.01, 0.0, 0.001]);
    // A helix from the end 30 runs against the stored direction.
    for (selector, direction, reversed) in [
        (29.0, along_y, false),
        (29.0, against_y, true),
        (30.0, along_y, true),
        (30.0, against_y, false),
    ] {
        let document = AxisDocument {
            function: HELIX,
            frame: &XY,
            members: &[section, Member2d::Line(line)],
            axis: AxisRecord::naming(FIRST_MEMBER + 1, direction),
            objects: &[],
            selector,
            older: false,
        };
        let result = decode(document.bytes());
        assert_follows_line(&result, Subject::ZAxis, reversed, line);
        let FeatureOperation::HelicalSweep(sweep) = operation(&result) else {
            panic!("expected a helical sweep, found {:?}", operation(&result));
        };
        let frame = sweep.helix.placement.resolved.as_ref().unwrap();
        let advance = Vector3::from(frame.z_axis);
        assert!((advance.y - if reversed { -1.0 } else { 1.0 }).abs() <= EPS_VALUE);
        assert_read_source(&result);

        let document = AxisDocument {
            members: &[section, Member2d::Shared(FIRST_OBJECT)],
            axis: AxisRecord::naming(FIRST_OBJECT, direction),
            objects: &[Extra::EdgeProxy { line, lines: 1 }],
            ..document
        };
        let result = decode(document.bytes());
        let (picked, against) = pick(only_input(&result), Subject::ZAxis);
        assert_eq!(picked.target, PickTarget::Native { within: None });
        assert_eq!(against, reversed);
        assert_read_source(&result);
    }
}
