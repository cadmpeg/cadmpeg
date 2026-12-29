// SPDX-License-Identifier: Apache-2.0

use super::{
    layout, parse, Bases, Layout, NameSlot, OperationLayout, Parsed, BODY_TYPE, COMPONENT_GUID,
    CONTEXT_TYPE, JOINT_TYPE_GUID, KIND, OCCURRENCE_PLACEMENT_TYPE_GUID, OPERATION_KIND,
    SKETCH_TYPE,
};
use crate::design::decode::external_derive::{ExternalDeriveVersion, EXTERNAL_DERIVE_TYPE};
use crate::design::test_support::design_type;
use crate::layout::indexed_design_record_header;
use crate::loss::F3dLossCode;
use crate::test_support::body_map_fixture::f3d_with_breps_design_and_assets;
use crate::test_support::streams_fixture::design_metastream_with_records;
use crate::test_support::{indexed_header, lp_utf16, push_reference_u64};
use cadmpeg_f3d_native::records::feature::derived_context::{
    DerivedContextForm, DesignDerivedContext, DesignDerivedContextScope, DesignDerivedIdentity,
    DesignDerivedListed, DesignDerivedSource, DesignDerivedSourceKind, ZERO_GUID,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_test_support::bytes::push_lp;

const RECORD: u32 = 470;
/// The entity that the type table lists for `RECORD`.
const ENTITY: u64 = 470;
const ASSET: &str = "1111abcd-2222-4333-8444-555555555555";
const OTHER_ASSET: &str = "9999abcd-2222-4333-8444-555555555555";
/// The value of each GUID that the reader does not keep.
const UNKEPT: &str = "ffffabcd-2222-4333-8444-555555555555";
const URN: &str = "urn:adsk.wipprod:fs.file:vf.abc?version=3";
const OTHER_URN: &str = "urn:adsk.wipprod:fs.file:vf.xyz?version=3";
/// The Body-container owner record that `RECORD` names.
const OWNER: u32 = 472;
const TAG: [u8; 3] = *b"256";
const KEY: u64 = 7;

/// A source element of a scope: its record, and whether it has the source
/// identity of the root component element. A record of `SKETCH` or more is a sketch.
type Body = (u64, bool);
const SKETCH: u64 = 1000;

const OPERATION_BASE_TYPE_GUID: &str = "A2052F46-21B4-4AAA-9AF1-C371F0AB6CAB";

/// A frame, and the offsets of its bytes that have one value.
#[derive(Clone)]
struct Frame {
    bytes: Vec<u8>,
    fixed: Vec<usize>,
    /// Whether each reference stores the type of its target after the index.
    inline: bool,
}

impl Frame {
    fn new(inline: bool) -> Self {
        Self {
            bytes: Vec::new(),
            fixed: Vec::new(),
            inline,
        }
    }

    fn fixed(&mut self, bytes: &[u8]) {
        self.fixed
            .extend(self.bytes.len()..self.bytes.len() + bytes.len());
        self.bytes.extend_from_slice(bytes);
    }

    /// A GUID that the reader does not keep. Its first hyphen has one value.
    fn guid(&mut self) {
        self.fixed.push(self.bytes.len() + 4 + 2 * 8);
        self.text(UNKEPT);
    }

    fn text(&mut self, text: &str) {
        lp_utf16(&mut self.bytes, text);
    }

    fn reference(&mut self, target: u32) {
        if self.inline {
            self.fixed(&[1]);
            self.bytes
                .extend_from_slice(&u64::from(target).to_le_bytes());
            push_lp(&mut self.bytes, UNKEPT);
            self.fixed(&[0; 2]);
            return;
        }
        let at = self.bytes.len();
        push_reference_u64(&mut self.bytes, u64::from(target));
        self.fixed.extend([at, at + 9, at + 10]);
    }

    fn element(&mut self, form: DerivedContextForm, (record, in_source): Body, type_guid: &str) {
        self.fixed(&[1]);
        self.bytes.extend_from_slice(&record.to_le_bytes());
        if self.inline {
            push_lp(&mut self.bytes, type_guid);
        }
        self.fixed(&[1]);
        if form == DerivedContextForm::Urn {
            self.bytes.extend_from_slice(&[0; 4]);
            self.text(if in_source { ASSET } else { OTHER_ASSET });
        } else {
            let key = if in_source { KEY } else { KEY + 1 };
            self.bytes.extend_from_slice(&key.to_le_bytes());
        }
        self.fixed(&[0]);
        if !self.inline {
            push_lp(&mut self.bytes, type_guid);
        }
        if form == DerivedContextForm::Urn {
            self.text(UNKEPT);
            self.fixed(&[1]);
            self.text(UNKEPT);
            self.text(if in_source { URN } else { OTHER_URN });
        } else {
            self.fixed(&[0]);
        }
    }
}

fn frame(
    form: DerivedContextForm,
    asset: &str,
    plain: &[u32],
    entries: &[(u32, &[Option<Body>])],
) -> Frame {
    let mut frame = Frame::new(false);
    indexed_header(&mut frame.bytes, TAG, RECORD);
    assert_eq!(frame.bytes.len(), indexed_design_record_header::LEN);
    frame.fixed(&[0; 10]);
    frame.guid();
    frame.reference(482);
    frame.reference(OWNER);
    frame.guid();
    frame
        .bytes
        .extend_from_slice(&0x5d55_2347_4504_4334u64.to_le_bytes());
    match form {
        DerivedContextForm::Name => {}
        DerivedContextForm::Key => frame.fixed(&[0; 8]),
        DerivedContextForm::Urn => frame.fixed(&[0; 4]),
    }
    frame.text(asset);
    if form == DerivedContextForm::Name {
        frame.fixed(&[0]);
    } else {
        frame.element(form, (3, true), COMPONENT_GUID);
    }
    frame.text("Source v17");
    if form == DerivedContextForm::Name {
        frame.fixed(&[0]);
    }
    frame.fixed(&[0, 1, 0, 0, 0, 0]);
    let count = |count: usize| u32::try_from(count).unwrap().to_le_bytes();
    frame.bytes.extend_from_slice(&count(plain.len()));
    for scope in plain {
        frame.reference(*scope);
    }
    frame.reference(479);
    frame.fixed(&[0; 8]);
    frame.bytes.extend_from_slice(&count(entries.len()));
    for (scope, sources) in entries {
        frame.reference(*scope);
        frame.fixed(&count(sources.len()));
        for source in *sources {
            match source {
                Some(body) if body.0 < SKETCH => frame.element(form, *body, BODY_TYPE),
                Some(sketch) => frame.element(form, *sketch, SKETCH_TYPE),
                None => frame.fixed(&[0]),
            }
        }
        frame.reference(485);
    }
    frame.fixed(&[0; 20]);
    frame.fixed(&[3, 0, 0, 0]);
    frame.text(ZERO_GUID);
    frame.fixed(&[0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF]);
    frame.text(KIND);
    frame.bytes.extend_from_slice(&2u32.to_le_bytes());
    frame.fixed(&[0; 8]);
    let scopes = plain
        .iter()
        .copied()
        .chain(entries.iter().map(|(scope, _)| *scope))
        .collect::<Vec<_>>();
    if scopes.is_empty() {
        frame.bytes.extend_from_slice(&count(0));
    } else {
        frame.bytes.extend_from_slice(&count(scopes.len() + 1));
        frame.reference(RECORD);
        for scope in &scopes {
            frame.reference(*scope);
        }
    }
    frame.fixed(&[0; 3]);
    frame.reference(478);
    frame.fixed(&[0, 0xFF, 0xFF, 0xFF, 0xFF]);
    frame.bytes.extend_from_slice(&177u32.to_le_bytes());
    frame.bytes.extend_from_slice(&0.0254f64.to_le_bytes());
    frame.bytes.extend_from_slice(&177u32.to_le_bytes());
    frame.reference(477);
    frame.fixed(&[0; 2]);
    frame.reference(476);
    if scopes.is_empty() {
        frame.fixed(&[0]);
    } else {
        frame.reference(RECORD);
    }
    frame.fixed(&[0]);
    frame
}

fn scope(
    form: DerivedContextForm,
    scope_record_index: u32,
    sources: &[Option<Body>],
) -> DesignDerivedContextScope {
    let other = if form == DerivedContextForm::Urn {
        DesignDerivedIdentity::File {
            segment: 0,
            asset: OTHER_ASSET.to_owned(),
            version_urn: Some(OTHER_URN.to_owned()),
        }
    } else {
        DesignDerivedIdentity::Occurrence(KEY + 1)
    };
    let source = |(record_index, matches_source_identity)| DesignDerivedSource {
        kind: if record_index < SKETCH {
            DesignDerivedSourceKind::Body
        } else {
            DesignDerivedSourceKind::Sketch
        },
        record_index,
        matches_source_identity: Some(matches_source_identity),
        other_identity: (!matches_source_identity).then(|| other.clone()),
    };
    DesignDerivedContextScope {
        scope_record_index,
        sources: sources.iter().map(|named| named.map(source)).collect(),
    }
}

#[test]
fn a_record_states_the_document_that_it_names_and_the_scopes_of_both_runs() {
    for (form, urn) in [
        (DerivedContextForm::Key, None),
        (DerivedContextForm::Urn, Some(URN.to_owned())),
    ] {
        let entries: [(u32, &[Option<Body>]); 4] = [
            (490, &[Some((855, true))]),
            (492, &[Some((856, false))]),
            (494, &[None]),
            (496, &[Some((857, true)), None, Some((SKETCH, true))]),
        ];
        let frame = frame(form, ASSET, &[486, 488], &entries);
        assert_eq!(
            parse(&frame.bytes, RECORD, form),
            Some(Parsed {
                owner_record: Some(OWNER),
                ordinal: 2,
                source_name: "Source v17".to_owned(),
                source_asset: Some(ASSET.to_owned()),
                source_version_urn: urn,
                scopes: vec![
                    scope(form, 486, &[]),
                    scope(form, 488, &[]),
                    scope(form, 490, entries[0].1),
                    scope(form, 492, entries[1].1),
                    scope(form, 494, entries[2].1),
                    scope(form, 496, entries[3].1),
                ],
                component_scopes: Vec::new(),
                component_sources: Vec::new(),
                listed_sources: Vec::new(),
            })
        );
    }
}

/// A record without a root component element has no identity to compare.
#[test]
fn a_body_of_a_record_without_a_root_element_compares_with_no_identity() {
    let frame = frame(
        DerivedContextForm::Name,
        ASSET,
        &[],
        &[(490, &[Some((855, true))])],
    );
    assert_eq!(
        matches_source_identity(&frame.bytes, DerivedContextForm::Name),
        None
    );
    let parsed = parse(&frame.bytes, RECORD, DerivedContextForm::Name).unwrap();
    assert_eq!(
        parsed.scopes[0].sources[0].as_ref().unwrap().other_identity,
        Some(DesignDerivedIdentity::Occurrence(KEY))
    );
}

/// Whether the one body of the record `bytes` has the source identity of the
/// root component element.
fn matches_source_identity(bytes: &[u8], form: DerivedContextForm) -> Option<bool> {
    let parsed = parse(bytes, RECORD, form).expect("a record");
    let [scope] = parsed.scopes.as_slice() else {
        panic!("one scope: {parsed:?}");
    };
    let [Some(body)] = scope.sources.as_slice() else {
        panic!("one body: {scope:?}");
    };
    assert_eq!(body.record_index, 855);
    body.matches_source_identity
}

/// `bytes` with the runs `from` of the increasing ordinals `which` replaced by
/// `to`.
fn replaced(bytes: &[u8], from: &[u8], to: &[u8], which: &[usize]) -> Vec<u8> {
    let runs = bytes
        .windows(from.len())
        .enumerate()
        .filter(|(_, window)| *window == from)
        .map(|(at, _)| at)
        .collect::<Vec<_>>();
    let mut out = bytes.to_vec();
    for run in which.iter().rev() {
        let at = runs[*run];
        out.splice(at..at + from.len(), to.iter().copied());
    }
    out
}

fn text(value: &str) -> Vec<u8> {
    let mut out = Vec::new();
    lp_utf16(&mut out, value);
    out
}

#[test]
fn a_zero_identity_is_not_compared() {
    let entries: [(u32, &[Option<Body>]); 1] = [(490, &[Some((855, true))])];
    let key = frame(DerivedContextForm::Key, ASSET, &[], &entries).bytes;
    assert_eq!(
        matches_source_identity(&key, DerivedContextForm::Key),
        Some(true)
    );
    let element = |record: u64, key: u64| {
        [&[1], &record.to_le_bytes()[..], &[1], &key.to_le_bytes()].concat()
    };
    for records in [&[3, 855][..], &[3], &[855]] {
        let changed = records.iter().fold(key.clone(), |bytes, record| {
            replaced(&bytes, &element(*record, KEY), &element(*record, 0), &[0])
        });
        assert_eq!(
            matches_source_identity(&changed, DerivedContextForm::Key),
            None,
            "{records:?}"
        );
    }

    let file = frame(DerivedContextForm::Urn, ASSET, &[], &entries).bytes;
    assert_eq!(
        matches_source_identity(&file, DerivedContextForm::Urn),
        Some(true)
    );
    for assets in [&[0, 1, 2][..], &[0, 1], &[2]] {
        let changed = replaced(&file, &text(ASSET), &text(ZERO_GUID), assets);
        assert_eq!(
            matches_source_identity(&changed, DerivedContextForm::Urn),
            None,
            "{assets:?}"
        );
        let changed = replaced(&changed, &text(URN), &text(OTHER_URN), &[1]);
        assert_eq!(
            matches_source_identity(&changed, DerivedContextForm::Urn),
            None,
            "{assets:?}"
        );
    }
}

#[test]
fn a_cloud_file_element_is_compared_where_both_its_identities_agree() {
    let body = |asset: &str, urn: &str| {
        let bytes = frame(
            DerivedContextForm::Urn,
            ASSET,
            &[],
            &[(490, &[Some((855, true))])],
        )
        .bytes;
        let bytes = replaced(&bytes, &text(ASSET), &text(asset), &[2]);
        let bytes = replaced(&bytes, &text(URN), &text(urn), &[1]);
        matches_source_identity(&bytes, DerivedContextForm::Urn)
    };
    assert_eq!(body(ASSET, URN), Some(true));
    assert_eq!(body(&ASSET.to_ascii_uppercase(), URN), Some(true));
    assert_eq!(body(OTHER_ASSET, OTHER_URN), Some(false));
    assert_eq!(body(ASSET, OTHER_URN), None);
    assert_eq!(body(OTHER_ASSET, URN), None);
}

#[test]
fn a_cloud_file_element_is_read_in_each_form_of_a_cross_document_reference() {
    let entries: [(u32, &[Option<Body>]); 1] = [(490, &[Some((855, true))])];
    let bytes = frame(DerivedContextForm::Urn, ASSET, &[], &entries).bytes;
    let asset = [&[1, 0, 0, 0, 0], &text(ASSET)[..]].concat();
    let segment = [&[1, 5, 0, 0, 0], &text(ASSET)[..]].concat();
    let link = |name: &str| [&text(name)[..], &[1], &text(UNKEPT)].concat();
    let tail = [&[1], &text(UNKEPT)[..], &text(URN)].concat();
    let read = |bytes: &[u8]| {
        let parsed = parse(bytes, RECORD, DerivedContextForm::Urn).expect("a record");
        let body = parsed.scopes[0].sources[0].clone().expect("a body");
        assert_eq!(
            body.other_identity.is_none(),
            body.matches_source_identity == Some(true)
        );
        (parsed.source_version_urn, body.matches_source_identity)
    };
    let changed = |from: &[u8], to: &[u8], which: &[usize]| replaced(&bytes, from, to, which);
    let urn = || Some(URN.to_owned());
    assert_eq!(
        read(&changed(&asset, &segment, &[0, 1])),
        (urn(), Some(true))
    );
    // The record index of a body in another segment names no record beside the
    // root component.
    for which in [0, 1] {
        let moved = changed(&asset, &segment, &[which]);
        assert_eq!(read(&moved), (urn(), Some(false)));
    }
    let named = link(&format!("{UNKEPT}_{URN}"));
    let named = changed(&link(UNKEPT), &named, &[0, 1]);
    assert_eq!(read(&named), (urn(), Some(true)));
    // The asset GUID decides where an element stores no version URN.
    for (which, stated) in [(&[0, 1][..], None), (&[0], None), (&[1], urn())] {
        let short = changed(&tail, &[0], which);
        assert_eq!(read(&short), (stated.clone(), Some(true)), "{which:?}");
        let other = replaced(&short, &text(ASSET), &text(OTHER_ASSET), &[2]);
        assert_eq!(read(&other), (stated, Some(false)), "{which:?}");
    }
}

#[test]
fn a_reference_of_a_record_can_store_the_type_of_its_target() {
    let bytes = frame(DerivedContextForm::Key, ASSET, &[486], &[]).bytes;
    let mut typed = [&[1], &482u64.to_le_bytes()[..]].concat();
    let plain = [&typed[..], &[0; 2]].concat();
    push_lp(&mut typed, BODY_TYPE);
    typed.extend_from_slice(&[0; 2]);
    let changed = replaced(&bytes, &plain, &typed, &[0]);
    assert!(parse(&changed, RECORD, DerivedContextForm::Key).is_some());
    let another_segment = [&plain[..10], &[1, 5, 0, 0, 0]].concat();
    let changed = replaced(&bytes, &plain, &another_segment, &[0]);
    assert_eq!(parse(&changed, RECORD, DerivedContextForm::Key), None);
}

/// `bytes` with the last text `from` replaced by `to`, of any length.
fn with_text(bytes: &[u8], from: &str, to: &str) -> Vec<u8> {
    let from = text(from);
    let at = bytes
        .windows(from.len())
        .rposition(|window| window == from)
        .unwrap();
    let mut out = bytes.to_vec();
    out.splice(at..at + from.len(), text(to));
    out
}

#[test]
fn a_cloud_file_element_with_a_text_off_its_form_leaves_the_record_unread() {
    let bytes = frame(
        DerivedContextForm::Urn,
        ASSET,
        &[],
        &[(490, &[Some((855, false))])],
    )
    .bytes;
    let reads = |from: &str, to: &str| {
        let changed = with_text(&bytes, from, to);
        parse(&changed, RECORD, DerivedContextForm::Urn).is_some()
    };
    assert!(reads(OTHER_ASSET, UNKEPT) && reads(OTHER_URN, "a"));
    assert!(!reads(OTHER_ASSET, "9999abcd-2222-4333-8444-55555555555g"));
    assert!(!reads(OTHER_URN, ""));
    let element = |record: u64| [&[1], &record.to_le_bytes()[..], &[1]].concat();
    for record in [3, 855] {
        let changed = replaced(&bytes, &element(record), &element(0), &[0]);
        assert_eq!(parse(&changed, RECORD, DerivedContextForm::Urn), None);
    }
}

#[test]
fn a_document_name_has_at_most_1024_code_units() {
    let bytes = frame(DerivedContextForm::Key, ASSET, &[486], &[]).bytes;
    let reads = |units: usize| {
        let changed = with_text(&bytes, "Source v17", &"v".repeat(units));
        parse(&changed, RECORD, DerivedContextForm::Key).is_some()
    };
    assert!(reads(1) && reads(1024));
    assert!(!reads(0) && !reads(1025));
}

#[test]
fn a_root_element_with_another_asset_than_its_record_leaves_it_unread() {
    let bytes = frame(DerivedContextForm::Urn, ASSET, &[486], &[]).bytes;
    let root = |asset: &str| {
        let bytes = replaced(&bytes, &text(ASSET), &text(asset), &[1]);
        parse(&bytes, RECORD, DerivedContextForm::Urn).is_some()
    };
    assert!(root(ASSET) && root(&ASSET.to_ascii_uppercase()));
    assert!(!root(OTHER_ASSET));
}

#[test]
fn a_record_with_a_guid_after_its_scopes_stays_unread() {
    let bytes = frame(DerivedContextForm::Key, ASSET, &[486], &[]).bytes;
    assert!(parse(&bytes, RECORD, DerivedContextForm::Key).is_some());
    let changed = replaced(&bytes, &text(ZERO_GUID), &text(OTHER_ASSET), &[0]);
    assert_eq!(parse(&changed, RECORD, DerivedContextForm::Key), None);
}

#[test]
fn a_record_whose_two_words_differ_stays_unread() {
    let bytes = frame(DerivedContextForm::Key, ASSET, &[486], &[]).bytes;
    let words = |second: u32| {
        [
            &177u32.to_le_bytes()[..],
            &0.0254f64.to_le_bytes(),
            &second.to_le_bytes(),
        ]
        .concat()
    };
    let with = |second| replaced(&bytes, &words(177), &words(second), &[0]);
    assert!(parse(&with(177), RECORD, DerivedContextForm::Key).is_some());
    assert_eq!(parse(&with(178), RECORD, DerivedContextForm::Key), None);
}

#[test]
fn the_zero_asset_states_no_asset() {
    let frame = frame(DerivedContextForm::Name, ZERO_GUID, &[490], &[]);
    let parsed = parse(&frame.bytes, RECORD, DerivedContextForm::Name).expect("a record");
    assert_eq!(parsed.source_asset, None);
    assert_eq!(parsed.source_name, "Source v17");
}

#[test]
fn a_record_without_a_scope_lists_none() {
    for form in [
        DerivedContextForm::Name,
        DerivedContextForm::Key,
        DerivedContextForm::Urn,
    ] {
        let frame = frame(form, ASSET, &[], &[]);
        assert!(parse(&frame.bytes, RECORD, form).is_some_and(|parsed| parsed.scopes.is_empty()));
    }
}

#[test]
fn the_name_form_can_store_a_reference_after_the_name() {
    let mut frame = frame(DerivedContextForm::Name, ASSET, &[490], &[]);
    let mut name = Vec::new();
    lp_utf16(&mut name, "Source v17");
    let at = frame
        .bytes
        .windows(name.len())
        .position(|window| window == name)
        .unwrap()
        + name.len();
    let mut reference = Vec::new();
    push_reference_u64(&mut reference, 20_362);
    frame.bytes.splice(at..=at, reference);
    assert!(parse(&frame.bytes, RECORD, DerivedContextForm::Name).is_some());
}

#[test]
fn a_changed_fixed_byte_leaves_the_record_unread() {
    let entries: &[(u32, &[Option<Body>])] = &[(490, &[Some((855, true))]), (494, &[None])];
    for (form, plain, entries) in [
        DerivedContextForm::Name,
        DerivedContextForm::Key,
        DerivedContextForm::Urn,
    ]
    .into_iter()
    .flat_map(|form| [(form, &[486][..], entries), (form, &[], &[])])
    {
        let frame = frame(form, ASSET, plain, entries);
        assert!(parse(&frame.bytes, RECORD, form).is_some());
        for at in &frame.fixed {
            let mut changed = frame.bytes.clone();
            changed[*at] ^= 2;
            assert_eq!(parse(&changed, RECORD, form), None, "byte {at}");
        }
    }
}

#[test]
fn a_record_that_ends_early_or_late_stays_unread() {
    let frame = frame(
        DerivedContextForm::Key,
        ASSET,
        &[486],
        &[(490, &[Some((855, true))])],
    );
    for end in indexed_design_record_header::LEN..frame.bytes.len() {
        assert_eq!(
            parse(&frame.bytes[..end], RECORD, DerivedContextForm::Key),
            None,
            "end {end}"
        );
    }
    let mut longer = frame.bytes;
    longer.push(0);
    assert_eq!(parse(&longer, RECORD, DerivedContextForm::Key), None);
}

#[test]
fn a_record_whose_reference_run_names_other_scopes_stays_unread() {
    let frame = frame(DerivedContextForm::Key, ASSET, &[486], &[]);
    assert_eq!(
        parse(&frame.bytes, RECORD + 1, DerivedContextForm::Key),
        None
    );
    let mut kind = Vec::new();
    lp_utf16(&mut kind, KIND);
    let run = frame
        .bytes
        .windows(kind.len())
        .position(|window| window == kind)
        .unwrap()
        + kind.len()
        + 16;
    let mut changed = frame.bytes;
    changed[run + 11 + 1] ^= 1;
    assert_eq!(parse(&changed, RECORD, DerivedContextForm::Key), None);
}

#[test]
fn a_source_element_of_another_type_leaves_the_record_unread() {
    for (guid, sources) in [(COMPONENT_GUID, false), (BODY_TYPE, true)] {
        let mut frame = frame(
            DerivedContextForm::Key,
            ASSET,
            &[],
            &[(490, &[Some((855, true))])],
        );
        let at = frame
            .bytes
            .windows(guid.len())
            .position(|window| window == guid.as_bytes())
            .unwrap();
        frame.bytes[at] = if frame.bytes[at] == b'0' { b'1' } else { b'0' };
        assert_eq!(
            parse(&frame.bytes, RECORD, DerivedContextForm::Key),
            None,
            "source {sources}"
        );
    }
}

#[test]
fn an_entry_without_a_source_count_leaves_the_record_unread() {
    let frame = frame(DerivedContextForm::Key, ASSET, &[], &[(490, &[])]);
    assert_eq!(parse(&frame.bytes, RECORD, DerivedContextForm::Key), None);
}

#[test]
fn a_record_that_ends_with_a_reference_to_another_record_stays_unread() {
    let mut frame = frame(DerivedContextForm::Key, ASSET, &[486], &[]);
    let at = frame.bytes.len() - 11;
    assert_eq!(frame.bytes[at..at + 4], RECORD.to_le_bytes());
    frame.bytes[at] ^= 1;
    assert_eq!(parse(&frame.bytes, RECORD, DerivedContextForm::Key), None);
}

#[test]
fn a_record_reads_only_in_the_form_of_its_base_type_version() {
    let forms = [
        DerivedContextForm::Urn,
        DerivedContextForm::Key,
        DerivedContextForm::Name,
    ];
    for form in forms {
        let frame = frame(form, ASSET, &[486], &[(490, &[None])]);
        for other in forms {
            assert_eq!(
                parse(&frame.bytes, RECORD, other).is_some(),
                other == form,
                "{form:?} as {other:?}"
            );
        }
    }
}

#[test]
fn the_version_of_the_base_type_selects_the_form() {
    let base_form = |types: &[_]| Bases::of(types).context;
    let row = |version, module: &str| {
        design_type(EXTERNAL_DERIVE_TYPE, None, version, module, Vec::new())
    };
    for (version, form) in [
        (0, None),
        (1, Some(DerivedContextForm::Urn)),
        (2, Some(DerivedContextForm::Key)),
        (3, Some(DerivedContextForm::Name)),
        (4, None),
    ] {
        assert_eq!(base_form(&[row(version, "Fusion")]), form, "{version}");
    }
    assert_eq!(base_form(&[]), None);
    assert_eq!(base_form(&[row(1, "Geometry")]), None);
    assert_eq!(
        base_form(&[row(2, "Fusion"), row(2, "Fusion")]),
        Some(DerivedContextForm::Key)
    );
    assert_eq!(base_form(&[row(2, "Fusion"), row(3, "Fusion")]), None);
}

/// What an `ExternalDerived` frame inserts: the source body of a derived base
/// scope, or the source placement of the component scopes.
#[derive(Clone, Copy)]
enum Inserted<'a> {
    Body(u32, Body),
    Components(&'a [u32], Body),
}

const THREE: OperationLayout = OperationLayout {
    version: ExternalDeriveVersion::Three,
    slot: NameSlot::Reference,
};

/// Read `bytes` as the `ExternalDerived` record `record_index` of version `3`.
fn parse_operation(bytes: &[u8], record_index: u32) -> Option<Parsed> {
    super::parse_operation(bytes, record_index, THREE).map(|(parsed, _)| parsed)
}

/// An `ExternalDerived` frame of version `3` whose lists have `lists` pairs of
/// the element types `types`.
fn operation(inserted: Inserted<'_>, lists: [usize; 4], types: [&str; 4]) -> Frame {
    operation_in((THREE, DerivedContextForm::Key), inserted, lists, types)
}

/// An `ExternalDerived` frame of the layout `layout` with source elements of
/// the form `form`.
fn operation_in(
    (layout, form): (OperationLayout, DerivedContextForm),
    inserted: Inserted<'_>,
    lists: [usize; 4],
    types: [&str; 4],
) -> Frame {
    use ExternalDeriveVersion::{Four, One, Three, Two, Zero};
    let mut frame = Frame::new(layout.version == Zero);
    let count = |count: usize| u32::try_from(count).unwrap().to_le_bytes();
    indexed_header(&mut frame.bytes, *b"357", RECORD);
    frame.fixed(&[0; 8]);
    if matches!(layout.version, Zero | One) {
        frame.fixed(&[0]);
    } else {
        frame.fixed(&[1]);
        frame.bytes.extend_from_slice(&count(2));
        for (target, flag) in [(600, 1u32), (601, 0)] {
            frame.reference(target);
            frame.bytes.extend_from_slice(&flag.to_le_bytes());
        }
    }
    frame.fixed(&[0]);
    match layout.version {
        Zero | Three | Four => {}
        One => frame.fixed(&[0; 4]),
        Two => frame.fixed(&[0; 8]),
    }
    frame.text(ASSET);
    frame.element(form, (3, true), COMPONENT_GUID);
    frame.text("Source v17");
    match layout.slot {
        NameSlot::Absent => {}
        NameSlot::Zero => frame.fixed(&[0]),
        NameSlot::Reference => {
            frame.reference(471);
            frame.fixed(&[0]);
        }
    }
    let (components, body) = match inserted {
        Inserted::Body(..) => (&[][..], true),
        Inserted::Components(scopes, _) => (scopes, false),
    };
    frame.fixed(&[u8::from(body)]);
    frame.bytes.extend_from_slice(&count(components.len()));
    for scope in components {
        frame.reference(*scope);
    }
    frame.fixed(&[0; 4]);
    frame.reference(472);
    frame.fixed(&[0; 3]);
    if layout.slot != NameSlot::Absent {
        frame.fixed(&[1]);
    }
    frame.fixed(&[0; 4]);
    frame.bytes.extend_from_slice(&count(1));
    let (source, source_type) = match inserted {
        Inserted::Body(scope, source) => {
            frame.reference(scope);
            (source, BODY_TYPE)
        }
        Inserted::Components(_, source) => {
            frame.fixed(&[0]);
            (source, OCCURRENCE_PLACEMENT_TYPE_GUID)
        }
    };
    frame.bytes.extend_from_slice(&count(1));
    frame.element(form, source, source_type);
    frame.reference(473);
    for (length, type_guid) in lists.into_iter().zip(types) {
        frame.bytes.extend_from_slice(&count(length));
        for _ in 0..length {
            frame.element(form, (9, false), type_guid);
            frame.reference(474);
        }
    }
    frame.fixed(&[0, 0, 0, 0, 3, 0, 0, 0]);
    frame.text(OTHER_ASSET);
    frame.fixed(&[0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF]);
    frame.text(OPERATION_KIND);
    frame.bytes.extend_from_slice(&5u32.to_le_bytes());
    frame
}

const LIST_TYPES: [&str; 4] = [
    COMPONENT_GUID,
    COMPONENT_GUID,
    JOINT_TYPE_GUID,
    COMPONENT_GUID,
];

fn operation_of(
    scopes: Vec<DesignDerivedContextScope>,
    component_scopes: &[u32],
    component_sources: Vec<Vec<DesignDerivedSource>>,
    listed_sources: Vec<DesignDerivedListed>,
) -> Parsed {
    Parsed {
        owner_record: None,
        ordinal: 5,
        source_name: "Source v17".to_owned(),
        source_asset: Some(ASSET.to_owned()),
        source_version_urn: None,
        scopes,
        component_scopes: component_scopes.to_vec(),
        component_sources,
        listed_sources,
    }
}

#[test]
fn an_external_derive_states_its_source_body_or_its_components() {
    for in_source in [true, false] {
        let body = (855, in_source);
        let frame = operation(Inserted::Body(490, body), [0; 4], LIST_TYPES);
        assert_eq!(
            parse_operation(&frame.bytes, RECORD),
            Some(operation_of(
                vec![scope(DerivedContextForm::Key, 490, &[Some(body)])],
                &[],
                Vec::new(),
                Vec::new()
            ))
        );
    }
    for in_source in [true, false] {
        let components = Inserted::Components(&[486, 488], (77, in_source));
        let frame = operation(components, [2, 0, 1, 0], LIST_TYPES);
        let element = |kind, record_index, in_source: bool| DesignDerivedSource {
            kind,
            record_index,
            matches_source_identity: Some(in_source),
            other_identity: (!in_source).then_some(DesignDerivedIdentity::Occurrence(KEY + 1)),
        };
        let listed = |kind| DesignDerivedListed {
            source: element(kind, 9, false),
            local_record_index: 474,
        };
        let [component, joint] = [
            DesignDerivedSourceKind::Component,
            DesignDerivedSourceKind::Joint,
        ]
        .map(listed);
        assert_eq!(
            parse_operation(&frame.bytes, RECORD),
            Some(operation_of(
                Vec::new(),
                &[486, 488],
                vec![vec![element(
                    DesignDerivedSourceKind::Occurrence,
                    77,
                    in_source
                )]],
                vec![component.clone(), component, joint]
            ))
        );
    }
}

/// The bytes of one source element of the type `type_guid`.
fn element(source: Body, type_guid: &str) -> Vec<u8> {
    let mut frame = Frame::new(false);
    frame.element(DerivedContextForm::Key, source, type_guid);
    frame.bytes
}

#[test]
fn an_external_derive_keeps_each_element_in_its_entry() {
    let count = |count: u32| count.to_le_bytes().to_vec();
    for (inserted, slots, types) in [
        (
            Inserted::Body(490, (855, true)),
            [reference(490), reference(492)],
            [BODY_TYPE, SKETCH_TYPE],
        ),
        (
            Inserted::Components(&[486], (855, true)),
            [vec![0], vec![0]],
            [OCCURRENCE_PLACEMENT_TYPE_GUID; 2],
        ),
    ] {
        let bytes = operation(inserted, [0; 4], LIST_TYPES).bytes;
        let [first, second, third] = [(855, 0), (SKETCH, 1), (857, 0)]
            .map(|(record, at)| element((record, true), types[at]));
        let end = reference(473);
        let one = [&count(1)[..], &slots[0], &count(1), &first, &end].concat();
        let two = [
            &count(2)[..],
            &slots[0],
            &count(2),
            &first,
            &second,
            &end,
            &slots[1],
            &count(1),
            &third,
            &end,
        ]
        .concat();
        let read = parse_operation(&respelled(&bytes, &one, &two), RECORD).unwrap();
        if matches!(inserted, Inserted::Body(..)) {
            let expected = [
                scope(
                    DerivedContextForm::Key,
                    490,
                    &[Some((855, true)), Some((SKETCH, true))],
                ),
                scope(DerivedContextForm::Key, 492, &[Some((857, true))]),
            ];
            assert_eq!(read.scopes, expected);
        } else {
            let entries = read.component_sources.iter().map(|entry| {
                let records = entry.iter().map(|source| source.record_index);
                records.collect::<Vec<_>>()
            });
            assert_eq!(entries.collect::<Vec<_>>(), [vec![855, SKETCH], vec![857]]);
        }
    }
}

#[test]
fn the_bytes_after_the_ordinal_of_an_external_derive_do_not_change_the_reading() {
    let bytes = operation(Inserted::Body(490, (855, true)), [0; 4], LIST_TYPES).bytes;
    let longer = [&bytes[..], &[7; 40]].concat();
    assert!(parse_operation(&bytes, RECORD).is_some());
    assert_eq!(
        parse_operation(&longer, RECORD),
        parse_operation(&bytes, RECORD)
    );
}

fn reference(target: u32) -> Vec<u8> {
    let mut out = Vec::new();
    push_reference_u64(&mut out, u64::from(target));
    out
}

/// `bytes` with the one run `from` replaced by `to`, of any length.
fn respelled(bytes: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut runs = bytes
        .windows(from.len())
        .enumerate()
        .filter(|(_, window)| *window == from)
        .map(|(at, _)| at);
    let at = runs.next().expect("the run");
    assert_eq!(runs.next(), None);
    [&bytes[..at], to, &bytes[at + from.len()..]].concat()
}

#[test]
fn a_result_of_an_external_derive_with_an_inline_type_leaves_the_record_unread() {
    let bytes = operation(Inserted::Body(490, (855, true)), [0; 4], LIST_TYPES).bytes;
    let mut typed = reference(600);
    typed.truncate(9);
    push_lp(&mut typed, BODY_TYPE);
    typed.extend_from_slice(&[0; 2]);
    let typed = respelled(&bytes, &reference(600), &typed);
    assert!(parse_operation(&bytes, RECORD).is_some());
    assert_eq!(parse_operation(&typed, RECORD), None);
}

#[test]
fn an_external_derive_with_an_element_of_another_type_stays_unread() {
    for (inserted, own) in [
        (Inserted::Body(490, (SKETCH, true)), BODY_TYPE),
        (
            Inserted::Components(&[486], (77, true)),
            OCCURRENCE_PLACEMENT_TYPE_GUID,
        ),
    ] {
        let bytes = operation(inserted, [0; 4], LIST_TYPES).bytes;
        assert!(parse_operation(&bytes, RECORD).is_some());
        for (from, to) in [
            (own, SKETCH_TYPE),
            (own, BODY_TYPE),
            (own, OCCURRENCE_PLACEMENT_TYPE_GUID),
            (COMPONENT_GUID, BODY_TYPE),
        ] {
            let other = respelled(&bytes, from.as_bytes(), to.as_bytes());
            let read = from == to || (own, to) == (BODY_TYPE, SKETCH_TYPE);
            assert_eq!(
                parse_operation(&other, RECORD).is_some(),
                read,
                "{from} {to}"
            );
        }
    }
}

#[test]
fn an_external_derive_without_a_source_stays_unread() {
    for inserted in [
        Inserted::Body(490, (855, true)),
        Inserted::Components(&[486], (77, true)),
    ] {
        let bytes = operation(inserted, [0; 4], LIST_TYPES).bytes;
        let entries = [&reference(472)[..], &[0, 0, 0, 1, 0, 0, 0, 0]].concat();
        let end = [&reference(473)[..], &[0; 16]].concat();
        let start = bytes
            .windows(entries.len())
            .position(|window| window == entries)
            .unwrap()
            + entries.len();
        let last = bytes
            .windows(end.len())
            .position(|window| window == end)
            .unwrap();
        let slot = match inserted {
            Inserted::Body(scope, _) => reference(scope),
            Inserted::Components(..) => vec![0],
        };
        let no_entry = [
            &bytes[..start],
            &[0; 4],
            &bytes[last + reference(473).len()..],
        ]
        .concat();
        assert_eq!(parse_operation(&no_entry, RECORD), None);
        let no_element = [
            &bytes[..start],
            &[1, 0, 0, 0],
            &slot,
            &[0; 4],
            &bytes[last..],
        ]
        .concat();
        assert_eq!(parse_operation(&no_element, RECORD), None);
    }
}

#[test]
fn an_external_derive_of_bodies_with_a_component_scope_stays_unread() {
    let bytes = operation(Inserted::Body(490, (855, true)), [0; 4], LIST_TYPES).bytes;
    let none = [&reference(471)[..], &[0, 1, 0, 0, 0, 0]].concat();
    let one = [&reference(471)[..], &[0, 1, 1, 0, 0, 0], &reference(486)].concat();
    assert_eq!(
        parse_operation(&respelled(&bytes, &none, &one), RECORD),
        None
    );
}

#[test]
fn the_flag_before_the_entries_and_a_zero_asset_do_not_change_the_reading() {
    let bytes = operation(Inserted::Body(490, (855, true)), [0; 4], LIST_TYPES).bytes;
    let set = [&reference(472)[..], &[0, 0, 0, 1]].concat();
    let clear = [&reference(472)[..], &[0, 0, 0, 0]].concat();
    assert_eq!(
        parse_operation(&respelled(&bytes, &set, &clear), RECORD),
        parse_operation(&bytes, RECORD)
    );
    let zero = parse_operation(&respelled(&bytes, &text(ASSET), &text(ZERO_GUID)), RECORD).unwrap();
    assert_eq!(zero.source_asset, None);
    assert_eq!(
        Some(zero.scopes),
        parse_operation(&bytes, RECORD).map(|own| own.scopes)
    );
}

#[test]
fn an_external_derive_can_store_a_zero_count_before_the_asset() {
    let mut frame = operation(Inserted::Body(490, (855, true)), [0; 4], LIST_TYPES);
    let mut asset = Vec::new();
    lp_utf16(&mut asset, ASSET);
    let at = frame
        .bytes
        .windows(asset.len())
        .position(|window| window == asset)
        .unwrap();
    frame.bytes.splice(at - 1..at, [1, 0, 0, 0, 0]);
    assert!(parse_operation(&frame.bytes, RECORD).is_some());
    frame.bytes[at] = 1;
    assert_eq!(parse_operation(&frame.bytes, RECORD), None);
}

#[test]
fn an_external_derive_off_its_grammar_stays_unread() {
    for (inserted, lists) in [
        (Inserted::Body(490, (855, true)), [0; 4]),
        (Inserted::Components(&[486], (77, true)), [1, 0, 1, 0]),
    ] {
        let frame = operation(inserted, lists, LIST_TYPES);
        assert!(parse_operation(&frame.bytes, RECORD).is_some());
        for at in &frame.fixed {
            let mut changed = frame.bytes.clone();
            changed[*at] ^= 2;
            assert_eq!(parse_operation(&changed, RECORD), None, "byte {at}");
        }
        let other_kind = with_text(&frame.bytes, OPERATION_KIND, KIND);
        assert_eq!(parse_operation(&other_kind, RECORD), None);
        for end in indexed_design_record_header::LEN..frame.bytes.len() {
            assert_eq!(
                parse_operation(&frame.bytes[..end], RECORD),
                None,
                "end {end}"
            );
        }
    }
    let components = Inserted::Components(&[], (77, true));
    let frame = operation(components, [0; 4], LIST_TYPES);
    assert_eq!(parse_operation(&frame.bytes, RECORD), None);
}

#[test]
fn a_list_of_an_external_derive_holds_only_its_element_type() {
    let components = Inserted::Components(&[486], (77, true));
    for list in 0..4 {
        let mut lists = [0; 4];
        lists[list] = 1;
        let typed = operation(components, lists, LIST_TYPES);
        assert_eq!(
            parse_operation(&typed.bytes, RECORD).is_some(),
            list == 0 || list == 2,
            "list {list}"
        );
        let other = operation(components, lists, [BODY_TYPE; 4]);
        assert_eq!(parse_operation(&other.bytes, RECORD), None, "list {list}");
    }
}

#[test]
fn the_type_and_its_version_select_the_layout() {
    let base = |version| design_type(EXTERNAL_DERIVE_TYPE, None, version, "Fusion", Vec::new());
    let operation = |operation| Bases {
        context: None,
        operation,
    };
    for (version, version_type) in [
        (0, ExternalDeriveVersion::Zero),
        (1, ExternalDeriveVersion::One),
        (2, ExternalDeriveVersion::Two),
    ] {
        for (base_version, slot) in [
            (None, None),
            (Some(2), None),
            (Some(3), Some(NameSlot::Absent)),
            (Some(4), Some(NameSlot::Zero)),
            (Some(5), None),
        ] {
            let expected = slot.map(|slot| {
                Layout::Operation(OperationLayout {
                    version: version_type,
                    slot,
                })
            });
            let selected = layout(&base(version), operation(base_version));
            assert_eq!(selected, expected, "{version} {base_version:?}");
        }
    }
    for base_version in [None, Some(3), Some(4)] {
        let bases = operation(base_version);
        assert_eq!(layout(&base(3), bases), Some(Layout::Operation(THREE)));
        assert_eq!(layout(&base(4), bases), None);
        assert_eq!(layout(&base(5), bases), None);
    }
    let other = design_type(EXTERNAL_DERIVE_TYPE, None, 3, "Geometry", Vec::new());
    assert_eq!(layout(&other, Bases::default()), None);
    let context = |version, module: &str| {
        let parent = Some(EXTERNAL_DERIVE_TYPE);
        design_type(CONTEXT_TYPE, parent, version, module, Vec::new())
    };
    let form = Some(DerivedContextForm::Key);
    let bases = Bases {
        context: form,
        operation: None,
    };
    assert_eq!(
        layout(&context(2, "Fusion"), bases),
        form.map(Layout::Context)
    );
    assert_eq!(layout(&context(3, "Fusion"), bases), None);
    assert_eq!(layout(&context(2, "Geometry"), bases), None);
    assert_eq!(layout(&context(2, "Fusion"), Bases::default()), None);
}

/// The layouts of versions `0` to `2`, each with the forms of a source element
/// that it can hold.
fn old_layouts() -> Vec<(OperationLayout, DerivedContextForm)> {
    use ExternalDeriveVersion::{One, Two, Zero};
    let mut out = Vec::new();
    for slot in [NameSlot::Absent, NameSlot::Zero] {
        for version in [Zero, One, Two] {
            out.push((OperationLayout { version, slot }, DerivedContextForm::Urn));
            if version != Zero {
                out.push((OperationLayout { version, slot }, DerivedContextForm::Key));
            }
        }
    }
    out
}

#[test]
fn an_older_external_derive_states_the_same_parts_in_its_own_layout() {
    for (layout, form) in old_layouts() {
        let urn = (form == DerivedContextForm::Urn).then(|| URN.to_owned());
        for in_source in [true, false] {
            let body = (855, in_source);
            let inserted = Inserted::Body(490, body);
            let frame = operation_in((layout, form), inserted, [0; 4], LIST_TYPES);
            let scopes = vec![scope(form, 490, &[Some(body)])];
            let expected = Parsed {
                source_version_urn: urn.clone(),
                ..operation_of(scopes, &[], Vec::new(), Vec::new())
            };
            assert_eq!(
                super::parse_operation(&frame.bytes, RECORD, layout),
                Some((expected, form)),
                "{layout:?}"
            );
        }
        let components = Inserted::Components(&[486, 488], (77, true));
        let frame = operation_in((layout, form), components, [2, 0, 1, 0], LIST_TYPES);
        let (read, _) = super::parse_operation(&frame.bytes, RECORD, layout).expect("a record");
        assert_eq!(read.source_version_urn, urn);
        assert_eq!(read.component_scopes, [486, 488]);
        let [entry] = read.component_sources.as_slice() else {
            panic!("one entry: {read:?}");
        };
        assert_eq!(entry[0].matches_source_identity, Some(true));
        let listed = read.listed_sources.iter();
        assert_eq!(
            listed
                .map(|row| (row.source.kind, row.source.matches_source_identity))
                .collect::<Vec<_>>(),
            [
                (DesignDerivedSourceKind::Component, Some(false)),
                (DesignDerivedSourceKind::Component, Some(false)),
                (DesignDerivedSourceKind::Joint, Some(false)),
            ]
        );
    }
}

#[test]
fn an_external_derive_reads_only_in_the_layout_of_its_versions() {
    let mut layouts = old_layouts();
    layouts.push((THREE, DerivedContextForm::Key));
    for inserted in [
        Inserted::Body(490, (855, true)),
        Inserted::Components(&[486], (77, true)),
    ] {
        for own in &layouts {
            let bytes = operation_in(*own, inserted, [0; 4], LIST_TYPES).bytes;
            for (other, _) in &layouts {
                assert_eq!(
                    super::parse_operation(&bytes, RECORD, *other).is_some(),
                    *other == own.0,
                    "{own:?} as {other:?}"
                );
            }
        }
    }
    let file = (THREE, DerivedContextForm::Urn);
    let bytes = operation_in(file, Inserted::Body(490, (855, true)), [0; 4], LIST_TYPES).bytes;
    assert_eq!(parse_operation(&bytes, RECORD), None);
}

#[test]
fn an_older_external_derive_off_its_grammar_stays_unread() {
    for (layout, form) in old_layouts() {
        for (inserted, lists) in [
            (Inserted::Body(490, (855, true)), [0; 4]),
            (Inserted::Components(&[486], (77, true)), [1, 0, 1, 0]),
        ] {
            let frame = operation_in((layout, form), inserted, lists, LIST_TYPES);
            let read = |bytes: &[u8]| super::parse_operation(bytes, RECORD, layout);
            assert!(read(&frame.bytes).is_some());
            for at in &frame.fixed {
                let mut changed = frame.bytes.clone();
                changed[*at] ^= 2;
                assert_eq!(read(&changed), None, "{layout:?} {form:?} byte {at}");
            }
            for end in 0..frame.bytes.len() {
                assert_eq!(read(&frame.bytes[..end]), None, "{layout:?} end {end}");
            }
        }
    }
}

/// `bytes` with the reference at `at` in the other form.
fn with_other_form(bytes: &[u8], at: usize) -> Vec<u8> {
    let mut type_guid = Vec::new();
    push_lp(&mut type_guid, UNKEPT);
    let after = at + 9;
    let mut out = bytes.to_vec();
    if out[after..].starts_with(&type_guid) {
        out.drain(after..after + type_guid.len());
    } else {
        out.splice(after..after, type_guid);
    }
    out
}

#[test]
fn an_older_external_derive_reads_a_reference_only_in_the_form_of_its_version() {
    let inserted = Inserted::Body(490, (855, true));
    for (layout, form) in old_layouts() {
        let bytes = operation_in((layout, form), inserted, [0; 4], LIST_TYPES).bytes;
        let read = |bytes: &[u8]| super::parse_operation(bytes, RECORD, layout);
        for target in [472u64, 490, 473] {
            let start = [&[1], &target.to_le_bytes()[..]].concat();
            let at = bytes
                .windows(start.len())
                .position(|window| window == start)
                .unwrap();
            let changed = with_other_form(&bytes, at);
            assert_eq!(with_other_form(&changed, at), bytes);
            assert_eq!(read(&changed), None, "{layout:?} {form:?} {target}");
        }
    }
    // Version `3` admits both forms.
    let bytes = operation(inserted, [0; 4], LIST_TYPES).bytes;
    let start = reference(472);
    let at = bytes
        .windows(start.len())
        .position(|window| window == start)
        .unwrap();
    assert!(parse_operation(&with_other_form(&bytes, at), RECORD).is_some());
}

#[test]
fn a_source_element_of_version_0_stores_its_type_after_its_index() {
    for slot in [NameSlot::Absent, NameSlot::Zero] {
        let [zero, one] = [ExternalDeriveVersion::Zero, ExternalDeriveVersion::One]
            .map(|version| OperationLayout { version, slot });
        let inserted = Inserted::Body(490, (855, true));
        let file = operation_in(
            (zero, DerivedContextForm::Urn),
            inserted,
            [0; 4],
            LIST_TYPES,
        );
        let read = |bytes: &[u8]| super::parse_operation(bytes, RECORD, zero).is_some();
        assert!(read(&file.bytes));
        let element = |inline, form| {
            let mut frame = Frame::new(inline);
            frame.element(form, (3, true), COMPONENT_GUID);
            frame.bytes
        };
        let own = element(true, DerivedContextForm::Urn);
        for form in [DerivedContextForm::Urn, DerivedContextForm::Key] {
            assert!(!read(&respelled(&file.bytes, &own, &element(false, form))));
        }
        let key = (zero, DerivedContextForm::Key);
        assert!(!read(
            &operation_in(key, inserted, [0; 4], LIST_TYPES).bytes
        ));
        let later = (one, DerivedContextForm::Urn);
        let later = operation_in(later, inserted, [0; 4], LIST_TYPES).bytes;
        let typed = respelled(&later, &element(false, DerivedContextForm::Urn), &own);
        assert!(super::parse_operation(&later, RECORD, one).is_some());
        assert_eq!(super::parse_operation(&typed, RECORD, one), None);
    }
}

#[test]
fn an_older_external_derive_can_store_a_zero_count_before_its_zero_bytes() {
    for (layout, form) in old_layouts() {
        let inserted = Inserted::Body(490, (855, true));
        let bytes = operation_in((layout, form), inserted, [0; 4], LIST_TYPES).bytes;
        let zeros = match layout.version {
            ExternalDeriveVersion::One => 4,
            ExternalDeriveVersion::Two => 8,
            _ => 0,
        };
        let asset = text(ASSET);
        let asset = bytes
            .windows(asset.len())
            .position(|window| window == asset)
            .unwrap();
        let at = asset - zeros - 1;
        let mut longer = bytes.clone();
        longer.splice(at..=at, [1, 0, 0, 0, 0]);
        let read = |bytes: &[u8]| super::parse_operation(bytes, RECORD, layout);
        assert!(read(&longer).is_some());
        assert_eq!(read(&longer), read(&bytes));
    }
}

#[test]
fn the_source_elements_of_an_older_external_derive_have_one_form_and_its_asset() {
    let layout = OperationLayout {
        version: ExternalDeriveVersion::One,
        slot: NameSlot::Zero,
    };
    let read = |bytes: &[u8]| super::parse_operation(bytes, RECORD, layout);
    let inserted = Inserted::Body(490, (855, true));
    let [file, key] = [DerivedContextForm::Urn, DerivedContextForm::Key].map(|form| {
        let element = |source, type_guid| {
            let mut frame = Frame::new(false);
            frame.element(form, source, type_guid);
            frame.bytes
        };
        (
            operation_in((layout, form), inserted, [0; 4], LIST_TYPES).bytes,
            element((3, true), COMPONENT_GUID),
            element((855, true), BODY_TYPE),
        )
    });
    for ((bytes, root, body), (_, other_root, other_body)) in [(&file, &key), (&key, &file)] {
        assert!(read(bytes).is_some());
        assert_eq!(read(&respelled(bytes, root, other_root)), None);
        assert_eq!(read(&respelled(bytes, body, other_body)), None);
    }
    let (bytes, ..) = file;
    let root = |asset: &str| read(&replaced(&bytes, &text(ASSET), &text(asset), &[1]));
    assert!(root(ASSET).is_some() && root(&ASSET.to_ascii_uppercase()).is_some());
    assert_eq!(root(OTHER_ASSET), None);
}

const DESIGN: &str = "FusionAssetName[Active]/Design1";
const SECOND_DESIGN: &str = "FusionAssetName[Active]/FusionDesignSegmentType2";

/// A type table row: type, base type, version, add-in, and records.
type Row = (
    &'static str,
    &'static str,
    u32,
    &'static str,
    &'static [u64],
);
const CONTEXT_ROW: Row = (CONTEXT_TYPE, EXTERNAL_DERIVE_TYPE, 2, "Fusion", &[ENTITY]);

fn base_row(version: u32) -> Row {
    (EXTERNAL_DERIVE_TYPE, "", version, "Fusion", &[])
}

/// The records of a design whose segments `Design1` and, when stated, a
/// second one hold the type rows and the record `RECORD` given for each.
fn decoded(first: (&[Row], &[u8]), second: Option<(&[Row], &[u8])>) -> Vec<DesignDerivedContext> {
    decoded_with_losses(first, second).0
}

fn archive(first: (&[Row], &[u8]), second: Option<(&[Row], &[u8])>) -> Vec<u8> {
    let meta = |rows: &[Row]| design_metastream_with_records(rows, &[(u64::from(RECORD), 0)]);
    let second = second.map(|(rows, bulk)| (meta(rows), bulk));
    let names = [
        format!("{SECOND_DESIGN}/BulkStream.dat"),
        format!("{SECOND_DESIGN}/MetaStream.dat"),
    ];
    let assets = second
        .iter()
        .flat_map(|(meta, bulk)| [(names[0].as_str(), *bulk), (names[1].as_str(), meta)])
        .collect::<Vec<_>>();
    f3d_with_breps_design_and_assets(&[], first.1, &meta(first.0), &assets)
}

fn decoded_with_losses(
    first: (&[Row], &[u8]),
    second: Option<(&[Row], &[u8])>,
) -> (Vec<DesignDerivedContext>, Vec<LossNote>) {
    read_archive(&archive(first, second))
}

/// The records of a design with the streams `bulk` and `meta` of its segment
/// `Design1`, and the entries `assets`.
fn contexts(bulk: &[u8], meta: &[u8], assets: &[(&str, &[u8])]) -> Vec<DesignDerivedContext> {
    read_archive(&f3d_with_breps_design_and_assets(&[], bulk, meta, assets)).0
}

fn read_archive(archive: &[u8]) -> (Vec<DesignDerivedContext>, Vec<LossNote>) {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, root) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(archive, &arena, &policy).unwrap();
    let scan = crate::container::scan(&ctx, root).unwrap();
    let mut losses = Vec::new();
    let read = super::decode(&ctx, &scan, &mut losses).unwrap();
    (read, losses)
}

