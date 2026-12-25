// SPDX-License-Identifier: Apache-2.0
use crate::test_support::records::entity_head;
use std::collections::{BTreeMap, HashMap};

use crate::feature::node::{Node, NodeKind, Nodes};
use cadmpeg_asm::kernel_header::RefWidth;
use cadmpeg_asm::sab::{Record, Token};
use cadmpeg_asm::test_support::carrier::{put_int, put_name, put_state, INT, REF};
use cadmpeg_asm::test_support::sab::record;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use super::*;
use crate::feature::body_selection::WrapperLink;
use crate::feature::tests::{body_entity_link, test_feature, test_header};
use crate::feature::{PmDcFeaturePropertyKind, PmDcFeaturePropertyPayload, SURFACE_BODY_TYPE};
use crate::pmdc::PmDcReference;
use crate::record_identity::{Located, RecordTypeId};

const FAMILY_TAG: &str =
    "NMx_Generated_Brep_tag-NMx_Brep_Name_tag-NMx_Brep_tag-NamingMatching-attrib";

fn tagged(name: &str, rest: &[Token]) -> Record {
    let mut tokens = entity_head(1);
    tokens.extend_from_slice(rest);
    record(0, name, tokens)
}

fn longs(values: &[i64]) -> Vec<Token> {
    values.iter().copied().map(Token::Long).collect()
}

fn custom(family: &str, values: &[i64]) -> Record {
    let mut rest = vec![Token::Str(family.to_owned())];
    rest.extend(longs(values));
    tagged("ATTRIB_CUSTOM-attrib", &rest)
}

#[test]
fn naming_tag_lists_every_source_of_its_pairs_in_schemas_38_40_42() {
    for schema in [38, 40, 42] {
        let one = tagged(FAMILY_TAG, &longs(&[schema, 1, 24, -1, 3, 0, 1]));
        assert_eq!(naming_sources(&one), Some(vec![24]));
        let two = tagged(FAMILY_TAG, &longs(&[schema, 2, 24, -1, 63, 5, 3, 0, 1]));
        assert_eq!(naming_sources(&two), Some(vec![24, 63]));
    }
    let hole = tagged(
        "NMx_Hole_Brep_tag-NMx_Brep_Name_tag-NMx_Brep_tag-NamingMatching-attrib",
        &longs(&[43, 1, 251, -1]),
    );
    assert_eq!(naming_sources(&hole), Some(vec![251]));
    let feature = tagged(
        "NMx_Brep_Feature_tag-NMx_Brep_tag-NamingMatching-attrib",
        &longs(&[38, 1, 20, -1]),
    );
    assert_eq!(naming_sources(&feature), Some(vec![20]));
}

#[test]
fn naming_tag_refuses_forms_outside_the_pair_layout() {
    let zero_count = tagged(FAMILY_TAG, &longs(&[38, 0]));
    assert_eq!(naming_sources(&zero_count), None);
    let short = tagged(FAMILY_TAG, &longs(&[38, 2, 24, -1, 63]));
    assert_eq!(naming_sources(&short), None);
    let negative_source = tagged(FAMILY_TAG, &longs(&[38, 1, -2, -1]));
    assert_eq!(naming_sources(&negative_source), None);
    let mut reference_name = entity_head(1);
    reference_name.extend(longs(&[38, 1, 24]));
    reference_name.push(Token::Ref(3));
    assert_eq!(naming_sources(&record(0, FAMILY_TAG, reference_name)), None);
    let mut no_schema = entity_head(1);
    no_schema.push(Token::Ref(3));
    assert_eq!(naming_sources(&record(0, FAMILY_TAG, no_schema)), None);
}

#[test]
fn naming_tag_refuses_classes_that_are_not_naming_tags() {
    let values = longs(&[38, 1, 281, -1, 2, 1]);
    for name in [
        "NMx_Matched_Entity-NamingMatching-attrib",
        "NMx_feature_dependency_attrib-NamingMatching-attrib",
        "NMx_Feature_Orientation-NamingMatching-attrib",
        "NMx_FFColor_Entity-NamingMatching-attrib",
        "Other_Brep_Name_tag-NMx_Brep_tag-NamingMatching-attrib",
        "NMx_Brep_Name_tag-NMx_Brep_tag-attrib",
    ] {
        assert_eq!(naming_sources(&tagged(name, &values)), None, "{name}");
    }
}

#[test]
fn schema_44_tag_lists_every_source_of_its_pairs() {
    for family in SCHEMA_44_FAMILIES {
        assert_eq!(
            naming_sources(&custom(family, &[1, 44, 1, 60, -1, 2, 0, 1])),
            Some(vec![60]),
            "{family}"
        );
    }
    assert_eq!(
        naming_sources(&custom(
            "INV_NMX_GEN_TAG",
            &[1, 44, 2, 24, -1, 63, -1, 3, 0, 1]
        )),
        Some(vec![24, 63])
    );
}

