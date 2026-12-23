// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::appearance::Appearance;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Color;

use crate::materials::{EntryOwner, FaceAppearanceAssignment};

const FACE_GUID: &str = "aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb";
const OTHER_GUID: &str = "cccccccc-1111-2222-3333-dddddddddddd";
const VISUAL: &str = "11111111-2222-3333-4444-555555555555_Post2015";
const REVISION: &str = "11111111-2222-3333-4444-555555555555_Post2015_Post2015";

fn assignment(guid: &str, token: &str) -> FaceAppearanceAssignment {
    FaceAppearanceAssignment {
        face_guid: guid.into(),
        visual_guid: token.to_owned().try_into().expect("visual token"),
        color: Some(Color::new(0.25, 0.5, 0.75, 1.0).expect("normalized color")),
        owner: EntryOwner::Unknown,
        common_form: true,
    }
}

fn model() -> cadmpeg_ir::CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("synthetic cube");
    for (index, guid) in [FACE_GUID, OTHER_GUID].into_iter().enumerate() {
        ir.model.attributes.push(SourceAttribute {
            id: format!("test:model:attribute#{index}")
                .try_into()
                .expect("identity"),
            target: AttributeTarget::Face(ir.geometry.faces[index].id.clone()).into(),
            name: "ATTRIB_CUSTOM-attrib".into(),
            values: vec![
                Some(AttributeValue::String("NEUTRON_Material_attrib_def".into())),
                Some(AttributeValue::String(guid.into())),
            ],
        });
    }
    for (index, token) in [VISUAL, REVISION].into_iter().enumerate() {
        ir.model.appearances.push(Appearance {
            id: format!("test:model:appearance#{index}")
                .try_into()
                .expect("identity"),
            name: None,
            asset_guid: None,
            library_id: None,
            visual_guid: Some(token.into()),
            physical_token: None,
            schema: None,
            category: None,
            base_color: None,
            properties: Default::default(),
            textures: Vec::new(),
        });
    }
    ir
}

#[test]
fn distinct_face_material_revisions_report_loss_without_selecting_by_order() {
    for tokens in [[VISUAL, REVISION, VISUAL], [REVISION, VISUAL, REVISION]] {
        let mut ir = model();
        let explicit = Color::new(0.75, 0.5, 0.25, 1.0).expect("normalized color");
        if tokens[0] == REVISION {
            ir.geometry.faces[0].color = Some(explicit);
        }
        let expected_color = ir.geometry.faces[0]
            .color
            .or(assignment(FACE_GUID, VISUAL).color);
        let mut assignments = tokens.map(|token| assignment(FACE_GUID, token)).to_vec();
        assignments.push(assignment(OTHER_GUID, VISUAL));
        let losses = super::super::resolve_face_appearance_bindings(&mut ir, &assignments)
            .expect("distinct visual tokens are admitted");
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code.local_code(),
            "material.face-appearance-ambiguous"
        );
        assert_eq!(
            losses[0].code,
            crate::loss::F3dLossCode::FaceAppearanceAmbiguous.kind()
        );
        assert_eq!(ir.model.appearances.len(), 2);
        assert_eq!(ir.model.appearance_bindings.len(), 1);
        assert_eq!(
            ir.model.appearance_bindings[0].target,
            cadmpeg_ir::appearance::AppearanceTarget::Face(ir.geometry.faces[1].id.clone()).into()
        );
        assert_eq!(ir.geometry.faces[0].color, expected_color);
    }
}

/// Copied bodies share the GUIDs of their faces. The entry of the record of
/// its own body gives the appearance of such a face.
#[test]
fn a_face_guid_of_several_bodies_takes_the_entry_of_its_own_body() {
    let other = cadmpeg_ir::ids::BodyId::mint("test:brep:body#other").expect("identity");
    for order in [[0, 1], [1, 0]] {
        let mut ir = model();
        let own = ir.geometry.bodies[0].id.clone();
        let entries = [(VISUAL, own.clone()), (REVISION, other.clone())].map(|(token, body)| {
            FaceAppearanceAssignment {
                owner: EntryOwner::Body(body),
                ..assignment(FACE_GUID, token)
            }
        });
        let losses = super::super::resolve_face_appearance_bindings(
            &mut ir,
            &order.map(|index| entries[index].clone()),
        )
        .expect("the entry of the own body");
        let [binding] = ir.model.appearance_bindings.as_slice() else {
            panic!("one binding")
        };
        assert_eq!(binding.appearance, ir.model.appearances[0].id);
        let [loss] = losses.as_slice() else {
            panic!("one loss: {losses:?}")
        };
        assert_eq!(
            loss.code,
            crate::loss::F3dLossCode::FaceAppearanceAmbiguous.kind()
        );
        assert!(loss.message.contains("(DR-4320)"), "{}", loss.message);
    }
}

