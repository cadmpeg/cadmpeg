//! Loft section and guide operands of `moBlend_c` records.

use super::{operands, LoftOperands};
use crate::records::{
    Feature, FeatureHistory, FeatureInputLane, FeatureInputName, FeatureSource, ObjectId,
};
use std::collections::BTreeMap;

const GENERAL_CURVE_REF: u16 = 0x809c;
const COMPONENT_PROFILE: u16 = 0x809e;
const ENTITY_GROUP: u16 = 0x8289;
const WIRE_CONTACT: u16 = 0x8286;
const LOFT: u32 = 30;
const LOFT_NAME: u64 = 10;
/// A header word that no source record version holds, so a reader that takes
/// the version word for the header word does not read the same bytes.
const HEADER_WORD: u32 = 6_140_003;
const SOURCE_VERSION: u32 = 17_000;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Tail {
    Loft,
    /// The short form: a two-handle source record at child prefix +41 and a
    /// tail of eight zero bytes.
    Short,
    /// The extended source placement with a tail of eight zero bytes.
    ShortAtExtended,
    /// A two-handle source record at child prefix +41 and the twenty-byte tail.
    LongAtShort,
    /// A u32 header word at prefix +81, a three-handle source at prefix +85,
    /// and the component-reference tail.
    HeaderWord,
    /// The header word at prefix +81 and a three-handle source at prefix +85,
    /// followed by the twenty-byte tail.
    HeaderWordLong,
    Sweep,
    NotUnit,
    BodyFlag,
    Suffix,
}

#[derive(Clone, Copy, PartialEq)]
enum Guide {
    Group,
    SectionChild,
    /// A profile child with the eight-byte tail at the extended placement.
    ShortTail,
    /// A profile child whose source record is at prefix +41 and whose tail
    /// is the twenty-byte form.
    ShortSource,
    /// A profile child with the header-word source and the component-reference tail.
    HeaderWord,
    AfterGap,
}

/// Which short profile-guide form a caller asks the operand reader to parse.
#[derive(Clone, Copy)]
pub(crate) enum ShortGuide {
    /// Eight-byte tail, extended source placement.
    Tail,
    /// Source record at prefix +41, twenty-byte tail.
    Source,
}

#[derive(Clone)]
struct Record {
    sections: Vec<u32>,
    wide_count: Option<u32>,
    tail: Tail,
    /// A tail for each section, in stored order, where it differs from `tail`.
    tails: Vec<Tail>,
    declared_guides: u16,
    guides: Vec<Guide>,
}

impl Record {
    fn sections(sections: &[u32]) -> Self {
        Self {
            sections: sections.to_vec(),
            wide_count: None,
            tail: Tail::Loft,
            tails: Vec::new(),
            declared_guides: 0,
            guides: Vec::new(),
        }
    }

    fn section_tails(self, tails: &[Tail]) -> Self {
        Self {
            tails: tails.to_vec(),
            ..self
        }
    }

    fn guides(self, declared: u16, bodies: usize) -> Self {
        self.guide_forms(declared, &vec![Guide::Group; bodies])
    }

    fn guide_forms(self, declared: u16, guides: &[Guide]) -> Self {
        Self {
            declared_guides: declared,
            guides: guides.to_vec(),
            ..self
        }
    }
}

fn section(payload: &mut Vec<u8>, source: u32, tail: Tail) {
    payload.extend(GENERAL_CURVE_REF.to_le_bytes());
    payload.extend(COMPONENT_PROFILE.to_le_bytes());
    if tail == Tail::Short || tail == Tail::LongAtShort {
        short_section(payload, source, tail);
        return;
    }
    if tail == Tail::HeaderWord || tail == Tail::HeaderWordLong {
        header_word_section(payload, source, tail);
        return;
    }
    let prefix = payload.len();
    payload.resize(prefix + 81, 0);
    payload[prefix..prefix + 10].copy_from_slice(&[0x2d, 0x80, 2, 0, 0, 0, 0, 0, 0, 0]);
    payload[prefix + 45..prefix + 61].fill(0xff);
    let mut record = [0; 52];
    record[0..4].copy_from_slice(&source.to_le_bytes());
    record[4..8].copy_from_slice(&0x603b_07f6u32.to_le_bytes());
    record[16..20].copy_from_slice(&0x65u32.to_le_bytes());
    record[24..28].fill(0xff);
    for handle in [32, 36, 40] {
        record[handle..handle + 4].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
    }
    record[48..52].copy_from_slice(&13_000u32.to_le_bytes());
    payload.extend(record);
    if tail == Tail::Sweep {
        payload.extend([0; 12]);
        payload.extend([0xff; 4]);
        payload.extend([0; 8]);
    } else if tail == Tail::ShortAtExtended {
        payload.extend([0; 8]);
    } else {
        payload.extend([0; 20]);
    }
    let unit: f64 = if tail == Tail::NotUnit { 2.0 } else { 1.0 };
    payload.extend(unit.to_le_bytes());
    payload.push(u8::from(tail == Tail::BodyFlag));
    payload.extend([if tail == Tail::Suffix { 0 } else { 0xff }; 8]);
    payload.extend([0; 6]);
}