#[test]
fn a_record_reads_from_the_streams_of_its_own_segment() {
    let key = frame(DerivedContextForm::Key, ASSET, &[486], &[]).bytes;
    let file = frame(DerivedContextForm::Urn, OTHER_ASSET, &[488], &[]).bytes;
    let file = replaced(&file, &text(ASSET), &text(OTHER_ASSET), &[0]);
    let read = decoded(
        (&[CONTEXT_ROW, base_row(2)], &key),
        Some((&[CONTEXT_ROW, base_row(1)], &file)),
    );
    let stated = |segment: &str| {
        let id = format!("f3d:{segment}/BulkStream.dat:design-derived-context#0");
        let context = read.iter().find(|context| context.id == id);
        context.map(|context| (context.source_asset.clone(), context.scopes.clone()))
    };
    assert_eq!(read.len(), 2);
    assert_eq!(
        stated(DESIGN),
        Some((
            Some(ASSET.to_owned()),
            vec![scope(DerivedContextForm::Key, 486, &[])]
        ))
    );
    assert_eq!(
        stated(SECOND_DESIGN),
        Some((
            Some(OTHER_ASSET.to_owned()),
            vec![scope(DerivedContextForm::Key, 488, &[])]
        ))
    );
}

/// Whether the record of the scopes `plain` states an empty Body container,
/// beside the owner record `OWNER` that names the container `named`, and the
/// container 473 that lists `bodies` and names the owner `back`.
fn empty_container(plain: &[u32], named: u32, bodies: &[u32], back: u32) -> bool {
    use cadmpeg_f3d_native::records::body_ownership::roster::{OWNER_BASE_GUID, OWNER_GUID};
    use cadmpeg_f3d_native::records::body_ownership::{CONTAINER_BASE_GUID, CONTAINER_GUID};
    let mut bulk = frame(DerivedContextForm::Key, ASSET, plain, &[]).bytes;
    let owner_at = u64::try_from(bulk.len()).unwrap();
    indexed_header(&mut bulk, *b"258", OWNER);
    bulk.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0, 0]);
    push_reference_u64(&mut bulk, u64::from(RECORD));
    bulk.extend_from_slice(&[0; 8]);
    bulk.extend_from_slice(&2u32.to_le_bytes());
    for target in [named, RECORD, 474, 475] {
        push_reference_u64(&mut bulk, u64::from(target));
    }
    bulk.extend_from_slice(&[0; 4]);
    indexed_header(&mut bulk, *b"257", OWNER);
    bulk.extend_from_slice(&[0; 9]);
    push_reference_u64(&mut bulk, 460);
    let container_at = u64::try_from(bulk.len()).unwrap();
    indexed_header(&mut bulk, *b"259", 473);
    bulk.extend_from_slice(&[7; 9]);
    bulk.extend_from_slice(&u32::try_from(bodies.len()).unwrap().to_le_bytes());
    for body in bodies {
        push_reference_u64(&mut bulk, u64::from(*body));
    }
    push_reference_u64(&mut bulk, u64::from(back));
    let rows: [Row; 5] = [
        CONTEXT_ROW,
        base_row(2),
        (OWNER_GUID, OWNER_BASE_GUID, 1, "Fusion", &[472]),
        (CONTAINER_GUID, CONTAINER_BASE_GUID, 4, "Body", &[473]),
        (BODY_TYPE, "", 1, "Body", &[480]),
    ];
    let records = [(ENTITY, 0), (472, owner_at), (473, container_at)];
    let meta = design_metastream_with_records(&rows, &records);
    let read = contexts(&bulk, &meta, &[]);
    let [context] = read.as_slice() else {
        panic!("one record: {read:?}");
    };
    context.empty_body_container
}

