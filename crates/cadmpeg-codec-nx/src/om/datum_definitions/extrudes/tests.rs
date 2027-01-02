// SPDX-License-Identifier: Apache-2.0
//! The operands of extrudes in made-up sections.

use super::{extrude_operands, DirectionSource, ExtrudeGap, ExtrudeOperands, ThinOffsets};
use crate::om::datum_definitions::{
    DatumGap, DatumSections, DatumTarget, ModelSection, ModelSections,
};
use crate::om::edge_picks::FaceName;
use crate::om::model_objects::{
    ExpressionObjectTable, ExtLinkTable, ModelObjectTable, OmSectionSpan,
};
use crate::om::operation_record::OperationPayload;
use crate::test_support::test_datums::{link_rows, object_section, with_classes};

const HISTORY_CLASSES: [(&str, Option<usize>); 21] = [
    ("UGS::FEATURE_PARMS", None),
    ("UGS::MSWP_extrude_parms", Some(0)),
    ("UGS::LIMITS_NON_SYMMETRIC", None),
    ("UGS::LIMITS_SYMMETRIC", None),
    ("UGS::SNAP_TO", None),
    ("UGS::SNAP_TO_distance", Some(4)),
    ("UGS::SNAP_TO_selected", Some(4)),
    ("UGS::SNAP_TO_thru", Some(4)),
    ("UGS::SNAP_TO_thru_all", Some(7)),
    ("UGS::SNAP_TO_thru_next", Some(7)),
    ("UGS::THICKEN", None),
    ("UGS::TAPER", None),
    ("UGS::TAPER_SIMPLE_FROM_EDGE", Some(11)),
    ("UGS::EXTRUDE", None),
    ("UGS::CM_object", None),
    ("UGS::CM_reference", Some(14)),
    ("UGS::FACE_REFERENCE", Some(15)),
    ("UGS::TAPER_other", Some(11)),
    ("UGS::Unknown", None),
    ("UGS::ModlUtils::BooleanComponent", None),
    ("UGS::ModlUtils::CurvyToPSMOptionData", None),
];
const PARAMETERS: u8 = 2;
const TWO_LIMITS: u8 = 3;
const SYMMETRIC: u8 = 4;
const DISTANCE: u8 = 6;
const SELECTED: u8 = 7;
const ALL: u8 = 9;
const NEXT: u8 = 10;
const THICKEN: u8 = 11;
const TAPER: u8 = 13;
const LABELS: u8 = 14;
const OTHER_TAPER: u8 = 18;
const UNKNOWN: u8 = 19;
const BOOLEAN: u8 = 20;
const OPTIONS: u8 = 21;

const MODEL_CLASSES: [(&str, Option<usize>); 9] = [
    ("UGS::OM::VersionedObject", None),
    ("UGS::RM_entity", Some(0)),
    ("UGS::RM_displayable_entity", Some(1)),
    ("UGS::SO", Some(2)),
    ("UGS::DIRR", Some(3)),
    ("UGS::SO_parms", None),
    ("UGS::DIRR_plane_parms", Some(5)),
    ("UGS::DIRR_line_parms", Some(5)),
    ("UGS::System::NativeVersioningService", None),
];
const ON_PLANE: u8 = 7;
const ALONG_LINE: u8 = 8;
const VERSION: u8 = 9;

const UNREAD_CLASSES: [&str; 2] = ["UGS::Unknown", "UGS::System::NativeVersioningService"];

// The operations, each in the object of the same place.
const SKETCH: usize = 0;
const BODY: usize = 1;
const EXTRUDE: usize = 2;
/// The name records of a face.
const FACE_NAME: usize = 3;
const SECOND_NAME: usize = 4;
/// The body that the Boolean changes.
const TARGET: usize = 5;

// The objects of the `model` section. Each row of the history names the one of
// the same number.
const SKETCH_OBJECT: usize = 0;
const FACE: usize = 1;
const DIRECTION: usize = 2;
const OTHER: usize = 3;
const MODEL_OBJECTS: usize = 4;
/// The rows that name the expressions `p0` to `p3`.
const EXPRESSIONS: [u8; 4] = [4, 5, 6, 7];

fn to(own: usize, target: usize) -> u8 {
    u8::try_from(0x40 + target - own).expect("a near object")
}