#[test]
fn a_tag_that_the_history_section_name_wraps_has_the_form_of_its_own_name() {
    let wrapped = |mut record: Record| {
        let chain = record
            .name
            .split('-')
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let (leaf, classes) = chain.split_last().expect("name chain");
        let mut tokens: Vec<_> = classes
            .iter()
            .map(|class| Token::SubIdent(class.clone().into()))
            .collect();
        tokens.push(Token::Ident(leaf.clone().into()));
        tokens.extend(record.tokens.iter().cloned());
        record.name = "End-of-ASM-History-Section".into();
        record.tokens = tokens.into();
        record
    };
    let values = [38, 1, 24, -1, 3, 0, 1];
    assert_eq!(
        naming_tag(&wrapped(custom("INV_NMX_GEN_TAG", &[1, 44, 1, 60, -1]))),
        Some((44, vec![60]))
    );
    assert_eq!(
        naming_tag(&wrapped(tagged(FAMILY_TAG, &longs(&values)))),
        Some((38, vec![24]))
    );
    let other = "NMx_Matched_Entity-NamingMatching-attrib";
    assert_eq!(naming_tag(&wrapped(tagged(other, &longs(&values)))), None);
}

#[test]
fn schema_44_tag_refuses_other_families_and_forms() {
    let body = [1, 44, 1, 60, -1];
    for family in [
        "INV_NMX_ORDERED_GEN_TAG",
        "INV_NMX_MATCHED_ATTRIB",
        "INV_NMX_DUP",
        "INV_FEATURE_ORIENTATION_ATTR",
    ] {
        assert_eq!(naming_sources(&custom(family, &body)), None, "{family}");
    }
    assert_eq!(
        naming_sources(&custom("INV_NMX_GEN_TAG", &[1, 43, 1, 60, -1])),
        None
    );
    assert_eq!(
        naming_sources(&custom("INV_NMX_GEN_TAG", &[2, 44, 1, 60, -1])),
        None
    );
    assert_eq!(
        naming_sources(&custom("INV_NMX_GEN_TAG", &[1, 44, 0])),
        None
    );
    assert_eq!(
        naming_sources(&custom("INV_NMX_GEN_TAG", &[1, 44, 1, 60])),
        None
    );
    let mut numeric_family = entity_head(1);
    numeric_family.extend(longs(&[7, 1, 44, 1, 60, -1]));
    assert_eq!(
        naming_sources(&record(0, "ATTRIB_CUSTOM-attrib", numeric_family)),
        None
    );
}

#[test]
fn body_records_classify_by_key() {
    let body = |key| record(0, "body", vec![Token::Ref(-1), Token::Long(key)]);
    assert_eq!(classify(&body(7)), Some(Class::Body(7)));
    assert_eq!(classify(&body(-1)), None);
    assert_eq!(classify(&record(0, "body", vec![Token::Ref(-1)])), None);
    assert_eq!(
        classify(&record(0, "face", vec![Token::Ref(-1), Token::Long(7)])),
        None
    );
}

// A carrier stream of three states, built byte by byte.
//
// Live records, newest state: 0 asmheader, 1 body key 7, 2 naming tag for
// source 5, 3 schema-44 tag for source 6. Archived revision 4 is a body with
// key 9. State chain from the head: H (inserts entity 3), M (replaces entity 1
// with revision 4 and inserts entity 2), L (inserts entity 1). From the oldest
// state the models are: L {asmheader, body 9}; M {asmheader, body 7, tag 5};
// H adds tag 6.

const BINARY_FILE_8_LEN: usize = 47;
const BINARY_FILE_4_LEN: usize = 31;

fn header(width: RefWidth) -> Vec<u8> {
    let (magic, len): (&[u8], usize) = match width {
        RefWidth::Four => (b"ASM BinaryFile4", BINARY_FILE_4_LEN),
        RefWidth::Eight => (b"ASM BinaryFile8", BINARY_FILE_8_LEN),
    };
    let mut bytes = magic.to_vec();
    bytes.resize(len, 0);
    for _ in 0..3 {
        bytes.extend_from_slice(&[0x07, 0]);
    }
    for _ in 0..3 {
        bytes.push(0x06);
        bytes.extend_from_slice(&1.0f64.to_le_bytes());
    }
    bytes
}

fn put_record(out: &mut Vec<u8>, width: RefWidth, name: &str, tokens: &[Token]) {
    put_name(out, name);
    for token in tokens {
        match token {
            Token::Long(value) => put_int(out, width, INT, *value),
            Token::Ref(value) => put_int(out, width, REF, *value),
            Token::Str(text) => {
                out.push(0x07);
                out.push(u8::try_from(text.len()).expect("fixture string fits a byte"));
                out.extend_from_slice(text.as_bytes());
            }
            other => panic!("fixture token {other:?}"),
        }
    }
    out.push(0x11);
}

fn tag_5_tokens() -> Vec<Token> {
    let mut tokens = entity_head(1);
    tokens.extend(longs(&[38, 1, 5, -1, 0]));
    tokens
}

fn tag_6_tokens() -> Vec<Token> {
    let mut tokens = entity_head(1);
    tokens.push(Token::Str("INV_NMX_GEN_TAG".to_owned()));
    tokens.extend(longs(&[1, 44, 1, 6, -1, 2]));
    tokens
}