#[test]
fn a_record_without_a_scope_states_whether_its_container_lists_no_body() {
    assert!(empty_container(&[], 473, &[], OWNER));
    assert!(!empty_container(&[], 473, &[480], OWNER));
    // The owner record names no container, or one that names another owner.
    assert!(!empty_container(&[], 474, &[], OWNER));
    assert!(!empty_container(&[], 473, &[], 471));
    assert!(!empty_container(&[486], 473, &[], OWNER));
    // The file holds neither record.
    let bytes = frame(DerivedContextForm::Key, ASSET, &[], &[]).bytes;
    let read = decoded((&[CONTEXT_ROW, base_row(2)], &bytes), None);
    assert_eq!(read.len(), 1);
    assert!(!read[0].empty_body_container);
}

#[test]
fn a_record_of_another_registration_stays_unread() {
    let bytes = frame(DerivedContextForm::Key, ASSET, &[486], &[]).bytes;
    let read = |row: Row| decoded((&[row, base_row(2)], &bytes), None).len();
    let (type_guid, base, version, add_in, records) = CONTEXT_ROW;
    assert_eq!(read(CONTEXT_ROW), 1);
    assert_eq!(read((BODY_TYPE, base, version, add_in, records)), 0);
    assert_eq!(read((type_guid, BODY_TYPE, version, add_in, records)), 0);
    assert_eq!(read((type_guid, "", version, add_in, records)), 0);
    assert_eq!(read((type_guid, base, 1, add_in, records)), 0);
    assert_eq!(read((type_guid, base, 3, add_in, records)), 0);
    assert_eq!(read((type_guid, base, version, "Geometry", records)), 0);
}