/// The object of a direction with the held `rule`.
fn direction(rule: &[u8]) -> Vec<u8> {
    let head = [
        0x01, 0x01, 0xff, 0x00, 0x80, 0xd9, 0x01, 0x03, 0x01, 0xc0, 0x45, 0x00, 0x00, 0x03, 0x01,
        0x00, 0x01,
    ];
    [&head[..], &[0x00, 0x00, 0x01, 0x00, 0x00, 0x00], rule].concat()
}

/// A rule of `class` that names `target`. `version` stands in the field of the
/// version object.
fn rule(class: u8, version: &[u8], target: usize, against: u8) -> Vec<u8> {
    let front = [class, 0x00, 0xff];
    let behind = [0x00, 0x01, 0x01, 0x01, 0x01, to(DIRECTION, target), against];
    [&front, version, &behind].concat()
}

fn on(target: usize, against: u8) -> Vec<u8> {
    direction(&rule(ON_PLANE, &[0x00], target, against))
}

fn face_name(own: usize, number: u8) -> Vec<u8> {
    let head = [0xff, 0xff, 0x00, number + 1, to(own, BODY), 0x08];
    let row = [0xf0, u8::try_from(FACE).expect("a row")];
    [&head[..], &row, &[0x09, 0x09, 0x93, 0x8c]].concat()
}

/// A limit of `class`, `start` for the one at the start.
fn limit(class: u8, kinds: [u8; 3], start: bool, own: &[u8]) -> Vec<u8> {
    let [first, second, option] = kinds;
    let head = [class, first, second, option, u8::from(start)];
    [&head, own].concat()
}

fn distance(expression: usize, start: bool) -> Vec<u8> {
    let own = [0xf0, EXPRESSIONS[expression], 0x01];
    limit(DISTANCE, [0x01, 0x01, 0x00], start, &own)
}

fn all(start: bool) -> Vec<u8> {
    limit(ALL, [0x01, 0x01, 0x00], start, &[0xff, to(EXTRUDE, TARGET)])
}

fn next() -> Vec<u8> {
    let own = [0xff, to(EXTRUDE, TARGET)];
    limit(NEXT, [0x01, 0x0a, 0x00], false, &own)
}

fn until(option: u8, offset: &[u8], start: bool) -> Vec<u8> {
    let own = [&[0x00], offset, &[to(EXTRUDE, FACE_NAME)]].concat();
    limit(SELECTED, [0x01, 0x06, option], start, &own)
}

/// The parameter object of an extrude.
struct Extrude {
    limits: Vec<u8>,
    /// The offsets of a thin wall and its options.
    wall: Vec<u8>,
    tapers: Vec<u8>,
    boolean: Vec<u8>,
    behind: Vec<u8>,
}

/// The Boolean component that cuts `targets`. `truths` are the one in front of the
/// targets and the two behind the mode, and `held` stands behind them.
fn boolean(truths: [u8; 3], targets: &[u8], held: &[u8]) -> Vec<u8> {
    let [combines, same, has_target] = truths;
    [
        &[
            BOOLEAN, 0x00, 0x03, 0x00, 0x00, 0xe0, 0x7f, 0xff, 0xff, 0xff, 0x01,
        ][..],
        &[combines],
        targets,
        &[
            0x00, 0x00, 0x00, 0xff, 0xff, 0x00, 0xff, 0x00, 0x00, 0x00, 0xff, 0x00, 0x00,
        ],
        &[
            0x03, 0x01, 0x00, 0x00, 0x01, 0x00, same, 0x01, 0x00, has_target,
        ],
        held,
    ]
    .concat()
}

fn one_target() -> [u8; 3] {
    [0x01, 0x02, to(EXTRUDE, TARGET)]
}

impl Extrude {
    fn new() -> Self {
        Self {
            limits: [&[TWO_LIMITS][..], &distance(0, true), &distance(1, false)].concat(),
            wall: vec![0x00, 0x00],
            tapers: [0x00, 0xff].repeat(6),
            boolean: boolean([0, 0, 1], &one_target(), &[0x00]),
            behind: vec![0x01, 0x01, 0x00],
        }
    }

    fn with_limits(start: &[u8], end: &[u8], behind: [u8; 2]) -> Self {
        Self {
            limits: [&[TWO_LIMITS], start, end].concat(),
            behind: vec![behind[0], behind[1], 0x00],
            ..Self::new()
        }
    }