fn header_word_section(payload: &mut Vec<u8>, source: u32, tail: Tail) {
    let prefix = payload.len();
    payload.resize(prefix + 85, 0);
    payload[prefix..prefix + 10].copy_from_slice(&[0x2d, 0x80, 2, 0, 0, 0, 0, 0, 0, 0]);
    payload[prefix + 45..prefix + 61].fill(0xff);
    payload[prefix + 81..prefix + 85].copy_from_slice(&HEADER_WORD.to_le_bytes());
    let mut record = [0; 52];
    record[0..4].copy_from_slice(&source.to_le_bytes());
    record[4..8].copy_from_slice(&0x603b_07f6u32.to_le_bytes());
    record[16..20].copy_from_slice(&0x65u32.to_le_bytes());
    record[24..28].fill(0xff);
    for handle in [32, 36, 40] {
        record[handle..handle + 4].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
    }
    record[48..52].copy_from_slice(&SOURCE_VERSION.to_le_bytes());
    payload.extend(record);
    if tail == Tail::HeaderWordLong {
        payload.extend([0; 20]);
    } else {
        payload.extend([0; 12]);
        payload.extend([0xff; 4]);
        payload.extend([0; 8]);
    }
    payload.extend(1.0f64.to_le_bytes());
    payload.push(0);
    payload.extend([0xff; 8]);
    payload.extend([0; 6]);
}

fn short_section(payload: &mut Vec<u8>, source: u32, tail: Tail) {
    let prefix = payload.len();
    payload.resize(prefix + 41, 0);
    payload[prefix..prefix + 10].copy_from_slice(&[0x2d, 0x80, 2, 0, 0, 0, 0, 0, 0, 0]);
    payload[prefix + 17..prefix + 19].copy_from_slice(&0x273cu16.to_le_bytes());
    let mut record = [0; 48];
    record[0..4].copy_from_slice(&source.to_le_bytes());
    record[4..8].copy_from_slice(&0x4f53_9d95u32.to_le_bytes());
    record[16..20].copy_from_slice(&0x65u32.to_le_bytes());
    for handle in [32, 36] {
        record[handle..handle + 4].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
    }
    record[44..48].copy_from_slice(&4_400u32.to_le_bytes());
    payload.extend(record);
    payload.resize(
        payload.len() + if tail == Tail::LongAtShort { 20 } else { 8 },
        0,
    );
    payload.extend(1.0f64.to_le_bytes());
    payload.push(0);
    payload.extend([0xff; 8]);
    payload.extend([0; 6]);
}

fn guide(payload: &mut Vec<u8>, form: Guide, source: u32) {
    if form == Guide::AfterGap {
        payload.extend([0; 8]);
    }
    payload.extend(WIRE_CONTACT.to_le_bytes());
    let body = payload.len();
    payload.resize(body + 62, 0);
    payload[body + 28..body + 32].copy_from_slice(&1u32.to_le_bytes());
    payload[body + 32..body + 36].copy_from_slice(&(-1i32).to_le_bytes());
    payload[body + 36..body + 38].copy_from_slice(&2u16.to_le_bytes());
    let profile = match form {
        Guide::SectionChild => Some(Tail::Loft),
        Guide::ShortTail => Some(Tail::ShortAtExtended),
        Guide::ShortSource => Some(Tail::LongAtShort),
        Guide::HeaderWord => Some(Tail::HeaderWord),
        Guide::Group | Guide::AfterGap => None,
    };
    if let Some(tail) = profile {
        section(payload, source, tail);
        return;
    }
    payload.extend(GENERAL_CURVE_REF.to_le_bytes());
    payload.extend(ENTITY_GROUP.to_le_bytes());
    payload.extend([0x2d, 0x80, 2, 0, 0, 0, 0, 0, 0, 0]);
    payload.extend([0; 20]);
    payload.extend([0xff; 8]);
    payload.extend([0; 6]);
}