/// Resolve `entries`, and return the visual token and the colour of the first
/// face, with the losses.
fn resolved(
    entries: &[FaceAppearanceAssignment],
) -> (Option<String>, Option<Color>, Vec<LossNote>) {
    let mut ir = model();
    ir.geometry.faces[0].color = None;
    let losses = super::super::resolve_face_appearance_bindings(&mut ir, entries)
        .expect("the entries are admitted");
    let visual = ir.model.appearance_bindings.first().and_then(|binding| {
        let mut appearances = ir.model.appearances.iter();
        appearances
            .find(|appearance| appearance.id == binding.appearance)
            .and_then(|appearance| appearance.visual_guid.clone())
    });
    (visual, ir.geometry.faces[0].color, losses)
}

fn own_body() -> EntryOwner {
    EntryOwner::Body(model().geometry.bodies[0].id.clone())
}

fn other_body(key: &str) -> EntryOwner {
    let id = cadmpeg_ir::ids::BodyId::mint(format!("test:brep:body#{key}"));
    EntryOwner::Body(id.expect("identity"))
}

fn red() -> Option<Color> {
    Color::new(1.0, 0.0, 0.0, 1.0)
}

fn assert_ambiguous(losses: &[LossNote], parts: &[&str]) {
    let ambiguous = crate::loss::F3dLossCode::FaceAppearanceAmbiguous.kind();
    assert_eq!(losses.len(), parts.len(), "{losses:?}");
    for (loss, part) in losses.iter().zip(parts) {
        assert_eq!(loss.code, ambiguous);
        assert!(loss.message.contains(part), "{}", loss.message);
    }
}

/// The face of a copied body that is painted again takes the appearance and
/// the colour of one entry.
#[test]
fn a_painted_face_of_a_copied_body_takes_no_colour_of_the_other_body() {
    let blue = assignment(FACE_GUID, VISUAL).color;
    for (own, other) in [(red(), blue), (None, blue), (red(), None)] {
        for (token, other_token) in [(VISUAL, REVISION), (VISUAL, VISUAL)] {
            // The appearance has no colour, so the default colour of the own
            // entry defers to another entry with that appearance.
            let expected = own.or(other.filter(|_| token == other_token));
            let mut entries = vec![
                FaceAppearanceAssignment {
                    owner: own_body(),
                    color: own,
                    ..assignment(FACE_GUID, token)
                },
                FaceAppearanceAssignment {
                    owner: other_body("other"),
                    color: other,
                    ..assignment(FACE_GUID, other_token)
                },
            ];
            for _ in 0..2 {
                let (visual, color, losses) = resolved(&entries);
                assert_eq!(visual.as_deref(), Some(VISUAL));
                assert_eq!(color, expected);
                assert_ambiguous(&losses, &["record of their own body"]);
                entries.reverse();
            }
        }
    }
}

/// Without an entry of its own body, a face keeps the entry of the common
/// form.
#[test]
fn a_face_without_an_entry_of_its_body_takes_that_of_the_common_form() {
    let common = FaceAppearanceAssignment {
        owner: other_body("other"),
        ..assignment(FACE_GUID, VISUAL)
    };
    let typed = FaceAppearanceAssignment {
        owner: other_body("third"),
        color: red(),
        common_form: false,
        ..assignment(FACE_GUID, REVISION)
    };
    for entries in [
        vec![common.clone()],
        vec![common.clone(), typed.clone()],
        vec![typed.clone(), common.clone()],
    ] {
        let (visual, color, losses) = resolved(&entries);
        assert_eq!(visual.as_deref(), Some(VISUAL));
        assert_eq!(color, common.color);
        assert_ambiguous(&losses, &["is not known to store one"]);
    }
    let other = FaceAppearanceAssignment {
        owner: other_body("other"),
        color: common.color,
        ..typed.clone()
    };
    let (visual, color, losses) = resolved(&[
        typed,
        FaceAppearanceAssignment {
            visual_guid: common.visual_guid,
            ..other
        },
    ]);
    assert_eq!((visual, color), (None, None));
    assert_ambiguous(&losses, &["was not selected", "different colours"]);
}

