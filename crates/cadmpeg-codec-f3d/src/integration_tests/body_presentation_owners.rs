// SPDX-License-Identifier: Apache-2.0
//! The join of body-presentation owners to the bodies of the body maps.

use std::io::Cursor;

use cadmpeg_ir::codec::DecodeOptions;

use crate::loss::F3dLossCode;
use crate::test_support::native_fixture::f3d_native;
use crate::test_support::rgba_owner_fixture::{
    synthetic_rgba_f3d, synthetic_rgba_f3d_with_maps, synthetic_rgba_f3d_with_owner_members,
    synthetic_rgba_f3d_with_owner_version, synthetic_rgba_protein_zip, RgbaBodyMaps, RgbaOwnerSpec,
};

fn assert_two_rgba_owners_bind(maps: &RgbaBodyMaps<'_>) {
    let snapshot = maps.snapshot.is_some();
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
    let f3d = synthetic_rgba_f3d_with_maps(
        maps,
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
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let native = crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, result.ir()).expect("validate the native namespace")
    });
    assert!(
        !native
            .iter()
            .any(|finding| finding.severity == cadmpeg_ir::report::Severity::Error),
        "{native:#?}"
    );
    assert_eq!(owner_losses(&result), 0);
    let losses = result.report().losses.iter();
    let assumed = losses
        .filter(|loss| loss.code == F3dLossCode::SnapshotBodyMapOwnerAssumed.kind())
        .map(|loss| loss.message.split(' ').next())
        .collect::<Vec<_>>();
    let expected = if snapshot { &[Some("2")][..] } else { &[] };
    assert_eq!(assumed, expected);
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
fn rgba_body_presentation_owners_bind_two_bodies_appearances_and_physical_materials() {
    assert_two_rgba_owners_bind(&RgbaBodyMaps {
        modern: Some(&[(42, 985), (43, 987)]),
        snapshot: None,
        edited_base_feature: None,
        hidden: None,
    });
}

#[test]
fn presentation_owners_bind_through_the_snapshot_maps_of_a_stream_without_a_modern_map() {
    assert_two_rgba_owners_bind(&RgbaBodyMaps {
        modern: None,
        snapshot: Some(&[(42, 985), (43, 987)]),
        edited_base_feature: None,
        hidden: None,
    });
}

#[test]
fn presentation_owners_bind_through_the_snapshot_maps_of_an_edited_base_feature() {
    assert_two_rgba_owners_bind(&RgbaBodyMaps {
        modern: Some(&[]),
        snapshot: Some(&[(42, 985), (43, 987)]),
        edited_base_feature: Some([985, 987]),
        hidden: None,
    });
}

/// A modern map without pairs that names a blob is no body map.
#[test]
fn presentation_owners_bind_through_the_snapshot_maps_beside_a_zero_pair_carrier() {
    assert_two_rgba_owners_bind(&RgbaBodyMaps {
        modern: Some(&[]),
        snapshot: Some(&[(42, 985), (43, 987)]),
        edited_base_feature: None,
        hidden: None,
    });
}

#[test]
fn the_opacity_of_a_body_fades_the_appearance_that_a_snapshot_map_joins() {
    let visual = "11111111-2222-3333-4444-555555555551";
    let protein = synthetic_rgba_protein_zip(&[(visual, "Steel Satin", [0.2, 0.4, 0.6, 1.0])], &[]);
    let decode = |opacity| {
        let archive = synthetic_rgba_f3d_with_owner_members(
            crate::records::presentation::BODY_PRESENTATION_TYPE_VERSION,
            &crate::test_support::body_display_fixture::display_members(1, opacity),
            &RgbaBodyMaps {
                modern: None,
                snapshot: Some(&[(42, 985)]),
                edited_base_feature: None,
                hidden: Some((985, &[985])),
            },
            &[RgbaOwnerSpec {
                entity: 985,
                rgba: [0.2, 0.4, 0.6, 1.0],
                phys_guid: "22222222-2222-3333-4444-555555555551",
                phys_token: "PrismMaterial-018",
                body_name: "Plate",
                visual_guid: visual,
            }],
            &protein,
        );
        crate::test_support::native_fixture::decode_full(&archive)
    };
    let color = |result: &Decoded| {
        let mut colors = result
            .ir()
            .geometry
            .bodies
            .iter()
            .filter_map(|body| body.color);
        let color = colors.next().expect("a joined body with a colour");
        assert_eq!(colors.next(), None);
        color
    };
    let opaque = color(&decode(1.0));
    let translucent = decode(0.5);
    assert_eq!(
        Some(color(&translucent)),
        opaque.with_alpha(opaque.a() * 0.5)
    );
    assert!(!translucent
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::BodyOpacityNative.kind()));
}

#[test]
fn a_snapshot_map_beside_a_modern_map_joins_no_presentation_owner() {
    let result = decode_one_rgba_owner(&RgbaBodyMaps {
        modern: Some(&[(42, 987)]),
        snapshot: Some(&[(42, 985)]),
        edited_base_feature: None,
        hidden: None,
    });
    assert_binds_nothing(&result);
    assert_eq!(owner_losses(&result), 1);
}

