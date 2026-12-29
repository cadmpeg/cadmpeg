// SPDX-License-Identifier: Apache-2.0

use crate::materials::bind_body_overrides;
use cadmpeg_ir::appearance::{AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::codec::Codec;
use cadmpeg_ir::ids::{AppearanceId, BodyId};
use std::collections::BTreeSet;

fn body(name: &str) -> BodyId {
    BodyId::mint(format!("f3d:brep/a.smbh/brep:entity#{name}")).expect("identity grammar")
}

fn binding(id: &str, body: &BodyId, appearance: &str) -> AppearanceBinding {
    AppearanceBinding {
        id: format!("f3d:appearance:body#{id}")
            .try_into()
            .expect("valid identity"),
        target: AppearanceTarget::Body(body.clone()).into(),
        appearance: AppearanceId::mint(format!("f3d:test:appearance#{appearance}"))
            .expect("identity grammar"),
        precedence: None,
        source_entity_id: None,
        visible: None,
        channels: Default::default(),
        native_ref: None,
    }
}

#[test]
fn a_repeat_of_the_assigned_appearance_does_not_consume_the_override() {
    let first = body("1");
    let assigned = binding("assigned-1", &first, "material");
    let repeat = binding("override-0", &first, "material");
    let over = binding("override-1", &first, "override");
    let mut bindings = vec![assigned];
    let mut overridden = Default::default();
    let mut losses = Vec::new();

    let none = BTreeSet::new();
    bind_body_overrides(&mut bindings, &mut overridden, &mut losses, [repeat], &none);
    bind_body_overrides(
        &mut bindings,
        &mut overridden,
        &mut losses,
        [over.clone()],
        &none,
    );

    assert_eq!(bindings, vec![over]);
    assert_eq!(losses.len(), 1);
}

/// `identifiers` is an appearance without a look. The first override of a body
/// counts, also where it replaces nothing.
#[test]
fn an_override_without_a_look_replaces_no_decoded_appearance() {
    let first = body("1");
    let placeholders = BTreeSet::from([
        binding("-", &first, "identifiers").appearance,
        binding("-", &first, "own-identifiers").appearance,
    ]);
    let (none, look) = ("identifiers", "look");
    for (assigned, overrides, bound, undecoded, losses_charged) in [
        ("material", &[none][..], "material", true, 0),
        ("own-identifiers", &[none][..], none, false, 1),
        ("material", &[look, none][..], look, false, 2),
        ("material", &[none, look][..], "material", true, 1),
        ("material", &[none, none][..], "material", true, 0),
    ] {
        let mut bindings = vec![binding("assigned", &first, assigned)];
        let mut losses = Vec::new();
        let yielding = bind_body_overrides(
            &mut bindings,
            &mut BTreeSet::new(),
            &mut losses,
            overrides.iter().map(|name| binding(name, &first, name)),
            &placeholders,
        );
        let [kept] = bindings.as_slice() else {
            panic!("one binding: {bindings:?}")
        };
        assert_eq!(kept.appearance, binding("-", &first, bound).appearance);
        assert_eq!(!yielding.is_empty(), undecoded, "{assigned} {overrides:?}");
        assert_eq!(losses.len(), losses_charged, "{assigned} {overrides:?}");
    }
}

#[test]
fn decode_binds_the_override_appearance_over_a_different_assignment_and_charges_the_assumption() {
    use crate::test_support::appearance_fixture::{
        f3d_with_appearance_record, BODY_VISUAL, EARLIER_BODY_PRESENTATION,
    };

    let assigned = BODY_VISUAL;
    let overriding = "00000000-2222-3333-4444-555555555555";
    let f3d = f3d_with_appearance_record(
        &crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh(),
        EARLIER_BODY_PRESENTATION,
        overriding,
    );
    let result = crate::F3dCodec
        .decode(
            &mut std::io::Cursor::new(f3d),
            &cadmpeg_ir::codec::DecodeOptions::default(),
        )
        .expect("override decode");
    let model = &result.ir().model;
    let appearance = |guid: &str| {
        model
            .appearances
            .iter()
            .find(|appearance| appearance.visual_guid.as_deref() == Some(guid))
            .unwrap_or_else(|| panic!("appearance {guid} decoded"))
            .id
            .clone()
    };
    assert_eq!(model.appearance_bindings.len(), 1);
    assert_eq!(
        model.appearance_bindings[0].appearance,
        appearance(overriding)
    );
    assert_ne!(
        model.appearance_bindings[0].appearance,
        appearance(assigned)
    );
    let charged = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::F3dLossCode::BodyOverridePrecedenceAssumed.kind())
        .count();
    assert_eq!(charged, 1);
}