/// Entries of one body that differ select nothing by their order. An entry of
/// the common form holds over one of another form.
#[test]
fn entries_of_one_body_that_differ_charge_a_loss() {
    let own = |token, color, common_form| FaceAppearanceAssignment {
        owner: own_body(),
        color,
        common_form,
        ..assignment(FACE_GUID, token)
    };
    let blue = assignment(FACE_GUID, VISUAL).color;
    let not_selected = "was not selected";
    let colors = "different colours";
    let applies = "several that differ";
    for (second, expected, parts) in [
        (own(REVISION, blue, true), (None, blue), &[not_selected][..]),
        (
            own(REVISION, red(), true),
            (None, None),
            &[not_selected, colors][..],
        ),
        (
            own(VISUAL, red(), true),
            (Some(VISUAL), None),
            &[colors][..],
        ),
        (
            own(REVISION, red(), false),
            (Some(VISUAL), blue),
            &[applies][..],
        ),
        (
            own(VISUAL, red(), false),
            (Some(VISUAL), blue),
            &[applies][..],
        ),
    ] {
        let first = own(VISUAL, blue, true);
        for entries in [[first.clone(), second.clone()], [second, first]] {
            let (visual, color, losses) = resolved(&entries);
            assert_eq!((visual.as_deref(), color), expected);
            assert_ambiguous(&losses, parts);
        }
    }
}

/// An entry of the body of the face yields to another one when it states no
/// colour and its visual token has no asset.
#[test]
fn an_own_entry_without_a_colour_and_an_asset_yields_to_another_entry() {
    const MISSING: &str = "99999999-2222-3333-4444-555555555555";
    let entry = |owner, token, color| FaceAppearanceAssignment {
        color,
        owner,
        ..assignment(FACE_GUID, token)
    };
    let blue = assignment(FACE_GUID, VISUAL).color;
    let others = [
        (
            entry(other_body("other"), VISUAL, blue),
            (Some(VISUAL), blue),
        ),
        (
            entry(other_body("other"), VISUAL, None),
            (Some(VISUAL), None),
        ),
    ];
    for (other, expected) in others {
        let own = FaceAppearanceAssignment {
            common_form: false,
            ..entry(own_body(), MISSING, None)
        };
        for entries in [[own.clone(), other.clone()], [other, own]] {
            let (visual, color, losses) = resolved(&entries);
            assert_eq!((visual.as_deref(), color), expected);
            assert_ambiguous(&losses, &["selects no decoded appearance"]);
        }
    }
    // Of two entries of the common form, the colour alone holds.
    let (visual, color, losses) = resolved(&[
        entry(own_body(), MISSING, None),
        entry(other_body("other"), VISUAL, blue),
    ]);
    assert_eq!((visual, color), (None, blue));
    assert_ambiguous(&losses, &["was not selected"]);
    // The colour of the own entry holds without its asset.
    let (visual, color, losses) = resolved(&[
        entry(own_body(), MISSING, red()),
        entry(other_body("other"), VISUAL, blue),
    ]);
    assert_eq!((visual, color), (None, red()));
    let codes = losses.iter().map(|loss| loss.code.local_code());
    assert_eq!(
        codes.collect::<Vec<_>>(),
        [
            "material.face-appearance-ambiguous",
            "material.face-appearance-unresolved"
        ]
    );
}

/// The entries of two bodies name two appearances by tokens that differ in
/// letter case alone. The face takes the one of its own body, and no colour of
/// the other entry.
#[test]
fn an_own_entry_holds_over_one_whose_token_differs_in_letter_case() {
    let lower = "abcdef01-2222-3333-4444-555555555555";
    let upper = "ABCDEF01-2222-3333-4444-555555555555";
    let blue = Color::new(0.0, 0.0, 1.0, 1.0);
    // The other entry can store a colour that an own asset without one would
    // take from an entry with its token.
    for (asset_color, other_color) in [(blue, None), (blue, red()), (None, red())] {
        for common_form in [true, false] {
            let mut entries = [
                FaceAppearanceAssignment {
                    owner: own_body(),
                    color: None,
                    common_form,
                    ..assignment(FACE_GUID, upper)
                },
                FaceAppearanceAssignment {
                    owner: other_body("other"),
                    color: other_color,
                    ..assignment(FACE_GUID, lower)
                },
            ];
            for _ in 0..2 {
                let mut ir = model();
                ir.geometry.faces[0].color = None;
                for (appearance, token) in ir.model.appearances.iter_mut().zip([lower, upper]) {
                    appearance.visual_guid = Some(token.into());
                }
                ir.model.appearances[0].base_color = Color::new(0.5, 0.5, 0.5, 1.0);
                ir.model.appearances[1].base_color = asset_color;
                let losses = super::super::resolve_face_appearance_bindings(&mut ir, &entries)
                    .expect("the entries are admitted");
                let [binding] = ir.model.appearance_bindings.as_slice() else {
                    panic!("one binding")
                };
                assert_eq!(binding.appearance, ir.model.appearances[1].id);
                assert_eq!(ir.geometry.faces[0].color, None);
                let codes = losses.iter().map(|loss| loss.code.local_code());
                assert_eq!(
                    codes.collect::<Vec<_>>(),
                    [
                        "material.face-appearance-ambiguous",
                        "appearance.visual-token-assumed"
                    ]
                );
                entries.reverse();
            }
        }
    }
}