fn name(id: &str, source: u32, offset: u64) -> FeatureInputName {
    FeatureInputName {
        id: format!("name:{id}"),
        parent: "lane#7".into(),
        ordinal: 0,
        offset,
        object_id: ObjectId::from_value(source),
        value: id.into(),
    }
}

/// A lane that holds one loft record after `pad` leading bytes, with extra
/// name records at the given offsets, shifted by `pad`.
fn lane(id: &str, record: &Record, pad: u64, extra: &[(&str, u32, u64)]) -> FeatureInputLane {
    lane_of(id, record, pad, extra, LOFT)
}

fn lane_of(
    id: &str,
    record: &Record,
    pad: u64,
    extra: &[(&str, u32, u64)],
    loft_source: u32,
) -> FeatureInputLane {
    let mut payload = vec![0; 40 + usize::try_from(pad).unwrap()];
    let count = u16::try_from(record.sections.len()).unwrap();
    payload.extend(record.wide_count.unwrap_or(u32::from(count)).to_le_bytes());
    payload.extend(count.to_le_bytes());
    for (index, source) in record.sections.iter().enumerate() {
        let tail = record.tails.get(index).copied().unwrap_or(record.tail);
        section(&mut payload, *source, tail);
    }
    payload.extend(record.declared_guides.to_le_bytes());
    for form in &record.guides {
        guide(&mut payload, *form, record.sections[0]);
    }
    payload.extend([0; 16]);
    let end = u64::try_from(payload.len()).unwrap();
    let mut names = vec![
        name("loft", loft_source, LOFT_NAME + pad),
        name("next", 40, end),
    ];
    names.extend(
        extra
            .iter()
            .map(|(id, source, offset)| name(id, *source, offset + pad)),
    );
    FeatureInputLane {
        id: id.into(),
        configuration: None,
        native_payload: payload.into(),
        classes: Vec::new(),
        names,
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    }
}

fn native(id: &str, parent: &str, source: u32, class: &str) -> Feature {
    Feature {
        id: id.into(),
        parent: parent.into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(source),
        ordinal: source,
        name: id.into(),
        kind: "Feature".into(),
        input_class: Some(class.into()),
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    }
}

fn history() -> FeatureHistory {
    FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![
            native("a", "history", 11, "moProfileFeature_c"),
            native("b", "history", 12, "moProfileFeature_c"),
            native("c", "history", 13, "moProfileFeature_c"),
            native("held", "history", 14, "moProfileFeature_c"),
            native("plane", "history", 20, "moRefPlane_c"),
            native("loft", "history", LOFT, "moBlend_c"),
            native("later", "history", 35, "moProfileFeature_c"),
            native("next", "history", 40, "moRefPlane_c"),
        ],
    }
}

fn stored_lanes(histories: &[FeatureHistory], lanes: &[FeatureInputLane]) -> Option<LoftOperands> {
    operands(&histories[0].features[5], histories, lanes)
}

fn read_lanes(histories: &[FeatureHistory], lanes: &[FeatureInputLane]) -> LoftOperands {
    stored_lanes(histories, lanes).expect("a lane holds the loft")
}

fn read(record: &Record, extra: &[(&str, u32, u64)]) -> LoftOperands {
    read_lanes(&[history()], &[lane("lane#7", record, 0, extra)])
}

/// Operands of a loft whose two sections use the long tail and whose one
/// profile guide uses `guide`. The guide and both sections name `sketch_source`.
pub(crate) fn operands_long_sections_short_guide(
    histories: &[FeatureHistory],
    loft: &Feature,
    sketch_source: u32,
    guide: ShortGuide,
) -> LoftOperands {
    let form = match guide {
        ShortGuide::Tail => Guide::ShortTail,
        ShortGuide::Source => Guide::ShortSource,
    };
    let record = Record::sections(&[sketch_source, sketch_source]).guide_forms(1, &[form]);
    let source = loft.source_value().expect("the loft names an object");
    operands(
        loft,
        histories,
        &[lane_of("lane#7", &record, 0, &[], source)],
    )
    .expect("the lane holds the loft")
}