    fn payload(&self) -> Vec<u8> {
        let direction = u8::try_from(DIRECTION).expect("a row");
        [
            &[
                PARAMETERS, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x03, 0x00,
            ][..],
            &self.limits,
            &self.wall,
            &[0x02, 0xf0, 0x00, 0x01, 0x00, 0x00],
            &[LABELS, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x01, 0x01],
            &[0x00],
            &self.tapers,
            &self.boolean,
            &[0xa0, 0x3c, 0x01, 0xf0, direction],
            &self.behind,
            &[0xff; 9],
        ]
        .concat()
    }
}

struct Part {
    direction: Vec<u8>,
    names: Vec<Vec<u8>>,
}

impl Part {
    fn new(direction: Vec<u8>) -> Self {
        let other = [0xff, 0xff, 0xee];
        Self {
            direction,
            names: vec![face_name(FACE_NAME, 0), other.to_vec()],
        }
    }

    fn read(&self, payload: &[u8]) -> ExtrudeOperands {
        let mut history = vec![vec![0xee; 6]; 3];
        history.extend(self.names.iter().cloned());
        history.push(vec![0xee; 6]);
        let mut history = object_section(&history, 40);
        link_rows(&mut history, &[10, 11, 12, 13, 100, 101, 102, 103]);
        let mut model = vec![vec![0xee; 3]; MODEL_OBJECTS];
        model[DIRECTION].clone_from(&self.direction);
        let section = object_section(&model, 10);
        let expressions =
            (*b"0123").map(|name| vec![0x01, 0x01, 0x04, 0x04, b'p', name, 0x00, 0xff]);
        let mut expressions = object_section(&expressions, 100);
        expressions.extend(b"UGS::EXP_expression");

        let sketch = [
            0x01, 0x00, 0x00, 0x00, 0x00, 0xf0, 0x00, 0x01, 0x00, 0x00, 0x00,
        ];
        assert_eq!(usize::from(sketch[6]), SKETCH_OBJECT);
        let operations = [
            (SKETCH, "SKETCH", &sketch[..]),
            (BODY, "BREP", &[0x00]),
            (EXTRUDE, "EXTRUDE", payload),
        ];
        let operations = operations.map(|(place, label, payload)| {
            let payload = OperationPayload::new(payload, 0, label).expect("a payload");
            (32 + 6 * place + 1, payload)
        });
        let span = |bytes| OmSectionSpan {
            file_offset: 0,
            bytes,
        };
        let table = ModelObjectTable::parse(span(&section)).expect("a table");
        let expressions = ExpressionObjectTable::parse(span(&expressions)).expect("a table");
        with_classes(&HISTORY_CLASSES, &UNREAD_CLASSES, &[], |history_classes| {
            with_classes(&MODEL_CLASSES, &UNREAD_CLASSES, &[], |classes| {
                let model = ModelSection {
                    table: &table,
                    classes,
                    links: None,
                };
                let sections = DatumSections {
                    history: &history,
                    history_classes,
                    links: &ExtLinkTable::parse(&history).expect("link rows"),
                    models: &ModelSections::new(vec![model], &[expressions]),
                    length_scale: 1.0,
                };
                let mut operands = extrude_operands(&sections, &operations);
                assert_eq!(operands[..EXTRUDE], [None, None]);
                operands.pop().flatten().expect("an extrude")
            })
        })
    }
}

fn read(extrude: &Extrude) -> ExtrudeOperands {
    Part::new(on(SKETCH_OBJECT, 0)).read(&extrude.payload())
}

fn directed(direction: Vec<u8>) -> ExtrudeOperands {
    Part::new(direction).read(&Extrude::new().payload())
}

const fn on_sketch(against: bool) -> DirectionSource {
    DirectionSource::Sketch {
        sketch: SKETCH,
        against,
    }
}

fn face() -> FaceName {
    FaceName {
        operation: BODY,
        label: 7,
    }
}

#[test]
fn a_direction_names_its_sketch_and_its_face() {
    let complete = |direction| ExtrudeOperands {
        direction,
        ..ExtrudeOperands::new()
    };
    assert_eq!(
        directed(direction(&[0x00])),
        complete(Some(DirectionSource::Fixed))
    );
    for against in [false, true] {
        let truth = u8::from(against);
        assert_eq!(
            directed(on(SKETCH_OBJECT, truth)),
            complete(Some(on_sketch(against)))
        );
        let on_face = DirectionSource::Face {
            face: face(),
            against,
        };
        assert_eq!(directed(on(FACE, truth)), complete(Some(on_face)));
    }
}

