// SPDX-License-Identifier: Apache-2.0

use super::{archive, archive_entries, FcstdCodec};
use cadmpeg_core::decode::{
    DecodePolicy, LimitScope, ResourceDimension, ResourceFailure, ResourceLimit,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, DecodeFailure, DecodeOptions};
use std::io::Cursor;

#[test]
fn brep_pipeline_isolates_part_limits_but_propagates_session_limits_and_io() {
    let part_limit = CodecError::ResourceLimit(ResourceLimit {
        scope: LimitScope::Part,
        dimension: ResourceDimension::DecompressedBytes,
        reason: ResourceFailure::BudgetExceeded,
        limit: 16,
        used: 0,
        additional: 32,
        operation: "test shape",
    });
    let session_limit = CodecError::ResourceLimit(ResourceLimit {
        scope: LimitScope::Session,
        dimension: ResourceDimension::DecompressedBytes,
        reason: ResourceFailure::BudgetExceeded,
        limit: 16,
        used: 0,
        additional: 32,
        operation: "test session",
    });
    let io_error = CodecError::Io(std::io::ErrorKind::UnexpectedEof.into());

    assert!(crate::brep::pipeline::costs_one_shape(&part_limit));
    assert!(!crate::brep::pipeline::costs_one_shape(&session_limit));
    assert!(!crate::brep::pipeline::costs_one_shape(&io_error));
}

#[test]
fn corrupt_element_map_gives_up_part_and_preserves_document_and_session_limit_propagates() {
    let document = br#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Feature" name="Part" id="1"/></Objects>
<ObjectData Count="1"><Object name="Part"><Properties Count="1">
<Property name="Shape" type="Part::PropertyPartShape">
<Part ElementMap="0.15.70200" file="Part.brp"><ElementMap2 count="1" file="missing.map"/></Part>
</Property>
</Properties></Object></ObjectData>
</Document>"#;
    let source = archive_entries(&[("Document.xml", document)]);
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(&source), &DecodeOptions::default())
        .expect("missing element-map entry should give up only the element map");
    assert!(!decoded.report().losses.is_empty());

    let mut session_policy = DecodePolicy::service();
    session_policy.limits.max_entities = 0;
    let error = FcstdCodec
        .decode(
            &mut Cursor::new(archive(
                r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="1"><Object type="Part::Feature" name="Part" id="1"/></Objects><ObjectData Count="1"><Object name="Part"><Properties Count="0"/></Object></ObjectData></Document>"#,
            )),
            &DecodeOptions {
                policy: session_policy,
                ..DecodeOptions::default()
            },
        )
        .expect_err("session limit must propagate");
    assert!(matches!(
        error,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit)) if limit.scope == LimitScope::Session
    ));
}