#[test]
fn a_record_whose_header_names_another_type_or_record_stays_unread() {
    let bytes = frame(DerivedContextForm::Key, ASSET, &[], &[]).bytes;
    let read = |bytes: &[u8]| decoded((&[CONTEXT_ROW, base_row(2)], bytes), None).len();
    assert_eq!(read(&bytes), 1);
    let header = |tag, record| {
        let mut header = Vec::new();
        indexed_header(&mut header, tag, record);
        header
    };
    for other in [header(*b"257", RECORD), header(TAG, RECORD + 1)] {
        assert_eq!(
            read(&replaced(&bytes, &header(TAG, RECORD), &other, &[0])),
            0
        );
    }
}

#[test]
fn a_record_that_its_type_row_names_twice_is_one_record() {
    let bytes = frame(DerivedContextForm::Key, ASSET, &[486], &[]).bytes;
    let (type_guid, base, version, add_in, _) = CONTEXT_ROW;
    let twice = (type_guid, base, version, add_in, &[ENTITY; 2][..]);
    assert_eq!(decoded((&[twice, base_row(2)], &bytes), None).len(), 1);
}

#[test]
fn a_segment_without_its_records_or_of_another_kind_states_no_derive() {
    let bytes = frame(DerivedContextForm::Key, ASSET, &[486], &[]).bytes;
    let record = (u64::from(RECORD), 0);
    let meta = |records: &[(u64, u64)]| {
        design_metastream_with_records(&[CONTEXT_ROW, base_row(2)], records)
    };
    assert_eq!(contexts(&bytes, &meta(&[record]), &[]).len(), 1);
    // The primary index names the record twice.
    assert!(contexts(&bytes, &meta(&[record, record]), &[]).is_empty());
    let other = |segment: &str, with_records: bool| {
        let names = ["MetaStream.dat", "BulkStream.dat"].map(|name| format!("{segment}/{name}"));
        let meta = meta(&[record]);
        let streams = [(names[0].as_str(), &meta[..]), (&names[1], &bytes)];
        let streams = if with_records {
            &streams[..]
        } else {
            &streams[..1]
        };
        contexts(&bytes, &design_metastream_with_records(&[], &[]), streams).len()
    };
    assert_eq!(other(SECOND_DESIGN, true), 1);
    assert_eq!(other(SECOND_DESIGN, false), 0);
    assert_eq!(other("FusionAssetName[Active]/FusionOther1", true), 0);
}

