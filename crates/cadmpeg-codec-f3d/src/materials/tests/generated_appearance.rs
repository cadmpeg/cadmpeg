// SPDX-License-Identifier: Apache-2.0

use crate::loss::F3dLossCode;
use crate::test_support::native_fixture::f3d_native;
use crate::test_support::rgba_owner_fixture::{
    synthetic_rgba_f3d, synthetic_rgba_protein_zip, RgbaOwnerSpec,
};
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::test_support::zip_fixture::f3d_with_smbh_and_protein;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::codec::DecodeOptions;

#[test]
fn an_entity_that_only_the_act_table_names_gives_its_channels_to_the_binding() {
    let f3d = f3d_with_smbh_and_protein(&synthetic_geometry_smbh());
    let result = crate::test_support::native_fixture::decode_full(&f3d);
    let native = f3d_native(result.ir());
    let mut entity = json::to_value(&native.act_entities[0]).unwrap();
    entity
        .as_object_mut()
        .unwrap()
        .remove("channel_entity_id_offset")
        .unwrap();
    let entity: cadmpeg_f3d_native::records::act::ActEntity = json::from_value(entity).unwrap();
    crate::test_support::zip_fixture::with_scan(&f3d, |scan| {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let assets = crate::materials::decode_assets(&ctx, scan).unwrap();
        let assignments = assets.design_assignments();
        let materials = crate::materials::bind_with_body_bindings(
            &ctx,
            assets,
            &[entity],
            &assignments,
            &native.design_body_bindings,
        )
        .unwrap();
        assert_eq!(
            materials.bindings[0]
                .channels
                .get("Appearance")
                .map(String::as_str),
            Some("aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb")
        );
    });
}

