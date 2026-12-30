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

fn longs(values: &[i64]) -> Vec<Token> {
    values.iter().copied().map(Token::Long).collect()
}

fn tagged(name: &str, rest: &[Token]) -> Record {
    let mut tokens = entity_head(1);
    tokens.extend_from_slice(rest);
    record(0, name, tokens)
}

fn custom(family: &str, values: &[i64]) -> Record {
    let mut rest = vec![Token::Str(family.to_owned())];
    rest.extend(longs(values));
    tagged("ATTRIB_CUSTOM-attrib", &rest)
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
fn a_base_and_an_import_tag_name_the_sources_of_their_faces() {
    let sources = |family: &str, values: &[i64]| naming_tag(&custom(family, values));
    for family in ["INV_NMX_BASE_TAG", "INV_NMX_IMPORT_TAG"] {
        assert_eq!(
            sources(family, &[1, 44, 1, 60, -1, 7]),
            Some((44, vec![60]))
        );
        assert_eq!(
            sources(family, &[1, 44, 2, 60, -1, 61, 3, 7]),
            Some((44, vec![60, 61]))
        );
        assert_eq!(sources(family, &[1, 44, 2, 60, -1]), None);
    }
    assert_eq!(sources("INV_NMX_BASE", &[1, 44, 1, 60, -1, 7]), None);
}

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

#[derive(Clone, Copy, Default)]
struct Break {
    /// Drop the last change of the oldest state, which leaves slot 1 live.
    open_chain: bool,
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
        out[middle + 13] = 0x7f;
    }
    out
}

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
fn a_scan_charges_an_older_state_for_its_changes_and_body_keys() {
    let bytes = carrier(RefWidth::Eight, Break::default());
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
fn a_split_needs_a_body_key_that_leaves_between_the_two_states() {
    let bound = bind(&index(), blank(5), Check::Split, Some(9), None);
    assert_eq!(bound.binding, Binding::Bound);
    assert_eq!(bound.body_key, Some(9));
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
    let kept = bind(&index(), blank(6), Check::Base, Some(7), None);
    assert_eq!(kept.binding, unbound(UnboundReason::BodyKeyMismatch));
}

#[test]
fn a_stated_result_key_records_a_body_key_the_state_after_holds() {
    let bound = bind(&index(), blank(5), Check::None, None, Some(7));
    assert_eq!(bound.binding, Binding::Bound);
    assert_eq!(bound.result_key, Some(7));
    assert_eq!(bound.body_key, None);
    let absent = bind(&index(), blank(5), Check::None, None, Some(9));
    assert_eq!(absent.binding, Binding::Bound);
    assert_eq!(absent.result_key, None);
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

fn token() -> cadmpeg_ir::ids::IdentityKey {
    cadmpeg_ir::identity_key!("fixture")
}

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

fn base_record() -> crate::feature::operation::Operation {
    crate::feature::operation::Operation::Stored {
        keys: Vec::new(),
        bodies: Vec::new(),
    }
}

fn extrude_record() -> crate::feature::operation::Operation {
    use crate::feature::operation::{BodyBoolean, Extent, ExtrudeOrigin, Side, Termination};
    crate::feature::operation::Operation::Extrude {
        profile_normal: None,
        profile: crate::feature::maps::ProfileRead::Native("profile".to_owned()),
        direction: cadmpeg_ir::scalar::UnitVector3::Z_AXIS,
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

    let unjoined = join(&index(), &inputs(&[]));
    assert_eq!(
        unjoined[0].binding,
        unbound(UnboundReason::BodyKeyUnresolved)
    );
    assert_eq!(
        unjoined[1].binding,
        unbound(UnboundReason::BodyKeyUnresolved)
    );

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

#[test]
fn each_reader_that_a_work_limit_cut_charges_one_loss() {
    let projection = Projection {
        cut: vec![
            (StateReader::TreatmentEdges, 2),
            (StateReader::StepEffects, 1),
        ],
        ..Projection::without_records(None)
    };
    let codes = losses(&projection)
        .into_iter()
        .map(|loss| loss.code)
        .collect::<Vec<_>>();
    assert_eq!(
        codes,
        [
            crate::loss::InventorLossCode::FeatureInputStateBounded.kind(),
            crate::loss::InventorLossCode::FeatureInputStateBounded.kind(),
        ]
    );
}

#[test]
fn schema_44_split_naming_tags_bind_their_sources() {
    for family in [
        "INV_NMX_SPLIT_VERTEX_TAG",
        "INV_NMX_SPLIT_EDGE_TAG",
        "INV_NMX_SPLIT_FACE_TAG",
    ] {
        assert_eq!(
            naming_tag(&custom(family, &[1, 44, 1, 60, -1])),
            Some((44, vec![60])),
            "{family}"
        );
    }
}

#[test]
fn given_up_history_body_emits_one_loss_without_split_base_attribution() {
    use super::super::history_bodies::{Built, Open, Unbuilt};
    use crate::loss::InventorLossCode;
    let body = cadmpeg_ir::ids::Identity::new("inventor:history-body:nest#h0000").expect("id");
    let projection_with = |bodies| Projection {
        schema_assumed: 0,
        records: Vec::new(),
        unread: None,
        cut: Vec::new(),
        bodies,
        step_effects: BTreeMap::new(),
    };

    let mut not_closed = Built::default();
    not_closed.outcome.open[Open::Kind.slot()] = 1;
    not_closed.unbuilt.push((
        body.clone(),
        Unbuilt::NotClosed(Open::Kind),
        "inventor:pmdc:feature#segment-6".to_owned(),
    ));
    let notes = losses(&projection_with(not_closed));
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(
        notes[0].code,
        InventorLossCode::FeatureHistoryBodyNotClosed.kind()
    );
    assert_eq!(notes[0].entity.as_deref(), Some(body.as_str()));
    assert!(!notes[0].message.contains("Split and Base"), "{notes:?}");

    let mut unbuilt_undecoded = Built::default();
    unbuilt_undecoded.outcome.undecoded = 1;
    unbuilt_undecoded.unbuilt.push((
        body.clone(),
        Unbuilt::Undecoded,
        "inventor:pmdc:feature#segment-6".to_owned(),
    ));
    let notes = losses(&projection_with(unbuilt_undecoded));
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(
        notes[0].code,
        InventorLossCode::FeatureHistoryBodyUndecoded.kind()
    );
    assert_eq!(notes[0].entity.as_deref(), Some(body.as_str()));

    let mut absent_ok_none = Built::default();
    absent_ok_none.outcome.undecoded = 1;
    let notes = losses(&projection_with(absent_ok_none));
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(
        notes[0].code,
        InventorLossCode::FeatureHistoryBodyUndecoded.kind()
    );
    assert_eq!(notes[0].count, Some(1));
    assert!(!notes[0].message.contains("Split and Base"), "{notes:?}");

    let mut both = Built::default();
    both.outcome.undecoded = 2;
    both.unbuilt.push((
        body.clone(),
        Unbuilt::Undecoded,
        "inventor:pmdc:feature#segment-6".to_owned(),
    ));
    let notes = losses(&projection_with(both));
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert!(notes
        .iter()
        .all(|note| note.code == InventorLossCode::FeatureHistoryBodyUndecoded.kind()));
    assert_eq!(notes[0].count, Some(1));
    assert_eq!(notes[1].entity.as_deref(), Some(body.as_str()));
}

#[test]
fn frame_carrier_reads_acis_and_asm_history_chains() {
    use cadmpeg_asm::kernel_header::KernelFamily;

    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let asm_stream =
        crate::test_support::history_carrier::introducing_carrier_bytes(RefWidth::Four, 38, 17, 9);
    let mut acis_stream = asm_stream.clone();
    assert!(acis_stream.starts_with(b"ASM BinaryFile4"));
    acis_stream[..b"ACIS BinaryFile".len()].copy_from_slice(b"ACIS BinaryFile");
    acis_stream[15..19].copy_from_slice(&21_800_u32.to_le_bytes());

    for (family, stream) in [
        (KernelFamily::Asm, asm_stream),
        (KernelFamily::Acis, acis_stream),
    ] {
        let payload = crate::test_support::history_carrier::framed_carrier(&stream);
        let (ctx, view) =
            DecodeContext::from_root_bytes(&payload, &arena, &policy).expect("carrier fits policy");
        let carrier =
            crate::kernel::parse_carrier(view, &cadmpeg_ir::identity_key!("seg"), 1, 0, 18)
                .expect("carrier parses");
        assert_eq!(carrier.family, family);
        let Framing::Framed(framed) = frame_carrier(&ctx, &carrier).expect("frame carrier") else {
            panic!("expected {family:?} carrier history chain to frame");
        };
        let Prepared::Ready(chain) =
            prepare(&ctx, &framed, carrier.bytes.window(), RefWidth::Four, None).expect("prepare")
        else {
            panic!("expected {family:?} carrier history chain to prepare");
        };
        let Reading::Read(index) = index_chain(&chain, 38, MAX_STATE_SCAN_WORK) else {
            panic!("expected {family:?} carrier history chain to index");
        };
        assert_eq!(index.first.get(&17), Some(&1));
    }
}