/// `meta`, whose secondary record index is empty, with one secondary record.
fn with_secondary(mut meta: Vec<u8>, entity: u64, offset: u64) -> Vec<u8> {
    let at = meta.len() - 20;
    assert_eq!(meta[at..], [0; 20]);
    meta.truncate(at);
    meta.extend_from_slice(&1u32.to_le_bytes());
    meta.extend_from_slice(&entity.to_le_bytes());
    meta.extend_from_slice(&offset.to_le_bytes());
    meta.extend_from_slice(&[0; 16]);
    meta
}

#[test]
fn a_record_ends_at_its_secondary_part_or_at_the_next_record() {
    let bytes = frame(DerivedContextForm::Key, ASSET, &[486], &[]).bytes;
    let end = u64::try_from(bytes.len()).unwrap();
    let longer = [&bytes[..], &[7; 40]].concat();
    let record = u64::from(RECORD);
    let meta = |records: &[(u64, u64)]| {
        design_metastream_with_records(&[CONTEXT_ROW, base_row(2)], records)
    };
    let read = |meta: &[u8]| contexts(&longer, meta, &[]).len();
    assert_eq!(read(&meta(&[(record, 0)])), 0);
    assert_eq!(read(&meta(&[(record, 0), (record + 1, end)])), 1);
    let secondary = with_secondary(meta(&[(record, 0)]), record, end);
    assert_eq!(read(&secondary), 1);
}