/// An attribute without one face GUID selects no appearance.
#[test]
fn a_malformed_face_material_attribute_charges_a_loss() {
    let text = |value: &str| Some(AttributeValue::String(value.into()));
    let name = "NEUTRON_Material_attrib_def";
    for values in [
        vec![text(name)],
        vec![text(name), text(FACE_GUID), text(OTHER_GUID)],
        vec![text(name), text(name), text(FACE_GUID)],
    ] {
        let mut ir = model();
        ir.model.attributes[0].values = values;
        let entries = [FACE_GUID, OTHER_GUID].map(|guid| assignment(guid, VISUAL));
        let losses = super::super::resolve_face_appearance_bindings(&mut ir, &entries)
            .expect("the other face keeps its appearance");
        let [binding] = ir.model.appearance_bindings.as_slice() else {
            panic!("one binding")
        };
        let face = ir.geometry.faces[1].id.clone();
        assert_eq!(
            binding.target,
            cadmpeg_ir::appearance::AppearanceTarget::Face(face).into()
        );
        let [loss] = losses.as_slice() else {
            panic!("one loss: {losses:?}")
        };
        assert_eq!(
            loss.code,
            crate::loss::F3dLossCode::FaceAppearanceUnresolved.kind()
        );
    }
}

#[test]
fn repeated_complete_face_material_token_binds_once_without_loss() {
    let mut ir = model();
    let assignment = assignment(FACE_GUID, VISUAL);
    let losses =
        super::super::resolve_face_appearance_bindings(&mut ir, &[assignment.clone(), assignment])
            .expect("equal complete tokens identify one candidate");
    assert!(losses.is_empty());
    assert_eq!(ir.model.appearance_bindings.len(), 1);
    assert_eq!(
        ir.model.appearance_bindings[0].appearance,
        ir.model.appearances[0].id
    );
}

/// Apply display members with opacity `0.5` to the first body of `ir`, and
/// return the codes of the charged losses.
fn halve_opacity(ir: &mut cadmpeg_ir::CadIr) -> Vec<cadmpeg_ir::report::loss::LossKind> {
    use crate::records::bodies::{BodyDisplay, BodyVisibility, BodyVisibilityWire};

    let visibility = BodyVisibility::try_from(BodyVisibilityWire {
        id: "f3d:Breps/BREP.synthetic.smbh:body-visibility#3".to_owned(),
        body: ir.geometry.bodies[0].id.clone(),
        stream: "Design/BulkStream.dat".to_owned(),
        byte_offset: 10,
        asm_body_key_offset: 20,
        asm_body_key: 3,
        entity_suffix: 7,
        browser_node_entity: 8,
        visible: true,
        display: Some(BodyDisplay {
            flag_offset: 30,
            shown: true,
            opacity: 0.5,
            record_version: 19,
        }),
    })
    .expect("body visibility");
    super::super::apply_body_opacities(ir, &[visibility])
        .into_iter()
        .map(|loss| loss.code)
        .collect()
}

/// The opacity of a body reaches the colour of a painted face, and the
/// assumption is charged.
#[test]
fn a_translucent_body_fades_its_painted_face_and_charges_the_assumption() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("synthetic cube");
    let color = Color::new(0.25, 0.5, 0.75, 1.0);
    ir.geometry.bodies[0].color = color;
    ir.geometry.faces[0].color = color;
    let losses = halve_opacity(&mut ir);
    let faded = Color::new(0.25, 0.5, 0.75, 0.5);
    assert_eq!(ir.geometry.bodies[0].color, faded);
    assert_eq!(ir.geometry.faces[0].color, faded);
    assert_eq!(ir.geometry.faces[1].color, None);
    assert_eq!(
        losses,
        [crate::loss::F3dLossCode::BodyDisplayAssumed.kind()]
    );
}