type Sections<'a> = Result<Vec<Result<&'a str, &'a str>>, &'a str>;

fn sections(operands: &LoftOperands) -> Sections<'_> {
    match &operands.sections {
        Ok(records) => Ok(records
            .iter()
            .map(|record| record.as_deref().map_err(String::as_str))
            .collect()),
        Err(reason) => Err(reason),
    }
}

/// Sections that all name the sketches of `records`.
fn named<'a>(records: &[&'a str]) -> Vec<Result<&'a str, &'a str>> {
    records.iter().copied().map(Ok).collect()
}

fn guides(operands: &LoftOperands) -> Result<usize, &'static str> {
    match &operands.guides {
        Ok(guides) => Ok(guides.len()),
        Err(reason) => Err(*reason),
    }
}

const UNREADABLE: &str = "its section records are unreadable";
const GUIDES_UNREADABLE: &str = "its guide-curve records are unreadable";
const SURFACE_FORM: &str = "its sections do not use the header-word source placement";

#[test]
fn sections_name_their_sketches_by_source_in_stored_order() {
    let read = read(&Record::sections(&[12, 11]), &[]);
    assert_eq!(sections(&read), Ok(named(&["b", "a"])));
    assert_eq!(guides(&read), Ok(0));
    assert!(!read.short_form);
}

#[test]
fn header_word_sections_name_their_sketches_and_state_the_assumed_form() {
    let read = read(
        &Record {
            tail: Tail::HeaderWord,
            ..Record::sections(&[12, 11])
        },
        &[],
    );
    assert_eq!(sections(&read), Ok(named(&["b", "a"])));
    assert_eq!(guides(&read), Ok(0));
    assert!(read.short_form);
}

#[test]
fn a_surface_loft_reads_only_header_word_sections() {
    let mut histories = [history()];
    histories[0].features[5].input_class = Some("moBlendRefSurface_c".into());
    for tail in [Tail::HeaderWord, Tail::HeaderWordLong] {
        let record = Record {
            tail,
            ..Record::sections(&[12, 11])
        };
        let read = read_lanes(&histories, &[lane("lane#7", &record, 0, &[])]);
        assert_eq!(sections(&read), Ok(named(&["b", "a"])), "{tail:?}");
        assert_eq!(guides(&read), Ok(0), "{tail:?}");
        assert!(read.short_form, "{tail:?}");
    }
    for tail in [Tail::Loft, Tail::Short, Tail::Sweep] {
        let record = Record {
            tail,
            ..Record::sections(&[11, 12])
        };
        let read = read_lanes(&histories, &[lane("lane#7", &record, 0, &[])]);
        assert_eq!(sections(&read), Err(SURFACE_FORM), "{tail:?}");
        assert_eq!(guides(&read), Err(SURFACE_FORM), "{tail:?}");
    }
}

#[test]
fn a_surface_loft_needs_every_section_in_the_header_word_form() {
    let mut histories = [history()];
    histories[0].features[5].input_class = Some("moBlendRefSurface_c".into());
    let record = Record::sections(&[12, 11]).section_tails(&[Tail::HeaderWord, Tail::Loft]);
    let read = read_lanes(&histories, &[lane("lane#7", &record, 0, &[])]);
    assert_eq!(sections(&read), Err(SURFACE_FORM));
    assert_eq!(guides(&read), Err(SURFACE_FORM));
}

#[test]
fn a_surface_loft_of_configurations_that_disagree_reads_no_section() {
    let mut histories = [history()];
    histories[0].features[5].input_class = Some("moBlendRefSurface_c".into());
    let lanes = [
        lane(
            "lane#7",
            &Record {
                tail: Tail::HeaderWord,
                ..Record::sections(&[12, 11])
            },
            0,
            &[],
        ),
        lane(
            "lane#8",
            &Record {
                tail: Tail::HeaderWord,
                ..Record::sections(&[11, 12])
            },
            0,
            &[],
        ),
    ];
    let read = read_lanes(&histories, &lanes);
    assert_eq!(
        sections(&read),
        Err("its configurations do not agree on its section records")
    );
    assert_eq!(
        guides(&read),
        Err("its configurations do not agree on its section records")
    );
}

