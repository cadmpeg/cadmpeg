// SPDX-License-Identifier: Apache-2.0

use super::*;

#[test]
fn extrude_fast_index_matches_linear_scan_including_duplicate_rejection() {
    let sketch_id = SketchId::mint("f3d:model:sketch#idx_test").unwrap();
    let e_unique = neutral_sketch_curve_id(&sketch_id, 10, 0);
    let e_dup = neutral_sketch_curve_id(&sketch_id, 20, 0);
    let e_sec = neutral_sketch_curve_id(&sketch_id, 30, 7);
    let entities = vec![
        SketchEntity::new(
            e_unique.clone(),
            sketch_id.clone(),
            SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(1.0).unwrap()).unwrap(),
        ),
        SketchEntity::new(
            e_dup.clone(),
            sketch_id.clone(),
            SketchGeometry::circle(Point2::new(2.0, 0.0), Length::new(1.0).unwrap()).unwrap(),
        ),
        SketchEntity::new(
            e_dup.clone(),
            sketch_id.clone(),
            SketchGeometry::circle(Point2::new(4.0, 0.0), Length::new(1.0).unwrap()).unwrap(),
        ),
        SketchEntity::new(
            e_sec.clone(),
            sketch_id.clone(),
            SketchGeometry::circle(Point2::new(6.0, 0.0), Length::new(1.0).unwrap()).unwrap(),
        ),
    ];
    let sketches = vec![Sketch {
        id: sketch_id.clone(),
        name: None,
        visible: None,
        frame: crate::design::sketches::SketchFrame::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles: Vec::new(),
        native_ref: None,
    }];
    let curves = vec![
        curve(5, 10, 0),
        curve(5, 20, 0),
        curve(5, 30, 7),
        curve(5, 30, 8),
        curve(5, 40, 0),
        curve(5, 40, 1),
    ];
    crate::test_support::with_decode_context(|ctx| {
        let work = ProfileGeometryWork::new();
        let inputs = super::super::ExtrudeBindInputs {
            groups: &[],
            members: &[],
            sketches: &sketches,
            curve_resolution: &super::super::SketchCurveSelectionResolution {
                groups: &[],
                operands: &[],
                profile_curves: &[],
                placements: &[],
                curve_identities: &curves,
                sketches: &sketches,
                sketch_entities: &entities,
                spatial_sketches: &[],
                spatial_sketch_entities: &[],
            },
            resolution: ExtrudeProfileResolution {
                entities: &entities,
                spatial_sketches: &[],
                spatial_entities: &[],
                histories: &[],
                scope_histories: &HashMap::new(),
                linear_tolerance: 1.0e-6,
                angular_tolerance: 1.0e-9,
                profile_work: &work,
                ctx,
            },
        };
        let fast = super::super::ExtrudeFastIndex::build(&inputs);

        let mk_member = |primary: u32, secondary: Option<u32>| -> DesignSketchProfileRegionMember {
            let mut val = cadmpeg_core::json!({
                "kind": 3,
                "kind_offset": 0,
                "curve_primary_id": primary,
                "curve_primary_id_offset": 4,
                "incidence_words": [0, 0, 0, 0, 1, 1, 0, 0],
                "incidence_words_offset": 8
            });
            if let Some(sec) = secondary {
                val["curve_secondary_id"] = cadmpeg_core::json!(sec);
                val["curve_secondary_id_offset"] = cadmpeg_core::json!(40);
            }
            cadmpeg_core::serde_erase::json::from_value(val).unwrap()
        };

        let cases = [
            (5, 10, None),    // unique match -> Some(&e_unique)
            (5, 20, None),    // duplicate entity id -> None
            (5, 30, Some(7)), // secondary disambiguates -> Some(&e_sec)
            (5, 30, None),    // multiple curves with no secondary -> None
            (5, 40, None),    // multiple curves with primary 40 -> None
            (5, 99, None),    // missing curve -> None
            (9, 10, None),    // wrong owner_reference -> None
        ];
        for (owner_ref, primary, secondary) in cases {
            let member = mk_member(primary, secondary);
            let linear = super::super::sketch_profile_member_entity(
                "Design/BulkStream.dat",
                owner_ref,
                &member,
                &sketches[0],
                &curves,
                &entities,
            );
            let indexed = super::super::sketch_profile_member_entity_indexed(
                "Design/BulkStream.dat",
                owner_ref,
                &member,
                &sketches[0],
                &curves,
                &entities,
                Some(&fast),
            );
            assert_eq!(
                indexed, linear,
                "mismatch for owner={owner_ref} primary={primary} secondary={secondary:?}"
            );
        }
    });
}