/// The opacity of a body multiplies the alpha of a transparent colour, and
/// the assumption is charged. An opaque colour charges nothing.
#[test]
fn a_translucent_body_with_a_transparent_colour_charges_the_assumption() {
    let assumed = vec![crate::loss::F3dLossCode::BodyDisplayAssumed.kind()];
    for (alpha, faded, charged) in [(1.0, 0.5, Vec::new()), (0.5, 0.25, assumed)] {
        let mut ir = cadmpeg_ir::examples::unit_cube().expect("synthetic cube");
        ir.geometry.bodies[0].color = Color::new(0.25, 0.5, 0.75, alpha);
        let losses = halve_opacity(&mut ir);
        assert_eq!(
            ir.geometry.bodies[0].color,
            Color::new(0.25, 0.5, 0.75, faded)
        );
        assert_eq!(losses, charged, "alpha {alpha}");
    }
}

#[test]
fn a_face_token_without_an_appearance_charges_a_loss() {
    let mut ir = model();
    let unknown = "99999999-2222-3333-4444-555555555555";
    let losses =
        super::super::resolve_face_appearance_bindings(&mut ir, &[assignment(FACE_GUID, unknown)])
            .expect("a visual token without an appearance is admitted");
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:#?}")
    };
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::FaceAppearanceUnresolved.kind()
    );
    assert!(ir.model.appearance_bindings.is_empty());
}

/// Two appearances can have the token of an entry in another letter case.
#[test]
fn a_face_token_that_several_appearances_have_takes_one_or_charges_a_loss() {
    use crate::loss::F3dLossCode::{FaceAppearanceUnresolved, VisualTokenAssumed};

    let tokens = [
        "abcdef01-2222-3333-4444-555555555555",
        "ABCDEF01-2222-3333-4444-555555555555",
    ];
    let mixed = "Abcdef01-2222-3333-4444-555555555555";
    for (token, differ, expected, code) in [
        (tokens[0], true, Some(0), VisualTokenAssumed),
        (tokens[1], true, Some(1), VisualTokenAssumed),
        (mixed, false, Some(0), VisualTokenAssumed),
        (mixed, true, None, FaceAppearanceUnresolved),
    ] {
        let mut ir = model();
        for (appearance, token) in ir.model.appearances.iter_mut().zip(tokens) {
            appearance.visual_guid = Some(token.into());
        }
        if differ {
            ir.model.appearances[1].base_color = Color::new(0.5, 0.5, 0.5, 1.0);
        }
        let losses = super::super::resolve_face_appearance_bindings(
            &mut ir,
            &[assignment(FACE_GUID, token)],
        )
        .expect("a visual token of several appearances is admitted");
        let [loss] = losses.as_slice() else {
            panic!("one loss: {losses:#?}")
        };
        assert_eq!(loss.code, code.kind(), "{token}, {differ}");
        let bound = ir.model.appearance_bindings.iter();
        let bound = bound.map(|binding| &binding.appearance).collect::<Vec<_>>();
        let expected = expected.map(|index: usize| &ir.model.appearances[index].id);
        assert_eq!(bound, expected.into_iter().collect::<Vec<_>>());
    }
}

/// Two entries of one face GUID whose tokens differ in letter case alone are
/// two candidates when they select two appearances.
#[test]
fn face_tokens_in_two_letter_cases_are_two_candidates_when_they_select_two_appearances() {
    use crate::loss::F3dLossCode::{self, FaceAppearanceAmbiguous, VisualTokenAssumed};

    let lower = "abcdef01-2222-3333-4444-555555555555";
    let upper = "ABCDEF01-2222-3333-4444-555555555555";
    for (second_token, entries, expected, code) in [
        (
            Some(upper),
            [lower, upper],
            None,
            Some(FaceAppearanceAmbiguous),
        ),
        (
            Some(upper),
            [upper, lower],
            None,
            Some(FaceAppearanceAmbiguous),
        ),
        (
            Some(upper),
            [upper, upper],
            Some(1),
            Some(VisualTokenAssumed),
        ),
        (None, [lower, upper], Some(0), None),
        (None, [upper, lower], Some(0), None),
    ] {
        let mut ir = model();
        ir.model.appearances[0].visual_guid = Some(lower.into());
        ir.model.appearances[1].visual_guid = second_token.map(Into::into);
        ir.model.appearances[1].base_color = Color::new(0.5, 0.5, 0.5, 1.0);
        let losses = super::super::resolve_face_appearance_bindings(
            &mut ir,
            &entries.map(|token| assignment(FACE_GUID, token)),
        )
        .expect("the entries are admitted");
        let codes = losses.iter().map(|loss| &loss.code);
        let wanted = code.map(F3dLossCode::kind);
        assert_eq!(
            codes.collect::<Vec<_>>(),
            wanted.iter().collect::<Vec<_>>(),
            "{entries:?}"
        );
        let bound = ir.model.appearance_bindings.iter();
        let bound = bound.map(|binding| &binding.appearance).collect::<Vec<_>>();
        let expected = expected.map(|index: usize| &ir.model.appearances[index].id);
        assert_eq!(bound, expected.into_iter().collect::<Vec<_>>());
    }
}

