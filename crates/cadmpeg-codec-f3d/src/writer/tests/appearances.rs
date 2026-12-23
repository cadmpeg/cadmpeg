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

use cadmpeg_test_support::EditableDecodeResult;

use cadmpeg_ir::codec::write::EncodeInput;

use cadmpeg_ir::codec::write::Encoder;

use crate::test_support::native_fixture::{f3d_native_mut, update_f3d_native};
use crate::test_support::protein_fixture::generated_prism_instance_properties;
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::test_support::zip_fixture::{
    f3d_with_smbh_and_instance_properties, f3d_with_smbh_and_protein,
    f3d_with_smbh_and_protein_guids,
};
use crate::F3dCodec;

#[test]
fn generated_source_less_writes_unassigned_protein_appearance() {
    use std::collections::BTreeMap;

    use cadmpeg_ir::appearance::Appearance;
    use cadmpeg_ir::ids::AppearanceId;
    use cadmpeg_ir::topology::Color;

    let visual_guid = "11111111-2222-3333-4444-555555555555";
    let appearance_id =
        AppearanceId::mint("generated:test:appearance#0").expect("identity grammar");
    let mut source_less = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    source_less.model.appearances = vec![Appearance {
        id: appearance_id.clone(),
        name: Some("Prism-Generated".into()),
        asset_guid: Some(visual_guid.into()),
        library_id: None,
        visual_guid: Some(visual_guid.into()),
        physical_token: Some("PrismMaterial-Generated".into()),
        schema: Some("GenericSchema".into()),
        category: Some("Plastic/Generated".into()),
        base_color: Some(Color::new(0.15, 0.35, 0.75, 1.0).expect("valid color")),
        properties: BTreeMap::from([
            (
                cadmpeg_core::nonblank_literal!("reflectivity_at_0deg"),
                cadmpeg_ir::scalar::FiniteReal::new(0.25).expect("finite scalar"),
            ),
            (
                cadmpeg_core::nonblank_literal!("refraction_index"),
                cadmpeg_ir::scalar::FiniteReal::new(1.5).expect("finite scalar"),
            ),
        ]),
        textures: Vec::new(),
    }];
    let mut encoded = Vec::new();
    F3dCodec
        .plan(EncodeInput::new(&source_less, None))
        .and_then(|plan| plan.write_to(&mut encoded))
        .expect("source-less Protein appearance encode");
    let round_trip = crate::test_support::native_fixture::decode_full(&encoded);
    assert_eq!(round_trip.ir().model.appearances.len(), 1);
    let appearance = &round_trip.ir().model.appearances[0];
    assert_eq!(appearance.name.as_deref(), Some("Prism-Generated"));
    assert_eq!(appearance.visual_guid.as_deref(), Some(visual_guid));
    assert_eq!(appearance.schema.as_deref(), Some("GenericSchema"));
    assert_eq!(appearance.category.as_deref(), Some("Plastic/Generated"));
    assert_eq!(
        appearance.base_color,
        Some(Color::new(0.15, 0.35, 0.75, 1.0).expect("valid color"))
    );
    assert_eq!(
        appearance
            .properties
            .get("reflectivity_at_0deg")
            .map(|value| value.get()),
        Some(0.25)
    );
    assert_eq!(
        appearance
            .properties
            .get("refraction_index")
            .map(|value| value.get()),
        Some(1.5)
    );
    assert!(round_trip.ir().model.appearance_bindings.is_empty());
    assert!(crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, round_trip.ir())
            .expect("validate the native namespace")
    })
    .is_empty());
    let validation = cadmpeg_ir::validate::validate_neutral(round_trip.ir())
        .expect("validate the neutral model");
    assert!(
        validation.is_ok(),
        "validation findings: {:?}",
        validation.findings
    );
}