#[test]
fn a_face_with_the_name_of_several_faces_is_named() {
    let mut part = Part::new(on(FACE, 0));
    part.names[SECOND_NAME - FACE_NAME] = face_name(SECOND_NAME, 1);
    // The second record names another object.
    let row = part.names[1].len() - 5;
    part.names[1][row] = u8::try_from(OTHER).expect("a row");
    let operands = part.read(&Extrude::new().payload());
    let on_face = DirectionSource::Face {
        face: face(),
        against: false,
    };
    assert_eq!(operands.direction, Some(on_face));
    assert_eq!(operands.gaps, [ExtrudeGap::Direction(DatumGap::Shared)]);
}

#[test]
fn a_direction_that_names_nothing_known_states_why() {
    let line = rule(ALONG_LINE, &[0x00], SKETCH_OBJECT, 0);
    let mut long = on(SKETCH_OBJECT, 0);
    long.push(0x00);
    for (direction, gap) in [
        (on(OTHER, 0), DatumGap::Name),
        (
            direction(&line),
            DatumGap::Rule("UGS::DIRR_line_parms".to_owned()),
        ),
        (long, DatumGap::Form),
        (vec![0xee; 3], DatumGap::Link),
    ] {
        let operands = directed(direction);
        assert_eq!(operands.direction, None, "{gap}");
        assert_eq!(operands.gaps, [ExtrudeGap::Direction(gap)]);
    }
}

#[test]
fn a_version_object_is_passed_where_one_length_fits() {
    let version = |bytes: &[u8]| {
        let object = [&[VERSION], bytes].concat();
        directed(direction(&rule(ON_PLANE, &object, SKETCH_OBJECT, 1)))
    };
    let one = version(&[0x01, 0x02, 0x01]);
    assert_eq!(one.direction, Some(on_sketch(true)));
    assert!(one.passes_version);
    assert_eq!(one.gaps, []);

    let two = version(&[0x07, 0x00, 0xe0, 0x07, 0x07]);
    assert_eq!(two.direction, None);
    assert!(!two.passes_version);
    let class = UNREAD_CLASSES[1].to_owned();
    assert_eq!(two.gaps, [ExtrudeGap::Version(class)]);
}

#[test]
fn the_fields_behind_a_direction_follow_the_limits() {
    let distances = [distance(0, true), distance(1, false)];
    let [start, end] = &distances;
    let face = |start| until(0, &[0xff], start);
    let symmetric = Extrude {
        limits: [&[SYMMETRIC][..], start].concat(),
        ..Extrude::new()
    };
    let extrudes = [
        (symmetric, [0x01, 0x01]),
        (Extrude::with_limits(start, end, [0; 2]), [0x01, 0x01]),
        (Extrude::with_limits(&all(true), end, [0; 2]), [0x01, 0x01]),
        (
            Extrude::with_limits(start, &all(false), [0; 2]),
            [0x01, 0x01],
        ),
        (Extrude::with_limits(start, &next(), [0; 2]), [0x01, 0x03]),
        (
            Extrude::with_limits(start, &face(false), [0; 2]),
            [0x01, 0x03],
        ),
        (
            Extrude::with_limits(&all(true), &next(), [0; 2]),
            [0x03, 0x02],
        ),
        (
            Extrude::with_limits(&face(true), &face(false), [0; 2]),
            [0x02, 0x02],
        ),
    ];
    for (mut extrude, kinds) in extrudes {
        let mut behind = |bytes: &[u8]| {
            extrude.behind = bytes.to_vec();
            !read(&extrude).gaps.contains(&ExtrudeGap::BehindDirection)
        };
        // The newer form has one field.
        assert!(behind(&[0x01]));
        for third in 0..3 {
            assert!(behind(&[kinds[0], kinds[1], third]), "{kinds:02x?}");
        }
        assert!(!behind(&[kinds[0], kinds[1], 0x03]));
        assert!(!behind(&[kinds[0], 0x04, 0x00]));
        assert!(!behind(&[0x02]));
    }
}

#[test]
fn the_fields_behind_a_direction_are_not_known_for_other_limits() {
    let start = until(0, &[0xff], true);
    let mut extrude = Extrude::with_limits(&start, &distance(1, false), [0; 2]);
    for values in [[0x00, 0x00], [0x01, 0x01], [0x02, 0x01]] {
        extrude.behind = vec![values[0], values[1], 0x00];
        let gaps = read(&extrude).gaps;
        assert!(gaps.contains(&ExtrudeGap::BehindDirection), "{values:02x?}");
    }
}