fn synthetic_body_presentation_payloads(entity: u64, body_name: &str) -> (Vec<u8>, Vec<u8>) {
    use crate::records::entity_header::DESIGN_MODULE_BODY;
    use crate::records::presentation::{
        BODY_PRESENTATION_BASE_TYPE_GUID, BODY_PRESENTATION_TYPE_GUID,
        BODY_PRESENTATION_TYPE_VERSION, BODY_SCENE_NODE_TYPE_GUID, BODY_SCENE_NODE_TYPE_VERSION,
        BREP_CONTAINER_TYPE_GUID, BREP_CONTAINER_TYPE_VERSION, MODERN_APPEARANCE_LIBRARY_IDS,
        PHYSICAL_MATERIAL_LIBRARY_ID,
    };
    use crate::test_support::streams_fixture::design_metastream_with_records;
    use crate::test_support::{lp_ascii, lp_utf16, push_reference_u64};

    let body_tag = 256u32;
    let node_guid = "11111111-2222-8333-A444-555555555555";
    let visual_guid = "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE_Post2015";
    let mut bulk = Vec::new();
    lp_ascii(&mut bulk, &body_tag.to_string());
    bulk.extend_from_slice(&entity.to_le_bytes());
    bulk.extend_from_slice(&[0; 6]);
    lp_utf16(&mut bulk, &format!("0_{entity}"));
    lp_utf16(&mut bulk, node_guid);
    bulk.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    lp_utf16(&mut bulk, "99999999-8888-8777-A666-555555555555");
    lp_utf16(&mut bulk, PHYSICAL_MATERIAL_LIBRARY_ID);
    lp_utf16(&mut bulk, "PrismMaterial-001");
    push_reference_u64(&mut bulk, 7);
    bulk.push(0);
    push_reference_u64(&mut bulk, entity + 1);
    lp_utf16(&mut bulk, body_name);
    bulk.extend_from_slice(&1.0f32.to_le_bytes());
    bulk.extend_from_slice(&[1, 1]);
    lp_utf16(&mut bulk, visual_guid);
    for marker in MODERN_APPEARANCE_LIBRARY_IDS {
        lp_utf16(&mut bulk, marker);
    }

    let types = [
        (
            BODY_PRESENTATION_TYPE_GUID,
            BODY_PRESENTATION_BASE_TYPE_GUID,
            BODY_PRESENTATION_TYPE_VERSION,
            DESIGN_MODULE_BODY,
            &[entity][..],
        ),
        (
            BREP_CONTAINER_TYPE_GUID,
            "",
            BREP_CONTAINER_TYPE_VERSION,
            "",
            &[7],
        ),
        (
            BODY_SCENE_NODE_TYPE_GUID,
            "",
            BODY_SCENE_NODE_TYPE_VERSION,
            "",
            &[entity + 1],
        ),
    ];
    let records = [(entity, 0)];
    let meta = design_metastream_with_records(&types, &records);
    (bulk, meta)
}

fn synthetic_body_presentation_archive(stream_name: &str, entity: u64, body_name: &str) -> Vec<u8> {
    use crate::test_support::manifest_fixture::write_synthetic_manifests;
    use std::io::{Cursor, Write};
    use zip::CompressionMethod;

    let (bulk, meta) = synthetic_body_presentation_payloads(entity, body_name);
    let meta_entry = format!(
        "{}/MetaStream.dat",
        stream_name
            .strip_suffix("/BulkStream.dat")
            .unwrap_or(stream_name)
    );

    let stored = crate::zip_write::file_options(CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut zip, stored);
    zip.start_file(stream_name, stored).unwrap();
    zip.write_all(&bulk).unwrap();
    zip.start_file(&meta_entry, stored).unwrap();
    zip.write_all(&meta).unwrap();
    zip.finish().unwrap().into_inner()
}