#[test]
fn a_suffix_in_two_snapshot_pairs_binds_nothing_and_keeps_the_bodies() {
    let result = decode_one_rgba_owner(&RgbaBodyMaps {
        modern: None,
        snapshot: Some(&[(42, 985), (43, 985)]),
        edited_base_feature: None,
        hidden: None,
    });
    assert_eq!(result.ir().geometry.bodies.len(), 2);
    assert_binds_nothing(&result);
    assert_ne!(owner_losses(&result), 0);
}

/// The owner joins its body, so no other loss names what stays unbound.
#[test]
fn an_owner_of_a_snapshot_pair_without_its_assets_charges_a_loss_for_each() {
    let visual = "11111111-2222-3333-4444-555555555551";
    let physical = "22222222-2222-3333-4444-555555555551";
    let aspect = "33333333-2222-3333-4444-555555555551";
    let appearance = (visual, "Steel Satin", [0.2, 0.4, 0.6, 1.0]);
    let material = (physical, "PrismMaterial-018", "Tool Steel", aspect, 7850.0);
    for (appearances, materials, unread, unresolved) in [
        (&[appearance][..], &[material][..], 0, 0),
        (&[appearance][..], &[][..], 0, 1),
        (&[][..], &[material][..], 1, 0),
    ] {
        let archive = synthetic_rgba_f3d_with_maps(
            &RgbaBodyMaps {
                modern: None,
                snapshot: Some(&[(42, 985)]),
                edited_base_feature: None,
                hidden: None,
            },
            &[RgbaOwnerSpec {
                entity: 985,
                rgba: [0.2, 0.4, 0.6, 1.0],
                phys_guid: physical,
                phys_token: "PrismMaterial-018",
                body_name: "Plate",
                visual_guid: visual,
            }],
            &synthetic_rgba_protein_zip(appearances, materials),
        );
        let result = crate::test_support::native_fixture::decode_full(&archive);
        assert_eq!(
            result.ir().model.mass_properties.len(),
            materials.len(),
            "{unread} {unresolved}"
        );
        let losses = &result.report().losses;
        let charged = losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::BodyPhysicalMaterialUnresolved.kind())
            .count();
        assert_eq!(charged, unresolved, "{losses:#?}");
        assert_eq!(unread_losses(losses), unread, "{losses:#?}");
        assert_eq!(owner_losses(&result), 0);
    }
}

#[test]
fn an_owner_of_a_history_only_pair_charges_the_omitted_body_at_each_depth() {
    use cadmpeg_core::decode::DecodeDepth;

    // One pair of two, and the only pair.
    for (pairs, listed, bodies) in [
        (&[(42, 985), (43, 987)][..], &[987_u64][..], 1),
        (&[(42, 985)][..], &[][..], 0),
    ] {
        let archive = one_rgba_owner_archive(&RgbaBodyMaps {
            modern: Some(pairs),
            snapshot: None,
            edited_base_feature: None,
            hidden: Some((985, listed)),
        });
        for depth in [DecodeDepth::Geometry, DecodeDepth::Design] {
            let result = crate::test_support::archive_session::decode(
                &mut Cursor::new(archive.clone()),
                &DecodeOptions {
                    demand: depth.into(),
                    ..DecodeOptions::default()
                },
            )
            .unwrap();
            assert_eq!(result.ir().geometry.bodies.len(), bodies, "{depth:?}");
            assert_binds_nothing(&result);
            assert_eq!(owner_losses(&result), 0, "{depth:?}");
            let omitted = result
                .report()
                .losses
                .iter()
                .filter(|loss| loss.code == F3dLossCode::HistoryOnlyBodyOmitted.kind())
                .count();
            assert_eq!(omitted, 1, "{depth:?}");
        }
    }
}