#[test]
fn generated_source_less_drops_material_assignment_alone() {
    use crate::records::references::DesignMaterialAssignment;

    let mut source_less = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    f3d_native_mut(&mut source_less).design_material_assignments = vec![DesignMaterialAssignment {
        id: "f3d:generated:material-assignment#0".into(),
        asm_body_key: 42,
        asm_body_key_offset: 0,

        entity_suffix_offset: 0,
        entity_id: crate::records::identity::DesignEntityId::try_from("0_985".to_owned())
            .expect("valid entity ID"),
        entity_id_offset: 0,
        visual_guid: crate::records::references::DesignVisualToken::try_from(
            "11111111-2222-3333-4444-555555555555".to_owned(),
        )
        .unwrap(),
        visual_guid_offset: 0,
        physical_token: Some(crate::records::identity::RecordedValue {
            value: "PrismMaterial-Generated".into(),
            offset: 0,
        }),
        visual_preset: None,
    }];

    let report = crate::test_support::assert_written_with_loss(
        &source_less,
        None,
        "export/native.records-omitted",
        "omits 1 native record(s) of `f3d` arena `design_material_assignments` because the \
         source-less Design stream has no form for these records",
    );
    assert!(
        report
            .losses
            .iter()
            .all(|loss| !loss.message.contains("of the Design stream")),
        "{:#?}",
        report.losses
    );
}

#[test]
fn generated_source_less_charges_the_second_visibility_of_a_body() {
    let mut source_less = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    source_less.geometry.bodies[0].visible = Some(false);
    let body = source_less.geometry.bodies[0].id.clone();
    f3d_native_mut(&mut source_less).body_visibilities = [985, 986]
        .into_iter()
        .enumerate()
        .map(|(ordinal, entity_suffix)| {
            crate::records::bodies::BodyVisibility::try_from(
                crate::records::bodies::BodyVisibilityWire {
                    id: format!("f3d:generated-{ordinal}:body-visibility#42"),
                    body: body.clone(),
                    stream: "generated/Design1/BulkStream.dat".into(),
                    byte_offset: 0,
                    asm_body_key_offset: 0,
                    asm_body_key: 42,
                    entity_suffix,
                    browser_node_entity: entity_suffix + 1,
                    visible: false,
                    display: None,
                },
            )
            .unwrap()
        })
        .collect();

    let mut bytes = Vec::new();
    let report = F3dCodec
        .plan(EncodeInput::new(&source_less, None))
        .and_then(|plan| plan.write_to(&mut bytes))
        .expect("source-less write");
    assert!(
        report.losses.iter().any(|loss| {
            loss.message
                .contains("of body visibilities that name the body or the Design entity")
                && loss
                    .message
                    .ends_with(": f3d:generated-1:body-visibility#42")
        }),
        "{:#?}",
        report.losses
    );
    let decoded = crate::test_support::native_fixture::decode_full(&bytes);
    let visibilities =
        &crate::test_support::native_fixture::f3d_native(decoded.ir()).body_visibilities;
    assert_eq!(visibilities.len(), 1);
    assert!(!visibilities[0].visible);
    assert_eq!(visibilities[0].entity_suffix, 985);
}

#[test]
fn generated_f3d_regenerates_on_material_assignment_divergence() {
    let source = f3d_with_smbh_and_protein(&synthetic_geometry_smbh());
    let decoded = crate::test_support::native_fixture::decode_full(&source);
    let (mut edited, _, fidelity) = decoded.into_parts();
    update_f3d_native(&mut edited, |native| {
        native.design_material_assignments[0]
            .physical_token
            .as_mut()
            .expect("material field")
            .value = "PrismMaterial-019".into();
    });

    crate::test_support::assert_patch_declined(&edited, Some(&fidelity), "");
}

#[test]
fn generated_f3d_regenerates_on_partial_material_assignment_identity_edit() {
    let source = f3d_with_smbh_and_protein(&synthetic_geometry_smbh());
    let decoded = crate::test_support::native_fixture::decode_full(&source);
    let (mut edited, _, fidelity) = decoded.into_parts();
    update_f3d_native(&mut edited, |native| {
        let assignment = &mut native.design_material_assignments[0];
        assignment.entity_id =
            crate::records::identity::DesignEntityId::try_from("0_986".to_owned())
                .expect("valid entity ID");
    });

    crate::test_support::assert_patch_declined(&edited, Some(&fidelity), "");
}