fn synthetic_two_stream_presentation_archive(
    stream1: &str,
    entity1: u64,
    name1: &str,
    stream2: &str,
    entity2: u64,
    name2: &str,
) -> Vec<u8> {
    use crate::test_support::manifest_fixture::write_synthetic_manifests;
    use std::io::{Cursor, Write};
    use zip::CompressionMethod;

    let stored = crate::zip_write::file_options(CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut zip, stored);

    for (stream, entity, name) in [(stream1, entity1, name1), (stream2, entity2, name2)] {
        let (bulk, meta) = synthetic_body_presentation_payloads(entity, name);
        let meta_entry = format!(
            "{}/MetaStream.dat",
            stream.strip_suffix("/BulkStream.dat").unwrap_or(stream)
        );
        zip.start_file(stream, stored).unwrap();
        zip.write_all(&bulk).unwrap();
        zip.start_file(&meta_entry, stored).unwrap();
        zip.write_all(&meta).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn make_body_binding(
    stream: &str,
    asm_key_offset: u64,
    entity_suffix: u64,
    body: &str,
) -> crate::records::bodies::DesignBodyBinding {
    crate::records::bodies::DesignBodyBinding::try_from(
        crate::records::bodies::DesignBodyBindingWire {
            component_owner: None,
            component_owner_unresolved: false,
            history_only: false,
            selector_ordinal: false,
            consumers: Vec::new(),
            id: crate::ids::native_design_body_binding_id(stream, asm_key_offset),
            stream: stream.into(),
            pair_count: 1,
            pair_ordinal: 0,
            asm_body_key: 7,
            asm_body_key_offset: asm_key_offset,
            entity_suffix,
            entity_suffix_offset: asm_key_offset + 8,
            blob_name: "BREP.synthetic.smbh".into(),
            blob_name_offset: asm_key_offset + 32,
            body: Some(cadmpeg_ir::ids::BodyId::mint(body).expect("identity grammar")),
        },
    )
    .unwrap()
}

#[test]
fn default_body_names_are_identified() {
    use crate::design::decode::presentation::is_default_body_name;
    assert!(is_default_body_name("Body"));
    assert!(is_default_body_name("Body1"));
    assert!(is_default_body_name("Body2"));
    assert!(is_default_body_name("Body42"));
    assert!(is_default_body_name("Body999"));
    assert!(!is_default_body_name("Body_1"));
    assert!(!is_default_body_name("BodyPart"));
    assert!(!is_default_body_name("Bottom"));
    assert!(!is_default_body_name("Top"));
    assert!(!is_default_body_name(""));
}

#[test]
fn apply_body_presentation_names_joins_custom_name_stream_qualified() {
    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let entity = 42u64;
    let archive = synthetic_body_presentation_archive(stream, entity, "Bottom");

    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        let mut ir = model();
        let body_id = ir.geometry.bodies[0].id.clone();
        ir.geometry.bodies[0].name = None;
        ir.geometry.bodies[0].visible = Some(true);

        let binding = make_body_binding(stream, 100, entity, body_id.as_str());
        super::super::apply_body_presentation_names(&mut ir, scan, &[binding]).unwrap();
        assert_eq!(ir.geometry.bodies[0].name.as_deref(), Some("Bottom"));
    });
}

#[test]
fn apply_body_presentation_names_skips_when_stream_mismatches() {
    let presentation_stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let binding_stream = "FusionAssetName[Active]/Design2/BulkStream.dat";
    let entity = 42u64;
    let archive = synthetic_body_presentation_archive(presentation_stream, entity, "Bottom");

    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        let mut ir = model();
        let body_id = ir.geometry.bodies[0].id.clone();
        ir.geometry.bodies[0].name = None;
        ir.geometry.bodies[0].visible = Some(true);

        let binding = make_body_binding(binding_stream, 100, entity, body_id.as_str());
        super::super::apply_body_presentation_names(&mut ir, scan, &[binding]).unwrap();
        assert_eq!(ir.geometry.bodies[0].name, None);
    });
}

#[test]
fn apply_body_presentation_names_skips_ambiguous_bindings_in_same_stream() {
    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let entity = 42u64;
    let archive = synthetic_body_presentation_archive(stream, entity, "Bottom");

    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        let mut ir = model();
        let body_id = ir.geometry.bodies[0].id.clone();
        ir.geometry.bodies[0].name = None;
        ir.geometry.bodies[0].visible = Some(true);

        let binding1 = make_body_binding(stream, 100, entity, body_id.as_str());
        let binding2 = make_body_binding(stream, 200, entity, body_id.as_str());
        let losses =
            super::super::apply_body_presentation_names(&mut ir, scan, &[binding1, binding2])
                .unwrap();
        assert_eq!(
            ir.geometry.bodies[0].name, None,
            "sole-pair check must skip ambiguous bindings"
        );
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::F3dLossCode::BodyDisplayNameAmbiguous
                .note("")
                .code
        );
    });
}