#[test]
fn an_owner_of_a_pair_without_a_body_stays_unresolved() {
    let archive = one_rgba_owner_archive(&RgbaBodyMaps {
        modern: Some(&[(44, 985)]),
        snapshot: None,
        edited_base_feature: None,
        hidden: None,
    });
    for depth in [
        cadmpeg_core::decode::DecodeDepth::Geometry,
        cadmpeg_core::decode::DecodeDepth::Design,
    ] {
        let result = crate::test_support::archive_session::decode(
            &mut Cursor::new(archive.clone()),
            &DecodeOptions {
                demand: depth.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
        assert_binds_nothing(&result);
        assert_eq!(
            owner_losses(&result),
            1,
            "{depth:?} {:#?}",
            result.report().losses
        );
    }
}

/// An earlier record joins its body through a snapshot pair, so its visual
/// token without a decoded appearance is reported for the body. In two pairs
/// the record names no body, which is reported in its place.
#[test]
fn an_owner_of_an_earlier_type_version_joins_through_the_snapshot_maps() {
    let protein = synthetic_rgba_protein_zip(
        &[(
            "11111111-2222-3333-4444-555555555522",
            "Steel Satin",
            [0.2, 0.4, 0.6, 1.0],
        )],
        &[],
    );
    for (pairs, unread, unresolved) in [
        (&[(42, 985)][..], 1, 0),
        (&[(42, 985), (43, 985)][..], 0, 1),
    ] {
        let archive = synthetic_rgba_f3d_with_owner_version(
            crate::records::presentation::BODY_PRESENTATION_TYPE_VERSION - 1,
            &RgbaBodyMaps {
                modern: None,
                snapshot: Some(pairs),
                edited_base_feature: None,
                hidden: None,
            },
            &[RgbaOwnerSpec {
                entity: 985,
                rgba: [0.2, 0.4, 0.6, 1.0],
                phys_guid: "22222222-2222-3333-4444-555555555521",
                phys_token: "PrismMaterial-018",
                body_name: "Plate",
                visual_guid: "11111111-2222-3333-4444-555555555521",
            }],
            &protein,
        );
        let result = crate::test_support::native_fixture::decode_full(&archive);
        assert_binds_nothing(&result);
        let losses = &result.report().losses;
        assert_eq!(unread_losses(losses), unread, "{pairs:?} {losses:#?}");
        assert_eq!(owner_losses(&result), unresolved, "{pairs:?} {losses:#?}");
    }
}

fn unread_losses(losses: &[cadmpeg_ir::report::loss::LossNote]) -> usize {
    losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::BodyAppearanceUnread.kind())
        .count()
}

type Decoded = cadmpeg_ir::codec::DecodeResult;

fn owner_losses(result: &Decoded) -> usize {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::BodyPresentationOwnerUnresolved.kind())
        .count()
}

fn assert_binds_nothing(result: &Decoded) {
    let model = &result.ir().model;
    assert!(model.appearance_bindings.is_empty());
    assert!(model.physical_materials.is_empty());
    assert!(model.mass_properties.is_empty());
    assert!(result
        .ir()
        .geometry
        .bodies
        .iter()
        .all(|body| body.name.is_none()));
}

/// Decode the design of [`one_rgba_owner_archive`].
fn decode_one_rgba_owner(maps: &RgbaBodyMaps<'_>) -> Decoded {
    crate::test_support::native_fixture::decode_full(&one_rgba_owner_archive(maps))
}

/// A design whose one presentation owner has the entity suffix 985.
fn one_rgba_owner_archive(maps: &RgbaBodyMaps<'_>) -> Vec<u8> {
    let vis = "11111111-2222-3333-4444-555555555521";
    let phys = "22222222-2222-3333-4444-555555555521";
    let aspect = "33333333-2222-3333-4444-555555555521";
    let protein = synthetic_rgba_protein_zip(
        &[(vis, "Steel Satin", [0.2, 0.4, 0.6, 1.0])],
        &[(phys, "PrismMaterial-018", "Tool Steel", aspect, 7850.0)],
    );
    synthetic_rgba_f3d_with_maps(
        maps,
        &[RgbaOwnerSpec {
            entity: 985,
            rgba: [0.2, 0.4, 0.6, 1.0],
            phys_guid: phys,
            phys_token: "PrismMaterial-018",
            body_name: "Plate",
            visual_guid: vis,
        }],
        &protein,
    )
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

    // Case 1: owner has a BodyMap entry pointing to missing ASM body key 999
    // (native assignment is kept, nothing is bound, and loss is charged).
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

    // Case 2: owner has no BodyMap entry at all.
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

/// Two body-map entries with the entity of one body-presentation record do not
/// say which body it describes.
#[test]
fn an_owner_with_two_body_map_entries_charges_loss_and_binds_nothing() {
    let vis = "11111111-2222-3333-4444-555555555511";
    let phys = "22222222-2222-3333-4444-555555555511";
    let aspect = "33333333-2222-3333-4444-555555555511";
    let protein = synthetic_rgba_protein_zip(
        &[(vis, "Steel Satin", [0.2, 0.4, 0.6, 1.0])],
        &[(phys, "PrismMaterial-018", "Tool Steel", aspect, 7850.0)],
    );
    let f3d = synthetic_rgba_f3d(
        &[(42, 985), (43, 985)],
        &[RgbaOwnerSpec {
            entity: 985,
            rgba: [0.2, 0.4, 0.6, 1.0],
            phys_guid: phys,
            phys_token: "PrismMaterial-018",
            body_name: "LeftPlate",
            visual_guid: vis,
        }],
        &protein,
    );
    let result = crate::test_support::native_fixture::decode_full(&f3d);
    let model = &result.ir().model;
    assert!(model.appearance_bindings.is_empty());
    assert!(model.physical_materials.is_empty());
    let bodies = &result.ir().geometry.bodies;
    assert!(bodies.iter().all(|body| body.name.is_none()));
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == F3dLossCode::BodyPresentationOwnerUnresolved.kind()
            && loss.message.contains("1 body entity or entities")
    }));
}