/// Options that break the fixture in one place.
#[derive(Clone, Copy, Default)]
struct Break {
    /// Drop the last change of the oldest state, which leaves slot 1 live.
    open_chain: bool,
    /// Corrupt the tag of the first header integer of the middle state.
    bad_header: bool,
}

fn carrier(width: RefWidth, flaw: Break) -> Vec<u8> {
    let mut out = header(width);
    put_record(&mut out, width, "asmheader", &[]);
    put_record(&mut out, width, "body", &[Token::Ref(-1), Token::Long(7)]);
    put_record(&mut out, width, FAMILY_TAG, &tag_5_tokens());
    put_record(&mut out, width, "ATTRIB_CUSTOM-attrib", &tag_6_tokens());
    put_state(&mut out, width, (13, -1, 1, 0), &[(-1, 3)]);
    let middle = out.len();
    put_state(&mut out, width, (12, 0, 2, 1), &[(4, 1), (-1, 2)]);
    put_record(&mut out, width, "body", &[Token::Ref(-1), Token::Long(9)]);
    let oldest: &[(i64, i64)] = if flaw.open_chain { &[] } else { &[(-1, 1)] };
    put_state(&mut out, width, (11, 1, -1, 2), oldest);
    if flaw.bad_header {
        // The identifier name of the record is 13 bytes; the tag of the first
        // header integer follows it.
        out[middle + 13] = 0x7f;
    }
    out
}

/// The state index of a stream, or `None` when it holds no `delta_state`.
fn read(bytes: &[u8], width: RefWidth, limit: usize) -> Option<Reading> {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &policy).expect("context");
    let framed = match frame_chain(&ctx, bytes, width).expect("frame") {
        Framing::Framed(chain) => chain,
        Framing::Absent => return None,
        Framing::Unread(unread) => return Some(Reading::Unread(unread.reason)),
    };
    Some(
        match prepare(&ctx, &framed, bytes, width, None).expect("prepare") {
            Prepared::Unread(reason) => Reading::Unread(reason),
            Prepared::Ready(chain) => index_chain(&chain, 44, limit),
        },
    )
}

#[test]
fn the_state_index_gives_the_oldest_state_of_each_source_in_both_reference_widths() {
    for width in [RefWidth::Four, RefWidth::Eight] {
        let bytes = carrier(width, Break::default());
        let Some(Reading::Read(index)) = read(&bytes, width, MAX_STATE_SCAN_WORK) else {
            panic!("chain did not read at {width:?}");
        };
        let ids: Vec<i64> = index.states.iter().map(|state| state.state_id).collect();
        assert_eq!(ids, [11, 12, 13]);
        let keys: Vec<Vec<i64>> = index
            .states
            .iter()
            .map(|state| state.body_keys.clone())
            .collect();
        assert_eq!(keys, [vec![9], vec![7], vec![7]]);
        assert_eq!(index.first.get(&5), Some(&1));
        assert_eq!(index.first.get(&6), Some(&2));
        assert_eq!(index.first.len(), 2);
        // The fixture reads as a schema-44 carrier, and the tag of source 5 stores 38.
        assert_eq!(index.schema_mismatch, BTreeSet::from([5]));
    }
}

#[test]
fn a_walk_gives_the_states_from_the_newest_to_the_oldest_that_it_is_asked_for() {
    let width = RefWidth::Eight;
    let bytes = carrier(width, Break::default());
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("context");
    let Framing::Framed(framed) = frame_chain(&ctx, &bytes, width).expect("frame") else {
        panic!("the chain frames");
    };
    let Prepared::Ready(chain) = prepare(&ctx, &framed, &bytes, width, None).expect("prepare")
    else {
        panic!("the chain closes");
    };
    let Reading::Read(index) = index_chain(&chain, 44, MAX_STATE_SCAN_WORK) else {
        panic!("the chain reads");
    };
    let closed = Closed::new(*chain, index, None);
    let visited = |oldest| {
        let mut states = Vec::new();
        let walked = closed.walk_back_to(oldest, |state| {
            states.push((state.ordinal, state.view.state_id));
            Ok(())
        });
        assert_eq!(walked.expect("walk"), Walked::All);
        states
    };
    assert_eq!(visited(0), [(2, 13), (1, 12), (0, 11)]);
    assert_eq!(visited(1), [(2, 13), (1, 12)]);

    let mut seen = 0;
    let walked = closed.walk_back_to(0, |_| {
        seen += 1;
        Err(Cut::Bounded)
    });
    assert_eq!((walked.expect("walk"), seen), (Walked::Bounded, 1));
    let refused = closed.walk_back_to(0, |_| Err(CodecError::malformed("a state").into()));
    assert!(matches!(refused, Err(CodecError::Malformed(_))));
}