#[test]
fn a_text_or_a_reference_off_its_form_leaves_the_record_unread() {
    let bytes = frame(DerivedContextForm::Key, ASSET, &[486], &[]).bytes;
    assert!(parse(&bytes, RECORD, DerivedContextForm::Key).is_some());
    let reference = |target: u64| [&[1], &target.to_le_bytes()[..], &[0; 2]].concat();
    let element = |record: u64| [&[1], &record.to_le_bytes()[..], &[1]].concat();
    for (from, to) in [
        (text(KIND), text("ExternalDerive")),
        (text(ASSET), text("1111abcd-2222-4333-8444-55555555555g")),
        (text(UNKEPT), text("ffffabcd02222-4333-8444-555555555555")),
        (reference(482), reference(0)),
        (reference(482), reference(482 + (1 << 32))),
        (element(3), element(0)),
    ] {
        let changed = replaced(&bytes, &from, &to, &[0]);
        assert_eq!(
            parse(&changed, RECORD, DerivedContextForm::Key),
            None,
            "{to:?}"
        );
    }
}

const fn operation_base_row(version: u32) -> Row {
    (OPERATION_BASE_TYPE_GUID, "", version, "Fusion", &[])
}

#[test]
fn an_older_external_derive_reports_each_assumption_that_reads_it() {
    let read = |rows: &[Row], bytes: &[u8]| decoded_with_losses((rows, bytes), None);
    for (layout, form) in old_layouts() {
        let (version, zeros) = match layout.version {
            ExternalDeriveVersion::Zero => {
                (0, "references that store the type of their target, no zero bytes before the asset GUID, and no result run")
            }
            ExternalDeriveVersion::One => {
                (1, "references without the type of their target, four zero bytes before the asset GUID, and no result run")
            }
            _ => (2, "references without the type of their target, eight zero bytes before the asset GUID, and a result run"),
        };
        let (base, slot) = if layout.slot == NameSlot::Absent {
            (
                3,
                "no byte after the document name and no Boolean byte before the entries",
            )
        } else {
            (
                4,
                "a zero byte after the document name and a Boolean byte before the entries",
            )
        };
        let elements = if form == DerivedContextForm::Urn {
            "cross-document references"
        } else {
            "elements with a source occurrence identity"
        };
        let inserted = Inserted::Body(490, (855, true));
        let bytes = with_tag(&operation_in((layout, form), inserted, [0; 4], LIST_TYPES).bytes);
        let rows = [operation_row(version), operation_base_row(base)];
        let (contexts, losses) = read(&rows, &bytes);
        let [context] = contexts.as_slice() else {
            panic!("one record: {contexts:?}");
        };
        assert!(context.external_derived);
        let assumed = F3dLossCode::HistoryExternalDeriveLayoutAssumed.note(format!(
            "derive record {}: its layout is assumed, with {zeros} for version {version} of its type, {slot} for version {base} of the operation base type, and {elements} by the bytes of its root component element (DR-4764).",
            context.id
        ));
        assert_eq!(losses, [assumed]);
        for rows in [
            &[operation_row(version)][..],
            &[operation_row(version), operation_base_row(7 - base)],
            &[rows[0], operation_base_row(3), operation_base_row(4)],
        ] {
            assert_eq!(read(rows, &bytes), (Vec::new(), Vec::new()));
        }
    }
}

