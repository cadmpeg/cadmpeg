// SPDX-License-Identifier: Apache-2.0

use super::{base_form, parse, Form, Parsed, BODY_TYPE, HEADER_LEN, KIND, ROOT_TYPE, SKETCH_TYPE};
use crate::design::decode::external_derive::EXTERNAL_DERIVE_TYPE;
use crate::design::test_support::design_type;
use crate::records::feature::derived_context::{
    DesignDerivedContextScope, DesignDerivedSource, DesignDerivedSourceKind, ZERO_GUID,
};
use crate::test_support::{indexed_header, lp_ascii, lp_utf16, push_reference_u64};

const RECORD: u32 = 470;
const ASSET: &str = "11111111-2222-4333-8444-555555555555";
const OTHER_ASSET: &str = "99999999-2222-4333-8444-555555555555";
const URN: &str = "urn:adsk.wipprod:fs.file:vf.abc?version=3";

/// A source element of a scope: its record, and whether its document is the
/// source document. A record of `SKETCH` or more is a sketch.
type Body = (u64, bool);
const SKETCH: u64 = 1000;

/// A frame, and the offsets of its bytes that have one value.
#[derive(Clone)]
struct Frame {
    bytes: Vec<u8>,
    fixed: Vec<usize>,
}

impl Frame {
    fn fixed(&mut self, bytes: &[u8]) {
        self.fixed
            .extend(self.bytes.len()..self.bytes.len() + bytes.len());
        self.bytes.extend_from_slice(bytes);
    }

    fn text(&mut self, text: &str) {
        lp_utf16(&mut self.bytes, text);
    }

    fn reference(&mut self, target: u32) {
        let at = self.bytes.len();
        push_reference_u64(&mut self.bytes, u64::from(target));
        self.fixed.extend([at, at + 9, at + 10]);
    }

    fn element(&mut self, form: Form, (record, in_source): Body, type_guid: &str) {
        self.fixed(&[1]);
        self.bytes.extend_from_slice(&record.to_le_bytes());
        self.fixed(&[1]);
        if form == Form::Urn {
            self.fixed(&[0; 4]);
            self.text(if in_source { ASSET } else { OTHER_ASSET });
        } else {
            let key = if in_source { 7u64 } else { 8 };
            self.bytes.extend_from_slice(&key.to_le_bytes());
        }
        self.fixed(&[0]);
        lp_ascii(&mut self.bytes, type_guid);
        if form == Form::Urn {
            self.text(OTHER_ASSET);
            self.fixed(&[1]);
            self.text(OTHER_ASSET);
            self.text(URN);
        } else {
            self.fixed(&[0]);
        }
    }
}

fn frame(form: Form, asset: &str, plain: &[u32], entries: &[(u32, &[Option<Body>])]) -> Frame {
    let mut frame = Frame {
        bytes: Vec::new(),
        fixed: Vec::new(),
    };
    indexed_header(&mut frame.bytes, *b"357", RECORD);
    assert_eq!(frame.bytes.len(), HEADER_LEN);
    frame.fixed(&[0; 10]);
    frame.text(OTHER_ASSET);
    frame.reference(482);
    frame.reference(472);
    frame.text(OTHER_ASSET);
    frame
        .bytes
        .extend_from_slice(&0x5d55_2347_4504_4334u64.to_le_bytes());
    match form {
        Form::Name => {}
        Form::Key => frame.fixed(&[0; 8]),
        Form::Urn => frame.fixed(&[0; 4]),
    }
    frame.text(asset);
    if form == Form::Name {
        frame.fixed(&[0]);
    } else {
        frame.element(form, (3, true), ROOT_TYPE);
    }
    frame.text("Source v17");
    if form == Form::Name {
        frame.bytes.push(0);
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
                None => frame.bytes.push(0),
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
        frame.bytes.push(0);
    } else {
        frame.reference(RECORD);
    }
    frame.fixed(&[0]);
    frame
}

fn scope(scope_record_index: u32, sources: &[Option<Body>]) -> DesignDerivedContextScope {
    let source = |(record_index, in_source_document)| DesignDerivedSource {
        kind: if record_index < SKETCH {
            DesignDerivedSourceKind::Body
        } else {
            DesignDerivedSourceKind::Sketch
        },
        record_index,
        in_source_document,
    };
    DesignDerivedContextScope {
        scope_record_index,
        sources: sources.iter().map(|named| named.map(source)).collect(),
    }
}

#[test]
fn a_record_states_its_source_document_and_the_scopes_of_both_runs() {
    for (form, urn) in [(Form::Key, None), (Form::Urn, Some(URN.to_owned()))] {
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
                ordinal: 2,
                source_name: "Source v17".to_owned(),
                source_asset: Some(ASSET.to_owned()),
                source_version_urn: urn,
                scopes: vec![
                    scope(486, &[]),
                    scope(488, &[]),
                    scope(490, entries[0].1),
                    scope(492, entries[1].1),
                    scope(494, entries[2].1),
                    scope(496, entries[3].1),
                ],
            })
        );
    }
}