/// The fixture of [`carrier`] where the tag of source 6 leaves the middle
/// state and an archived copy of it is live again in the oldest state.
fn returning_tag_carrier(width: RefWidth) -> Vec<u8> {
    let mut out = header(width);
    put_record(&mut out, width, "asmheader", &[]);
    put_record(&mut out, width, "body", &[Token::Ref(-1), Token::Long(7)]);
    put_record(&mut out, width, FAMILY_TAG, &tag_5_tokens());
    put_record(&mut out, width, "ATTRIB_CUSTOM-attrib", &tag_6_tokens());
    put_state(&mut out, width, (13, -1, 1, 0), &[(-1, 3)]);
    put_state(&mut out, width, (12, 0, 2, 1), &[(4, 1), (-1, 2), (5, -1)]);
    put_record(&mut out, width, "body", &[Token::Ref(-1), Token::Long(9)]);
    put_record(&mut out, width, "ATTRIB_CUSTOM-attrib", &tag_6_tokens());
    put_state(&mut out, width, (11, 1, -1, 2), &[(-1, 1), (-1, 5)]);
    out
}

#[test]
fn a_source_that_leaves_a_state_and_returns_in_an_older_one_binds_to_the_older_state() {
    for width in [RefWidth::Four, RefWidth::Eight] {
        let bytes = returning_tag_carrier(width);
        let Some(Reading::Read(index)) = read(&bytes, width, MAX_STATE_SCAN_WORK) else {
            panic!("chain did not read at {width:?}");
        };
        let keys: Vec<Vec<i64>> = index
            .states
            .iter()
            .map(|state| state.body_keys.clone())
            .collect();
        assert_eq!(keys, [vec![9], vec![7], vec![7]]);
        assert_eq!(index.first.get(&5), Some(&1));
        assert_eq!(index.first.get(&6), Some(&0));
        assert_eq!(index.first.len(), 2);
        assert_eq!(index.schema_mismatch, BTreeSet::from([5]));
    }
}

#[test]
fn a_stream_without_states_is_absent() {
    for width in [RefWidth::Four, RefWidth::Eight] {
        let mut bytes = header(width);
        put_record(&mut bytes, width, "asmheader", &[]);
        assert_eq!(read(&bytes, width, MAX_STATE_SCAN_WORK), None);
    }
}

#[test]
fn a_chain_that_does_not_close_or_frame_is_unread() {
    for width in [RefWidth::Four, RefWidth::Eight] {
        let open = carrier(
            width,
            Break {
                open_chain: true,
                ..Break::default()
            },
        );
        assert_eq!(
            read(&open, width, MAX_STATE_SCAN_WORK),
            Some(Reading::Unread(Unread::Unclosed))
        );
        let broken = carrier(
            width,
            Break {
                bad_header: true,
                ..Break::default()
            },
        );
        assert_eq!(
            read(&broken, width, MAX_STATE_SCAN_WORK),
            Some(Reading::Unread(Unread::Unclosed))
        );
    }
}

#[test]
fn a_scan_over_the_work_cap_is_bounded() {
    let bytes = carrier(RefWidth::Eight, Break::default());
    assert_eq!(
        read(&bytes, RefWidth::Eight, 1),
        Some(Reading::Unread(Unread::Bounded))
    );
}

#[test]
fn a_scan_charges_an_older_state_for_its_changes_and_body_keys() {
    let bytes = carrier(RefWidth::Eight, Break::default());
    // The head state holds four records, one change leads to the middle state
    // and two to the oldest, and each state holds one body.
    let work = (4 + 1) + (1 + 1) + (2 + 1);
    assert!(matches!(
        read(&bytes, RefWidth::Eight, work),
        Some(Reading::Read(_))
    ));
    assert_eq!(
        read(&bytes, RefWidth::Eight, work - 1),
        Some(Reading::Unread(Unread::Bounded))
    );
}

fn index() -> StateIndex {
    StateIndex {
        states: vec![
            IndexedState {
                state_id: 11,
                body_keys: vec![9],
            },
            IndexedState {
                state_id: 12,
                body_keys: vec![7],
            },
            IndexedState {
                state_id: 13,
                body_keys: vec![7],
            },
        ],
        first: HashMap::from([(5, 1), (6, 2), (8, 0)]),
        schema_mismatch: BTreeSet::new(),
    }
}

fn blank(source_index: u32) -> FeatureHistoryState {
    FeatureHistoryState {
        id: "state".to_owned(),
        feature: "feature".to_owned(),
        source_index,
        kind: String::new(),
        state_after: None,
        state_before: None,
        body_key: None,
        result_key: None,
        binding: Binding::Bound,
    }
}

fn unbound(reason: UnboundReason) -> Binding {
    Binding::Unbound { reason }
}

#[test]
fn a_feature_binds_to_the_state_that_adds_its_tag_and_the_state_before() {
    let record = bind(&index(), blank(5), Check::None, None, None);
    assert_eq!(record.binding, Binding::Bound);
    assert_eq!(
        record.state_after,
        Some(StateRef {
            ordinal: 1,
            state_id: 12
        })
    );
    assert_eq!(record.state_before, Some(0));
    assert_eq!(record.body_key, None);
}

