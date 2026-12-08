// SPDX-License-Identifier: Apache-2.0
use super::{fidelity, id, record, report};
use crate::annotations::AnnotationBuilder;
use crate::hash::digest::Sha256Digest;
use crate::source_fidelity::{DecodeSidecar, SourceFidelity};
use crate::Exactness;
use cadmpeg_core::decode::ArenaClass;

fn written(
    report: &crate::report::decode::DecodeReport,
    fidelity: &SourceFidelity,
    annotations: &crate::Annotations,
) -> String {
    let mut bytes = Vec::new();
    DecodeSidecar::write_bound(
        &mut bytes,
        &Sha256Digest::digest(b"cadir"),
        report,
        fidelity,
        annotations,
    )
    .unwrap();
    String::from_utf8(bytes).unwrap()
}

#[test]
fn a_bound_sidecar_states_the_given_annotations_and_no_record_of_the_cadir_read() {
    let mut source = fidelity();
    source
        .insert_retained_record(
            id("kept"),
            record(b"kept").with_untyped([ArenaClass::Model]),
        )
        .unwrap();
    source
        .insert_retained_record(
            id("read"),
            record(b"read").with_untyped([ArenaClass::Design]),
        )
        .unwrap();
    source.cadir_stubs.insert(id("read").as_str().to_owned());
    let mut builder = AnnotationBuilder::new();
    builder.exactness("test:model:point#written", Exactness::Derived);
    let annotations = builder.build();

    let mut stated = fidelity();
    stated
        .insert_retained_record(
            id("kept"),
            record(b"kept").with_untyped([ArenaClass::Model]),
        )
        .unwrap();
    stated.annotations = annotations.clone();
    let expected = DecodeSidecar::bind_sha256(Sha256Digest::digest(b"cadir"), report(), stated)
        .to_canonical_json()
        .unwrap();
    assert_eq!(written(&report(), &source, &annotations), expected);
    assert!(!expected.contains(id("read").as_str()));
    assert!(expected.contains("test:model:point#written"));
}