#[test]
fn a_surface_loft_reads_its_guide_curves() {
    let mut histories = [history()];
    histories[0].features[5].input_class = Some("moBlendRefSurface_c".into());
    let record = Record {
        tail: Tail::HeaderWord,
        ..Record::sections(&[12, 11])
    }
    .guide_forms(1, &[Guide::HeaderWord]);
    let read = read_lanes(&histories, &[lane("lane#7", &record, 0, &[])]);
    assert_eq!(sections(&read), Ok(named(&["b", "a"])));
    assert_eq!(read.guides, Ok(vec![Some(Ok("b".to_owned()))]));
    assert!(read.short_form);
}

#[test]
fn short_form_sections_read_at_prefix_41_with_a_short_tail() {
    let read = read(
        &Record {
            tail: Tail::Short,
            ..Record::sections(&[12, 11])
        },
        &[],
    );
    assert_eq!(sections(&read), Ok(named(&["b", "a"])));
    assert_eq!(guides(&read), Ok(0));
    assert!(read.short_form);
}

#[test]
fn three_sections_keep_their_stored_order() {
    let read = read(&Record::sections(&[11, 13, 12]), &[]);
    assert_eq!(sections(&read), Ok(named(&["a", "c", "b"])));
}

#[test]
fn a_single_section_is_no_loft() {
    assert_eq!(
        sections(&read(&Record::sections(&[11]), &[])),
        Err(UNREADABLE)
    );
}

#[test]
fn the_two_section_counts_must_agree() {
    let record = Record {
        wide_count: Some(3),
        ..Record::sections(&[11, 12])
    };
    assert_eq!(sections(&read(&record, &[])), Err(UNREADABLE));
}

#[test]
fn a_section_needs_the_loft_section_tail() {
    for tail in [Tail::NotUnit, Tail::BodyFlag, Tail::Suffix] {
        let record = Record {
            tail,
            ..Record::sections(&[11, 12])
        };
        assert_eq!(sections(&read(&record, &[])), Err(UNREADABLE), "{tail:?}");
    }
}

#[test]
fn a_section_reads_an_unconfirmed_pair_of_source_and_tail() {
    for tail in [Tail::Sweep, Tail::HeaderWordLong] {
        let read = read(
            &Record {
                tail,
                ..Record::sections(&[12, 11])
            },
            &[],
        );
        assert_eq!(sections(&read), Ok(named(&["b", "a"])), "{tail:?}");
        assert_eq!(guides(&read), Ok(0), "{tail:?}");
        assert!(read.short_form, "{tail:?}");
    }
}

#[test]
fn a_sketch_held_in_place_does_not_end_the_loft() {
    let read = read(&Record::sections(&[11, 12]), &[("held", 14, 20)]);
    assert_eq!(sections(&read), Ok(named(&["a", "b"])));
}

#[test]
fn another_object_ends_the_loft() {
    for (id, source) in [("plane", 20), ("later", 35)] {
        let read = read(&Record::sections(&[11, 12]), &[(id, source, 20)]);
        assert_eq!(sections(&read), Err(UNREADABLE));
    }
}

#[test]
fn a_section_names_a_preceding_sketch_of_its_history() {
    for (source, reason) in [
        (35, "section 35 names a later feature"),
        (20, "section 20 names no sketch"),
        (99, "section 99 names no feature of its history"),
    ] {
        let read = read(&Record::sections(&[11, source]), &[]);
        assert_eq!(sections(&read), Ok(vec![Ok("a"), Err(reason)]));
    }
}

#[test]
fn a_source_of_another_history_leaves_the_section_unique() {
    let mut other = history();
    other.id = "other".into();
    other.features = vec![native("other-a", "other", 11, "moProfileFeature_c")];
    let read = read_lanes(
        &[history(), other],
        &[lane("lane#7", &Record::sections(&[11, 12]), 0, &[])],
    );
    assert_eq!(sections(&read), Ok(named(&["a", "b"])));
}

#[test]
fn a_record_that_no_lane_holds_states_nothing() {
    assert_eq!(stored_lanes(&[history()], &[]), None);
}

#[test]
fn a_loft_cut_record_is_not_read() {
    let mut histories = [history()];
    histories[0].features[5].input_class = Some("moBlendCut_c".into());
    let lanes = [lane("lane#7", &Record::sections(&[11, 12]), 0, &[])];
    assert_eq!(stored_lanes(&histories, &lanes), None);
}

