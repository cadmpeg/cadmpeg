// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::topology::{Body, BodyKind};
use cadmpeg_ir::unknown::part::record_undecoded_kind;
use cadmpeg_test_support::ids::mint;

use super::state_records;
use crate::brep::site::Brep;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};

fn body() -> Body {
    Body {
        id: mint::<BodyId>("sldprt:brep:body#42"),
        kind: BodyKind::Sheet,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    }
}

/// The give-up of a site part that drops `record`, which does not read.
fn withheld(record: &str) -> GivenUpPart {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    ctx.give_up_part(
        Part::at(
            "sldprt",
            "parasolid-site",
            0,
            b"bytes",
            [cadmpeg_core::decode::ArenaClass::Model],
        )
        .dropping([cadmpeg_ir::ids::Identity::try_from(record.to_owned()).unwrap()]),
        Cause::Undecoded,
        cadmpeg_core::CodecError::NotImplemented("the record does not read".to_owned()),
    )
    .unwrap()
}

#[test]
fn a_replayed_state_keeps_readable_bodies_and_reports_withheld_records() {
    let body = body();
    let state = state_records(Brep {
        bodies: vec![body.clone()],
        given_up: vec![withheld("sldprt:brep:body#43")],
        ..Brep::default()
    })
    .unwrap();
    assert_eq!(state.bodies.as_slice(), std::slice::from_ref(&body.id));
    assert_eq!(state.geometry.bodies, [body]);
    assert_eq!(state.losses.len(), 1);
    assert_eq!(state.losses[0].code, record_undecoded_kind());
    assert!(state.losses[0].message.contains("sldprt:brep:body#43"));
}

#[test]
fn a_replayed_partition_whose_body_was_withheld_does_not_state_an_empty_model() {
    let state = state_records(Brep {
        given_up: vec![withheld("sldprt:brep:body#43")],
        ..Brep::default()
    });
    assert!(matches!(state, Err(reason) if reason == "the state has no readable body"));
}