#[test]
fn generated_f3d_regenerates_on_invalid_or_structural_protein_property_edits() {
    let source = f3d_with_smbh_and_protein(&synthetic_geometry_smbh());
    let decoded =
        EditableDecodeResult::from(crate::test_support::native_fixture::decode_full(&source));

    let mut invalid = decoded.ir().clone();
    invalid.model.appearances[0].properties.insert(
        cadmpeg_core::nonblank_literal!("refraction_index"),
        cadmpeg_ir::scalar::FiniteReal::HALF,
    );
    crate::test_support::assert_patch_declined(
        &invalid,
        Some(decoded.source_fidelity()),
        "refraction_index",
    );

    let (mut structural, _, fidelity) = decoded.into_parts();
    structural.model.appearances[0].properties.insert(
        cadmpeg_core::nonblank_literal!("unserialized_property"),
        cadmpeg_ir::scalar::FiniteReal::HALF,
    );
    crate::test_support::assert_patch_declined(
        &structural,
        Some(&fidelity),
        "unchanged property set",
    );
}

#[test]
fn generated_f3d_routes_appearance_edits_across_multiple_protein_assets() {
    let source = f3d_with_smbh_and_protein_guids(
        &synthetic_geometry_smbh(),
        &[
            "11111111-2222-3333-4444-555555555555",
            "99999999-2222-3333-4444-555555555555",
        ],
    );
    let decoded = crate::test_support::native_fixture::decode_full(&source);
    assert_eq!(decoded.ir().model.appearances.len(), 2);
    let (mut edited, _, fidelity) = decoded.into_parts();
    edited.model.appearances[0].base_color =
        Some(cadmpeg_ir::topology::Color::new(0.2, 0.3, 0.4, 1.0).expect("valid color"));
    edited.model.appearances[1].base_color =
        Some(cadmpeg_ir::topology::Color::new(0.6, 0.7, 0.8, 1.0).expect("valid color"));

    let mut regenerated = Vec::new();
    crate::test_support::plan_inherited_write(&edited, &fidelity, &mut regenerated)
        .expect("multi-Protein appearance regeneration");
    let round_trip = crate::test_support::native_fixture::decode_full(&regenerated);
    assert_eq!(round_trip.ir().model.appearances, edited.model.appearances);
}

const LOWER_CASE: &str = "abcdef01-2222-3333-4444-555555555555";
const UPPER_CASE: &str = "ABCDEF01-2222-3333-4444-555555555555";

fn other_color() -> Option<cadmpeg_ir::topology::Color> {
    cadmpeg_ir::topology::Color::new(0.6, 0.7, 0.8, 1.0)
}

/// An edit of one of two appearances that a visual token or a preset selects
/// can change which one a body shows.
#[test]
fn an_edit_of_one_of_several_selected_appearances_declines_the_patch() {
    for (guids, fragment) in [
        ([LOWER_CASE, UPPER_CASE], "shares its visual token"),
        // No appearance has the token of the generated assignment, and both
        // have its preset.
        (
            [LOWER_CASE, "99999999-2222-3333-4444-555555555555"],
            "changes the appearance that material assignment",
        ),
    ] {
        let source = f3d_with_smbh_and_protein_guids(&synthetic_geometry_smbh(), &guids);
        let decoded = crate::test_support::native_fixture::decode_full(&source);
        let (mut edited, _, fidelity) = decoded.into_parts();
        edited.model.appearances[0].base_color = other_color();
        crate::test_support::assert_patch_declined(&edited, Some(&fidelity), fragment);
    }
}

/// Two appearances with one token do not decline the edit of a third one.
#[test]
fn an_edit_beside_appearances_with_one_visual_token_is_patched() {
    const EDITED: &str = "11111111-2222-3333-4444-555555555555";
    let source = f3d_with_smbh_and_protein_guids(
        &synthetic_geometry_smbh(),
        &[EDITED, LOWER_CASE, UPPER_CASE],
    );
    let decoded = crate::test_support::native_fixture::decode_full(&source);
    let (mut edited, _, fidelity) = decoded.into_parts();
    let appearance = edited
        .model
        .appearances
        .iter_mut()
        .find(|appearance| appearance.visual_guid.as_deref() == Some(EDITED))
        .expect("the edited appearance");
    appearance.base_color = other_color();
    let mut regenerated = Vec::new();
    crate::test_support::plan_inherited_write(&edited, &fidelity, &mut regenerated)
        .expect("appearance regeneration");
    let round_trip = crate::test_support::native_fixture::decode_full(&regenerated);
    assert_eq!(round_trip.ir().model.appearances, edited.model.appearances);
}