#[test]
fn a_feature_without_a_tag_is_unbound() {
    let record = bind(&index(), blank(99), Check::None, None, None);
    assert_eq!(record.binding, unbound(UnboundReason::NoTag));
    assert_eq!(record.state_after, None);
    assert_eq!(record.state_before, None);
    let split = bind(&index(), blank(99), Check::Split, Some(9), None);
    assert_eq!(split.binding, unbound(UnboundReason::NoTag));
}

#[test]
fn a_split_needs_a_body_key_that_leaves_between_the_two_states() {
    let bound = bind(&index(), blank(5), Check::Split, Some(9), None);
    assert_eq!(bound.binding, Binding::Bound);
    assert_eq!(bound.body_key, Some(9));
    // The key stays in both states, or is in neither, or only appears.
    for key in [7, 3] {
        let record = bind(&index(), blank(5), Check::Split, Some(key), None);
        assert_eq!(
            record.binding,
            unbound(UnboundReason::BodyKeyMismatch),
            "{key}"
        );
    }
    let unresolved = bind(&index(), blank(5), Check::Split, None, None);
    assert_eq!(
        unresolved.binding,
        unbound(UnboundReason::BodyKeyUnresolved)
    );
}

#[test]
fn a_base_needs_a_body_key_that_appears_between_the_two_states() {
    let bound = bind(&index(), blank(5), Check::Base, Some(7), None);
    assert_eq!(bound.binding, Binding::Bound);
    assert_eq!(bound.body_key, Some(7));
    for key in [9, 3] {
        let record = bind(&index(), blank(5), Check::Base, Some(key), None);
        assert_eq!(
            record.binding,
            unbound(UnboundReason::BodyKeyMismatch),
            "{key}"
        );
    }
    // Source 6 is added in the newest state, which keeps key 7 from the state
    // before it.
    let kept = bind(&index(), blank(6), Check::Base, Some(7), None);
    assert_eq!(kept.binding, unbound(UnboundReason::BodyKeyMismatch));
}

#[test]
fn a_body_check_at_the_oldest_state_has_no_predecessor() {
    let record = bind(&index(), blank(8), Check::Base, Some(9), None);
    assert_eq!(record.state_before, None);
    assert_eq!(record.binding, unbound(UnboundReason::NoPredecessor));
    let plain = bind(&index(), blank(8), Check::None, None, None);
    assert_eq!(plain.binding, Binding::Bound);
    assert_eq!(plain.state_before, None);
}

#[test]
fn a_stated_result_key_records_a_body_key_the_state_after_holds() {
    // Source 5 first appears in state 1, whose body records hold key 7.
    let bound = bind(&index(), blank(5), Check::None, None, Some(7));
    assert_eq!(bound.binding, Binding::Bound);
    assert_eq!(bound.result_key, Some(7));
    assert_eq!(bound.body_key, None);
    // A stated key that no body record of the state has states nothing.
    let absent = bind(&index(), blank(5), Check::None, None, Some(9));
    assert_eq!(absent.binding, Binding::Bound);
    assert_eq!(absent.result_key, None);
    // A stated key that shares the state with another body still states the
    // result. The other key does too, and a key the state does not hold does not.
    let mut shared = index();
    shared.states[1].body_keys.push(9);
    let among = bind(&shared, blank(5), Check::None, None, Some(7));
    assert_eq!(among.binding, Binding::Bound);
    assert_eq!(among.result_key, Some(7));
    let other = bind(&shared, blank(5), Check::None, None, Some(9));
    assert_eq!(other.result_key, Some(9));
    let missing = bind(&shared, blank(5), Check::None, None, Some(3));
    assert_eq!(missing.result_key, None);
}

#[test]
fn a_stated_result_key_records_the_sole_body_at_the_oldest_state() {
    // Source 8 first appears in the oldest state, whose body records hold key 9.
    let bound = bind(&index(), blank(8), Check::None, None, Some(9));
    assert_eq!(bound.binding, Binding::Bound);
    assert_eq!(bound.state_before, None);
    assert_eq!(bound.result_key, Some(9));
}

fn token() -> cadmpeg_ir::ids::IdentityKey {
    cadmpeg_ir::identity_key!("fixture")
}

/// A surface-body wrapper record at `ordinal`.
fn wrapper_property(ordinal: u32) -> PmDcFeatureProperty {
    Located::new(
        PmDcFeaturePropertyPayload {
            save_version_major: 18,
            header: test_header(),
            kind: PmDcFeaturePropertyKind::SurfaceBody {
                body: PmDcReference::from_packed(ordinal),
            },
        },
        RecordTypeId::from_bytes(SURFACE_BODY_TYPE),
        token(),
        ordinal,
    )
}

fn source(ordinal: u32, source_index: u32, slots: &[(usize, u32)]) -> PmDcFeature {
    let feature = test_feature(ordinal, if slots.is_empty() { 0 } else { 3 }, slots);
    let mut feature = Located::new(
        (*feature).clone(),
        RecordTypeId::from_bytes(crate::feature::FEATURE_TYPE),
        token(),
        ordinal,
    );
    feature.edit(|payload| payload.header.source_index = source_index);
    feature
}