#[test]
fn a_limit_at_a_face_names_the_face() {
    let start = distance(0, true);
    for (option, offset, extra) in [
        (0, &[0xff][..], &[][..]),
        (1, &[0xf0, EXPRESSIONS[2]], &[ExtrudeGap::UntilOffset]),
    ] {
        let end = until(option, offset, false);
        let operands = read(&Extrude::with_limits(&start, &end, [0x01, 0x03]));
        assert_eq!(operands.until, [None, Some(DatumTarget::Face(face()))]);
        let gaps = [&[ExtrudeGap::UntilKind], extra].concat();
        assert_eq!(operands.gaps, gaps);
        assert_eq!(operands.direction, Some(on_sketch(false)));
    }
    let mut part = Part::new(on(SKETCH_OBJECT, 0));
    part.names[0] = face_name(FACE_NAME, 1);
    let end = until(0, &[0xff], false);
    let extrude = Extrude::with_limits(&start, &end, [0x01, 0x03]);
    let shared = part.read(&extrude.payload());
    assert!(shared.until[1].is_some());
    assert_eq!(shared.gaps[1], ExtrudeGap::Until(DatumGap::Shared));
}

#[test]
fn a_limit_with_a_value_that_is_not_known_states_it() {
    let start = distance(0, true);
    let end = distance(1, false);
    let changed = |limit: &[u8], at: usize, value: u8| {
        let mut limit = limit.to_vec();
        limit[at] = value;
        limit
    };
    for end in [
        changed(&end, 1, 0x02),
        changed(&end, 7, 0x02),
        changed(&all(false), 5, 0xf0),
        changed(&until(0, &[0xff], false), 2, 0x03),
    ] {
        let operands = read(&Extrude::with_limits(&start, &end, [0x01, 0x01]));
        assert!(
            matches!(operands.gaps.as_slice(), [ExtrudeGap::Parameters(_)]),
            "{end:02x?}: {:?}",
            operands.gaps
        );
        assert_eq!(operands.direction, Some(on_sketch(false)));
    }
    let unknown = read(&Extrude::with_limits(&start, &[UNKNOWN], [0x01, 0x01]));
    let class = DatumGap::Class("UGS::Unknown".to_owned());
    assert_eq!(unknown.gaps, [ExtrudeGap::Parameters(class)]);
}

/// The offsets `p2` and `p3` with `options`.
fn wall(options: [u8; 3]) -> Vec<u8> {
    let offsets = [&[TWO_LIMITS][..], &distance(2, true), &distance(3, false)].concat();
    [&offsets[..], &[THICKEN], &options].concat()
}

#[test]
fn a_thin_wall_names_its_offsets() {
    let thin = |wall| {
        read(&Extrude {
            wall,
            ..Extrude::new()
        })
    };
    let operands = thin(wall([0x00, 0x00, 0x01]));
    let offsets = ThinOffsets {
        start: "p2".to_owned(),
        end: "p3".to_owned(),
    };
    assert_eq!(operands.wall, Some(offsets));
    assert_eq!(operands.gaps, [ExtrudeGap::WallSide]);

    let symmetric = [&[SYMMETRIC][..], &distance(2, true), &[THICKEN, 0, 0, 1]].concat();
    let without = [&[0x00][..], &[THICKEN, 0, 0, 1]].concat();
    for (wall, gap) in [
        (wall([0x00, 0x00, 0x02]), DatumGap::Variant),
        (
            symmetric,
            DatumGap::Rule("UGS::LIMITS_SYMMETRIC".to_owned()),
        ),
        (without, DatumGap::Form),
    ] {
        let operands = thin(wall);
        assert_eq!(operands.wall, None);
        assert_eq!(operands.gaps, [ExtrudeGap::Wall(gap)]);
    }
}

#[test]
fn a_taper_names_its_angle() {
    let tapered = |place: usize, class: u8, angle: &[u8]| {
        let none = [0x00, 0xff];
        let taper = [&[class, 0x05], angle].concat();
        let tapers = [none.repeat(place), taper, none.repeat(5 - place)].concat();
        read(&Extrude {
            tapers,
            ..Extrude::new()
        })
    };
    let angle = [0xf0, EXPRESSIONS[2]];
    let operands = tapered(0, TAPER, &angle);
    assert_eq!(operands.taper.as_deref(), Some("p2"));
    assert_eq!(operands.gaps, [ExtrudeGap::TaperStart]);
    for (operands, gap) in [
        (tapered(3, TAPER, &angle), DatumGap::Variant),
        (tapered(0, TAPER, &[0xff]), DatumGap::Form),
        (
            tapered(0, OTHER_TAPER, &angle),
            DatumGap::Rule("UGS::TAPER_other".to_owned()),
        ),
    ] {
        assert_eq!(operands.taper, None);
        assert_eq!(operands.gaps, [ExtrudeGap::Taper(gap)]);
    }
}

