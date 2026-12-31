// SPDX-License-Identifier: Apache-2.0
//! Writer-domain synthetic tests.
#![allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::default_trait_access,
    clippy::if_not_else,
    clippy::needless_pass_by_value,
    clippy::range_plus_one,
    clippy::semicolon_if_nothing_returned,
    clippy::trivially_copy_pass_by_ref
)]

use crate::test_support::native_fixture::{decode_full, f3d_native, update_f3d_native};
use crate::test_support::round_trip::rewrite_and_decode_full;
use crate::test_support::smbh_geometry_fixture::{
    synthetic_geometry_smbh, synthetic_geometry_with_history_smbh,
};
use crate::test_support::zip_fixture::{
    f3d_with_smbh, f3d_with_smbh_and_protein, with_design_asset_base,
};
use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveGeometry;
use cadmpeg_f3d_native::records::sketch_relations::SketchRelationDefinition;

#[test]
fn generated_f3d_rewrites_design_recipe_and_persistent_reference() {
    let source = f3d_with_smbh_and_protein(&synthetic_geometry_smbh());
    let decoded = crate::test_support::native_fixture::decode_full(&source);
    let (mut edited, _, fidelity) = decoded.into_parts();
    let mut native = f3d_native(&edited);
    let reference = native
        .persistent_references
        .iter_mut()
        .find(|reference| reference.value == 439)
        .expect("generated persistent reference");
    assert!(reference.byte_offset > 0);
    assert!(reference.value_offset > 0);
    reference.value = 9_001;
    let recipe = &mut native.construction_recipes[0];
    assert!(recipe.byte_offset > 0);
    assert!(recipe.record_index.is_some());
    assert!(recipe
        .design
        .as_ref()
        .is_some_and(|design| design.id.offset > 0));
    recipe.record_index =
        recipe.record_index.map(
            |index| cadmpeg_f3d_native::records::identity::RecordedValue {
                value: 777,
                ..index
            },
        );
    recipe.design.as_mut().expect("recipe id").id.value = "333".into();
    let member = native
        .design_body_members
        .iter_mut()
        .find(|member| member.entity_suffix == 985)
        .expect("generated body member");
    assert!(member.byte_offset() > 0);
    member.entity_suffix = 12_345;
    member.flags = 7;
    let header = native
        .design_entity_headers
        .iter_mut()
        .find(|header| header.in_sketch_module())
        .expect("generated sketch entity header");
    assert!(header.byte_offset > 0);
    let list = header
        .sketch_references_mut()
        .expect("parsed reference list");
    list.record_reference = Some(585);
    let references = &mut list.references;
    assert_eq!(references.len(), 2);
    let [first, second] = references.as_mut_slice() else {
        panic!("two reference slots");
    };
    std::mem::swap(&mut first.value, &mut second.value);
    let object = native
        .design_types
        .iter_mut()
        .find(|design_type| design_type.entities.values().copied().eq([33, 44]))
        .expect("generated relation design type");
    assert!(object.byte_offset < object.version_offset);
    let Some(entities) = object.entities.located_rows() else {
        panic!("parsed entity locations");
    };
    assert_eq!(entities.len(), 2);
    object.set_type_guid(
        "91111111-2222-3333-4444-555555555555"
            .to_owned()
            .try_into()
            .expect("type GUID"),
    );
    let base_offset = object.base_type_guid.offset().expect("located base GUID");
    object.set_base_type_guid(
        cadmpeg_f3d_native::records::entity_header::BaseTypeGuid::Guid {
            value: "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeef"
                .to_owned()
                .try_into()
                .expect("base GUID"),
            offset: base_offset,
        },
    );
    object.set_version(9);
    let act_guid = native
        .act_guids
        .iter_mut()
        .find(|guid| guid.guid.as_str() == "eeeeeeee-1111-2222-3333-ffffffffffff")
        .expect("generated standalone ACT GUID");
    assert!(act_guid.guid_offset() > act_guid.byte_offset());
    act_guid.guid = String::from("ffffffff-1111-2222-3333-444444444444")
        .try_into()
        .unwrap();
    native.act_registry_channels[0].guid = "dddddddd-1111-2222-3333-eeeeeeeeeeee"
        .to_string()
        .try_into()
        .unwrap();
    let act_root = &mut native.act_component_links[0];
    act_root.references.instance_root = 71;
    act_root.references.components_root = 72;
    act_root.registry_flag = cadmpeg_f3d_native::records::act::ActRegistryFlag::Off;
    act_root
        .try_set_strings("1_3".into(), "(Renamed)".into())
        .unwrap();
    let act_entity = &mut native.act_entities[0];
    assert!(act_entity.table_entity_id_offset().is_some());
    assert!(act_entity.channel_entity_id_offset().is_some());
    act_entity
        .set_channel_guid(
            "Appearance",
            String::from("dddddddd-1111-2222-3333-eeeeeeeeeeee")
                .try_into()
                .unwrap(),
        )
        .unwrap();
    let binding = &mut edited.model.appearance_bindings[0];
    binding.channels.insert(
        cadmpeg_core::nonblank_literal!("Appearance"),
        "dddddddd-1111-2222-3333-eeeeeeeeeeee".into(),
    );
    let lost_edge = &mut native.lost_edge_references[0];
    assert!(lost_edge.class_tag_offset() > lost_edge.record_byte_offset());
    assert!(lost_edge.class_tag_offset() < lost_edge.byte_offset());
    lost_edge.class_tag = "420".to_owned().try_into().unwrap();
    lost_edge.record_index = 4_700;
    let assignment = &mut native.design_material_assignments[0];
    assert!(assignment.entity_id_offset > 0);
    assert!(assignment.asm_body_key_offset > 0);
    assignment
        .physical_token
        .as_mut()
        .expect("material field")
        .value = "PrismMaterial-019".into();
    assignment
        .visual_preset
        .as_mut()
        .expect("material field")
        .value = "Prism-002".into();
    native.body_native_keys[0].asm_body_key = Some(84);
    edited.model.appearances[0].physical_token = Some("PrismMaterial-019".into());
    edited.model.appearances[0].base_color =
        Some(cadmpeg_ir::topology::Color::new(0.8, 0.6, 0.4, 1.0).expect("valid color"));
    edited.model.appearances[0].properties.insert(
        cadmpeg_core::nonblank_literal!("reflectivity_at_0deg"),
        cadmpeg_ir::scalar::FiniteReal::new(0.7).expect("finite scalar"),
    );
    edited.model.appearances[0].properties.insert(
        cadmpeg_core::nonblank_literal!("refraction_index"),
        cadmpeg_ir::scalar::FiniteReal::new(1.8).expect("finite scalar"),
    );
    assert_eq!(
        native.act_entities[0].entity_id(),
        native.design_material_assignments[0].entity_id.as_str()
    );
    native
        .store(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            edited
                .native
                .namespace_any_mut(cadmpeg_ir::codec_id!("f3d")),
        )
        .unwrap();

    let round_trip =
        rewrite_and_decode_full(&edited, &fidelity, "persistent-reference regeneration");
    assert_eq!(
        f3d_native(round_trip.ir()).design_material_assignments[0].asm_body_key,
        84
    );
    assert!(f3d_native(round_trip.ir())
        .persistent_references
        .iter()
        .any(|reference| reference.value == 9_001));
    assert_eq!(
        f3d_native(round_trip.ir()).construction_recipes[0]
            .record_index
            .map(|index| index.value),
        Some(777)
    );
    assert_eq!(
        f3d_native(round_trip.ir()).construction_recipes[0]
            .design
            .as_ref()
            .map(|design| design.id.value.as_str()),
        Some("333")
    );
    assert!(f3d_native(round_trip.ir())
        .design_body_members
        .iter()
        .any(|member| member.entity_suffix == 12_345 && member.flags == 7));
    let header = f3d_native(round_trip.ir())
        .design_entity_headers
        .iter()
        .find(|header| header.in_sketch_module())
        .cloned()
        .expect("round-trip sketch entity header");
    assert_eq!(header.entity_id.suffix(), 277);
    assert_eq!(header.entity_id.as_str(), "0_277");
    assert_eq!(
        header
            .sketch_references()
            .and_then(|list| list.record_reference),
        Some(585)
    );
    assert_eq!(
        header.reference_values().copied().collect::<Vec<_>>(),
        [44, 33]
    );
    let object = f3d_native(round_trip.ir())
        .design_types
        .iter()
        .find(|design_type| design_type.entities.values().copied().eq([33, 44]))
        .cloned()
        .expect("round-trip relation design type");
    assert_eq!(
        object.entities.values().copied().collect::<Vec<_>>(),
        [33, 44]
    );
    assert_eq!(
        object.type_guid.as_str(),
        "91111111-2222-3333-4444-555555555555"
    );
    assert_eq!(
        object
            .base_type_guid
            .value()
            .map(cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::as_str),
        Some("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeef")
    );
    assert_eq!(object.version, 9);
    assert!(f3d_native(round_trip.ir())
        .act_guids
        .iter()
        .any(|guid| guid.guid.as_str() == "ffffffff-1111-2222-3333-444444444444"));
    let act_root = &f3d_native(round_trip.ir()).act_component_links[0];
    assert_eq!(act_root.record_index, 9);
    assert_eq!(act_root.references.instance_root, 71);
    assert_eq!(act_root.references.components_root, 72);
    assert_eq!(
        act_root.registry_flag,
        cadmpeg_f3d_native::records::act::ActRegistryFlag::Off
    );
    assert_eq!(act_root.layout().entity_id(), "1_3");
    assert_eq!(act_root.layout().display_name(), "(Renamed)");
    assert_eq!(
        f3d_native(round_trip.ir()).act_registry_channels[0]
            .guid
            .as_str(),
        "dddddddd-1111-2222-3333-eeeeeeeeeeee"
    );
    let act_entity = &f3d_native(round_trip.ir()).act_entities[0];
    assert_eq!(act_entity.entity_id(), "0_985");
    assert_eq!(
        act_entity
            .channel_group()
            .channels()
            .get("Appearance")
            .map(|guid| guid.value.as_str()),
        Some("dddddddd-1111-2222-3333-eeeeeeeeeeee")
    );
    let binding = &round_trip.ir().model.appearance_bindings[0];
    assert_eq!(binding.source_entity_id.as_deref(), Some("0_985"));
    assert_eq!(
        binding.channels.get("Appearance").map(String::as_str),
        Some("dddddddd-1111-2222-3333-eeeeeeeeeeee")
    );
    let lost_edge = &f3d_native(round_trip.ir()).lost_edge_references[0];
    assert_eq!(lost_edge.class_tag.as_str(), "420");
    assert_eq!(lost_edge.record_index, 4_700);
    assert_eq!(
        f3d_native(round_trip.ir()).design_material_assignments[0]
            .entity_id
            .as_str(),
        "0_985"
    );
    assert_eq!(
        f3d_native(round_trip.ir()).design_material_assignments[0]
            .visual_preset
            .as_ref()
            .map(|field| field.value.as_str()),
        Some("Prism-002")
    );
    assert_eq!(
        round_trip.ir().model.appearances[0]
            .physical_token
            .as_deref(),
        Some("PrismMaterial-019")
    );
    assert_eq!(
        round_trip.ir().model.appearances[0].base_color,
        Some(cadmpeg_ir::topology::Color::new(0.8, 0.6, 0.4, 1.0).expect("valid color"))
    );
    assert_eq!(
        round_trip.ir().model.appearances[0]
            .properties
            .get("reflectivity_at_0deg")
            .map(|value| value.get()),
        Some(0.7)
    );
    assert_eq!(
        round_trip.ir().model.appearances[0]
            .properties
            .get("refraction_index")
            .map(|value| value.get()),
        Some(1.8)
    );
}