/// A record without a source element does not state which document its body
/// elements name.
#[test]
fn a_body_of_a_record_without_a_source_element_is_in_no_stated_document() {
    let frame = frame(Form::Name, ASSET, &[], &[(490, &[Some((855, true))])]);
    let parsed = parse(&frame.bytes, RECORD, Form::Name).expect("a record");
    assert_eq!(parsed.scopes, [scope(490, &[Some((855, false))])]);
}

#[test]
fn the_zero_asset_states_no_asset() {
    let frame = frame(Form::Name, ZERO_GUID, &[490], &[]);
    let parsed = parse(&frame.bytes, RECORD, Form::Name).expect("a record");
    assert_eq!(parsed.source_asset, None);
    assert_eq!(parsed.source_name, "Source v17");
}

#[test]
fn a_record_without_a_scope_lists_none() {
    for form in [Form::Name, Form::Key, Form::Urn] {
        let frame = frame(form, ASSET, &[], &[]);
        assert!(parse(&frame.bytes, RECORD, form).is_some_and(|parsed| parsed.scopes.is_empty()));
    }
}

#[test]
fn the_name_form_can_store_a_reference_after_the_name() {
    let mut frame = frame(Form::Name, ASSET, &[490], &[]);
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
    assert!(parse(&frame.bytes, RECORD, Form::Name).is_some());
}

#[test]
fn a_changed_fixed_byte_leaves_the_record_unread() {
    for form in [Form::Name, Form::Key, Form::Urn] {
        let frame = frame(
            form,
            ASSET,
            &[486],
            &[(490, &[Some((855, true))]), (494, &[None])],
        );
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
    let frame = frame(Form::Key, ASSET, &[486], &[(490, &[Some((855, true))])]);
    for end in HEADER_LEN..frame.bytes.len() {
        assert_eq!(
            parse(&frame.bytes[..end], RECORD, Form::Key),
            None,
            "end {end}"
        );
    }
    let mut longer = frame.bytes;
    longer.push(0);
    assert_eq!(parse(&longer, RECORD, Form::Key), None);
}

#[test]
fn a_record_whose_reference_run_names_other_scopes_stays_unread() {
    let frame = frame(Form::Key, ASSET, &[486], &[]);
    assert_eq!(parse(&frame.bytes, RECORD + 1, Form::Key), None);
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
    assert_eq!(parse(&changed, RECORD, Form::Key), None);
}

#[test]
fn a_source_element_of_another_type_leaves_the_record_unread() {
    for (guid, sources) in [(ROOT_TYPE, false), (BODY_TYPE, true)] {
        let mut frame = frame(Form::Key, ASSET, &[], &[(490, &[Some((855, true))])]);
        let at = frame
            .bytes
            .windows(guid.len())
            .position(|window| window == guid.as_bytes())
            .unwrap();
        frame.bytes[at] = if frame.bytes[at] == b'0' { b'1' } else { b'0' };
        assert_eq!(
            parse(&frame.bytes, RECORD, Form::Key),
            None,
            "source {sources}"
        );
    }
}

#[test]
fn an_entry_without_a_source_count_leaves_the_record_unread() {
    let frame = frame(Form::Key, ASSET, &[], &[(490, &[])]);
    assert_eq!(parse(&frame.bytes, RECORD, Form::Key), None);
}

#[test]
fn a_record_that_ends_with_a_reference_to_another_record_stays_unread() {
    let mut frame = frame(Form::Key, ASSET, &[486], &[]);
    let at = frame.bytes.len() - 11;
    assert_eq!(frame.bytes[at..at + 4], RECORD.to_le_bytes());
    frame.bytes[at] ^= 1;
    assert_eq!(parse(&frame.bytes, RECORD, Form::Key), None);
}

#[test]
fn a_record_reads_only_in_the_form_of_its_base_type_version() {
    let forms = [Form::Urn, Form::Key, Form::Name];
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
    let row = |version, module: &str| {
        design_type(EXTERNAL_DERIVE_TYPE, None, version, module, Vec::new())
    };
    for (version, form) in [
        (0, None),
        (1, Some(Form::Urn)),
        (2, Some(Form::Key)),
        (3, Some(Form::Name)),
        (4, None),
    ] {
        assert_eq!(base_form(&[row(version, "Fusion")]), form, "{version}");
    }
    assert_eq!(base_form(&[]), None);
    assert_eq!(base_form(&[row(1, "Geometry")]), None);
    assert_eq!(
        base_form(&[row(2, "Fusion"), row(2, "Fusion")]),
        Some(Form::Key)
    );
    assert_eq!(base_form(&[row(2, "Fusion"), row(3, "Fusion")]), None);
}
