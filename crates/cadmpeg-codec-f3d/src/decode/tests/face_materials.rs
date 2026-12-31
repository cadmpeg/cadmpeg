// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::appearance::Appearance;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::topology::Color;
use cadmpeg_test_support::appearance::bind_color;

use crate::materials::{EntryOwner, FaceAppearanceAssignment};
use crate::test_support::body_map_fixture::resolved_body_binding;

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
            values: vec![
                Some(AttributeValue::String("NEUTRON_Material_attrib_def".into())),
                Some(AttributeValue::String(guid.into())),
            ],
            ..SourceAttribute::new(
                format!("test:model:attribute#{index}")
                    .try_into()
                    .expect("identity"),
                AttributeTarget::Face(ir.geometry.faces[index].id.clone()).into(),
                "ATTRIB_CUSTOM-attrib".into(),
            )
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
        let losses = super::super::resolve_face_appearance_bindings(
            &mut ir,
            &assignments,
            &std::collections::BTreeSet::new(),
        )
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
            &std::collections::BTreeSet::new(),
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

#[test]
fn an_own_entry_holds_over_one_whose_token_differs_in_letter_case() {
    let lower = "abcdef01-2222-3333-4444-555555555555";
    let upper = "ABCDEF01-2222-3333-4444-555555555555";
    let blue = Color::new(0.0, 0.0, 1.0, 1.0);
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
                let losses = super::super::resolve_face_appearance_bindings(
                    &mut ir,
                    &entries,
                    &std::collections::BTreeSet::new(),
                )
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
        let losses = super::super::resolve_face_appearance_bindings(
            &mut ir,
            &entries,
            &std::collections::BTreeSet::new(),
        )
        .expect("the other face keeps its appearance");
        let [binding] = ir.model.appearance_bindings.as_slice() else {
            panic!("one binding")
        };
        let face = ir.geometry.faces[1].id.clone();
        assert_eq!(
            binding.target,
            cadmpeg_ir::appearance::AppearanceTarget::Face(face).into()
        );
        let [attribute, assignment] = losses.as_slice() else {
            panic!("the attribute and the assignment that no face carries: {losses:?}")
        };
        for loss in [attribute, assignment] {
            assert_eq!(
                loss.code,
                crate::loss::F3dLossCode::FaceAppearanceUnresolved.kind()
            );
        }
    }
}

#[test]
fn repeated_complete_face_material_token_binds_once_without_loss() {
    let mut ir = model();
    let assignment = assignment(FACE_GUID, VISUAL);
    let losses = super::super::resolve_face_appearance_bindings(
        &mut ir,
        &[assignment.clone(), assignment],
        &std::collections::BTreeSet::new(),
    )
    .expect("equal complete tokens identify one candidate");
    assert!(losses.is_empty());
    assert_eq!(ir.model.appearance_bindings.len(), 1);
    assert_eq!(
        ir.model.appearance_bindings[0].appearance,
        ir.model.appearances[0].id
    );
}