const ESCAPED_ASSET_BASE: &str = "Fusion Asset: 100%";

#[test]
fn a_history_edit_is_written_to_a_brep_stream_whose_name_its_record_ids_escape() {
    let source = with_design_asset_base(
        &f3d_with_smbh(&synthetic_geometry_with_history_smbh()),
        ESCAPED_ASSET_BASE,
    );
    let (mut edited, _, fidelity) = decode_full(&source).into_parts();
    let expected = update_f3d_native(&mut edited, |native| {
        let state = &mut native.asm_histories[0].states_mut()[0];
        state.version_flag += 1;
        state.version_flag
    });

    let round_trip = rewrite_and_decode_full(&edited, &fidelity, "escaped-stream history");
    assert_eq!(
        f3d_native(round_trip.ir()).asm_histories[0].states()[0].version_flag,
        expected
    );
}

#[test]
fn design_edits_are_written_to_a_stream_whose_name_its_record_ids_escape() {
    let source = with_design_asset_base(
        &f3d_with_smbh_and_protein(&synthetic_geometry_smbh()),
        ESCAPED_ASSET_BASE,
    );
    let (mut edited, _, fidelity) = decode_full(&source).into_parts();
    let arc = SketchCurveGeometry::arc(
        cadmpeg_ir::math::Point3::new(10.0, 20.0, 0.0),
        cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
        cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
        35.0,
        0.25,
        2.75,
    )
    .expect("edited arc");
    let point_id = update_f3d_native(&mut edited, |native| {
        native.persistent_references[0].value = 9_001;
        let recipe = &mut native.construction_recipes[0];
        recipe.record_index =
            recipe.record_index.map(
                |index| cadmpeg_f3d_native::records::identity::RecordedValue {
                    value: 777,
                    ..index
                },
            );
        native.design_body_members[0].flags = 7;
        native
            .design_entity_headers
            .iter_mut()
            .find_map(|header| header.sketch_references_mut())
            .expect("a sketch entity header")
            .record_reference = Some(585);
        native
            .design_types
            .iter_mut()
            .find(|design_type| design_type.entities.values().copied().eq([33, 44]))
            .expect("the relation design type")
            .set_version(9);
        let point = &mut native.sketch_points[0];
        let mut coordinates = point.coordinates();
        coordinates.u = 12.5;
        point.try_set_coordinates(coordinates).unwrap();
        native.sketch_curve_identities[0].geometry = Some(arc.clone());
        let relation = &mut native.sketch_relations[0];
        relation.definition =
            SketchRelationDefinition::new(0x40, relation.definition.pattern().cloned())
                .expect("valid relation definition");
        native.sketch_points[0].id.clone()
    });
    assert!(point_id.contains("%20Asset"), "{point_id}");

    let round_trip = rewrite_and_decode_full(&edited, &fidelity, "escaped-stream Design edits");
    let native = f3d_native(round_trip.ir());
    assert_eq!(native.persistent_references[0].value, 9_001);
    assert_eq!(
        native.construction_recipes[0]
            .record_index
            .map(|index| index.value),
        Some(777)
    );
    assert_eq!(native.design_body_members[0].flags, 7);
    assert!(native
        .design_entity_headers
        .iter()
        .filter_map(|header| header.sketch_references())
        .any(|list| list.record_reference == Some(585)));
    assert!(native
        .design_types
        .iter()
        .any(|design_type| design_type.version == 9
            && design_type.entities.values().copied().eq([33, 44])));
    assert!((native.sketch_points[0].coordinates().u - 12.5).abs() <= 1e-9);
    let Some(SketchCurveGeometry::Arc { radius, .. }) = &native.sketch_curve_identities[0].geometry
    else {
        panic!("the rewritten sketch curve is an arc")
    };
    assert!((radius.get() - 35.0).abs() <= 1e-9);
    assert_eq!(native.sketch_relations[0].definition.state(), 0x40);
}

