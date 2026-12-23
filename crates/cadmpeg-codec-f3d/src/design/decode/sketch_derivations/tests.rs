// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::report::loss::LossNote;

use super::{
    decode_stream, DERIVATION_TYPE, RESULT_MAP_TYPE, SKETCH_SCOPE_TYPE, SOURCE_SELECTION_TYPE,
};
use crate::design::test_support::{design_type, primary_record};
use crate::records::sketch_geometry::SketchDerivation;

const STREAM: &str = "Design/BulkStream.dat";
const DERIVATION: u32 = 30;
const SOURCE: u32 = 31;
const RESULTS: u32 = 32;
const SKETCH: u32 = 20;

fn header(out: &mut Vec<u8>, class_tag: &str, record_index: u32) {
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(class_tag.as_bytes());
    out.extend_from_slice(&record_index.to_le_bytes());
}

/// A local reference to `target`, inline-typed with `guid` when given.
fn reference(out: &mut Vec<u8>, target: u32, guid: Option<&str>) {
    out.push(1);
    out.extend_from_slice(&u64::from(target).to_le_bytes());
    if let Some(guid) = guid {
        out.extend_from_slice(&36u32.to_le_bytes());
        out.extend_from_slice(guid.as_bytes());
    }
    out.extend_from_slice(&[0; 2]);
}

/// The form of a synthetic derivation record.
#[derive(Clone, Copy)]
struct Form {
    version: u32,
    projected: bool,
    kind: u32,
    /// Whether every reference stores its inline type.
    typed: bool,
    /// Whether the item tail repeats the evaluation epoch.
    repeated_epoch: bool,
}

impl Form {
    fn new(version: u32, projected: bool, kind: u32) -> Self {
        Self {
            version,
            projected,
            kind,
            typed: false,
            repeated_epoch: true,
        }
    }

    fn guid<'a>(&self, guid: &'a str) -> Option<&'a str> {
        self.typed.then_some(guid)
    }
}

fn derivation(form: Form) -> Vec<u8> {
    let mut out = Vec::new();
    header(&mut out, "256", DERIVATION);
    out.extend_from_slice(&[0; 10]);
    if form.version == 4 {
        out.extend_from_slice(&[1, 0, 0]);
    }
    out.push(u8::from(form.projected));
    reference(&mut out, RESULTS, form.guid(RESULT_MAP_TYPE));
    if form.version == 4 {
        out.push(1);
        out.extend_from_slice(&0.001f64.to_le_bytes());
    }
    out.extend_from_slice(&form.kind.to_le_bytes());
    reference(&mut out, SKETCH, form.guid(SKETCH_SCOPE_TYPE));
    reference(&mut out, SOURCE, form.guid(SOURCE_SELECTION_TYPE));
    out.extend_from_slice(&155u32.to_le_bytes());
    out.extend_from_slice(&1.0e-5f64.to_le_bytes());
    if form.repeated_epoch {
        out.extend_from_slice(&155u32.to_le_bytes());
    }
    reference(&mut out, 41, None);
    if form.version == 4 {
        out.extend_from_slice(&[1, 0, 0]);
    } else {
        out.extend_from_slice(&[0, 0]);
    }
    reference(&mut out, 40, None);
    out.push(0);
    reference(&mut out, SKETCH, form.guid(SKETCH_SCOPE_TYPE));
    out
}

fn result_map(results: &[Option<u32>], typed: bool) -> Vec<u8> {
    let mut out = Vec::new();
    header(&mut out, "257", RESULTS);
    out.extend_from_slice(&[0; 10]);
    out.extend_from_slice(&u32::try_from(results.len()).unwrap().to_le_bytes());
    for (tracking, result) in (50..).zip(results) {
        reference(
            &mut out,
            tracking,
            typed.then_some("4B31DA1B-FCD6-4527-BC3E-BE1FBAF867FE"),
        );
        out.extend_from_slice(&result.map_or(u64::MAX, u64::from).to_le_bytes());
    }
    out.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0]);
    out
}