#[test]
fn a_payload_that_is_cut_gives_a_gap() {
    let extrude = Extrude {
        wall: wall([0x00, 0x00, 0x01]),
        ..Extrude::with_limits(&distance(0, true), &until(0, &[0xff], false), [0x01, 0x03])
    };
    let payload = extrude.payload();
    for end in 0..payload.len() - 8 {
        let operands = Part::new(on(FACE, 0)).read(&payload[..end]);
        assert!(!operands.gaps.is_empty(), "{end}");
    }
}

/// The reals 0.2 and 5, and the other options.
const HELD: [u8; 17] = [
    OPTIONS, 0x4f, 0xe9, 0x99, 0x9a, 0x50, 0x34, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x01, 0x00,
    0x00, 0x00,
];

#[test]
fn the_fields_of_a_boolean_that_say_nothing_else_are_passed() {
    let newer = [&[0x00; 3], &HELD[..]].concat();
    for component in [
        boolean([0, 0, 1], &one_target(), &[0x00]),
        boolean([0, 1, 1], &one_target(), &HELD),
        boolean([1, 1, 1], &one_target(), &newer),
        boolean([0, 1, 0], &[0x00], &HELD),
        boolean([0, 1, 0], &[0x00], &[0x00; 4]),
    ] {
        let operands = read(&Extrude {
            boolean: component.clone(),
            ..Extrude::new()
        });
        assert_eq!(operands.gaps, [], "{component:02x?}");
    }
}

#[test]
fn another_value_in_the_fields_of_a_boolean_is_a_gap() {
    /// The target and the mode, which the reader of the Boolean states, and the
    /// last bytes of two reals, which are below their rounding.
    const OTHERS: [usize; 4] = [14, 28, 42, 46];
    let gap = |component: &[u8]| {
        let extrude = Extrude {
            boolean: component.to_vec(),
            ..Extrude::new()
        };
        matches!(read(&extrude).gaps.as_slice(), [ExtrudeGap::Boolean(_)])
    };
    let usual = boolean([1, 1, 1], &one_target(), &HELD);
    assert!(!gap(&usual));
    for at in (0..usual.len()).filter(|at| !OTHERS.contains(at)) {
        let mut changed = usual.clone();
        changed[at] ^= 0x02;
        assert!(gap(&changed), "{at}");
    }
    assert!(gap(&boolean([1, 1, 0], &[0x00], &HELD)));
    assert!(gap(&boolean([0, 1, 0], &one_target(), &HELD)));
    assert!(gap(&boolean([0, 1, 1], &[0x00], &HELD)));
    assert!(gap(&[&usual[..], &[0x00]].concat()));
}

#[test]
fn a_limit_through_a_body_names_the_target_of_the_boolean() {
    let with = |component| Extrude {
        boolean: component,
        ..Extrude::with_limits(&distance(0, true), &next(), [0x01, 0x03])
    };
    let usual = with(boolean([0, 0, 1], &one_target(), &[0x00]));
    assert_eq!(read(&usual).gaps, []);
    let other = [0x01, 0x02, to(EXTRUDE, FACE_NAME)];
    let two = [0x01, 0x03, to(EXTRUDE, TARGET), to(EXTRUDE, TARGET)];
    for (truth, targets) in [(1, &other[..]), (1, &two), (0, &[0x00])] {
        let operands = read(&with(boolean([0, 0, truth], targets, &[0x00])));
        assert_eq!(operands.gaps, [ExtrudeGap::Boolean(DatumGap::Variant)]);
    }
}

#[test]
fn another_second_tolerance_is_a_gap() {
    let mut payload = Extrude::new().payload();
    payload[6] = 0x01;
    let operands = Part::new(on(SKETCH_OBJECT, 0)).read(&payload);
    assert_eq!(operands.gaps, [ExtrudeGap::Parameters(DatumGap::Variant)]);
}

#[test]
fn a_link_behind_the_direction_is_a_gap() {
    let mut payload = Extrude::new().payload();
    let last = payload.len() - 1;
    payload[last] = 0x40;
    let operands = Part::new(on(SKETCH_OBJECT, 0)).read(&payload);
    assert_eq!(operands.gaps, [ExtrudeGap::BehindDirection]);
}