#[test]
fn each_design_edit_family_round_trips_alone() {
    let source = f3d_with_smbh_and_protein(&synthetic_geometry_smbh());
    let base = decode_full(&source);
    let base_native = f3d_native(base.ir());
    let families = [
        "persistent_reference",
        "construction_recipe",
        "body_member",
        "entity_header",
        "design_type",
        "sketch_point",
        "sketch_curve",
        "sketch_relation",
    ];
    for family in families {
        let (mut edited, _, fidelity) = base.clone().into_parts();
        update_f3d_native(&mut edited, |native| match family {
            "persistent_reference" => native.persistent_references[0].value = 9_001,
            "construction_recipe" => {
                let recipe = &mut native.construction_recipes[0];
                recipe.record_index = recipe.record_index.map(|index| {
                    cadmpeg_f3d_native::records::identity::RecordedValue {
                        value: 777,
                        ..index
                    }
                });
            }
            "body_member" => native.design_body_members[0].flags = 7,
            "entity_header" => {
                native
                    .design_entity_headers
                    .iter_mut()
                    .find_map(|header| header.sketch_references_mut())
                    .expect("a sketch entity header")
                    .record_reference = Some(585);
            }
            "design_type" => {
                native
                    .design_types
                    .iter_mut()
                    .find(|design_type| design_type.entities.values().copied().eq([33, 44]))
                    .expect("the relation design type")
                    .set_version(9);
            }
            "sketch_point" => {
                let point = &mut native.sketch_points[0];
                let mut coordinates = point.coordinates();
                coordinates.u = 12.5;
                point.try_set_coordinates(coordinates).unwrap();
            }
            "sketch_curve" => {
                native.sketch_curve_identities[0].geometry = Some(
                    SketchCurveGeometry::arc(
                        cadmpeg_ir::math::Point3::new(10.0, 20.0, 0.0),
                        cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                        cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                        35.0,
                        0.25,
                        2.75,
                    )
                    .expect("edited arc"),
                );
            }
            "sketch_relation" => {
                let relation = &mut native.sketch_relations[0];
                relation.definition =
                    SketchRelationDefinition::new(0x40, relation.definition.pattern().cloned())
                        .expect("valid relation definition");
            }
            other => panic!("unexpected family {other}"),
        });
        let round_trip = rewrite_and_decode_full(&edited, &fidelity, family);
        let native = f3d_native(round_trip.ir());
        assert_eq!(
            native.persistent_references[0].value,
            if family == "persistent_reference" {
                9_001
            } else {
                base_native.persistent_references[0].value
            },
            "{family}"
        );
        assert_eq!(
            native.construction_recipes[0]
                .record_index
                .map(|index| index.value),
            if family == "construction_recipe" {
                Some(777)
            } else {
                base_native.construction_recipes[0]
                    .record_index
                    .map(|index| index.value)
            },
            "{family}"
        );
        assert_eq!(
            native.design_body_members[0].flags,
            if family == "body_member" {
                7
            } else {
                base_native.design_body_members[0].flags
            },
            "{family}"
        );
        let header_ref = native
            .design_entity_headers
            .iter()
            .find_map(|header| header.sketch_references())
            .and_then(|list| list.record_reference);
        let base_header_ref = base_native
            .design_entity_headers
            .iter()
            .find_map(|header| header.sketch_references())
            .and_then(|list| list.record_reference);
        assert_eq!(
            header_ref,
            if family == "entity_header" {
                Some(585)
            } else {
                base_header_ref
            },
            "{family}"
        );
        let type_version = native
            .design_types
            .iter()
            .find(|design_type| design_type.entities.values().copied().eq([33, 44]))
            .map(|design_type| design_type.version);
        let base_type_version = base_native
            .design_types
            .iter()
            .find(|design_type| design_type.entities.values().copied().eq([33, 44]))
            .map(|design_type| design_type.version);
        assert_eq!(
            type_version,
            if family == "design_type" {
                Some(9)
            } else {
                base_type_version
            },
            "{family}"
        );
        let expected_u = if family == "sketch_point" {
            12.5
        } else {
            base_native.sketch_points[0].coordinates().u
        };
        assert!(
            (native.sketch_points[0].coordinates().u - expected_u).abs() <= 1e-9,
            "{family}"
        );
        if family == "sketch_curve" {
            let Some(SketchCurveGeometry::Arc { radius, .. }) =
                &native.sketch_curve_identities[0].geometry
            else {
                panic!("the rewritten sketch curve is an arc");
            };
            assert!((radius.get() - 35.0).abs() <= 1e-9, "{family}");
        } else {
            assert_eq!(
                native.sketch_curve_identities[0].geometry,
                base_native.sketch_curve_identities[0].geometry,
                "{family}"
            );
        }
        assert_eq!(
            native.sketch_relations[0].definition.state(),
            if family == "sketch_relation" {
                0x40
            } else {
                base_native.sketch_relations[0].definition.state()
            },
            "{family}"
        );
    }
}