fn stream(form: Form, results: &[Option<u32>]) -> (Vec<u8>, crate::metastream::MetaStream) {
    let held = results.iter().flatten().copied().collect::<Vec<_>>();
    stream_holding(form, results, &held)
}

/// A stream whose result map names `results` and which holds the records
/// `held` besides the derivation and the records it references.
fn stream_holding(
    form: Form,
    results: &[Option<u32>],
    held: &[u32],
) -> (Vec<u8>, crate::metastream::MetaStream) {
    let mut sketch = Vec::new();
    header(&mut sketch, "258", SKETCH);
    let mut source = Vec::new();
    header(&mut source, "259", SOURCE);
    source.extend_from_slice(&0u32.to_le_bytes());
    let mut bytes = Vec::new();
    for record in held {
        header(&mut bytes, "260", *record);
    }
    let mut records = Vec::new();
    for (id, frame) in [
        (SKETCH, sketch),
        (DERIVATION, derivation(form)),
        (SOURCE, source),
        (RESULTS, result_map(results, form.typed)),
    ] {
        records.push(primary_record(u64::from(id), bytes.len()));
        bytes.extend_from_slice(&frame);
    }
    let meta = crate::metastream::MetaStream {
        types: vec![
            design_type(
                DERIVATION_TYPE,
                Some("E8BDB9D4-2E39-405C-B05E-E2206AD3F125"),
                form.version,
                "Fusion",
                vec![u64::from(DERIVATION)],
            ),
            design_type(RESULT_MAP_TYPE, None, 0, "Fusion", vec![u64::from(RESULTS)]),
            design_type(
                SKETCH_SCOPE_TYPE,
                None,
                3,
                "Fusion",
                vec![u64::from(SKETCH)],
            ),
            design_type(
                SOURCE_SELECTION_TYPE,
                None,
                1,
                "Fusion",
                vec![u64::from(SOURCE)],
            ),
        ],
        records,
        secondary_records: vec![],
    };
    (bytes, meta)
}

fn decode(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
) -> (Vec<SketchDerivation>, Vec<LossNote>) {
    let frames = crate::design::decode::meta::design_primary_frames(bytes, meta).unwrap();
    let mut losses = Vec::new();
    let derivations = decode_stream(bytes, STREAM, &frames, &mut losses);
    (derivations, losses)
}

fn decoded(form: Form, results: &[Option<u32>]) -> SketchDerivation {
    let (bytes, meta) = stream(form, results);
    let (derivations, losses) = decode(&bytes, &meta);
    assert!(losses.is_empty(), "{losses:?}");
    let [derivation] = <[_; 1]>::try_from(derivations).expect("one derivation");
    derivation
}

#[test]
fn version_one_record_keeps_its_flag_kind_references_and_results() {
    let derivation = decoded(Form::new(1, true, 3), &[Some(61), None, Some(64), Some(62)]);
    assert_eq!(derivation.record_index, DERIVATION);
    assert_eq!(derivation.version, 1);
    assert!(derivation.projected);
    assert_eq!(derivation.kind, 3);
    assert_eq!(derivation.sketch_reference, SKETCH);
    assert_eq!(derivation.source_reference, SOURCE);
    assert_eq!(derivation.results, [Some(61), None, Some(64), Some(62)]);
    assert!(derivation
        .id
        .ends_with(&format!(":sketch-derivation#{}", derivation.byte_offset)));
}

#[test]
fn version_four_record_reads_the_flag_after_its_marker_bytes() {
    let derivation = decoded(Form::new(4, false, 1), &[Some(70)]);
    assert_eq!(derivation.version, 4);
    assert!(!derivation.projected);
    assert_eq!(derivation.kind, 1);
    assert_eq!(derivation.results, [Some(70)]);
    let (mut bytes, meta) = stream(Form::new(4, true, 2), &[Some(70)]);
    let start = usize::try_from(meta.records[1].bulk_offset).unwrap();
    bytes[start + 21] = 0;
    let (derivations, losses) = decode(&bytes, &meta);
    assert!(losses.is_empty(), "{losses:?}");
    assert!(derivations[0].projected);
    assert_eq!(derivations[0].kind, 2);
}