#[test]
fn configurations_agree_on_content() {
    let record = Record::sections(&[11, 12]);
    let read = read_lanes(
        &[history()],
        &[
            lane("lane#7", &record, 0, &[]),
            lane("lane#8", &record, 8, &[]),
        ],
    );
    assert_eq!(sections(&read), Ok(named(&["a", "b"])));
    for other in [Record::sections(&[11, 13]), Record::sections(&[11])] {
        let read = read_lanes(
            &[history()],
            &[
                lane("lane#7", &record, 0, &[]),
                lane("lane#8", &other, 0, &[]),
            ],
        );
        assert_eq!(
            sections(&read),
            Err("its configurations do not agree on its section records")
        );
    }
}

#[test]
fn guide_curves_are_counted() {
    let read = read(&Record::sections(&[11, 12]).guides(2, 2), &[]);
    assert_eq!(sections(&read), Ok(named(&["a", "b"])));
    assert_eq!(guides(&read), Ok(2));
}

#[test]
fn unreadable_guide_curves_keep_the_sections() {
    for (declared, bodies) in [(2, 1), (2, 0)] {
        let read = read(&Record::sections(&[11, 12]).guides(declared, bodies), &[]);
        assert_eq!(sections(&read), Ok(named(&["a", "b"])));
        assert_eq!(guides(&read), Err(GUIDES_UNREADABLE));
    }
}

#[test]
fn a_guide_shaped_record_after_the_counted_guides_is_kept_apart() {
    for (declared, bodies) in [(0, 1), (1, 2)] {
        let read = read(&Record::sections(&[11, 12]).guides(declared, bodies), &[]);
        assert_eq!(sections(&read), Ok(named(&["a", "b"])));
        assert_eq!(guides(&read), Ok(usize::from(declared)));
    }
}

#[test]
fn guide_curves_are_consecutive() {
    let record = Record::sections(&[11, 12]).guide_forms(2, &[Guide::Group, Guide::AfterGap]);
    assert_eq!(guides(&read(&record, &[])), Err(GUIDES_UNREADABLE));
}

#[test]
fn a_profile_child_names_the_sketch_its_source_names() {
    let record = Record::sections(&[11, 12]).guide_forms(1, &[Guide::SectionChild]);
    let read = read(&record, &[]);
    assert_eq!(read.guides, Ok(vec![Some(Ok("a".to_owned()))]));
    assert!(!read.short_form);
}

#[test]
fn a_header_word_profile_guide_names_its_sketch_and_states_the_assumed_form() {
    let record = Record::sections(&[11, 12]).guide_forms(1, &[Guide::HeaderWord]);
    let read = read(&record, &[]);
    assert_eq!(sections(&read), Ok(named(&["a", "b"])));
    assert_eq!(read.guides, Ok(vec![Some(Ok("a".to_owned()))]));
    assert!(read.short_form);
}

#[test]
fn a_short_profile_guide_marks_the_assumed_form_beside_long_sections() {
    for form in [Guide::ShortTail, Guide::ShortSource] {
        let record = Record::sections(&[11, 12]).guide_forms(1, &[form]);
        let read = read(&record, &[]);
        assert_eq!(sections(&read), Ok(named(&["a", "b"])));
        assert_eq!(read.guides, Ok(vec![Some(Ok("a".to_owned()))]));
        assert!(read.short_form);
    }
}

#[test]
fn a_name_after_the_first_section_ends_the_loft() {
    let record = Record::sections(&[11, 12]).guides(2, 2);
    let read = read(&record, &[("held", 14, 420)]);
    assert_eq!(guides(&read), Err(GUIDES_UNREADABLE));
}

#[test]
fn a_name_without_an_object_identifier_ends_the_loft() {
    let mut lane = lane("lane#7", &Record::sections(&[11, 12]), 0, &[]);
    lane.names.push(FeatureInputName {
        object_id: None,
        ..name("unnamed", 0, 20)
    });
    assert_eq!(
        sections(&read_lanes(&[history()], &[lane])),
        Err(UNREADABLE)
    );
}

#[test]
fn configurations_that_differ_on_guides_keep_the_sections() {
    let lanes = [
        lane("lane#7", &Record::sections(&[11, 12]).guides(2, 2), 0, &[]),
        lane("lane#8", &Record::sections(&[11, 12]).guides(1, 1), 0, &[]),
    ];
    let read = read_lanes(&[history()], &lanes);
    assert_eq!(sections(&read), Ok(named(&["a", "b"])));
    assert_eq!(
        guides(&read),
        Err("its configurations do not agree on its guide-curve records")
    );
}

