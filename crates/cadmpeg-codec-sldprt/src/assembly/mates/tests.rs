// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::test_support::service_decode_context;
use cadmpeg_ir::ids::OccurrenceId;

use super::{read_list, InstanceNames, MateAlignment, MateRecord, Mates};

const EPS_VALUE: f64 = 1.0e-12;
const EPS_ANGLE: f64 = 1.0e-12;

/// The class-map index of the first class of a synthetic list.
const BASE: u16 = 0x00c8;

fn framed(text: &str) -> Vec<u8> {
    let units = text.encode_utf16().collect::<Vec<_>>();
    let mut bytes = vec![0xff, 0xfe, 0xff, u8::try_from(units.len()).expect("short")];
    bytes.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
    bytes
}

/// The class tag of a record: a declaration or a reference.
#[derive(Clone, Copy)]
enum Class {
    New(&'static str),
    Reference(u16),
}

fn class_tag(class: Class) -> Vec<u8> {
    match class {
        Class::New(name) => {
            let mut bytes = vec![0xff, 0xff, 0x01, 0x00];
            bytes.extend(u16::try_from(name.len()).expect("short").to_le_bytes());
            bytes.extend(name.as_bytes());
            bytes
        }
        Class::Reference(index) => (index | 0x8000).to_le_bytes().to_vec(),
    }
}

/// A name and the first `length` bytes of its name tail.
fn named(name: &str, id: u32, suppressed: u8, length: usize) -> Vec<u8> {
    let mut tail = vec![0; length];
    tail[4..8].copy_from_slice(&0x4000_0000_u32.to_le_bytes());
    tail[8..12].copy_from_slice(&id.to_le_bytes());
    if length > 32 {
        tail[32] = suppressed;
    }
    let mut bytes = framed(name);
    bytes.extend(tail);
    bytes
}

/// One side of a synthetic record: the two class tags, the side mark and the
/// strings that follow it.
struct Side {
    wrapper: Class,
    texts: Vec<&'static str>,
}

/// The marker of the side marks of the synthetic lists.
const MARKER: [u8; 2] = [0x9a, 0x01];

fn side(wrapper: Class, texts: &[&'static str]) -> Side {
    Side {
        wrapper,
        texts: texts.to_vec(),
    }
}

fn side_bytes(side: &Side) -> Vec<u8> {
    let mut bytes = class_tag(side.wrapper);
    bytes.extend(class_tag(Class::Reference(0x0120)));
    bytes.extend(MARKER);
    bytes.extend([2, 0]);
    bytes.extend([0; 16]);
    for text in &side.texts {
        bytes.extend([0x42, 0x80]);
        bytes.extend(framed(text));
    }
    bytes
}

struct Mate {
    /// The flag byte of the operand-list head.
    flag: u8,
    sides: Vec<Side>,
    class: Class,
    name: &'static str,
    id: u32,
    suppressed: u8,
    alignment: u16,
    count: u32,
    texts: Vec<&'static str>,
    value: Option<f64>,
    /// The bytes that end the record.
    tail: Vec<u8>,
}

fn mate(class: Class, name: &'static str, id: u32) -> Mate {
    Mate {
        flag: 1,
        sides: Vec::new(),
        class,
        name,
        id,
        suppressed: 0,
        alignment: 1,
        count: 2,
        texts: vec!["left-1@top", "right-1@top"],
        value: None,
        tail: Vec::new(),
    }
}

fn record(mate: &Mate) -> Vec<u8> {
    let mut bytes = class_tag(mate.class);
    bytes.extend([0x06, 0x80]);
    bytes.extend(named(mate.name, mate.id, mate.suppressed, 163));
    bytes.extend(mate.alignment.to_le_bytes());
    bytes.extend([mate.flag, 0, 0]);
    bytes.extend(mate.count.to_le_bytes());
    bytes.extend([0; 4]);
    for text in &mate.texts {
        bytes.extend([0x42, 0x80]);
        bytes.extend(framed(text));
    }
    for side in &mate.sides {
        bytes.extend(side_bytes(side));
    }
    if let Some(value) = mate.value {
        bytes.extend([0x27, 0x80]);
        bytes.extend(named("D1", u32::MAX, 0, 16));
        bytes.extend(framed(""));
        bytes.extend([0, 0]);
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(&mate.tail);
    bytes
}

/// The end of a concentric record with the rotation lock word `lock`.
fn concentric_tail(lock: u32) -> Vec<u8> {
    let mut bytes = [framed(""), framed("")].concat();
    bytes.extend(lock.to_le_bytes());
    bytes.extend(u32::MAX.to_le_bytes());
    bytes
}

/// The end of a distance record with the flip word `word`.
fn distance_tail(word: u16) -> Vec<u8> {
    let mut bytes = word.to_le_bytes().to_vec();
    bytes.extend([1, 0, 3, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0]);
    bytes
}

/// The end of an angle record with the flip word `word`.
fn angle_tail(word: u32) -> Vec<u8> {
    let mut bytes = 24_u32.to_le_bytes().to_vec();
    bytes.extend(word.to_le_bytes());
    bytes.extend([0; 14]);
    bytes.extend(1.0_f64.to_le_bytes());
    bytes.extend((-1.0_f64).to_le_bytes());
    bytes
}

fn list(count: u16, mates: &[Mate]) -> Vec<u8> {
    let mut bytes = u32::from(BASE).to_le_bytes().to_vec();
    bytes.extend(count.to_le_bytes());
    bytes.extend(mates.iter().flat_map(record));
    bytes
}

fn occurrence(key: &str) -> OccurrenceId {
    format!("sldprt:assembly:occurrence#{key}")
        .try_into()
        .expect("an occurrence id")
}

fn instances() -> InstanceNames {
    [("left-1", "4"), ("right-1", "7"), ("bolt-1", "9")]
        .into_iter()
        .map(|(name, key)| (name.to_owned(), Some(occurrence(key))))
        .collect()
}

fn read(bytes: &[u8]) -> Mates {
    let mut mates = Mates::default();
    read_list(
        &service_decode_context(),
        0,
        bytes,
        &instances(),
        &mut mates,
    )
    .expect("read");
    mates
}

/// A mate whose record ends with an unlocked concentric tail.
fn concentric(class: Class, name: &'static str, id: u32) -> Mate {
    let mut mate = mate(class, name, id);
    mate.tail = concentric_tail(0);
    mate
}

fn classes(mates: &Mates) -> Vec<Option<&str>> {
    mates
        .records
        .iter()
        .map(|record| record.class.as_deref())
        .collect()
}

fn components(record: &MateRecord) -> Vec<(&str, Option<&OccurrenceId>)> {
    record
        .components
        .iter()
        .map(|component| (component.instance.as_str(), component.occurrence.as_ref()))
        .collect()
}

#[test]
fn a_mate_states_its_class_name_identifier_state_and_components() {
    let mates = read(&list(
        1,
        &[mate(Class::New("moMateCoincident"), "Coincident1", 30)],
    ));
    assert_eq!(mates.unread, Vec::<String>::new());
    let [record] = mates.records.as_slice() else {
        panic!("one record");
    };
    assert_eq!(record.class.as_deref(), Some("moMateCoincident"));
    assert_eq!(record.name, "Coincident1");
    assert_eq!(record.source_id, 30);
    assert_eq!(record.suppressed, Some(false));
    assert_eq!(record.alignment, Some(MateAlignment::Aligned));
    assert_eq!(record.operand_count, Some(2));
    assert_eq!(
        components(record),
        [
            ("left-1@top", Some(&occurrence("4"))),
            ("right-1@top", Some(&occurrence("7"))),
        ]
    );
}

#[test]
fn the_suppression_byte_and_each_alignment_are_read() {
    for (stored, alignment) in [
        (0, MateAlignment::None),
        (1, MateAlignment::Aligned),
        (2, MateAlignment::AntiAligned),
    ] {
        let mut stored_mate = mate(Class::New("moMateCoincident"), "Coincident1", 30);
        stored_mate.alignment = stored;
        stored_mate.suppressed = 1;
        let mates = read(&list(1, &[stored_mate]));
        assert_eq!(mates.records[0].alignment, Some(alignment));
        assert_eq!(mates.records[0].suppressed, Some(true));
        assert_eq!(mates.unread, Vec::<String>::new());
    }
}

#[test]
fn unknown_suppression_and_alignment_values_are_reported() {
    let mut stored = mate(Class::New("moMateCoincident"), "Coincident1", 30);
    stored.alignment = 3;
    stored.suppressed = 2;
    let mates = read(&list(1, &[stored]));
    assert_eq!(mates.records[0].alignment, None);
    assert_eq!(mates.records[0].suppressed, None);
    assert_eq!(
        mates.unread,
        [
            "mate list 0 mate Coincident1: suppression",
            "mate list 0 mate Coincident1: alignment",
        ]
    );
}

#[test]
fn a_class_reference_names_the_first_class_or_the_only_other_class() {
    let mates = read(&list(
        4,
        &[
            mate(Class::New("moMateCoincident"), "Coincident1", 30),
            concentric(Class::New("moMateConcentric"), "Concentric1", 31),
            mate(Class::Reference(BASE), "Coincident2", 32),
            concentric(Class::Reference(BASE + 9), "Concentric2", 33),
        ],
    ));
    assert_eq!(
        classes(&mates),
        [
            Some("moMateCoincident"),
            Some("moMateConcentric"),
            Some("moMateCoincident"),
            Some("moMateConcentric"),
        ]
    );
    assert_eq!(mates.unread, Vec::<String>::new());
}

#[test]
fn a_class_reference_after_two_later_classes_states_no_class() {
    let mates = read(&list(
        4,
        &[
            mate(Class::New("moMateCoincident"), "Coincident1", 30),
            concentric(Class::New("moMateConcentric"), "Concentric1", 31),
            mate(Class::New("moMateParallel"), "Parallel1", 32),
            mate(Class::Reference(BASE + 9), "Concentric2", 33),
        ],
    ));
    assert_eq!(classes(&mates)[3], None);
    assert_eq!(mates.records[3].components.len(), 2);
    assert_eq!(mates.unread, ["mate list 0 mate Concentric2: mate class"]);
}

#[test]
fn a_stale_assembly_name_binds_and_a_feature_text_is_no_component() {
    let mut stored = mate(Class::New("moMateCoincident"), "Coincident1", 30);
    stored.texts = vec![
        "left-1@earlier",
        "right-1@earlier",
        "Top Plane@right-1@earlier",
        "D1@Distance1",
    ];
    let mates = read(&list(1, &[stored]));
    assert_eq!(
        components(&mates.records[0]),
        [
            ("left-1@earlier", Some(&occurrence("4"))),
            ("right-1@earlier", Some(&occurrence("7"))),
        ]
    );
    assert_eq!(mates.unread, Vec::<String>::new());
}

#[test]
fn an_unknown_instance_name_keeps_the_text_and_is_reported() {
    let mut stored = mate(Class::New("moMateCoincident"), "Coincident1", 30);
    stored.texts = vec!["left-1@top", "right-5@top"];
    let mates = read(&list(1, &[stored]));
    assert_eq!(components(&mates.records[0])[1], ("right-5@top", None));
    assert_eq!(
        mates.unread,
        ["mate list 0 mate Coincident1: occurrence of right-5@top"]
    );
}

#[test]
fn an_operand_without_a_component_name_is_reported() {
    let mut stored = mate(Class::New("moMateCoincident"), "Coincident1", 30);
    stored.texts = vec!["right-1@top"];
    let mates = read(&list(1, &[stored]));
    assert_eq!(mates.records[0].components.len(), 1);
    assert_eq!(
        mates.unread,
        ["mate list 0 mate Coincident1: 2 operand(s) and 1 component name(s)"]
    );
}

#[test]
fn a_mate_with_four_operands_keeps_each_component_name() {
    let mut stored = mate(Class::New("moMateWidth"), "Width1", 30);
    stored.count = 4;
    stored.texts = vec!["left-1@top", "right-1@top", "left-1@top", "right-1@top"];
    let mates = read(&list(1, &[stored]));
    assert_eq!(mates.records[0].operand_count, Some(4));
    assert_eq!(mates.records[0].components.len(), 4);
    assert_eq!(mates.unread, Vec::<String>::new());
}

#[test]
fn a_distance_is_millimetres_and_an_angle_is_radians() {
    let mut distance = mate(Class::New("moMateDistanceDim_c"), "Distance1", 31);
    distance.value = Some(0.012);
    distance.tail = distance_tail(1);
    let mut angle = mate(Class::New("moMatePlanarAngleDim_c"), "Angle1", 32);
    angle.value = Some(std::f64::consts::FRAC_PI_4);
    angle.tail = angle_tail(1);
    let mates = read(&list(2, &[distance, angle]));
    assert_eq!(mates.unread, Vec::<String>::new());
    let distance = mates.records[0].distance.expect("a distance").get();
    assert!((distance - 12.0).abs() < EPS_VALUE);
    assert_eq!(mates.records[0].angle, None);
    let angle = mates.records[1].angle.expect("an angle").get();
    assert!((angle - std::f64::consts::FRAC_PI_4).abs() < EPS_ANGLE);
    assert_eq!(mates.records[1].distance, None);
}

#[test]
fn a_distance_mate_without_its_parameter_or_tail_is_reported() {
    let mates = read(&list(
        1,
        &[mate(Class::New("moMateDistanceDim_c"), "Distance1", 31)],
    ));
    assert_eq!(mates.records[0].distance, None);
    assert_eq!(mates.records[0].dimension_flip, None);
    assert_eq!(
        mates.unread,
        [
            "mate list 0 mate Distance1: distance",
            "mate list 0 mate Distance1: dimension flip",
        ]
    );
    assert_eq!(mates.flips_assumed, Vec::<String>::new());
}

#[test]
fn a_flip_word_of_zero_is_a_flipped_dimension_and_the_reading_is_named() {
    for (word, flip) in [(1, false), (0, true)] {
        let mut distance = mate(Class::New("moMateDistanceDim_c"), "Distance1", 31);
        distance.value = Some(0.005);
        distance.tail = distance_tail(word);
        let mut angle = mate(Class::New("moMatePlanarAngleDim_c"), "Angle1", 32);
        angle.value = Some(std::f64::consts::FRAC_PI_6);
        angle.tail = angle_tail(u32::from(word));
        // A record ends where the next record starts.
        let mates = read(&list(2, &[distance, angle]));
        assert_eq!(mates.unread, Vec::<String>::new());
        assert_eq!(mates.records[0].dimension_flip, Some(flip));
        assert_eq!(mates.records[1].dimension_flip, Some(flip));
        assert_eq!(
            mates.flips_assumed,
            ["mate list 0 mate Distance1", "mate list 0 mate Angle1"]
        );
    }
}

#[test]
fn the_rotation_lock_ends_a_concentric_record() {
    for (word, lock) in [(0, Some(false)), (1, Some(true)), (2, None)] {
        let mut concentric = mate(Class::New("moMateConcentric"), "Concentric1", 30);
        concentric.tail = concentric_tail(word);
        let mates = read(&list(
            2,
            &[
                concentric,
                mate(Class::New("moMateCoincident"), "Coincident1", 31),
            ],
        ));
        assert_eq!(mates.records[0].lock_rotation, lock);
        assert_eq!(mates.records[1].lock_rotation, None);
        let unread: &[&str] = if lock.is_some() {
            &[]
        } else {
            &["mate list 0 mate Concentric1: rotation lock"]
        };
        assert_eq!(mates.unread, unread);
    }
}

#[test]
fn a_record_without_the_operand_head_keeps_its_name_and_components() {
    let mut bytes = list(
        1,
        &[mate(Class::New("moMateCoincident"), "Coincident1", 30)],
    );
    // The marker of the operand-list head.
    let marker = bytes
        .windows(9)
        .position(|window| window == [1, 0, 1, 0, 0, 2, 0, 0, 0])
        .expect("the operand head");
    bytes[marker + 2] = 7;
    let mates = read(&bytes);
    let [record] = mates.records.as_slice() else {
        panic!("one record");
    };
    assert_eq!(record.name, "Coincident1");
    assert_eq!(record.suppressed, Some(false));
    assert_eq!(record.alignment, None);
    assert_eq!(record.operand_count, None);
    assert_eq!(record.components.len(), 2);
    assert_eq!(
        mates.unread,
        ["mate list 0 mate Coincident1: alignment and operand count"]
    );
}

#[test]
fn a_count_that_disagrees_with_the_records_is_reported() {
    let mates = read(&list(
        2,
        &[mate(Class::New("moMateCoincident"), "Coincident1", 30)],
    ));
    assert_eq!(mates.records.len(), 1);
    assert_eq!(
        mates.unread,
        ["mate list 0: the header counts 2 mate(s) and 1 are found"]
    );
}

#[test]
fn an_empty_list_and_a_cut_header_give_no_record() {
    let empty = read(&list(0, &[]));
    assert_eq!(empty.records, Vec::new());
    assert_eq!(empty.unread, Vec::<String>::new());
    let cut = read(&[0xc8, 0, 0]);
    assert_eq!(cut.records, Vec::new());
    assert_eq!(cut.unread, ["mate list 0: the header is cut short"]);
}

#[test]
fn compact_empty_list_has_no_unread_header() {
    let mates = read(&0_u16.to_le_bytes());
    assert!(mates.records.is_empty());
    assert!(mates.unread.is_empty());
}

#[test]
fn compact_list_counts_declared_mates_and_keeps_parameters() {
    let mut distance = mate(Class::New("moMateDistanceDim_c"), "Distance", 1);
    distance.texts = vec!["left-1@Assembly", "right-1@Assembly"];
    distance.value = Some(0.025);
    distance.tail = distance_tail(1);
    let bytes = list(1, &[distance]);
    let mates = read(&bytes[4..]);
    assert_eq!(mates.records.len(), 1);
    assert_eq!(
        mates.records[0]
            .distance
            .map(cadmpeg_ir::scalar::FiniteReal::get),
        Some(25.0)
    );
    assert!(!mates
        .unread
        .iter()
        .any(|note| note.contains("header counts")));
}

#[test]
fn suppression_survives_an_unread_operand_head() {
    let mut source = mate(Class::New("moMateCoincident"), "Coincident", 1);
    source.suppressed = 1;
    let mut bytes = list(1, &[source]);
    let marker = 6
        + class_tag(Class::New("moMateCoincident")).len()
        + 2
        + framed("Coincident").len()
        + 163
        + 2;
    bytes[marker] = 2;
    let mates = read(&bytes);
    assert_eq!(mates.records.len(), 1);
    assert_eq!(mates.records[0].suppressed, Some(true));
    assert_eq!(mates.records[0].alignment, None);
    assert!(mates
        .unread
        .iter()
        .any(|note| note.ends_with("alignment and operand count")));
}

#[test]
fn compact_list_count_survives_an_unread_mate_body() {
    let mut bytes = 3_u16.to_le_bytes().to_vec();
    bytes.extend(class_tag(Class::New("moMateCoincident")));
    let mates = read(&bytes);
    assert!(mates.records.is_empty());
    assert_eq!(
        mates.unread,
        ["mate list 0: the header counts 3 mate(s) and 0 are found"]
    );
}

/// A coincident mate between two faces, one of each of the components
/// `left-1` and `right-1`.
fn faces(class: Class, second: Class) -> Mate {
    let mut stored = mate(Class::New("moMateCoincident"), "Coincident1", 30);
    stored.texts = Vec::new();
    stored.sides = vec![
        side(class, &["left-1@top", "moEndFaceSurfIdRep_c,36,1,0,"]),
        side(second, &["right-1@top", "moEndFaceSurfIdRep_c,40,1,0,"]),
    ];
    stored
}

#[test]
fn each_side_states_its_wrapper_class_component_and_face_string() {
    let mates = read(&list(
        1,
        &[faces(
            Class::New("moPlaneRef_w"),
            Class::Reference(BASE + 3),
        )],
    ));
    let [record] = mates.records.as_slice() else {
        panic!("one record");
    };
    let [first, second] = record.sides.as_slice() else {
        panic!("two sides");
    };
    assert_eq!(first.class.as_deref(), Some("moPlaneRef_w"));
    assert_eq!(second.class.as_deref(), Some("moPlaneRef_w"));
    assert!(first.listed && second.listed);
    assert_eq!(first.instances, ["left-1@top"]);
    assert_eq!(first.surfaces, ["moEndFaceSurfIdRep_c,36,1,0,"]);
    assert_eq!(second.instances, ["right-1@top"]);
    assert_eq!(second.surfaces, ["moEndFaceSurfIdRep_c,40,1,0,"]);
    assert!(first.features.is_empty());
}

#[test]
fn a_compact_list_reads_its_sides_and_charges_the_class_it_cannot_name() {
    let bytes = list(
        1,
        &[faces(
            Class::New("moPlaneRef_w"),
            Class::Reference(BASE + 3),
        )],
    );
    let mates = read(&bytes[4..]);
    let [record] = mates.records.as_slice() else {
        panic!("one record");
    };
    let [first, second] = record.sides.as_slice() else {
        panic!("two sides");
    };
    assert_eq!(first.class.as_deref(), Some("moPlaneRef_w"));
    assert_eq!(first.instances, ["left-1@top"]);
    assert_eq!(first.surfaces, ["moEndFaceSurfIdRep_c,36,1,0,"]);
    assert_eq!(second.class, None);
    assert_eq!(second.instances, ["right-1@top"]);
    assert_eq!(second.surfaces, ["moEndFaceSurfIdRep_c,40,1,0,"]);
    assert_eq!(
        mates.unread,
        ["mate list 0 mate Coincident1: wrapper class of side 2"]
    );
}

#[test]
fn a_side_after_the_listed_ones_is_not_listed_and_has_no_component() {
    let mut stored = faces(Class::New("moPlaneRef_w"), Class::Reference(BASE + 3));
    stored.count = 1;
    stored.sides[1].texts = Vec::new();
    let mates = read(&list(1, &[stored]));
    let [first, second] = mates.records[0].sides.as_slice() else {
        panic!("two sides");
    };
    assert!(first.listed);
    assert!(!second.listed);
    assert!(second.instances.is_empty());
}

#[test]
fn a_feature_side_states_the_feature_name_and_no_face_string() {
    let mut stored = faces(Class::New("moPointRef_w"), Class::Reference(BASE + 3));
    stored.sides[0].texts = vec!["left-1@top", "Origin@left-1@top"];
    let mates = read(&list(1, &[stored]));
    let first = &mates.records[0].sides[0];
    assert_eq!(first.features, ["Origin"]);
    assert_eq!(first.instances, ["left-1@top"]);
    assert!(first.surfaces.is_empty());
}

#[test]
fn a_class_reference_after_two_other_wrapper_classes_names_no_class() {
    let mut first = faces(Class::New("moPlaneRef_w"), Class::New("moCylinderRef_w"));
    first.count = 2;
    let mut second = faces(Class::New("moLineRef_w"), Class::Reference(BASE + 3));
    second.name = "Coincident2";
    second.id = 31;
    let mut third = faces(Class::Reference(0x00ff), Class::Reference(BASE + 3));
    third.name = "Coincident3";
    third.id = 32;
    let mates = read(&list(3, &[first, second, third]));
    let classes = mates
        .records
        .iter()
        .map(|record| {
            record
                .sides
                .iter()
                .map(|side| side.class.as_deref())
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    assert_eq!(classes[0], [Some("moPlaneRef_w"), Some("moCylinderRef_w")]);
    assert_eq!(classes[1], [Some("moLineRef_w"), Some("moPlaneRef_w")]);
    assert_eq!(classes[2], [None, Some("moPlaneRef_w")]);
}

#[test]
fn a_list_whose_records_hold_no_side_mark_states_no_side() {
    let mates = read(&list(
        1,
        &[mate(Class::New("moMateCoincident"), "Coincident1", 30)],
    ));
    assert!(mates.records[0].sides.is_empty());
}

#[test]
fn an_operand_head_flag_of_zero_or_one_is_read_and_another_is_not() {
    for (flag, read_head) in [(0, true), (1, true), (2, false)] {
        let mut stored = mate(Class::New("moMateCoincident"), "Coincident1", 30);
        stored.flag = flag;
        let mates = read(&list(1, &[stored]));
        assert_eq!(
            mates.records[0].operand_count,
            read_head.then_some(2),
            "flag {flag}"
        );
    }
}