#[test]
fn decode_transfers_generated_protein_appearance() {
    let f3d = f3d_with_smbh_and_protein(&synthetic_geometry_smbh());
    let result = crate::test_support::native_fixture::decode_full(&f3d);

    assert_eq!(result.ir().model.appearances.len(), 1);
    let appearance = &result.ir().model.appearances[0];
    assert_eq!(appearance.name.as_deref(), Some("Prism-001"));
    assert_eq!(
        appearance.visual_guid.as_deref(),
        Some("11111111-2222-3333-4444-555555555555")
    );
    let color = appearance.base_color.expect("decoded diffuse color");
    assert_eq!((color.r(), color.g(), color.b()), (0.1, 0.2, 0.3));
    assert_eq!(
        appearance.physical_token.as_deref(),
        Some("PrismMaterial-018")
    );
    assert_eq!(appearance.schema.as_deref(), Some("GenericSchema"));
    assert_eq!(
        appearance.category.as_deref(),
        Some("Plastic/Thermoplastic")
    );
    assert_eq!(result.ir().model.appearance_bindings.len(), 1);
    assert_eq!(f3d_native(result.ir()).act_entities.len(), 1);
    assert_eq!(f3d_native(result.ir()).act_entities[0].record_index(), 7);
    assert_eq!(f3d_native(result.ir()).act_entities[0].entity_id(), "0_985");
    assert_eq!(f3d_native(result.ir()).act_guids.len(), 1);
    assert_eq!(
        f3d_native(result.ir()).act_guids[0].guid.as_str(),
        "eeeeeeee-1111-2222-3333-ffffffffffff"
    );
    assert_eq!(f3d_native(result.ir()).act_registry_channels.len(), 2);
    assert_eq!(f3d_native(result.ir()).act_table_references.len(), 1);
    assert_eq!(
        f3d_native(result.ir()).act_table_references[0].target_record,
        9
    );
    assert_eq!(
        f3d_native(result.ir()).act_registry_channels[0].name(),
        "Appearance"
    );
    assert_eq!(
        f3d_native(result.ir()).act_registry_channels[1].name(),
        "PhysicalMaterial"
    );
    assert!(f3d_native(result.ir()).act_entities[0].in_table());
    assert_eq!(f3d_native(result.ir()).act_component_links.len(), 1);
    assert_eq!(
        f3d_native(result.ir()).act_component_links[0]
            .layout()
            .entity_id(),
        "0_3"
    );
    assert_eq!(
        f3d_native(result.ir()).act_component_links[0]
            .layout()
            .display_name(),
        "(Unsaved)"
    );
    assert_eq!(
        f3d_native(result.ir()).act_component_links[0]
            .references
            .instance_root,
        12
    );
    assert_eq!(
        json::to_value(&f3d_native(result.ir()).act_component_links[0]).unwrap()
            ["tracked_entity_record"],
        3
    );
    assert_eq!(
        f3d_native(result.ir()).act_component_links[0]
            .references
            .components_root,
        7
    );
    assert_eq!(
        f3d_native(result.ir()).act_component_links[0].registry_flag,
        cadmpeg_f3d_native::records::act::ActRegistryFlag::On
    );
    assert_eq!(
        Some(f3d_native(result.ir()).act_entities[0].channel_class_tag()),
        Some("261")
    );
    assert_eq!(
        result.ir().model.appearance_bindings[0].appearance,
        appearance.id
    );
    assert!(matches!(
        &result.ir().model.appearance_bindings[0].target.entity,
        cadmpeg_ir::appearance::AppearanceTarget::Body(body) if body == &result.ir().geometry.bodies[0].id
    ));
    assert_eq!(
        result.ir().model.appearance_bindings[0]
            .channels
            .get("Appearance")
            .map(String::as_str),
        Some("aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb")
    );
    assert_eq!(
        result.ir().model.appearance_bindings[0]
            .source_entity_id
            .as_deref(),
        Some("0_985")
    );
    assert_eq!(f3d_native(result.ir()).construction_recipes.len(), 1);
    assert_eq!(
        f3d_native(result.ir()).construction_recipes[0].kind,
        cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind::Body
    );
    assert_eq!(
        f3d_native(result.ir()).construction_recipes[0]
            .design
            .as_ref()
            .map(|design| design.id.value.as_str()),
        Some("322")
    );
    assert_eq!(
        f3d_native(result.ir()).construction_recipes[0]
            .record_index
            .map(|index| index.value),
        Some(123)
    );
    assert_eq!(f3d_native(result.ir()).persistent_references.len(), 10);
    assert!(f3d_native(result.ir())
        .persistent_references
        .iter()
        .any(|reference| reference.value == 439));
    assert!(f3d_native(result.ir())
        .persistent_references
        .iter()
        .any(|reference| {
            reference.value == 440
                && reference.kind
                    == cadmpeg_f3d_native::records::references::PersistentReferenceKind::CurvePrimary
        }));
    assert_eq!(f3d_native(result.ir()).lost_edge_references.len(), 1);
    assert_eq!(
        f3d_native(result.ir()).lost_edge_references[0]
            .class_tag
            .as_str(),
        "419"
    );
    assert_eq!(
        f3d_native(result.ir()).lost_edge_references[0].record_index,
        4645
    );
    assert_eq!(
        f3d_native(result.ir()).lost_edge_references[0].next_record_index,
        4646
    );
    assert!(result.report().losses.iter().any(|loss| loss
        .message
        .contains("source parametric edge reference(s) were marked")));
    assert_eq!(f3d_native(result.ir()).design_types.len(), 12);
    let sketch = f3d_native(result.ir())
        .design_types
        .iter()
        .find(|design_type| {
            design_type
                .entities
                .values()
                .any(|registered| *registered == 277)
        })
        .cloned()
        .unwrap();
    assert_eq!(
        sketch.entities.values().copied().collect::<Vec<_>>(),
        vec![277]
    );
    assert_eq!(sketch.version, 4);
    assert_eq!(f3d_native(result.ir()).design_entity_headers.len(), 2);
    let sketch_header = f3d_native(result.ir())
        .design_entity_headers
        .iter()
        .find(|header| header.entity_id.suffix() == 277)
        .cloned()
        .expect("generated sketch entity header");
    assert_eq!(sketch_header.entity_id.as_str(), "0_277");
    assert_eq!(sketch_header.class_tag.as_str(), "257");
    assert!(sketch_header.optional_slot_present);
    assert_eq!(
        sketch_header.module(),
        Some(cadmpeg_f3d_native::records::entity_header::DESIGN_MODULE_SKETCH)
    );
    assert_eq!(
        sketch_header
            .sketch_references()
            .and_then(|list| list.record_reference),
        Some(584)
    );
    assert_eq!(sketch_header.declared_reference_count(), Some(2));
    assert_eq!(
        sketch_header
            .reference_values()
            .copied()
            .collect::<Vec<_>>(),
        [33, 44]
    );
    assert_eq!(f3d_native(result.ir()).design_record_headers.len(), 6);
    let record_33 = f3d_native(result.ir())
        .design_record_headers
        .iter()
        .find(|record| record.record_index == 33)
        .cloned()
        .expect("record 33");
    assert_eq!(record_33.class_tag.as_str(), "259");
    assert_eq!(f3d_native(result.ir()).sketch_relations.len(), 2);
    assert_eq!(
        f3d_native(result.ir()).sketch_relations[0].member_indices(),
        vec![100, 200]
    );
    assert_eq!(
        f3d_native(result.ir()).sketch_relations[0].return_member_indices(),
        vec![200, 100]
    );
    assert_eq!(
        f3d_native(result.ir()).sketch_relations[0].owner_reference,
        277
    );
    assert_eq!(
        f3d_native(result.ir()).sketch_relations[0].constraint_kinds(),
        [cadmpeg_f3d_native::records::sketch_relations::SketchConstraintKind::Parallel]
    );
    assert_eq!(
        f3d_native(result.ir()).sketch_relations[0].unknown_constraint_bits(),
        0
    );
    assert!(f3d_native(result.ir()).sketch_relations[1]
        .auxiliary_references()
        .is_empty());
    assert_eq!(
        f3d_native(result.ir()).sketch_relations[0]
            .raw_bytes()
            .len(),
        101
    );
    assert_eq!(f3d_native(result.ir()).sketch_points.len(), 5);
    let point_500 = f3d_native(result.ir())
        .sketch_points
        .iter()
        .find(|point| point.persistent_id() == Some(500))
        .cloned()
        .expect("point 500");
    assert_eq!(point_500.coordinates().u, 12.5);
    assert_eq!(point_500.coordinates().v, -25.0);
    let point_600 = f3d_native(result.ir())
        .sketch_points
        .iter()
        .find(|point| point.persistent_id() == Some(600))
        .cloned()
        .expect("point 600");
    assert_eq!(point_600.coordinates().u, -40.0);
    assert_eq!(point_600.entity_genesis(), Some(9));
    assert_eq!(f3d_native(result.ir()).sketch_curve_identities.len(), 2);
    assert_eq!(
        f3d_native(result.ir()).sketch_curve_identities[0]
            .primary_id
            .get(),
        440
    );
    assert_eq!(
        f3d_native(result.ir()).sketch_curve_identities[0].secondary_id,
        0
    );
    assert_eq!(
        f3d_native(result.ir()).sketch_curve_identities[1].entity_genesis,
        Some(10)
    );
    assert!(matches!(
        f3d_native(result.ir()).sketch_curve_identities[0].geometry,
        Some(cadmpeg_f3d_native::records::sketch_geometry::SketchCurveGeometry::Arc { radius, .. })
            if radius.get() == 30.0
    ));
    assert!(matches!(
        &f3d_native(result.ir()).sketch_curve_identities[1].geometry,
        Some(cadmpeg_f3d_native::records::sketch_geometry::SketchCurveGeometry::Nurbs {
            carrier_reference: Some(42),
            geometry,
            ..
        }) if geometry.degree() == 2
            && geometry.poles().weights().next().is_none()
            && geometry.poles().point_count() == 3
    ));
    assert_eq!(f3d_native(result.ir()).design_body_members.len(), 2);
    assert_eq!(
        f3d_native(result.ir()).design_body_members[0].entity_suffix,
        985
    );
    assert_eq!(
        f3d_native(result.ir()).design_body_members[1].entity_suffix,
        8422
    );
    assert!(f3d_native(result.ir())
        .design_body_members
        .iter()
        .all(|member| member.flags == 0));
    assert!(crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, result.ir()).expect("validate the native namespace")
    })
    .is_empty());
}