/// `bytes` with the class tag of the first type row in its header.
fn with_tag(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    indexed_header(&mut out, TAG, RECORD);
    out.extend_from_slice(&bytes[indexed_design_record_header::LEN..]);
    out
}

fn operation_row(version: u32) -> Row {
    (EXTERNAL_DERIVE_TYPE, "", version, "Fusion", CONTEXT_ROW.4)
}

fn operation_record() -> Vec<u8> {
    with_tag(&operation(Inserted::Body(490, (855, true)), [0; 4], LIST_TYPES).bytes)
}

/// The bytes after the header of a version `1` derive of two components whose
/// source elements are cross-document references with a version URN, in a
/// segment with version `4` of the operation base type.
pub(crate) fn older_component_operation_body() -> Vec<u8> {
    let layout = OperationLayout {
        version: ExternalDeriveVersion::One,
        slot: NameSlot::Zero,
    };
    let components = Inserted::Components(&[486, 488], (77, true));
    let form = DerivedContextForm::Urn;
    let bytes = operation_in((layout, form), components, [1, 0, 0, 0], LIST_TYPES).bytes;
    [&bytes[indexed_design_record_header::LEN..], &[0; 40]].concat()
}

/// The version URN that the root element of `older_component_operation_body`
/// stores.
pub(crate) const OLDER_COMPONENT_URN: &str = URN;