#[test]
fn inline_typed_references_and_a_single_epoch_decode_alike() {
    let mut form = Form::new(1, true, 2);
    form.typed = true;
    form.repeated_epoch = false;
    let derivation = decoded(form, &[Some(61), Some(62)]);
    assert_eq!(derivation.kind, 2);
    assert_eq!(derivation.source_reference, SOURCE);
    assert_eq!(derivation.results, [Some(61), Some(62)]);
}

#[test]
fn an_entry_whose_record_the_stream_does_not_hold_names_no_result() {
    let (bytes, meta) = stream_holding(
        Form::new(4, true, 1),
        &[Some(61), Some(62), None, Some(63)],
        &[61, 63],
    );
    let (derivations, losses) = decode(&bytes, &meta);
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(derivations[0].results, [Some(61), None, None, Some(63)]);
}

/// A version-4 stream whose item-tail separator is `separator`.
fn stream_with_separator(separator: [u8; 3]) -> (Vec<u8>, crate::metastream::MetaStream) {
    let (mut bytes, meta) = stream(Form::new(4, true, 1), &[Some(61)]);
    let end = usize::try_from(meta.records[2].bulk_offset).unwrap();
    // The separator, an eleven-byte reference, one zero byte, and the
    // eleven-byte sketch reference close the record.
    bytes[end - 26..end - 23].copy_from_slice(&separator);
    (bytes, meta)
}

#[test]
fn a_separator_that_starts_with_one_can_set_its_second_and_third_bytes() {
    for separator in [[1, 0, 0], [1, 1, 0], [1, 1, 1]] {
        let (bytes, meta) = stream_with_separator(separator);
        let (derivations, losses) = decode(&bytes, &meta);
        assert!(losses.is_empty(), "{separator:?}: {losses:?}");
        assert_eq!(derivations[0].source_reference, SOURCE);
        assert_eq!(derivations[0].results, [Some(61)]);
    }
}

fn assert_undecoded(bytes: &[u8], meta: &crate::metastream::MetaStream) {
    let (derivations, losses) = decode(bytes, meta);
    assert!(derivations.is_empty());
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::SketchDerivationUndecoded.kind()
    );
    assert!(loss.message.starts_with(&format!(
        "1 sketch derivation record(s) in {STREAM}, first record {DERIVATION},"
    )));
}

#[test]
fn a_flag_other_than_zero_or_one_leaves_the_record_undecoded() {
    let (mut bytes, meta) = stream(Form::new(1, true, 1), &[Some(61)]);
    let start = usize::try_from(meta.records[1].bulk_offset).unwrap();
    bytes[start + 21] = 2;
    assert_undecoded(&bytes, &meta);
}

#[test]
fn a_reference_to_a_record_of_another_type_leaves_the_record_undecoded() {
    let (bytes, mut meta) = stream(Form::new(1, true, 1), &[Some(61)]);
    meta.types[3].type_guid = SKETCH_SCOPE_TYPE.to_owned().try_into().unwrap();
    assert_undecoded(&bytes, &meta);
}

#[test]
fn a_result_map_without_its_closing_bytes_leaves_the_record_undecoded() {
    let (mut bytes, meta) = stream(Form::new(4, true, 1), &[Some(61)]);
    let last = bytes.len() - 8;
    bytes[last] = 2;
    assert_undecoded(&bytes, &meta);
}

#[test]
fn an_unknown_class_version_leaves_the_record_undecoded() {
    let (bytes, mut meta) = stream(Form::new(1, true, 1), &[Some(61)]);
    meta.types[0].version = 2;
    assert_undecoded(&bytes, &meta);
}

#[test]
fn a_separator_of_another_form_leaves_the_record_undecoded() {
    for separator in [[1, 0, 1], [1, 2, 0], [1, 1, 2], [2, 0, 0]] {
        let (bytes, meta) = stream_with_separator(separator);
        assert_undecoded(&bytes, &meta);
    }
}