fn halve_opacity(ir: &mut cadmpeg_ir::CadIr) -> Vec<cadmpeg_ir::report::loss::LossKind> {
    use cadmpeg_f3d_native::records::bodies::{BodyDisplay, BodyVisibility, BodyVisibilityWire};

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

#[test]
fn a_translucent_body_fades_the_colours_of_its_bindings() {
    use cadmpeg_ir::appearance::AppearanceTarget;

    let mut ir = cadmpeg_ir::examples::unit_cube().expect("synthetic cube");
    let (red, blue) = (
        Color::new(1.0, 0.0, 0.0, 1.0),
        Color::new(0.0, 0.0, 1.0, 1.0),
    );
    let body = AppearanceTarget::Body(ir.geometry.bodies[0].id.clone());
    let face = AppearanceTarget::Face(ir.geometry.faces[0].id.clone());
    ir.geometry.bodies[0].color = None;
    bind_color(&mut ir, body, "body", red);
    bind_color(&mut ir, face, "face", blue);
    let model = ir.model.clone();
    halve_opacity(&mut ir);
    assert_eq!(ir.geometry.bodies[0].color, Color::new(1.0, 0.0, 0.0, 0.5));
    assert_eq!(ir.geometry.faces[0].color, Color::new(0.0, 0.0, 1.0, 0.5));
    assert_eq!(ir.geometry.faces[1].color, None);
    assert_eq!(ir.model, model);
}

fn synthetic_body_presentation_payloads(entity: u64, body_name: &str) -> (Vec<u8>, Vec<u8>) {
    use crate::test_support::streams_fixture::design_metastream_with_records;
    use crate::test_support::{lp_utf16, push_reference_u64};
    use cadmpeg_f3d_native::records::entity_header::DESIGN_MODULE_BODY;
    use cadmpeg_f3d_native::records::presentation::{
        BODY_PRESENTATION_BASE_TYPE_GUID, BODY_PRESENTATION_TYPE_GUID,
        BODY_PRESENTATION_TYPE_VERSION, BODY_SCENE_NODE_TYPE_GUID, BODY_SCENE_NODE_TYPE_VERSION,
        BREP_CONTAINER_TYPE_GUID, BREP_CONTAINER_TYPE_VERSION, MODERN_APPEARANCE_LIBRARY_IDS,
        PHYSICAL_MATERIAL_LIBRARY_ID,
    };
    use cadmpeg_test_support::bytes::push_lp;

    let body_tag = 256u32;
    let node_guid = "11111111-2222-8333-A444-555555555555";
    let visual_guid = "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE_Post2015";
    let mut bulk = Vec::new();
    push_lp(&mut bulk, body_tag.to_string());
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

    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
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

    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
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

#[track_caller]
fn apply_to_first_body(
    archive: &[u8],
    entity: u64,
    name: Option<&str>,
    visible: Option<bool>,
    bindings: &[(&str, u64)],
) -> (cadmpeg_ir::CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
    crate::test_support::zip_fixture::with_scan(archive, |scan| {
        let mut ir = model();
        let body_id = ir.geometry.bodies[0].id.clone();
        ir.geometry.bodies[0].name = name.map(str::to_owned);
        ir.geometry.bodies[0].visible = visible;

        let bindings = bindings
            .iter()
            .map(|&(stream, offset)| {
                resolved_body_binding(
                    stream,
                    offset,
                    entity,
                    "BREP.synthetic.smbh",
                    body_id.as_str(),
                )
            })
            .collect::<Vec<_>>();
        let losses = super::super::apply_body_presentation_names(&mut ir, scan, &bindings).unwrap();
        (ir, losses)
    })
}

#[test]
fn apply_body_presentation_names_skips_ambiguous_bindings_in_same_stream() {
    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let entity = 42u64;
    let archive = synthetic_body_presentation_archive(stream, entity, "Bottom");

    let (ir, losses) = apply_to_first_body(
        &archive,
        entity,
        None,
        Some(true),
        &[(stream, 100), (stream, 200)],
    );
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
}

#[test]
fn apply_body_presentation_names_preserves_existing_body_name() {
    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let entity = 42u64;
    let archive = synthetic_body_presentation_archive(stream, entity, "Bottom");

    let (ir, _) = apply_to_first_body(
        &archive,
        entity,
        Some("CustomExisting"),
        Some(true),
        &[(stream, 100)],
    );
    assert_eq!(
        ir.geometry.bodies[0].name.as_deref(),
        Some("CustomExisting")
    );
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

        let binding1 = resolved_body_binding(
            stream1,
            100,
            entity,
            "BREP.synthetic.smbh",
            body1_id.as_str(),
        );
        let binding2 = resolved_body_binding(
            stream2,
            200,
            entity,
            "BREP.synthetic.smbh",
            body2_id.as_str(),
        );
        super::super::apply_body_presentation_names(&mut ir, scan, &[binding1, binding2]).unwrap();
        assert_eq!(ir.geometry.bodies[0].name.as_deref(), Some("PlateOne"));
        assert_eq!(ir.geometry.bodies[1].name.as_deref(), Some("PlateTwo"));
    });
}

#[test]
fn an_assignment_that_no_face_carries_is_reported() {
    let mut ir = model();
    let losses = super::super::resolve_face_appearance_bindings(
        &mut ir,
        &[assignment("eeeeeeee-1111-2222-3333-ffffffffffff", VISUAL)],
        &std::collections::BTreeSet::new(),
    )
    .expect("an unmatched assignment is admitted");
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::FaceAppearanceUnresolved.kind()
    );
}

#[test]
fn an_unread_appearance_entry_for_a_face_that_is_not_decoded_is_reported() {
    let unread =
        std::collections::BTreeSet::from(["0a1b2c3d-0000-0000-0000-000000000000".to_owned()]);
    let losses = super::super::unread_face_appearance_loss(&cadmpeg_ir::CadIr::empty(), &unread)
        .into_iter()
        .collect::<Vec<_>>();
    assert!(
        losses.iter().any(|loss| loss
            .message
            .contains("0a1b2c3d-0000-0000-0000-000000000000")),
        "{losses:#?}"
    );
}