#[test]
fn generated_f3d_rewrites_prism_scalar_properties() {
    let source = f3d_with_smbh_and_instance_properties(
        &synthetic_geometry_smbh(),
        &[
            generated_prism_instance_properties(
                "PrismOpaqueSchema",
                "11111111-2222-3333-4444-555555555555",
            ),
            generated_prism_instance_properties(
                "PrismTransparentSchema",
                "99999999-2222-3333-4444-555555555555",
            ),
        ],
    );
    let decoded = crate::test_support::native_fixture::decode_full(&source);
    let (mut edited, _, fidelity) = decoded.into_parts();
    let opaque = edited
        .model
        .appearances
        .iter_mut()
        .find(|appearance| appearance.schema.as_deref() == Some("PrismOpaqueSchema"))
        .expect("opaque appearance");
    opaque.properties.insert(
        cadmpeg_core::nonblank_literal!("surface_roughness"),
        cadmpeg_ir::scalar::FiniteReal::new(0.75).expect("finite scalar"),
    );
    let transparent = edited
        .model
        .appearances
        .iter_mut()
        .find(|appearance| appearance.schema.as_deref() == Some("PrismTransparentSchema"))
        .expect("transparent appearance");
    transparent.properties.insert(
        cadmpeg_core::nonblank_literal!("refraction_index"),
        cadmpeg_ir::scalar::FiniteReal::new(2.25).expect("finite scalar"),
    );

    let mut regenerated = Vec::new();
    crate::test_support::plan_inherited_write(&edited, &fidelity, &mut regenerated)
        .expect("Prism scalar regeneration");
    let round_trip = crate::test_support::native_fixture::decode_full(&regenerated);
    assert!(round_trip.ir().model.appearances.iter().any(|appearance| {
        appearance.schema.as_deref() == Some("PrismOpaqueSchema")
            && appearance
                .properties
                .get("surface_roughness")
                .map(|value| value.get())
                == Some(0.75)
    }));
    assert!(round_trip.ir().model.appearances.iter().any(|appearance| {
        appearance.schema.as_deref() == Some("PrismTransparentSchema")
            && appearance
                .properties
                .get("refraction_index")
                .map(|value| value.get())
                == Some(2.25)
    }));
}

#[test]
fn synthesized_appearance_properties_report_each_unwritten_key() {
    use cadmpeg_ir::{appearance::Appearance, scalar::FiniteReal};
    for (schema, supported) in [
        (
            "GenericSchema",
            vec!["reflectivity_at_0deg", "refraction_index"],
        ),
        ("PrismOpaqueSchema", vec!["surface_roughness"]),
        ("PrismMetalSchema", vec!["surface_roughness"]),
        ("PrismTransparentSchema", vec!["refraction_index"]),
        ("PhysMatSchema", Vec::new()),
    ] {
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let properties = [
            "reflectivity_at_0deg",
            "refraction_index",
            "surface_roughness",
            "extra_property",
        ]
        .into_iter()
        .map(|key| {
            (
                cadmpeg_core::text::NonBlankString::new(key).unwrap(),
                FiniteReal::ONE,
            )
        })
        .collect();
        ir.model.appearances.push(Appearance {
            id: "test:model:appearance#properties".try_into().unwrap(),
            name: Some("test".into()),
            asset_guid: Some("11111111-2222-3333-4444-555555555555".into()),
            visual_guid: None,
            physical_token: None,
            library_id: None,
            schema: Some(schema.into()),
            category: None,
            base_color: Some(cadmpeg_ir::topology::Color::new(0.2, 0.3, 0.4, 1.0).unwrap()),
            properties,
            textures: Vec::new(),
        });
        let plan = F3dCodec.plan(EncodeInput::new(&ir, None)).unwrap();
        let loss = plan
            .report()
            .losses
            .iter()
            .find(|loss| {
                loss.code == crate::loss::F3dLossCode::WriterAppearancePropertiesOmitted.kind()
            })
            .unwrap();
        assert!(loss.message.starts_with(&format!(
            "{} appearance property record(s)",
            4 - supported.len()
        )));
        for key in [
            "reflectivity_at_0deg",
            "refraction_index",
            "surface_roughness",
            "extra_property",
        ] {
            assert_eq!(loss.message.contains(key), !supported.contains(&key));
        }
        ir.model.appearances[0]
            .properties
            .retain(|key, _| supported.contains(&key.as_str()));
        let plan = F3dCodec.plan(EncodeInput::new(&ir, None)).unwrap();
        assert!(!plan
            .report()
            .losses
            .iter()
            .any(|loss| loss.code
                == crate::loss::F3dLossCode::WriterAppearancePropertiesOmitted.kind()));
    }
}