#[test]
fn a_source_that_names_several_features_names_no_sketch() {
    let mut histories = [history()];
    histories[0]
        .features
        .push(native("twin", "history", 12, "moProfileFeature_c"));
    let lanes = [lane("lane#7", &Record::sections(&[11, 12]), 0, &[])];
    assert_eq!(
        sections(&read_lanes(&histories, &lanes)),
        Ok(vec![Ok("a"), Err("section 12 names several features")])
    );
}

#[test]
fn a_loft_record_without_an_object_identifier_reads_no_sections() {
    let mut histories = [history()];
    histories[0].features[5].source_id = None;
    let lanes = [lane("lane#7", &Record::sections(&[11, 12]), 0, &[])];
    let read = read_lanes(&histories, &lanes);
    assert_eq!(sections(&read), Err("it has no object identifier"));
    assert_eq!(guides(&read), Err("it has no object identifier"));
}

#[test]
fn a_sketch_of_another_history_ends_the_loft_where_this_history_holds_another_object() {
    let mut other = history();
    other.id = "other".into();
    other.features = vec![native("other-sketch", "other", 20, "moProfileFeature_c")];
    let lanes = [lane(
        "lane#7",
        &Record::sections(&[11, 12]),
        0,
        &[("plane", 20, 20)],
    )];
    assert_eq!(
        sections(&read_lanes(&[history(), other], &lanes)),
        Err(UNREADABLE)
    );
}

#[test]
fn the_last_guide_curve_ends_with_the_component_reference_suffix() {
    let record = Record::sections(&[11, 12]).guides(1, 1);
    let mut lane = lane("lane#7", &record, 0, &[]);
    let mut payload = lane.native_payload.to_vec();
    let end = payload.len() - 16;
    payload[end - 14..end - 6].fill(0);
    lane.native_payload = payload.into();
    let read = read_lanes(&[history()], &[lane]);
    assert_eq!(sections(&read), Ok(named(&["a", "b"])));
    assert_eq!(guides(&read), Err(GUIDES_UNREADABLE));
}

#[test]
fn a_loft_name_found_by_display_name_states_the_loft_object() {
    for (object, expected) in [
        (Some(50), Err("its name record names another object")),
        (None, Ok(named(&["a", "b"]))),
    ] {
        let mut lane = lane("lane#7", &Record::sections(&[11, 12]), 0, &[]);
        lane.names[0].object_id = object.and_then(ObjectId::from_value);
        assert_eq!(sections(&read_lanes(&[history()], &[lane])), expected);
    }
}

#[test]
fn every_counted_section_operand_must_read() {
    let record = Record {
        wide_count: Some(3),
        ..Record::sections(&[11, 12])
    };
    let mut lane = lane("lane#7", &record, 0, &[]);
    lane.native_payload[44..46].copy_from_slice(&3u16.to_le_bytes());
    assert_eq!(
        sections(&read_lanes(&[history()], &[lane])),
        Err(UNREADABLE)
    );
}

#[test]
fn the_first_guide_curve_follows_its_count() {
    let record = Record::sections(&[11, 12]).guide_forms(1, &[Guide::AfterGap]);
    assert_eq!(guides(&read(&record, &[])), Err(GUIDES_UNREADABLE));
}

#[test]
fn a_section_shaped_operand_without_the_counts_does_not_end_the_search() {
    let mut stray = Vec::new();
    section(&mut stray, 13, Tail::Loft);
    let pad = u64::try_from(stray.len() + 20).unwrap();
    let mut lane = lane("lane#7", &Record::sections(&[11, 12]), pad, &[]);
    lane.names[0].offset = 0;
    lane.native_payload[20..20 + stray.len()].copy_from_slice(&stray);
    assert_eq!(
        sections(&read_lanes(&[history()], &[lane])),
        Ok(named(&["a", "b"]))
    );
}

#[test]
fn a_counted_run_that_does_not_read_voids_the_loft() {
    let mut one = Vec::new();
    section(&mut one, 11, Tail::Loft);
    let mut lane = lane("lane#7", &Record::sections(&[11, 12, 11, 12]), 0, &[]);
    let third = 46 + 2 * one.len();
    lane.native_payload[third - 6..third].copy_from_slice(&[2, 0, 0, 0, 2, 0]);
    assert_eq!(
        sections(&read_lanes(&[history()], &[lane])),
        Err(UNREADABLE)
    );
}
