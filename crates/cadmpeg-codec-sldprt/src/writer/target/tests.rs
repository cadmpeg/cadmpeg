// SPDX-License-Identifier: Apache-2.0

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, ResourceLimits};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::features::geometry::FinitePoint3;
use cadmpeg_ir::math::Point3;

use super::stored_losses;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::parasolid::triangle_body;
use crate::writer::SourceInput;
use crate::SldprtCodec;

/// The losses of a part written as stored name the records that differ from
/// the source, and a decode the session refuses refuses the write.
#[test]
fn stored_losses_name_the_records_that_differ_from_the_source() {
    let image = sldprt_with_body(&triangle_body());
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(&image), &DecodeOptions::default())
        .unwrap();
    let mut edited = decoded.ir().clone();
    let at = edited.geometry.points[0].position().get();
    edited.geometry.points[0]
        .set_position(FinitePoint3::new(Point3::new(at.x + 1.0, at.y, at.z)).unwrap());
    let moved = edited.geometry.points[0].id.as_str().to_owned();

    let arena = DecodeArena::new();
    let policy = DecodePolicy {
        limits: ResourceLimits::desktop(),
    };
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let losses = stored_losses(&ctx, &edited, &SourceInput::new(&image), "the test").unwrap();
    assert!(
        losses.iter().any(|loss| loss.message.contains(&moved)),
        "{losses:?}"
    );

    let policy = DecodePolicy {
        limits: ResourceLimits {
            max_entities: 1,
            ..ResourceLimits::desktop()
        },
    };
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    assert!(matches!(
        stored_losses(&ctx, &edited, &SourceInput::new(&image), "the test"),
        Err(CodecError::ResourceLimit(_))
    ));
}