#[test]
fn rgba_body_presentation_owners_bind_two_bodies_appearances_and_physical_materials() {
    let vis1 = "11111111-2222-3333-4444-555555555501";
    let vis2 = "11111111-2222-3333-4444-555555555502";
    let phys1 = "22222222-2222-3333-4444-555555555501";
    let phys2 = "22222222-2222-3333-4444-555555555502";
    let aspect1 = "33333333-2222-3333-4444-555555555501";
    let aspect2 = "33333333-2222-3333-4444-555555555502";

    let protein = synthetic_rgba_protein_zip(
        &[
            (vis1, "Steel Satin", [0.2, 0.4, 0.6, 1.0]),
            (vis2, "Aluminum Blue", [0.8, 0.3, 0.1, 1.0]),
        ],
        &[
            (phys1, "PrismMaterial-018", "Tool Steel", aspect1, 7850.0),
            (phys2, "PrismMaterial-033", "Aluminum 6061", aspect2, 2700.0),
        ],
    );
    let f3d = synthetic_rgba_f3d(
        &[(42, 985), (43, 987)],
        &[
            RgbaOwnerSpec {
                entity: 985,
                rgba: [0.2, 0.4, 0.6, 1.0],
                phys_guid: phys1,
                phys_token: "PrismMaterial-018",
                body_name: "LeftPlate",
                visual_guid: vis1,
            },
            RgbaOwnerSpec {
                entity: 987,
                rgba: [0.8, 0.3, 0.1, 1.0],
                phys_guid: phys2,
                phys_token: "PrismMaterial-033",
                body_name: "RightPlate",
                visual_guid: vis2,
            },
        ],
        &protein,
    );

    let result = crate::test_support::native_fixture::decode_full(&f3d);
    let model = &result.ir().model;
    assert_eq!(result.ir().geometry.bodies.len(), 2);
    assert_eq!(model.appearance_bindings.len(), 2);
    assert_eq!(model.physical_materials.len(), 2);
    assert_eq!(model.mass_properties.len(), 2);

    let mut body_names = result
        .ir()
        .geometry
        .bodies
        .iter()
        .map(|body| body.name.as_deref())
        .collect::<Vec<_>>();
    body_names.sort();
    assert_eq!(body_names, vec![Some("LeftPlate"), Some("RightPlate")]);

    for body in &result.ir().geometry.bodies {
        assert!(model.appearance_bindings.iter().any(|binding| {
            matches!(
                &binding.target.entity,
                cadmpeg_ir::appearance::AppearanceTarget::Body(id) if id == &body.id
            )
        }));
        let mass = model
            .mass_properties
            .iter()
            .find(|mass| {
                matches!(
                    &mass.target.entity,
                    cadmpeg_ir::physics::PhysicsTarget::Body { body: id } if id == &body.id
                )
            })
            .expect("body mass properties");
        let mat_id = mass.material.as_ref().expect("bound physical material");
        let mat = model
            .physical_materials
            .iter()
            .find(|m| &m.id == mat_id)
            .expect("material record");
        match body.name.as_deref() {
            Some("LeftPlate") => {
                assert_eq!(mat.name.as_deref(), Some("Tool Steel"));
                assert!((mat.density.unwrap().get() - 7.85e-6).abs() < 1e-18);
            }
            Some("RightPlate") => {
                assert_eq!(mat.name.as_deref(), Some("Aluminum 6061"));
                assert!((mat.density.unwrap().get() - 2.7e-6).abs() < 1e-18);
            }
            other => panic!("unexpected body name: {other:?}"),
        }
    }
    assert_eq!(f3d_native(result.ir()).design_material_assignments.len(), 2);
}