fn node(feature: &PmDcFeature, family: &str) -> Node {
    Node::new(
        &feature.identity,
        feature.id(),
        0,
        None,
        NodeKind::Feature(family.to_owned()),
    )
    .expect("node")
}

/// The record of a Base.
fn base_record() -> crate::feature::operation::Operation {
    crate::feature::operation::Operation::Stored {
        keys: Vec::new(),
        bodies: Vec::new(),
    }
}

/// The record of a blind extrusion.
fn extrude_record() -> crate::feature::operation::Operation {
    use crate::feature::operation::{BodyBoolean, Extent, ExtrudeOrigin, Side, Termination};
    crate::feature::operation::Operation::Extrude {
        profile_normal: None,
        profile: crate::feature::maps::ProfileRead::Native("profile".to_owned()),
        direction: cadmpeg_ir::units::UnitVector3::Z_AXIS,
        origin: ExtrudeOrigin::ProfilePlane,
        extent: Box::new(Extent::One(Side {
            termination: Termination::Blind(
                cadmpeg_ir::scalar::NonZeroLength::new(1.0).expect("length"),
            ),
            draft: None,
        })),
        op: BodyBoolean::NewBody,
        solid: true,
        bodies: crate::feature::maps::BodyOperand::set(Vec::new()),
    }
}

fn wrapper_link(wrapper: &PmDcFeatureProperty, link: &PmDcKernelEntityLink) -> WrapperLink {
    WrapperLink {
        id: format!("body-wrapper-link#{}", wrapper.identity.record_ordinal),
        wrapper: wrapper.id(),
        link: link.id(),
        reference: PmDcReference::new(1, false).expect("reference"),
    }
}

#[test]
fn the_join_resolves_split_and_base_body_keys_through_their_links() {
    let split = source(1, 5, &[]);
    let base = source(2, 5, &[(0, 11), (1, 12)]);
    let native_base = source(3, 6, &[(0, 11), (1, 13)]);
    let plain = source(4, 6, &[]);
    let untagged = source(5, 77, &[]);
    let wrappers = [10, 11, 12, 13].map(wrapper_property);
    let links = [
        body_entity_link(token(), 20, 9),
        body_entity_link(token(), 21, 7),
    ];
    let model = [
        node(&split, "Split"),
        node(&base, "Base"),
        node(&native_base, "Base"),
        node(&plain, "Extrude"),
        node(&untagged, "Extrude"),
    ];
    let joins = [
        wrapper_link(&wrappers[0], &links[0]),
        wrapper_link(&wrappers[2], &links[1]),
        wrapper_link(&wrappers[3], &links[1]),
    ];
    let split_id = split.id();
    let features = [split, base, native_base, plain, untagged];
    let mut operations = BTreeMap::new();
    operations.insert(
        split_id,
        crate::feature::operation::Operation::SplitBody {
            targets: crate::feature::maps::BodyOperand::one(wrappers[0].id()),
            tool: crate::feature::operation::SplitTool::Surface {
                native: "tool".to_owned(),
            },
            extend: None,
        },
    );
    operations.insert(features[1].id(), base_record());
    for feature in &features[3..] {
        operations.insert(feature.id(), extrude_record());
    }
    let inputs = |wrapper_links| Inputs {
        results: &[],
        features: &features,
        nodes: Nodes {
            nodes: &model,
            operations: &operations,
        },
        kernel_links: &links,
        wrapper_links,
        properties: &wrappers,
    };
    let records = join(&index(), &inputs(&joins));
    let summary: Vec<_> = records
        .iter()
        .map(|record| (record.kind.as_str(), record.binding, record.body_key))
        .collect();
    // Source 5 first appears in state 1, which gains key 7 and loses key 9.
    // Source 6 first appears in state 2, which keeps key 7.
    assert_eq!(
        summary,
        [
            (SPLIT_TAG, Binding::Bound, Some(9)),
            (BASE_TAG, Binding::Bound, Some(7)),
            (
                NATIVE_BASE_KIND,
                unbound(UnboundReason::BodyKeyMismatch),
                Some(7)
            ),
            ("extrude", Binding::Bound, None),
            ("extrude", unbound(UnboundReason::NoTag), None),
        ]
    );
    let carrier = ActiveCarrierRecord::NotApplicable {
        id: "fixture".to_owned(),
    };
    assert!(validate(&records, &features, &carrier)
        .iter()
        .all(|finding| finding.contains("active carrier")));

    // Without a link join the body key is unresolved. A Split or Base is never
    // bound by the movement of a key alone.
    let unjoined = join(&index(), &inputs(&[]));
    assert_eq!(
        unjoined[0].binding,
        unbound(UnboundReason::BodyKeyUnresolved)
    );
    assert_eq!(
        unjoined[1].binding,
        unbound(UnboundReason::BodyKeyUnresolved)
    );

    // A Base whose property vector is not the two-wrapper form has no result wrapper.
    let short = source(2, 5, &[(0, 11)]);
    let features = [short];
    let model = [node(&features[0], "Base")];
    let operations = BTreeMap::from([(features[0].id(), base_record())]);
    let records = join(
        &index(),
        &Inputs {
            results: &[],
            features: &features,
            nodes: Nodes {
                nodes: &model,
                operations: &operations,
            },
            kernel_links: &links,
            wrapper_links: &joins,
            properties: &wrappers,
        },
    );
    assert_eq!(
        records[0].binding,
        unbound(UnboundReason::BodyKeyUnresolved)
    );
}