#[test]
fn appearances_sharing_a_guid_with_different_assets_take_distinct_guids() {
    use cadmpeg_ir::appearance::Appearance;
    use cadmpeg_ir::ids::AppearanceId;
    use cadmpeg_ir::topology::Color;

    let shared = "11111111-2222-3333-4444-555555555555";
    let appearance = |ordinal: u8, name: &str, red: f64| Appearance {
        id: AppearanceId::mint(format!("generated:test:appearance#{ordinal}"))
            .expect("identity grammar"),
        name: Some(name.into()),
        asset_guid: Some(shared.into()),
        library_id: None,
        visual_guid: Some(shared.into()),
        physical_token: None,
        schema: Some("GenericSchema".into()),
        category: None,
        base_color: Some(Color::new(red, 0.35, 0.75, 1.0).expect("valid color")),
        properties: std::collections::BTreeMap::new(),
        textures: Vec::new(),
    };
    let mut source_less = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    source_less.model.appearances = vec![
        appearance(0, "Generic", 0.15),
        appearance(1, "Prism-152", 0.85),
    ];
    let mut encoded = Vec::new();
    let report = F3dCodec
        .plan(EncodeInput::new(&source_less, None))
        .and_then(|plan| plan.write_to(&mut encoded))
        .expect("source-less Protein appearances encode");
    let round_trip = crate::test_support::native_fixture::decode_full(&encoded);
    let appearances = &round_trip.ir().model.appearances;
    let guid_of = |name: &str| {
        appearances
            .iter()
            .find(|appearance| appearance.name.as_deref() == Some(name))
            .and_then(|appearance| appearance.visual_guid.clone())
            .unwrap_or_else(|| panic!("appearance {name} is written: {appearances:#?}"))
    };
    assert_eq!(guid_of("Generic"), shared);
    assert_ne!(guid_of("Prism-152"), shared);

    let replaced = format!(
        "generated:test:appearance#1 from {shared} to {}",
        guid_of("Prism-152")
    )
    .to_ascii_lowercase();
    assert!(
        report.losses.iter().any(|loss| {
            loss.code == crate::loss::F3dLossCode::WriterAppearanceGuidAllocated.kind()
                && loss.message.to_ascii_lowercase().contains(&replaced)
        }),
        "{:#?}",
        report.losses
    );
}

#[test]
fn an_appearance_with_no_guid_is_written_under_an_allocated_guid_with_a_loss() {
    use cadmpeg_ir::appearance::Appearance;
    use cadmpeg_ir::ids::AppearanceId;
    use cadmpeg_ir::topology::Color;

    let mut source_less = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    source_less.model.appearances = vec![Appearance {
        id: AppearanceId::mint("generated:test:appearance#0").expect("identity grammar"),
        name: Some("Generic".into()),
        asset_guid: None,
        library_id: None,
        visual_guid: None,
        physical_token: None,
        schema: Some("GenericSchema".into()),
        category: None,
        base_color: Some(Color::new(0.15, 0.35, 0.75, 1.0).expect("valid color")),
        properties: std::collections::BTreeMap::new(),
        textures: Vec::new(),
    }];
    let mut encoded = Vec::new();
    let report = F3dCodec
        .plan(EncodeInput::new(&source_less, None))
        .and_then(|plan| plan.write_to(&mut encoded))
        .expect("a source-less Protein appearance encodes");
    let round_trip = crate::test_support::native_fixture::decode_full(&encoded);
    let written = round_trip
        .ir()
        .model
        .appearances
        .iter()
        .find(|appearance| appearance.name.as_deref() == Some("Generic"))
        .and_then(|appearance| {
            appearance
                .asset_guid
                .clone()
                .or_else(|| appearance.visual_guid.clone())
        })
        .expect("the appearance is written under a GUID");
    let allocated = format!("generated:test:appearance#0 as {written}").to_ascii_lowercase();
    assert!(
        report.losses.iter().any(|loss| {
            loss.code == crate::loss::F3dLossCode::WriterAppearanceGuidAllocated.kind()
                && loss.message.to_ascii_lowercase().contains(&allocated)
        }),
        "{:#?}",
        report.losses
    );
}