#[test]
fn rgba_body_presentation_owner_unresolved_charges_loss_and_binds_nothing() {
    let vis = "11111111-2222-3333-4444-555555555511";
    let phys = "22222222-2222-3333-4444-555555555511";
    let aspect = "33333333-2222-3333-4444-555555555511";
    let protein = synthetic_rgba_protein_zip(
        &[(vis, "Steel Satin", [0.2, 0.4, 0.6, 1.0])],
        &[(phys, "PrismMaterial-018", "Tool Steel", aspect, 7850.0)],
    );

    let f3d_missing_body = synthetic_rgba_f3d(
        &[(999, 985)],
        &[RgbaOwnerSpec {
            entity: 985,
            rgba: [0.2, 0.4, 0.6, 1.0],
            phys_guid: phys,
            phys_token: "PrismMaterial-018",
            body_name: "GhostPlate",
            visual_guid: vis,
        }],
        &protein,
    );
    let result = crate::test_support::native_fixture::decode_full_with_options(
        &f3d_missing_body,
        &DecodeOptions::default(),
    )
    .expect("decode unresolved RGBA owner archive");
    assert!(result.ir().model.appearance_bindings.is_empty());
    assert!(result.ir().model.physical_materials.is_empty());
    assert!(result.ir().model.mass_properties.is_empty());
    assert!(result
        .ir()
        .geometry
        .bodies
        .iter()
        .all(|body| body.name.is_none()));
    assert_eq!(f3d_native(result.ir()).design_material_assignments.len(), 1);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::BodyPresentationOwnerUnresolved.kind()));

    let f3d_no_map = synthetic_rgba_f3d(
        &[],
        &[RgbaOwnerSpec {
            entity: 985,
            rgba: [0.2, 0.4, 0.6, 1.0],
            phys_guid: phys,
            phys_token: "PrismMaterial-018",
            body_name: "GhostPlate",
            visual_guid: vis,
        }],
        &protein,
    );
    let result_no_map = crate::test_support::native_fixture::decode_full(&f3d_no_map);
    assert!(result_no_map.ir().model.appearance_bindings.is_empty());
    assert!(result_no_map.ir().model.physical_materials.is_empty());
    assert!(result_no_map.ir().model.mass_properties.is_empty());
    assert!(result_no_map
        .ir()
        .geometry
        .bodies
        .iter()
        .all(|body| body.name.is_none()));
    assert!(result_no_map
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::BodyPresentationOwnerUnresolved.kind()));
}

