// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;

#[test]
fn work_plane_validator_checks_solved_matrix_and_source_offset_for_each_form() {
    use crate::design::decode::placement_construction::work_planes::bind;
    use crate::test_support::work_plane::{placements, scope};
    crate::test_support::with_decode_context(|service_ctx| {
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        for placement in placements()
            .into_iter()
            .chain(crate::test_support::placement_construction::modern_placements())
        {
            let mut scope = scope(&placement);
            let native = crate::native::F3dNative {
                design_placement_constructions: vec![placement],
                ..Default::default()
            };
            assert!(bind(
                std::slice::from_mut(&mut scope),
                &native.design_placement_constructions
            )
            .is_empty());
            let scope = json::from_value::<crate::records::feature::scope::DesignParameterScope>(
                json::to_value(scope).unwrap(),
            )
            .unwrap();
            let ctx = super::super::Ctx::new(&ir, &native, service_ctx);
            assert!(super::super::work_geometry::valid_work_plane_construction(
                &ctx,
                &scope,
                "f3d:Design/BulkStream.dat"
            ));
            let mut bad_offset = scope.clone();
            bad_offset
                .work_plane_frame_mut()
                .unwrap()
                .work_plane_transform_offset += 1;
            assert!(!super::super::work_geometry::valid_work_plane_construction(
                &ctx,
                &bad_offset,
                "f3d:Design/BulkStream.dat"
            ));
            let mut bad_matrix = scope;
            let frame = bad_matrix.work_plane_frame_mut().unwrap();
            let mut rows = frame.work_plane_transform.rows();
            rows[1][3] += 7.0;
            frame.work_plane_transform = rows.try_into().unwrap();
            assert!(!super::super::work_geometry::valid_work_plane_construction(
                &ctx,
                &bad_matrix,
                "f3d:Design/BulkStream.dat"
            ));
        }
    });
}

#[test]
fn work_plane_validator_refuses_a_frame_whose_typed_placement_does_not_bind() {
    use crate::design::decode::placement_construction::work_planes::bind;
    use crate::test_support::work_plane::{placements, scope};
    crate::test_support::with_decode_context(|service_ctx| {
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let placement = placements().remove(0);
        let mut scope = scope(&placement);
        assert!(bind(
            std::slice::from_mut(&mut scope),
            std::slice::from_ref(&placement)
        )
        .is_empty());
        assert!(scope.work_plane_frame().is_some());
        let mut unbound = placement;
        unbound.fields.z_flip.value = 1;
        let native = crate::native::F3dNative {
            design_placement_constructions: vec![unbound],
            ..Default::default()
        };
        let ctx = super::super::Ctx::new(&ir, &native, service_ctx);
        assert!(!super::super::work_geometry::valid_work_plane_construction(
            &ctx,
            &scope,
            "f3d:Design/BulkStream.dat"
        ));
    });
}

#[test]
fn work_plane_validator_rejects_modern_controls_that_do_not_bind_the_retained_frame() {
    use crate::design::decode::placement_construction::work_planes::bind;
    crate::test_support::with_decode_context(|service_ctx| {
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        for placement in crate::test_support::placement_construction::modern_placements()
            .into_iter()
            .filter(|placement| placement.type_version == 16)
        {
            let mut scope = crate::test_support::work_plane::scope(&placement);
            assert!(bind(
                std::slice::from_mut(&mut scope),
                std::slice::from_ref(&placement)
            )
            .is_empty());
            for slot in 0..4 {
                let mut unbound = placement.clone();
                match slot {
                    0 => unbound.fields.periodic_face_mode.as_mut().unwrap().value = 1,
                    1 => unbound.fields.use_u_direction.as_mut().unwrap().value = 2,
                    2 => unbound.fields.z_flip.value = 1,
                    3 => unbound.fields.axis_flipped.as_mut().unwrap().value = 1,
                    _ => unreachable!(),
                }
                let native = crate::native::F3dNative {
                    design_placement_constructions: vec![unbound],
                    ..Default::default()
                };
                let ctx = super::super::Ctx::new(&ir, &native, service_ctx);
                assert!(!super::super::work_geometry::valid_work_plane_construction(
                    &ctx,
                    &scope,
                    "f3d:Design/BulkStream.dat"
                ));
            }
        }
    });
}