#[test]
fn a_split_with_a_local_target_binds_through_its_wrapper_link() {
    let split = source(1, 5, &[]);
    let wrappers = [wrapper_property(10)];
    let links = [body_entity_link(token(), 20, 9)];
    let model = [node(&split, "Split")];
    let joins = [wrapper_link(&wrappers[0], &links[0])];
    let split_id = split.id();
    let features = [split];
    let mut operations = BTreeMap::new();
    operations.insert(
        split_id,
        crate::feature::operation::Operation::SplitBody {
            targets: crate::feature::maps::BodyOperand::local(
                wrappers[0].id(),
                vec![wrappers[0].id()],
            ),
            tool: crate::feature::operation::SplitTool::Surface {
                native: "tool".to_owned(),
            },
            extend: None,
        },
    );
    let records = join(
        &index(),
        &Inputs {
            results: &[],
            features: &features,
            nodes: Nodes {
                nodes: &model,
                operations: &operations,
            },
            kernel_links: &links,
            wrapper_links: &joins,
            properties: &wrappers,
        },
    );
    // Source 5 first appears in state 1, which loses key 9.
    assert_eq!(records[0].binding, Binding::Bound);
    assert_eq!(records[0].body_key, Some(9));
}

#[test]
fn the_join_records_a_stated_result_key_that_is_the_sole_body() {
    let extrude = source(1, 5, &[]);
    let properties = [wrapper_property(10)];
    let wrapper = &properties[0];
    let model = [node(&extrude, "Extrude")];
    let features = [extrude];
    let operations = BTreeMap::from([(features[0].id(), extrude_record())]);
    let results = [crate::feature::result::FeatureResult {
        output_of: model[0].id.clone(),
        bodies: vec![cadmpeg_core::text::NonBlankString::new(wrapper.id()).expect("wrapper")],
        edges: Vec::new(),
        native_ref: "collection".to_owned(),
    }];
    let join_with = |kernel_links: &[PmDcKernelEntityLink], wrapper_links: &[WrapperLink]| {
        join(
            &index(),
            &Inputs {
                features: &features,
                nodes: Nodes {
                    nodes: &model,
                    operations: &operations,
                },
                kernel_links,
                wrapper_links,
                properties: &properties,
                results: &results,
            },
        )
    };
    // The wrapper joins to key 7, which state 1 holds: source 5 first appears
    // in state 1.
    let kernel_link = body_entity_link(token(), 20, 7);
    let joins = [wrapper_link(wrapper, &kernel_link)];
    let records = join_with(std::slice::from_ref(&kernel_link), &joins);
    assert_eq!(records[0].binding, Binding::Bound);
    assert_eq!(records[0].result_key, Some(7));
    // A wrapper that joins to key 9, which no body record of state 1 has,
    // states nothing.
    let far_link = body_entity_link(token(), 21, 9);
    let far_joins = [wrapper_link(wrapper, &far_link)];
    let records = join_with(std::slice::from_ref(&far_link), &far_joins);
    assert_eq!(records[0].binding, Binding::Bound);
    assert_eq!(records[0].result_key, None);
    // A result whose wrapper has no link join states nothing.
    let records = join_with(std::slice::from_ref(&kernel_link), &[]);
    assert_eq!(records[0].binding, Binding::Bound);
    assert_eq!(records[0].result_key, None);
}

#[test]
fn a_validated_arena_refuses_a_forged_record() {
    let features = [source(1, 5, &[])];
    let model = [node(&features[0], "Extrude")];
    let inputs = Inputs {
        results: &[],
        features: &features,
        nodes: Nodes {
            nodes: &model,
            operations: &BTreeMap::new(),
        },
        kernel_links: &[],
        wrapper_links: &[],
        properties: &[],
    };
    let carrier = ActiveCarrierRecord::Unavailable {
        id: "fixture".to_owned(),
        detail: "none".to_owned(),
    };
    let records = join(&index(), &inputs);
    let ok: Vec<_> = validate(&records, &features, &carrier);
    assert_eq!(ok.len(), 1, "{ok:?}");
    let selected = |records: &[FeatureHistoryState]| {
        validate(records, &features, &carrier)
            .into_iter()
            .filter(|finding| !finding.contains("active carrier"))
            .collect::<Vec<_>>()
    };
    assert!(selected(&records).is_empty());
    let mut stored_result = records.clone();
    stored_result[0].body_key = Some(7);
    assert!(selected(&stored_result).is_empty());
    let mut unchecked_split = records.clone();
    unchecked_split[0].kind = SPLIT_TAG.to_owned();
    assert_eq!(selected(&unchecked_split).len(), 1);
    let mut wrong_source = records.clone();
    wrong_source[0].source_index = 6;
    assert_eq!(selected(&wrong_source).len(), 1);
    let mut wrong_order = records.clone();
    wrong_order[0].state_before = Some(0);
    wrong_order[0].state_after = Some(StateRef {
        ordinal: 2,
        state_id: 13,
    });
    assert_eq!(selected(&wrong_order).len(), 1);
    let mut repeated = records.clone();
    repeated.push(records[0].clone());
    assert!(selected(&repeated).len() >= 2);
    let mut no_state = records.clone();
    no_state[0].state_after = None;
    no_state[0].state_before = None;
    assert_eq!(selected(&no_state).len(), 1);
}