#[test]
fn bind_extrude_profile_selections_lpt_matches_single_thread_order() {
    use crate::design::profile_select::{
        bind_extrude_profile_selections, ExtrudeBindInputs, SketchCurveSelectionResolution,
    };
    use crate::design::profiles::{PlanarProfileRef, ProfileRef};
    use crate::design::sketches::SketchFrame;
    use crate::records::feature::scope::DesignParameterScope;

    crate::test_support::with_decode_context(|ctx| {
        let mut sketches = Vec::new();
        let mut entities = Vec::new();
        let mut curves = Vec::new();
        let mut scopes = Vec::new();
        let mut extrusions = Vec::new();

        // Varying entity counts per sketch force LPT reordering relative to input order,
        // plus two intentionally unresolved items to assert deterministic loss commit order.
        for sketch_idx in 0..8_u32 {
            let sketch_id = SketchId::mint(format!("f3d:model:sketch#lpt_{sketch_idx}")).unwrap();
            let mut profile_uses = Vec::new();
            let extra = if sketch_idx % 2 == 0 {
                usize::try_from(sketch_idx).unwrap_or(0) * 3
            } else {
                0
            };
            for k in 0..=extra {
                let e_id = SketchEntityId::mint(format!("f3d:sketch:entity#lpt_{sketch_idx}_{k}"))
                    .unwrap();
                entities.push(SketchEntity::new(
                    e_id.clone(),
                    sketch_id.clone(),
                    SketchGeometry::circle(
                        Point2::new(f64::from(u32::try_from(k).unwrap_or(0)) * 10.0, 0.0),
                        Length::new(1.5).unwrap(),
                    )
                    .unwrap(),
                ));
                if k == 0 {
                    profile_uses.push(SketchEntityUse {
                        entity: e_id,
                        reversed: false,
                    });
                }
            }
            sketches.push(Sketch {
                id: sketch_id,
                name: None,
                visible: None,
                frame: SketchFrame::new(
                    Point3::new(0.0, 0.0, f64::from(sketch_idx)),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
                origin: None,
                profiles: vec![profile_uses],
                native_ref: None,
            });
            let scope_idx = 10 + sketch_idx * 10;
            let op_idx = 200 + sketch_idx * 10;
            let region_idx = 300 + sketch_idx * 10;
            let missing_primary = if sketch_idx == 2 || sketch_idx == 5 {
                9999 + sketch_idx
            } else {
                100 + sketch_idx
            };
            if missing_primary < 9000 {
                curves.push(curve(20 + sketch_idx, u64::from(100 + sketch_idx), 0));
            }
            let operand: DesignSketchProfileOperand =
                cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
                    "scope_reference_ordinal": 0,
                    "record_index": op_idx,
                    "byte_offset": 10,
                    "class_tag": "301",
                    "asset_id": "01234567-89ab-cdef-0123-456789abcdef",
                    "asset_id_offset": 20,
                    "entity_id": "0_42",
                    "entity_suffix": 42,
                    "entity_reference_offset": 100,
                    "paired_class_tag": "259",
                    "paired_byte_offset": 200,
                    "region_selection": {
                        "record_index": region_idx,
                        "byte_offset": 300,
                        "class_tag": "302",
                        "region_count_offset": 336,
                        "regions": [{
                            "member_count_offset": 340,
                            "members": [{
                                "kind": 3,
                                "kind_offset": 0,
                                "curve_primary_id": missing_primary,
                                "curve_primary_id_offset": 4,
                                "incidence_words": [0, 0, 0, 0, 1, 1, 0, 0],
                                "incidence_words_offset": 8
                            }]
                        }],
                        "companion_class_tag": "260",
                        "companion_byte_offset": 700
                    }
                }))
                .unwrap();
            let mut scope = DesignParameterScope::empty(
                &format!("f3d:Design/BulkStream.dat:scope#{scope_idx}"),
                crate::records::feature::scope::DesignScopePayload::Extrude(Some(
                    crate::records::feature::scope::DesignExtrudeScope {
                        extrude_profile: Some(operand),
                        ..crate::records::feature::scope::DesignExtrudeScope::default()
                    },
                )),
                scope_idx,
            );
            scope
                .try_edit(|draft| {
                    draft.frame_length = 124;
                    draft.paired_byte_offset = 124;
                })
                .unwrap();
            scopes.push(scope);
        }
        for (sketch_idx, scope) in scopes.iter().enumerate() {
            extrusions.push(crate::test_support::extrusion::new_body(
                scope,
                ProfileRef::Planar(PlanarProfileRef::Sketch(
                    SketchId::mint(format!("f3d:model:sketch#lpt_{sketch_idx}")).unwrap(),
                )),
            ));
        }

        let work_batch = ProfileGeometryWork::new();
        let mut batch_extrusions = extrusions.clone();
        let batch_losses = bind_extrude_profile_selections(
            &mut batch_extrusions,
            &ExtrudeBindInputs {
                groups: &[],
                members: &[],
                sketches: &sketches,
                curve_resolution: &SketchCurveSelectionResolution {
                    groups: &[],
                    operands: &[],
                    profile_curves: &[],
                    placements: &[],
                    curve_identities: &curves,
                    sketches: &sketches,
                    sketch_entities: &entities,
                    spatial_sketches: &[],
                    spatial_sketch_entities: &[],
                },
                resolution: ExtrudeProfileResolution {
                    entities: &entities,
                    spatial_sketches: &[],
                    spatial_entities: &[],
                    histories: &[],
                    scope_histories: &HashMap::new(),
                    linear_tolerance: 1.0e-6,
                    angular_tolerance: 1.0e-9,
                    profile_work: &work_batch,
                    ctx,
                },
            },
        )
        .unwrap();

        let mut serial_losses = Vec::new();
        let mut serial_extrusions = extrusions;
        for ext in &mut serial_extrusions {
            let work_single = ProfileGeometryWork::new();
            let losses = bind_extrude_profile_selections(
                std::slice::from_mut(ext),
                &ExtrudeBindInputs {
                    groups: &[],
                    members: &[],
                    sketches: &sketches,
                    curve_resolution: &SketchCurveSelectionResolution {
                        groups: &[],
                        operands: &[],
                        profile_curves: &[],
                        placements: &[],
                        curve_identities: &curves,
                        sketches: &sketches,
                        sketch_entities: &entities,
                        spatial_sketches: &[],
                        spatial_sketch_entities: &[],
                    },
                    resolution: ExtrudeProfileResolution {
                        entities: &entities,
                        spatial_sketches: &[],
                        spatial_entities: &[],
                        histories: &[],
                        scope_histories: &HashMap::new(),
                        linear_tolerance: 1.0e-6,
                        angular_tolerance: 1.0e-9,
                        profile_work: &work_single,
                        ctx,
                    },
                },
            )
            .unwrap();
            serial_losses.extend(losses);
        }

        let batch_profiles: Vec<_> = batch_extrusions.into_iter().map(|e| e.profile).collect();
        let serial_profiles: Vec<_> = serial_extrusions.into_iter().map(|e| e.profile).collect();
        assert_eq!(batch_profiles, serial_profiles);
        assert_eq!(batch_losses, serial_losses);
    });
}
