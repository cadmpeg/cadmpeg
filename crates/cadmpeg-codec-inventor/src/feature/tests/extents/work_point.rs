// SPDX-License-Identifier: Apache-2.0
//! Work-point extrusion targets.

use super::*;

#[test]
fn work_point_plane_follows_the_placed_profile_and_reversed_travel() {
    for reverse in [false, true] {
        let z = if reverse { -2.0 } else { 3.0 };
        let feature = placed_extent_extrusion(
            7,
            false,
            &[(25, 24), (3, 20)],
            vec![
                work_point(24, [4.0, 5.0, z]),
                test_property(
                    20,
                    PmDcFeaturePropertyKind::Boolean {
                        name: String::new(),
                        name_value: 0,
                        value: reverse,
                    },
                ),
            ],
            [
                [0.0, -1.0, 0.0, 1.0],
                [1.0, 0.0, 0.0, 2.0],
                [0.0, 0.0, 1.0, 1.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
            |_| {},
            |source, label, index, projected| {
                let definition = projected.expect("projected");
                let (extent, _) = extrude_definition(definition);
                let Extent::One(side) = extent else {
                    panic!("extrusion")
                };
                let Termination::ToPlane(target) = &side.termination else {
                    panic!("plane")
                };
                let plane = &target.plane;
                let native = &target.native;
                assert_eq!(plane.origin.get(), Point3::new(40.0, 50.0, z * 10.0));
                assert_eq!(
                    *plane.normal.as_raw(),
                    Vector3::new(0.0, 0.0, if reverse { -1.0 } else { 1.0 })
                );
                assert_eq!(*plane.u_axis.as_raw(), Vector3::new(0.0, 1.0, 0.0));
                assert_eq!(native.as_str(), work_point(24, [4.0, 5.0, z]).id().as_str());
                assert!(operands_state(index, source, label, definition));
            },
        );
        assert!(feature.is_some());
    }
}

#[test]
fn work_point_refuses_changed_operands() {
    for slot in [2, 11, 13, 18, 25] {
        configured_extent_extrusion(
            7,
            false,
            &POINT_SLOTS,
            vec![work_point(24, [0.0, 0.0, 2.5])],
            |_| {},
            |source, label, index, projected| {
                let mut source = source.clone();
                let mut slots = source.properties.references().to_vec();
                slots[slot] = reference(if slot == 2 { 62 } else { 40 });
                let mut payload = (*source).clone();
                payload.properties = PmDcReferenceList::new(
                    2,
                    Some(crate::pmdc::PmDcListMetadata::U32([30, 0])),
                    slots,
                )
                .expect("slots");
                source = Located::new(
                    payload,
                    source.identity.type_id.clone(),
                    source.identity.segment_token.clone(),
                    source.identity.record_ordinal,
                );
                assert!(!operands_state(
                    index,
                    &source,
                    label,
                    projected.expect("projected")
                ));
            },
        );
    }
}

#[test]
fn work_point_extent_accept_each_value_count() {
    for version in [19, 21, 22, 23, 25, 29] {
        let record = work_point_with(
            24,
            0,
            if version > 21 {
                vec![0, 0, 0]
            } else {
                vec![0, 0]
            },
            [0.0, 0.0, 2.5],
            [&[], &[]],
        );
        let mut payload = (*record).clone();
        payload.save_version_major = version;
        let point = Located::new(payload, record.identity.type_id.clone(), segment(), 24);
        let feature = extent_extrusion(7, false, &POINT_SLOTS, vec![point]).expect("point extent");
        let Extent::One(side) = extrude_definition(&feature).0 else {
            panic!("one-sided");
        };
        assert_to_plane(
            &side.termination,
            [0.0, 0.0, 25.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            &work_point(24, [0.0, 0.0, 2.5]).id(),
        );
    }
    for values in [vec![1, 0], vec![], vec![0], vec![0, 0, 0]] {
        assert!(point_extrusion(
            work_point_with(24, 0, values, [0.0, 0.0, 2.5], [&[], &[]]),
            &[]
        )
        .is_none());
    }
}

#[test]
fn work_point_checks_direction_controls() {
    configured_extent_extrusion(
        7,
        false,
        &POINT_SLOTS,
        vec![work_point(24, [0.0, 0.0, 2.5])],
        |_| {},
        |source, label, index, projected| {
            assert!(projected.is_some());
            for (flags, parameter, extension) in [(1, 0.0, None), (0, 1.0, None), (0, 0.0, Some(1))]
            {
                let record = index.directions[&("generated", 60)].expect("direction");
                let mut payload = (**record).clone();
                payload.entity_flags = flags;
                payload.parameter = cadmpeg_ir::scalar::FiniteReal::new(parameter).expect("finite");
                payload.extension = extension;
                let direction =
                    Located::new(payload, record.identity.type_id.clone(), segment(), 60);
                let mut changed = crate::feature::ProjectionIndex {
                    properties: index.properties.clone(),
                    sketches: index.sketches.clone(),
                    transforms: index.transforms.clone(),
                    directions: index.directions.clone(),
                    ..crate::feature::ProjectionIndex::default()
                };
                changed
                    .directions
                    .insert(("generated", 60), Some(&direction));
                assert!(crate::feature::extrusion::work_point_plane(
                    source,
                    label,
                    &changed,
                    &cadmpeg_ir::units::UnitVector3::Z_AXIS
                )
                .is_none());
            }
        },
    );
}

#[test]
fn work_point_extent_pins_direction_controls_and_oblique_travel() {
    for ordinal in [63, 64, 65, 67] {
        assert!(point_extrusion(work_point(24, [0.0, 0.0, 2.5]), &[(2, ordinal)]).is_none());
    }
    assert!(point_extrusion(work_point(24, [0.0, 0.0, 2.5]), &[(2, 66)]).is_some());
}

#[test]
fn work_point_extent_require_type_two_lists() {
    for list in 0..2 {
        let record = work_point(24, [0.0, 0.0, 2.5]);
        let mut payload = (*record).clone();
        let PmDcFeaturePropertyKind::WorkPoint { references, .. } = &mut payload.kind else {
            panic!("point");
        };
        references[list] = PmDcReferenceList::new(8, None, Vec::new()).expect("empty list");
        let point = Located::new(payload, record.identity.type_id.clone(), segment(), 24);
        assert!(point_extrusion(point, &[]).is_none());
    }
}

#[test]
fn work_point_extent_keep_the_opposite_side() {
    let feature = extent_extrusion(
        7,
        false,
        &[(25, 24), (27, 72), (28, 71), (29, 22)],
        vec![
            work_point(24, [0.0, 0.0, 2.5]),
            enum_property(22, PmDcFeatureEnumFamily::Extent, 1),
        ],
    )
    .expect("two-sided point extent");
    let Extent::Two { first, second } = extrude_definition(&feature).0 else {
        panic!("two-sided");
    };
    assert_to_plane(
        &first.termination,
        [0.0, 0.0, 25.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        &work_point(24, [0.0, 0.0, 2.5]).id(),
    );
    assert!(matches!(second.termination, Termination::Blind(length) if length.get() == 3.0));
}

#[test]
fn work_point_extent_keep_a_native_profile_selection() {
    configured_extent_extrusion(
        7,
        false,
        &POINT_SLOTS,
        vec![work_point(24, [0.0, 0.0, 2.5])],
        |index| index.sketch_ids.clear(),
        assert_native_profile,
    )
    .expect("native profile point extent");
}

#[test]
fn work_point_extent_require_the_work_point_record_type() {
    let mut point = work_point(24, [0.0, 0.0, 2.5]);
    point.identity.type_id =
        crate::record_identity::RecordTypeId::from_bytes(crate::feature::BOOLEAN_TYPE);
    assert!(point_extrusion(point, &[]).is_none());
}

#[test]
fn work_point_extent_refuse_an_indeterminate_travel_distance() {
    assert!(placed_extent_extrusion(
        7,
        false,
        &POINT_SLOTS,
        vec![work_point(24, [1.0e307, 0.0, -1.0])],
        [
            [1.0, 0.0, 0.0, -1.0e307],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
        |_| {},
        |_, _, _, projected| assert!(projected.is_none()),
    )
    .is_none());
}

#[test]
fn parses_work_point_across_header_and_value_count_forms() {
    let point = [0.5, -0.25, 1.75];
    let empty_list = [2u8, 0, 0, 0x30, 0, 0, 0, 0];
    for (version, stamps, extended) in [
        (19, &[][..], false),
        (21, &[][..], false),
        (22, &[][..], true),
        (23, &[-1][..], true),
        (25, &[-1, -1][..], true),
        (29, &[-1, -1][..], true),
    ] {
        let mut record = crate::test_support::test_fixtures::content_at(13, version, stamps);
        record.extend_from_slice(&0u32.to_le_bytes());
        record.extend_from_slice(&[0; 8]);
        if extended {
            record.extend_from_slice(&0u32.to_le_bytes());
        }
        push_f64s(&mut record, &point);
        record.extend_from_slice(&empty_list);
        record.extend_from_slice(&empty_list);
        let header_len = crate::test_support::test_fixtures::content_at(13, version, stamps).len();
        let parsed = parse(&record, |ctx, source| {
            crate::feature::parse_work_point(ctx, source, version).expect("work point")
        });
        let PmDcFeaturePropertyKind::WorkPoint {
            entity_flags,
            values,
            origin,
            references,
        } = parsed.kind
        else {
            panic!("work point kind");
        };
        assert_eq!(entity_flags, 0);
        assert_eq!(values.len(), if extended { 3 } else { 2 });
        assert_eq!(origin.map(cadmpeg_ir::scalar::FiniteReal::get), point);
        assert!(references.iter().all(|list| list.references().is_empty()));
        assert_eq!(
            record.len() - header_len,
            crate::layout::pm_dc_work_point_fields::LEN
                + if extended { 4 } else { 0 }
                + 2 * empty_list.len()
        );

        // A list that holds one reference parses and keeps it; the extrusion
        // target refuses it.
        let list = [
            2u8, 0, 0, 0x30, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 5, 0, 0, 0x80,
        ];
        let mut listed = record[..record.len() - 2 * empty_list.len()].to_vec();
        listed.extend_from_slice(&list);
        listed.extend_from_slice(&empty_list);
        let parsed = parse(&listed, |ctx, source| {
            crate::feature::parse_work_point(ctx, source, version).expect("work point with a list")
        });
        let PmDcFeaturePropertyKind::WorkPoint { references, .. } = parsed.kind else {
            panic!("work point kind");
        };
        assert_eq!(references[0].references().len(), 1);
        assert_eq!(references[0].references()[0].index(), 5);
        assert!(references[0].references()[0].qualified());
        assert!(references[1].references().is_empty());

        // A byte more or fewer is not a work point.
        for variant in [
            record[..record.len() - 1].to_vec(),
            [record.clone(), vec![0]].concat(),
        ] {
            assert!(parse(&variant, |ctx, source| {
                crate::feature::parse_work_point(ctx, source, version)
            })
            .is_err());
        }
    }
}