#[test]
fn work_plane_validator_admits_input_selections_only_on_an_angle_placement() {
    use crate::design::decode::placement_construction::work_planes::{bind, ANGLE_REF_TYPE};
    use crate::records::decal::DesignRecordHeader;
    use crate::records::entity_header::{BaseTypeGuid, SegmentType, SegmentTypeData};
    use crate::records::feature::path_features::pipe::{PERSISTENT_GUID, SELECTION_BASE};
    use crate::records::feature::scope::{DesignParameterScope, DesignWorkPlaneInputSelection};
    use crate::test_support::work_plane::{placements, scope_referencing};

    const STREAM: &str = "f3d:Design/BulkStream.dat";
    const IDENTITY: &str = "90055C05-546C-4EE7-B3C9-3DD922AD0C9C";
    const FIRST: u32 = 410;
    const SECOND: u32 = 415;
    let selection =
        |record_index: u32, primary_identity_offset: u64| DesignWorkPlaneInputSelection {
            record_index,
            primary_identity: u64::from(record_index) + 90,
            primary_identity_offset,
        };
    let header = |record_index: u32, byte_offset: u64| DesignRecordHeader {
        id: format!("{STREAM}:design-record-header#{record_index}"),
        record_index,
        class_tag: "397".to_owned().try_into().unwrap(),
        byte_offset,
    };
    let design_type = |offset: u64, guid: &str, version: u32, entities: Vec<u64>| {
        SegmentType::try_new(
            format!("f3d:Design/MetaStream.dat:design-type#{offset}"),
            SegmentTypeData {
                byte_offset: offset,
                type_guid: guid.to_owned().try_into().unwrap(),
                type_guid_offset: 0,
                base_type_guid: BaseTypeGuid::Guid {
                    value: SELECTION_BASE.to_owned().try_into().unwrap(),
                    offset: 0,
                },
                version,
                version_offset: 0,
                module: "Fusion".into(),
                entities: crate::records::identity::ReferenceRun::unlocated(entities),
            },
        )
        .unwrap()
    };
    let registered = vec![
        design_type(
            0,
            PERSISTENT_GUID,
            1,
            vec![u64::from(FIRST), u64::from(SECOND)],
        ),
        design_type(
            100,
            IDENTITY,
            0,
            vec![u64::from(FIRST + 3), u64::from(SECOND + 3)],
        ),
    ];
    crate::test_support::with_decode_context(|service_ctx| {
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        for ref_type in [ANGLE_REF_TYPE, 2] {
            let mut placement = placements().remove(0);
            placement.fields.ref_type.value = ref_type;
            let mut scope = scope_referencing(&[
                408,
                placement.record_index,
                u64::from(FIRST),
                u64::from(SECOND),
                427,
            ]);
            assert!(bind(
                std::slice::from_mut(&mut scope),
                std::slice::from_ref(&placement)
            )
            .is_empty());
            let headers = vec![
                header(FIRST, 100),
                header(FIRST + 3, 110),
                header(FIRST + 4, 139),
                header(SECOND, 200),
            ];
            let typed = crate::native::F3dNative {
                design_placement_constructions: vec![placement.clone()],
                design_record_headers: headers.clone(),
                design_types: registered.clone(),
                ..Default::default()
            };
            let untyped = crate::native::F3dNative {
                design_record_headers: headers.clone(),
                design_types: registered.clone(),
                ..Default::default()
            };
            let unregistered = crate::native::F3dNative {
                design_placement_constructions: vec![placement.clone()],
                design_record_headers: headers.clone(),
                design_types: vec![registered[0].clone()],
                ..Default::default()
            };
            let twice = crate::native::F3dNative {
                design_placement_constructions: vec![placement],
                design_record_headers: headers,
                design_types: vec![
                    registered[0].clone(),
                    registered[1].clone(),
                    design_type(200, IDENTITY, 0, vec![u64::from(FIRST + 3)]),
                ],
                ..Default::default()
            };
            let with = |selections: Option<Vec<DesignWorkPlaneInputSelection>>| {
                let mut scope: DesignParameterScope = scope.clone();
                scope.work_plane_frame_mut().unwrap().input_selections = selections;
                scope
            };
            let valid = |native: &crate::native::F3dNative, scope: &DesignParameterScope| {
                let ctx = super::super::Ctx::new(&ir, native, service_ctx);
                super::super::work_geometry::valid_work_plane_construction(&ctx, scope, STREAM)
            };
            let read = vec![selection(FIRST, 131), selection(SECOND, 230)];
            assert!(valid(&typed, &with(None)));
            assert!(valid(&untyped, &with(None)));
            assert!(!valid(&untyped, &with(Some(read.clone()))));
            assert_eq!(
                valid(&typed, &with(Some(read.clone()))),
                ref_type == ANGLE_REF_TYPE,
                "refType {ref_type}"
            );
            if ref_type != ANGLE_REF_TYPE {
                continue;
            }
            assert!(!valid(&unregistered, &with(Some(read.clone()))));
            assert!(!valid(&twice, &with(Some(read))));
            for refused in [
                Vec::new(),
                vec![selection(FIRST, 131), selection(FIRST, 131)],
                vec![selection(SECOND, 230), selection(FIRST, 131)],
                vec![selection(FIRST, 90)],
                vec![selection(FIRST, 105)],
                vec![selection(FIRST, 130)],
                vec![selection(FIRST, u64::MAX)],
                vec![selection(SECOND, 90)],
                vec![selection(FIRST, 131), selection(427, 530)],
                vec![selection(FIRST, 131), selection(999, 1030)],
            ] {
                assert!(!valid(&typed, &with(Some(refused.clone()))), "{refused:?}");
            }
        }
    });
}
