use super::*;
use crate::test_support::{indexed_header, push_marked_reference};
use cadmpeg_test_support::bytes::push_lp;

/// CADIR §3.3: each give-up states its own cause. A nonfinite scalar breaks
/// the frame, and the adjacent form without a reading conforms to it.
#[test]
fn work_axis_failures_of_different_causes_stay_separate() {
    let mut bytes = f64::NAN.to_le_bytes().to_vec();
    bytes.extend_from_slice(&[0; 8]);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, source) = DecodeContext::from_root_bytes(
        &bytes,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    let mut reader = Reader::new(source, 0, bytes.len()).unwrap();
    assert_eq!(reader.real(), ReadField::Unread);
    reader.tail(
        8,
        Cause::Undecoded,
        "WorkAxis carrier has an unreadable class tail",
    );
    let spans = reader
        .failures
        .iter()
        .map(|failure| (failure.start, failure.end, failure.cause))
        .collect::<Vec<_>>();
    assert_eq!(
        spans,
        [(0, 8, Cause::Unreadable), (8, 16, Cause::Undecoded)]
    );
    assert!(matches!(
        reader.failures[1].error,
        CodecError::NotImplemented(_)
    ));
    ctx.finish_session().unwrap();
}

/// f3d.md: a `WorkAxis` scope references its axis entity after its property
/// block and a u32.
#[test]
fn a_work_axis_scope_names_the_axis_entity_that_it_references() {
    let record = |block: &[u8], target: u32| {
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, *b"301", 77);
        bytes.extend_from_slice(&[0; 9]);
        bytes.extend_from_slice(block);
        bytes.extend_from_slice(&6u32.to_le_bytes());
        push_marked_reference(&mut bytes, target);
        bytes
    };
    let mut property = vec![1, 1, 0, 0, 0];
    push_lp(&mut property, "EntityGenesis");
    push_lp(&mut property, "IntrinsicMetaTypeuint64");
    property.extend_from_slice(&5u64.to_le_bytes());
    let entities = crate::design::decode::meta::StreamTypes::from_iter([
        (74, (ORIGIN_AXIS_TYPE_GUID, 0)),
        (75, (POINT_DATA_TYPE_GUID, 1)),
    ]);
    let classes = HashMap::new();
    let registrations = WorkAxisRegistrations {
        entities: &entities,
        classes: &classes,
    };
    for block in [&[0][..], &[1, 0, 0, 0, 0][..], &property[..]] {
        assert_eq!(
            axis_entity(&record(block, 74), 0, registrations),
            Some(74),
            "{block:?}"
        );
        // Another type, and an identity that the type table does not list.
        assert_eq!(axis_entity(&record(block, 75), 0, registrations), None);
        assert_eq!(axis_entity(&record(block, 76), 0, registrations), None);
    }
    let mut null = record(&[0], 74);
    null.truncate(25);
    null.push(0);
    assert_eq!(axis_entity(&null, 0, registrations), None);
}