/// The source indices of a naming tag, without its stored schema.
fn naming_sources(record: &Record) -> Option<Vec<u32>> {
    naming_tag(record).map(|(_, sources)| sources)
}

#[test]
fn the_schema_assumption_counts_retained_states_whether_bound_or_not() {
    let mut mismatched = index();
    mismatched.schema_mismatch = BTreeSet::from([5, 6]);
    let state = StateRef {
        ordinal: 1,
        state_id: 12,
    };
    let mut bound = blank(1);
    bound.source_index = 5;
    bound.state_after = Some(state);
    let mut unresolved = blank(2);
    unresolved.source_index = 6;
    unresolved.state_after = Some(state);
    unresolved.binding = unbound(UnboundReason::BodyKeyUnresolved);
    // A feature with a retained state from a tag of the carrier schema.
    let mut matching = blank(3);
    matching.source_index = 8;
    matching.state_after = Some(state);
    // A listed source with no retained state.
    let mut stateless = blank(4);
    stateless.source_index = 5;
    stateless.state_after = None;
    stateless.binding = unbound(UnboundReason::NoTag);
    assert_eq!(
        schema_assumed(&[bound, unresolved, matching, stateless], &mismatched),
        2
    );
}

#[test]
fn a_binding_through_a_tag_of_another_schema_states_the_assumption() {
    // A tag keeps its stored schema, which classify reports with its sources.
    let tag = tagged(
        "NMx_Generated_Brep_tag-NMx_Brep_Name_tag-NMx_Brep_tag-NamingMatching-attrib",
        &[
            Token::Long(99),
            Token::Long(1),
            Token::Long(7),
            Token::Long(-1),
        ],
    );
    assert_eq!(naming_tag(&tag), Some((99, vec![7])));
    assert_eq!(classify(&tag), Some(Class::Naming(99, vec![7])));
    let notes = losses(&Projection {
        records: Vec::new(),
        unread: None,
        schema_assumed: 2,
        bodies: crate::feature::history_bodies::Built::default(),
        step_effects: BTreeMap::new(),
    });
    assert_eq!(notes.len(), 1);
    assert_eq!(
        notes[0].code.local_code(),
        "source.kernel-history-tag-schema-assumed"
    );
    assert!(notes[0].message.starts_with("2 feature(s)"));
}

#[test]
fn losses_count_unbound_split_and_base_features_and_unread_chains() {
    let mut record = blank(1);
    record.kind = SPLIT_TAG.to_owned();
    record.binding = unbound(UnboundReason::NoTag);
    let mut plain = blank(2);
    plain.kind = "extrude".to_owned();
    plain.binding = unbound(UnboundReason::NoTag);
    let notes = losses(&Projection {
        records: vec![record, plain],
        unread: None,
        schema_assumed: 0,
        bodies: crate::feature::history_bodies::Built::default(),
        step_effects: BTreeMap::new(),
    });
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].code.local_code(), "feature.history-state-unbound");
    assert_eq!(
        unread_note(Unread::Unclosed).code.local_code(),
        "source.kernel-history-unclosed"
    );
    assert_eq!(
        unread_note(Unread::Bounded).code.local_code(),
        "source.kernel-history-bounded"
    );
    assert!(losses(&Projection {
        records: Vec::new(),
        unread: None,
        schema_assumed: 0,
        bodies: crate::feature::history_bodies::Built::default(),
        step_effects: BTreeMap::new(),
    })
    .is_empty());
}

#[test]
fn result_wrapper_link_supplies_a_non_base_feature_body_key() {
    let feature = source(1, 6, &[]);
    let wrappers = [wrapper_property(10)];
    let links = [body_entity_link(token(), 20, 7)];
    let joins = [wrapper_link(&wrappers[0], &links[0])];
    let model = [node(&feature, "Extrude")];
    let operations = BTreeMap::from([(feature.id(), extrude_record())]);
    let results = [crate::feature::result::FeatureResult::new(
        &feature.identity,
        vec![cadmpeg_core::text::NonBlankString::new(wrappers[0].id()).unwrap()],
        wrappers[0].id(),
    )
    .unwrap()
    .unwrap()];
    let features = [feature];
    let records = join(
        &index(),
        &Inputs {
            results: &results,
            features: &features,
            nodes: Nodes {
                nodes: &model,
                operations: &operations,
            },
            kernel_links: &links,
            wrapper_links: &joins,
            properties: &wrappers,
        },
    );
    assert_eq!(records[0].binding, Binding::Bound);
    assert_eq!(records[0].body_key, Some(7));
}