/// The bytes after the header of a derive of two components, with a component
/// and a joint in its lists and a tail.
pub(crate) fn component_operation_body() -> Vec<u8> {
    let components = Inserted::Components(&[486, 488], (77, true));
    let bytes = operation(components, [1, 0, 1, 0], LIST_TYPES).bytes;
    [&bytes[indexed_design_record_header::LEN..], &[0; 40]].concat()
}

#[test]
fn a_record_of_the_assumed_layout_reports_the_assumption() {
    let bytes = operation_record();
    let codes = |rows: &[Row], bytes: &[u8]| {
        let (read, losses) = decoded_with_losses((rows, bytes), None);
        (read.len(), losses)
    };
    let assumed = F3dLossCode::HistoryExternalDeriveLayoutAssumed.note(format!(
        "derive record f3d:{DESIGN}/BulkStream.dat:design-derived-context#0: version 3 of its type is read as the one that selects its layout, and the layout is assumed (DR-4548)."
    ));
    assert_eq!(codes(&[operation_row(3)], &bytes), (1, vec![assumed]));
    assert_eq!(codes(&[operation_row(4)], &bytes), (0, Vec::new()));
    let context = frame(DerivedContextForm::Key, ASSET, &[486], &[]).bytes;
    assert_eq!(
        codes(&[CONTEXT_ROW, base_row(2)], &context),
        (1, Vec::new())
    );
}
