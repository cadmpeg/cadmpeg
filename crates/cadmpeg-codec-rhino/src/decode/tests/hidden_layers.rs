// SPDX-License-Identifier: Apache-2.0

use super::{
    object_record_with_payload, point_payload, scan_with_objects, with_expand, ArchiveVersion,
    DecodeContext, ObjectRecord, RhinoCodec, POINT_CLASS,
};
use crate::test_support::test_dump::set_identity;
use cadmpeg_ir::codec::Codec;

/// A hidden layer is a gate of its own, so it leaves the flag of its object.
#[test]
fn the_flag_of_an_object_is_stated_without_its_layer() {
    let record = object_record_with_payload(ArchiveVersion::V5, 1, POINT_CLASS, &[]);
    let mut scan = scan_with_objects(&[record]);
    set_identity(&mut scan, 0, [0x31; 16], "layered", None, true);
    let ObjectRecord::Framed(object) = &mut scan.objects[0] else {
        panic!("test object is framed");
    };
    object.identity.effective_visible = false;
    let shown = |parent| crate::decode::object_display(&object.identity, None, parent).visible;
    assert_eq!(shown(None), Some(true));
    assert_eq!(shown(Some(false)), Some(false));
    object.identity.own_visible = Some(false);
    assert_eq!(
        crate::decode::object_display(&object.identity, None, None).visible,
        Some(false)
    );
}

/// The layers of two objects with one UUID cannot be told apart, so the flag
/// of each body keeps what its own layer hides.
#[test]
fn an_object_that_shares_its_uuid_stays_hidden_with_its_layer() {
    let record =
        |at| object_record_with_payload(ArchiveVersion::V5, 1, POINT_CLASS, &point_payload(at));
    let mut scan = scan_with_objects(&[record([1.0, 0.0, 0.0]), record([2.0, 0.0, 0.0])]);
    set_identity(&mut scan, 0, [0x31; 16], "on", None, true);
    set_identity(&mut scan, 1, [0x31; 16], "off", None, true);
    let ObjectRecord::Framed(object) = &mut scan.objects[1] else {
        panic!("test object is framed");
    };
    object.identity.effective_visible = false;
    with_expand(&scan, |expand| {
        let mut context = DecodeContext::new(RhinoCodec.native_token(), &scan, expand)
            .expect("transaction admitted");
        context.decode_geometry().expect("two points");
        let bodies = &context.session.document().geometry.bodies;
        let shown = bodies.iter().map(|body| body.visible).collect::<Vec<_>>();
        assert_eq!(shown, [Some(true), Some(false)]);
    });
}