#[test]
fn apply_body_presentation_names_reports_loss_on_conflicting_body_names() {
    let stream1 = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let stream2 = "FusionAssetName[Active]/FusionDesignSegmentType2/BulkStream.dat";
    let entity = 42u64;
    let archive = synthetic_two_stream_presentation_archive(
        stream1, entity, "Bottom", stream2, entity, "Top",
    );

    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        let mut ir = model();
        let body_id = ir.geometry.bodies[0].id.clone();
        ir.geometry.bodies[0].name = None;
        ir.geometry.bodies[0].visible = Some(true);

        let binding1 = make_body_binding(stream1, 100, entity, body_id.as_str());
        let binding2 = make_body_binding(stream2, 200, entity, body_id.as_str());
        let losses =
            super::super::apply_body_presentation_names(&mut ir, scan, &[binding1, binding2])
                .unwrap();
        assert_eq!(ir.geometry.bodies[0].name, None);
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::F3dLossCode::BodyDisplayNameAmbiguous
                .note("")
                .code
        );
    });
}

#[test]
fn apply_body_presentation_names_ignores_default_body_names() {
    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let entity = 42u64;
    for default_name in ["Body", "Body1", "Body42"] {
        let archive = synthetic_body_presentation_archive(stream, entity, default_name);

        crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            let mut ir = model();
            let body_id = ir.geometry.bodies[0].id.clone();
            ir.geometry.bodies[0].name = None;
            ir.geometry.bodies[0].visible = Some(true);

            let binding = make_body_binding(stream, 100, entity, body_id.as_str());
            super::super::apply_body_presentation_names(&mut ir, scan, &[binding]).unwrap();
            assert_eq!(ir.geometry.bodies[0].name, None);
        });
    }
}

#[test]
fn apply_body_presentation_names_renames_body_with_none_visibility() {
    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let entity = 42u64;
    let archive = synthetic_body_presentation_archive(stream, entity, "Bottom");

    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        let mut ir = model();
        let body_id = ir.geometry.bodies[0].id.clone();
        ir.geometry.bodies[0].name = None;
        ir.geometry.bodies[0].visible = None;

        let binding = make_body_binding(stream, 100, entity, body_id.as_str());
        super::super::apply_body_presentation_names(&mut ir, scan, &[binding]).unwrap();
        assert_eq!(ir.geometry.bodies[0].name.as_deref(), Some("Bottom"));
    });
}

#[test]
fn apply_body_presentation_names_preserves_existing_body_name() {
    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let entity = 42u64;
    let archive = synthetic_body_presentation_archive(stream, entity, "Bottom");

    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        let mut ir = model();
        let body_id = ir.geometry.bodies[0].id.clone();
        ir.geometry.bodies[0].name = Some("CustomExisting".to_string());
        ir.geometry.bodies[0].visible = Some(true);

        let binding = make_body_binding(stream, 100, entity, body_id.as_str());
        super::super::apply_body_presentation_names(&mut ir, scan, &[binding]).unwrap();
        assert_eq!(
            ir.geometry.bodies[0].name.as_deref(),
            Some("CustomExisting")
        );
    });
}

#[test]
fn apply_body_presentation_names_does_not_alias_across_streams() {
    let stream1 = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let stream2 = "FusionAssetName[Active]/FusionDesignSegmentType2/BulkStream.dat";
    let entity = 42u64;
    let archive = synthetic_two_stream_presentation_archive(
        stream1, entity, "PlateOne", stream2, entity, "PlateTwo",
    );

    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        let mut ir = model();
        let body1_id = ir.geometry.bodies[0].id.clone();
        ir.geometry.bodies[0].name = None;
        ir.geometry.bodies[0].visible = Some(true);

        let mut body2 = ir.geometry.bodies[0].clone();
        let body2_id = cadmpeg_ir::ids::BodyId::mint("test:model:body#2").unwrap();
        body2.id = body2_id.clone();
        body2.name = None;
        body2.visible = Some(true);
        ir.geometry.bodies.push(body2);

        let binding1 = make_body_binding(stream1, 100, entity, body1_id.as_str());
        let binding2 = make_body_binding(stream2, 200, entity, body2_id.as_str());
        super::super::apply_body_presentation_names(&mut ir, scan, &[binding1, binding2]).unwrap();
        assert_eq!(ir.geometry.bodies[0].name.as_deref(), Some("PlateOne"));
        assert_eq!(ir.geometry.bodies[1].name.as_deref(), Some("PlateTwo"));
    });
}
