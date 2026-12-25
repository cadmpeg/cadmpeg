//! Loft section and guide operands of `moBlend_c` records.

use super::{operands, LoftOperands};
use crate::records::{
    Feature, FeatureHistory, FeatureInputLane, FeatureInputName, FeatureSource, ObjectId,
};
use crate::test_support::history::bare_feature;
use crate::test_support::records::input_name;
use std::collections::BTreeMap;

use crate::test_support::history::bare_lane;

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
    declared_guides: u16,
    guides: Vec<Guide>,
}

impl Record {
    fn sections(sections: &[u32]) -> Self {
        Self {
            sections: sections.to_vec(),
            wide_count: None,
            tail: Tail::Loft,
            declared_guides: 0,
            guides: Vec::new(),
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
        object_id: ObjectId::from_value(source),
        ..input_name(&format!("name:{id}"), "lane#7", offset, id)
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
    for source in &record.sections {
        section(&mut payload, *source, record.tail);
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
        native_payload: payload.into(),
        names,
        ..bare_lane(id)
    }
}

fn native(id: &str, parent: &str, source: u32, class: &str) -> Feature {
    Feature {
        parent: parent.into(),
        source_id: FeatureSource::from_value(source),
        ordinal: source,
        input_class: Some(class.into()),
        ..bare_feature(id)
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
const SURFACE_FORM: &str = "its sections do not use the header-word source placement";

#[test]
fn sections_name_their_sketches_by_source_in_stored_order() {
    let read = read(&Record::sections(&[12, 11]), &[]);
    assert_eq!(sections(&read), Ok(named(&["b", "a"])));
    assert_eq!(guides(&read), Ok(0));
    assert!(!read.short_form);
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
fn a_loft_cut_record_is_not_read() {
    let mut histories = [history()];
    histories[0].features[5].input_class = Some("moBlendCut_c".into());
    let lanes = [lane("lane#7", &Record::sections(&[11, 12]), 0, &[])];
    assert_eq!(stored_lanes(&histories, &lanes), None);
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
