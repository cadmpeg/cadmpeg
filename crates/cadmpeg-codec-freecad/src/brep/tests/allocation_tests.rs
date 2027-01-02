// SPDX-License-Identifier: Apache-2.0
//! Input-sized BREP parser allocation tests.

use crate::native::{PropertyBody, PropertyRecord, RetainedXml};
use crate::property_type::PropertyFamily;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

fn shape_property(xml: &str) -> PropertyRecord {
    PropertyRecord {
        id: "fcstd:native:property#Owner:Shape".into(),
        owner: "fcstd:native:object#Owner".into(),
        name: "Shape".into(),
        type_name: "Part::PropertyPartShape".into(),
        family: PropertyFamily::Geometry,
        status: None,
        body: PropertyBody::Transient,
        order: 0,
        xml: RetainedXml::from_text(xml.into(), 0).expect("test XML span"),
    }
}

#[test]
fn uppercase_binary_shape_extension_selects_binary_reader() {
    let property = shape_property("<Property><Part file=\"Body.BIN\"/></Property>");
    let entry = crate::test_support::entry_record(
        "fcstd:native:entry#Body.BIN".into(),
        "Body.BIN".into(),
        cadmpeg_core::container::ContainerRole::Brep,
        Vec::new(),
        b"garbage\n".to_vec(),
    );
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &policy).expect("empty root is within policy");
    let error = super::super::parse_payloads(&ctx, &[property], &[entry])
        .expect_err("malformed binary payload");
    assert!(error
        .to_string()
        .contains("unsupported binary B-rep header"));
}