#[test]
fn a_physical_material_that_no_library_states_charges_a_loss() {
    let vis = "11111111-2222-3333-4444-555555555521";
    let protein = synthetic_rgba_protein_zip(&[(vis, "Steel Satin", [0.2, 0.4, 0.6, 1.0])], &[]);
    let f3d = synthetic_rgba_f3d(
        &[(42, 985)],
        &[RgbaOwnerSpec {
            entity: 985,
            rgba: [0.2, 0.4, 0.6, 1.0],
            phys_guid: "22222222-2222-3333-4444-555555555521",
            phys_token: "PrismMaterial-018",
            body_name: "LeftPlate",
            visual_guid: vis,
        }],
        &protein,
    );
    let result = crate::test_support::native_fixture::decode_full(&f3d);
    assert_eq!(result.ir().model.appearance_bindings.len(), 1);
    assert!(result.ir().model.mass_properties.is_empty());
    let charges = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::BodyPhysicalMaterialUnresolved.kind())
        .collect::<Vec<_>>();
    assert_eq!(charges.len(), 1);
    assert!(charges[0].message.contains("PrismMaterial-018"));
}

/// A second body can have a material assignment with the token of the override,
/// which gives an appearance with the identifiers of the token and no look.
#[test]
fn an_override_with_an_undecoded_token_replaces_no_decoded_appearance() {
    use crate::test_support::appearance_fixture::{
        f3d_with_appearance_record_and_assets, BODY_VISUAL, EARLIER_BODY_PRESENTATION,
    };
    use crate::test_support::protein_fixture::GENERATED_COLOR;
    use cadmpeg_f3d_native::records::bodies::DesignBodyBindingWire;

    const UNDECODED: &str = "00000000-2222-3333-4444-555555555555";
    const OWN_UNDECODED: &str = "22222222-2222-3333-4444-555555555555";
    for (own_token, other_body, shown, snapshot, losses) in [
        (Some(BODY_VISUAL), true, BODY_VISUAL, false, 1),
        (Some(BODY_VISUAL), true, BODY_VISUAL, true, 1),
        (Some(OWN_UNDECODED), true, UNDECODED, false, 1),
        // The record of the body itself is left out here.
        (Some(OWN_UNDECODED), false, OWN_UNDECODED, true, 2),
        (None, true, UNDECODED, false, 1),
        (None, true, UNDECODED, true, 1),
    ] {
        let assets = [(BODY_VISUAL, GENERATED_COLOR)];
        let f3d = f3d_with_appearance_record_and_assets(
            &synthetic_geometry_smbh(),
            EARLIER_BODY_PRESENTATION,
            UNDECODED,
            &assets,
        );
        let result = crate::test_support::native_fixture::decode_full(&f3d);
        let mut native = f3d_native(result.ir());
        for binding in &mut native.design_body_bindings {
            if snapshot {
                let mut wire = DesignBodyBindingWire::from(binding.clone());
                wire.blob_name = wire.blob_name.replace(".smbh", ".smb");
                *binding = wire.try_into().unwrap();
            }
            assert_eq!(binding.of_snapshot_map(), snapshot);
        }
        crate::test_support::zip_fixture::with_scan(&f3d, |scan| {
            let ctx = cadmpeg_core::decode::test_support::service_decode_context();
            let mut assets = crate::materials::decode_assets(&ctx, scan).unwrap();
            let assets_decoded = assets.appearances.len();
            for stream in &mut assets.bulkstreams {
                let set = &mut stream.body_appearances.set;
                set.retain(|(_, token)| other_body || &**token != BODY_VISUAL);
            }
            let own = assets.design_assignments();
            let mut other = own[0].clone();
            other.id.push_str("-other");
            other.asm_body_key += 1;
            other.visual_guid = UNDECODED.to_owned().try_into().unwrap();
            other.visual_preset = None;
            let assignments = own
                .into_iter()
                .filter_map(|mut own| {
                    own.visual_guid = own_token?.to_owned().try_into().unwrap();
                    own.visual_preset = None;
                    Some(own)
                })
                .chain(other_body.then_some(other))
                .collect::<Vec<_>>();
            let materials = crate::materials::bind_with_body_bindings(
                &ctx,
                assets,
                &[],
                &assignments,
                &native.design_body_bindings,
            )
            .unwrap();
            let [binding] = materials.bindings.as_slice() else {
                panic!("one binding: {:#?}", materials.bindings)
            };
            let bound = materials
                .appearances
                .iter()
                .find(|appearance| appearance.id == binding.appearance)
                .unwrap();
            assert_eq!(bound.visual_guid.as_deref(), Some(shown));
            assert_eq!(materials.decoded_appearances(), assets_decoded);
            let cadmpeg_ir::appearance::AppearanceTarget::Body(body) = &binding.target.entity
            else {
                panic!("a body")
            };
            assert_eq!(
                materials.occurrence_appearances.yields(body),
                snapshot,
                "{own_token:?}"
            );
            let unread = F3dLossCode::BodyAppearanceUnread.kind();
            let unread = materials.losses.iter().filter(|loss| loss.code == unread);
            assert_eq!(
                unread.count(),
                losses,
                "{own_token:?} {:#?}",
                materials.losses
            );
        });
    }
}
