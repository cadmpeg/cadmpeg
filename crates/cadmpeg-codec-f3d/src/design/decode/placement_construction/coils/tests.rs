// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::decode::operands::face_sources::indexed_operand_headers as index;
use crate::test_support::{indexed_header, lp_utf16};
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::identity::RecordedValue;

fn placed(bound: Option<(Bound, &DesignPlacementConstruction)>) -> DesignCoilPlacement {
    match bound {
        Some((Bound::Placement(placement), _)) => *placement,
        other => panic!("expected a placement with its selection, found {other:?}"),
    }
}

fn fixture() -> (
    Vec<u8>,
    DesignParameterScope,
    DesignRecordHeader,
    DesignPlacementConstruction,
) {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"333", 100);
    bytes.extend_from_slice(&[0; 10]);
    bytes.push(1);
    bytes.extend_from_slice(&103u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    lp_utf16(&mut bytes, "11111111-1111-4111-8111-111111111111");
    lp_utf16(&mut bytes, "22222222-2222-4222-8222-222222222222");
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    indexed_header(&mut bytes, *b"265", 100);
    indexed_header(&mut bytes, *b"301", 101);
    indexed_header(&mut bytes, *b"446", 102);
    indexed_header(&mut bytes, *b"429", 103);
    bytes.extend_from_slice(&[0; 18]);
    bytes.extend_from_slice(&1331u64.to_le_bytes());
    bytes.extend_from_slice(&183u64.to_le_bytes());
    indexed_header(&mut bytes, *b"311", 104);
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#1",
        DesignFeatureKind::CoilPrimitive,
        1,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.frame_length = 431;
            draft.paired_byte_offset = draft.byte_offset + 431;
            draft.reference_members =
                cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(vec![
                    100, 41, 300, 301, 302, 303, 304, 305,
                ]);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    let header = DesignRecordHeader {
        id: "f3d:Design/BulkStream.dat:design-record-header#0".into(),
        record_index: 100,
        byte_offset: 0,
        class_tag: "333".to_owned().try_into().unwrap(),
    };
    let placement = crate::test_support::placement_construction::grammar_placement(8, 0);
    (bytes, scope, header, placement)
}

#[test]
fn compact_coil_requires_unique_checked_local_carriers() {
    let (bytes, scope, header, placement) = fixture();
    let mut foreign = placement.clone();
    foreign.id = "f3d:Other/BulkStream.dat:design-placement-construction#0".into();
    let mut flipped = placement.clone();
    flipped.fields.z_flip.value = 1;
    let mut inferred = placement.clone();
    inferred.fields.inferred_z_axis.value = 1;
    let mut inferred_x = placement.clone();
    inferred_x.fields.inferred_x_axis.value = 1;
    let mut axis_flipped = placement.clone();
    axis_flipped.fields.axis_flipped.as_mut().unwrap().value = 1;
    let mut version = placement.clone();
    version.type_version = 7;
    let mut reflected = placement.clone();
    let mut matrix = reflected.fields.matrix.unwrap();
    let mut rows = matrix.value.rows();
    for row in &mut rows {
        row[0] = -row[0];
    }
    matrix.value = rows.try_into().unwrap();
    reflected.fields.matrix = Some(matrix);
    for placements in [
        vec![],
        vec![foreign],
        vec![flipped],
        vec![inferred],
        vec![inferred_x],
        vec![axis_flipped],
        vec![version],
        vec![reflected],
        vec![placement.clone(), placement.clone()],
    ] {
        assert!(resolved_placement(
            &bytes,
            &scope,
            &index(std::slice::from_ref(&header)),
            &placements
        )
        .is_none());
    }
    assert!(resolved_placement(
        &bytes,
        &scope,
        &index(&[header.clone(), header]),
        &[placement]
    )
    .is_none());
    let (bytes, scope, header, placement) = fixture();
    assert!(resolved_placement(
        &[],
        &scope,
        &index(std::slice::from_ref(&header)),
        std::slice::from_ref(&placement)
    )
    .is_none());
    let mut foreign = header.clone();
    foreign.id = "f3d:Other/BulkStream.dat:design-record-header#0".into();
    assert!(resolved_placement(&bytes, &scope, &index(&[foreign]), &[placement]).is_none());
}

fn version_twelve_placement() -> DesignPlacementConstruction {
    let mut placement = crate::test_support::placement_construction::grammar_placement(9, 0);
    placement.type_version = 12;
    placement
}

fn version_twelve(
    mut scope: DesignParameterScope,
    frame_length: u64,
    references: Vec<u32>,
) -> DesignParameterScope {
    let ten = references.len() == 10;
    scope
        .try_edit(|draft| {
            draft.frame_length = frame_length;
            draft.paired_byte_offset = draft.byte_offset + frame_length;
            draft.reference_members =
                cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(references);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    if ten {
        if let DesignScopePayloadMut::CoilPrimitive(slot) = scope.payload_mut() {
            slot.get_or_insert_with(Default::default).operation =
                Some(cadmpeg_f3d_native::records::identity::RecordedValue {
                    value:
                        cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation::Join,
                    offset: 26,
                });
        }
    }
    scope
}

#[test]
fn version_twelve_coils_bind_the_placement_after_their_support_selection() {
    let (bytes, scope, header, _) = fixture();
    let placement = version_twelve_placement();
    for (frame_length, references) in [
        (444, vec![100, 41, 300, 301, 302, 303, 304, 305]),
        (466, vec![100, 41, 300, 301, 302, 303, 304, 305, 306, 307]),
        (466, vec![300, 301, 100, 41, 302, 303, 304, 305, 306, 307]),
    ] {
        let scope = version_twelve(scope.clone(), frame_length, references);
        let resolved = placed(resolved_placement(
            &bytes,
            &scope,
            &index(std::slice::from_ref(&header)),
            std::slice::from_ref(&placement),
        ));
        assert_eq!(resolved.selection_record_index, 100);
        assert_eq!(resolved.transform_record_index, 41);
        assert_eq!(
            resolved.transform().rows(),
            crate::test_support::placement_construction::GRAMMAR_FRAME_ROWS
        );
    }
    let mut second = placement.clone();
    second.record_index = 101;
    let both = version_twelve(
        scope.clone(),
        466,
        vec![100, 41, 300, 101, 302, 303, 304, 305, 306, 307],
    );
    assert!(resolved_placement(
        &bytes,
        &both,
        &index(std::slice::from_ref(&header)),
        &[placement.clone(), second]
    )
    .is_none());
    let eight = crate::test_support::placement_construction::grammar_placement(8, 0);
    let scope = version_twelve(scope, 444, vec![100, 41, 300, 301, 302, 303, 304, 305]);
    assert!(resolved_placement(
        &bytes,
        &scope,
        &index(std::slice::from_ref(&header)),
        &[eight]
    )
    .is_none());
}

fn version_sixteen_placement() -> DesignPlacementConstruction {
    let mut placement = crate::test_support::placement_construction::grammar_placement(9, 0);
    placement.type_version = 16;
    placement
}

#[test]
fn a_long_coil_matrix_lies_in_the_frame_of_its_placement_construction() {
    let (_, scope, _, _) = fixture();
    let placement = version_sixteen_placement();
    let local = [
        [1.0, 0.0, 0.0, -1.5],
        [0.0, 1.0, 0.0, 2.5],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    for references in [
        vec![300, 301, 100, 41, 302, 303, 304, 305, 306, 307],
        vec![100, 41, 302, 303, 304, 305, 306, 307, 300, 301],
    ] {
        let mut long = version_twelve(scope.clone(), 578, references);
        if let DesignScopePayloadMut::CoilPrimitive(slot) = long.payload_mut() {
            slot.get_or_insert_with(Default::default).transform = Some(DesignCoilTransform {
                transform: local.try_into().unwrap(),
                transform_offset: 77,
            });
        }
        let support = crate::test_support::placement_construction::GRAMMAR_FRAME_ROWS;
        let expected: [[f64; 4]; 4] = std::array::from_fn(|row| {
            std::array::from_fn(|column| {
                (0..4)
                    .map(|inner| support[row][inner] * local[inner][column])
                    .sum()
            })
        });
        let mut placed_scope = long.clone();
        assert!(matches!(
            place_stored_matrix(&mut placed_scope, std::slice::from_ref(&placement)),
            LongSupport::Placed(_)
        ));
        assert_eq!(
            placed_scope.coil_transform().unwrap().transform.rows(),
            expected
        );
        let mut unplaced = long;
        assert!(matches!(
            place_stored_matrix(&mut unplaced, &[]),
            LongSupport::Refused
        ));
    }
}

fn version_four_placement() -> DesignPlacementConstruction {
    let mut placement = crate::test_support::placement_construction::grammar_placement(8, 0);
    placement.type_version = 4;
    placement
}

#[test]
fn a_matrix_beside_an_extent_word_needs_the_frame_of_its_support() {
    use cadmpeg_f3d_native::records::feature::coil::DesignCoilExtent;

    let (_, scope, _, _) = fixture();
    let placement = version_four_placement();
    let rows = crate::test_support::placement_construction::GRAMMAR_FRAME_ROWS;
    let read = |extent: MaybeRecordedValue<DesignCoilExtent>,
                placements: &[DesignPlacementConstruction]| {
        let mut scope = version_twelve(
            scope.clone(),
            1314,
            vec![100, 41, 300, 301, 302, 303, 304, 305],
        );
        if let DesignScopePayloadMut::CoilPrimitive(slot) = scope.payload_mut() {
            let coil = slot.get_or_insert_with(Default::default);
            coil.extent = Some(extent);
            coil.transform = Some(DesignCoilTransform {
                transform: SketchPlacementMatrix::IDENTITY,
                transform_offset: 241,
            });
        }
        let support = place_stored_matrix(&mut scope, placements);
        assert_eq!(
            matches!(support, LongSupport::Placed(_)),
            !placements.is_empty()
        );
        scope.coil_transform().map(|frame| frame.transform.rows())
    };
    let extent = DesignCoilExtent::RevolutionsPitch;
    let stored = MaybeRecordedValue::Located(RecordedValue {
        value: extent,
        offset: 30,
    });
    assert_eq!(read(stored, std::slice::from_ref(&placement)), Some(rows));
    assert_eq!(read(stored, &[]), None);
    assert_eq!(
        read(MaybeRecordedValue::Unlocated(extent), &[]),
        Some(SketchPlacementMatrix::IDENTITY.rows())
    );
}

#[test]
fn version_four_coils_bind_the_placement_after_their_support_selection() {
    let (bytes, scope, header, _) = fixture();
    let placement = version_four_placement();
    let rows = crate::test_support::placement_construction::GRAMMAR_FRAME_ROWS;
    let eight = vec![100, 41, 300, 301, 302, 303, 304, 305];
    let ten = vec![100, 41, 300, 301, 302, 303, 304, 305, 306, 307];
    for (frame_length, references) in [
        (426, eight.clone()),
        (427, eight.clone()),
        (437, eight.clone()),
        (1186, eight.clone()),
        (448, ten),
    ] {
        let scope = version_twelve(scope.clone(), frame_length, references);
        let read = |bytes: &[u8], placement: &DesignPlacementConstruction| {
            resolved_placement(
                bytes,
                &scope,
                &index(std::slice::from_ref(&header)),
                std::slice::from_ref(placement),
            )
            .map(|(bound, _)| bound)
        };
        let Some(Bound::Placement(resolved)) = read(&bytes, &placement) else {
            panic!("expected a placement with its selection")
        };
        assert_eq!(resolved.selection_record_index, 100);
        assert_eq!(resolved.transform_record_index, 41);
        assert_eq!(resolved.transform().rows(), rows);
        let Some(Bound::Frame(frame)) = read(&[], &placement) else {
            panic!("expected the frame alone")
        };
        assert_eq!(frame.transform.rows(), rows);
        let mut flipped = placement.clone();
        flipped.fields.z_flip.value = 1;
        assert!(read(&bytes, &flipped).is_none());
        let sixteen = version_sixteen_placement();
        assert!(read(&bytes, &sixteen).is_none());
    }
}

#[test]
fn a_version_four_coil_without_the_prefix_word_is_four_bytes_shorter() {
    let (bytes, scope, header, _) = fixture();
    let placement = version_four_placement();
    let eight = vec![100, 41, 300, 301, 302, 303, 304, 305];
    let ten = vec![100, 41, 300, 301, 302, 303, 304, 305, 306, 307];
    for (frame_length, references, operation) in [
        (422, eight.clone(), DesignExtrudeOperation::NewBody),
        (423, eight.clone(), DesignExtrudeOperation::NewBody),
        (433, eight.clone(), DesignExtrudeOperation::NewBody),
        (1182, eight, DesignExtrudeOperation::NewBody),
        (444, ten, DesignExtrudeOperation::Cut),
    ] {
        let read = |frame_length: u64, operation_at: Option<u64>| {
            let mut scope = version_twelve(scope.clone(), frame_length, references.clone());
            let start = scope.byte_offset();
            if let DesignScopePayloadMut::CoilPrimitive(slot) = scope.payload_mut() {
                slot.get_or_insert_with(Default::default).operation =
                    operation_at.map(|offset| RecordedValue {
                        value: operation,
                        offset: start + offset,
                    });
            }
            resolved_placement(
                &bytes,
                &scope,
                &index(std::slice::from_ref(&header)),
                std::slice::from_ref(&placement),
            )
            .map(|(bound, _)| match bound {
                Bound::Placement(placement) => placement.transform().rows(),
                Bound::Frame(frame) => frame.transform.rows(),
            })
        };
        let rows = crate::test_support::placement_construction::GRAMMAR_FRAME_ROWS;
        assert_eq!(read(frame_length, Some(22)), Some(rows));
        assert_eq!(read(frame_length, Some(26)), None);
        assert_eq!(read(frame_length, None), None);
        assert_eq!(read(frame_length + 4, Some(22)), None);
    }
}

fn bind_losses(
    stream: &[u8],
    scope: &mut DesignParameterScope,
    header: &DesignRecordHeader,
    placements: &[DesignPlacementConstruction],
) -> Vec<LossNote> {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    let archive =
        crate::test_support::body_map_fixture::f3d_with_breps_and_design(&[], stream, &[]);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, root) = DecodeContext::from_root_bytes(&archive, &arena, &policy).unwrap();
    let scan = crate::container::scan(&ctx, root).unwrap();
    bind(
        &scan,
        std::slice::from_mut(scope),
        std::slice::from_ref(header),
        placements,
    )
    .unwrap()
}

fn inferred(x: u8, z: u8) -> DesignPlacementConstruction {
    let mut placement = version_four_placement();
    placement.fields.inferred_x_axis.value = x;
    placement.fields.inferred_z_axis.value = z;
    placement
}

#[test]
fn a_version_four_frame_with_an_inferred_axis_places_the_coil_and_is_charged() {
    const DESIGN: &str = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";
    let (bytes, scope, header, _) = fixture();
    let mut scope = version_twelve(scope, 426, vec![100, 41, 300, 301, 302, 303, 304, 305]);
    scope.id = format!("{DESIGN}:design-parameter-scope#1");
    let mut header = header;
    header.id = format!("{DESIGN}:design-record-header#0");
    for (x, z, charged) in [(0, 0, false), (1, 0, true), (0, 1, true)] {
        let mut placement = inferred(x, z);
        placement.id = format!("{DESIGN}:design-placement-construction#0");
        let mut scope = scope.clone();
        let losses = bind_losses(
            &bytes,
            &mut scope,
            &header,
            std::slice::from_ref(&placement),
        );
        assert!(scope.coil_placement().is_some() || scope.coil_transform().is_some());
        let codes = losses.into_iter().map(|loss| loss.code).collect::<Vec<_>>();
        let code = F3dLossCode::CoilInferredAxisAssumed.kind();
        assert_eq!(
            codes,
            charged.then_some(code).into_iter().collect::<Vec<_>>()
        );
    }
}

#[test]
fn an_inferred_axis_is_charged_only_where_its_frame_places_the_coil() {
    let (bytes, scope, header, _) = fixture();
    let local = [
        [1.0, 0.0, 0.0, -1.5],
        [0.0, 1.0, 0.0, 2.5],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let mut flipped = inferred(1, 0);
    flipped.fields.z_flip.value = 1;
    let mut unknown_version = inferred(1, 0);
    unknown_version.type_version = 7;
    let mut second = inferred(1, 0);
    second.record_index = 101;
    let mut plain = version_four_placement();
    plain.record_index = 101;
    let used = vec![100, 41, 300, 301, 302, 303, 304, 305];
    let both = vec![100, 41, 300, 101, 302, 303, 304, 305];
    let elsewhere = vec![100, 300, 301, 302, 41, 303, 304, 305];
    let beside = vec![100, 101, 300, 301, 41, 303, 304, 305];
    let inferred_code = F3dLossCode::CoilInferredAxisAssumed.kind();
    let refused_code = F3dLossCode::CoilSupportRefusedAssumed.kind();
    for (references, placements, placed, expected_loss) in [
        (
            used.clone(),
            vec![inferred(1, 0)],
            true,
            Some(inferred_code),
        ),
        (
            used.clone(),
            vec![flipped],
            false,
            Some(refused_code.clone()),
        ),
        (
            used,
            vec![unknown_version],
            false,
            Some(refused_code.clone()),
        ),
        (
            both,
            vec![inferred(1, 0), second],
            false,
            Some(refused_code.clone()),
        ),
        (elsewhere, vec![inferred(1, 0)], false, Some(refused_code)),
        (beside, vec![inferred(1, 0), plain], true, None),
    ] {
        let label = format!("{references:?}");
        let mut scope = version_twelve(scope.clone(), 578, references);
        if let DesignScopePayloadMut::CoilPrimitive(slot) = scope.payload_mut() {
            slot.get_or_insert_with(Default::default).transform = Some(DesignCoilTransform {
                transform: local.try_into().unwrap(),
                transform_offset: 77,
            });
        }
        let losses = bind_losses(&bytes, &mut scope, &header, &placements);
        let rows = scope.coil_transform().unwrap().transform.rows();
        if placed {
            assert_ne!(rows, local, "{label}");
        } else {
            assert_eq!(rows, local, "{label}");
        }
        let codes = losses.into_iter().map(|loss| loss.code).collect::<Vec<_>>();
        assert_eq!(
            codes,
            expected_loss.into_iter().collect::<Vec<_>>(),
            "{label}"
        );
    }
}

#[test]
fn supported_long_frame_cancels_large_translations_without_overflow() {
    let (_, scope, _, _) = fixture();
    let mut scope = version_twelve(scope, 578, vec![100, 41, 300, 301, 302, 303, 304, 305]);
    let local = [
        [1.0, 0.0, 0.0, 1.3e308],
        [0.0, 1.0, 0.0, 1.3e308],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    if let DesignScopePayloadMut::CoilPrimitive(slot) = scope.payload_mut() {
        slot.get_or_insert_with(Default::default).transform = Some(DesignCoilTransform {
            transform: local.try_into().unwrap(),
            transform_offset: 77,
        });
    }
    let mut placement = version_four_placement();
    let support = [
        [0.6, 0.8, 0.0, -1.7e307],
        [-0.8, 0.6, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let mut matrix = placement.fields.matrix.unwrap();
    matrix.value = support.try_into().unwrap();
    placement.fields.matrix = Some(matrix);
    assert!(super::super::checked_solved_frame(&placement).is_some());
    assert!(matches!(
        place_stored_matrix(&mut scope, std::slice::from_ref(&placement)),
        LongSupport::Placed(_)
    ));
    let rows = scope.coil_transform().unwrap().transform.rows();
    assert!(
        (rows[0][3] - 1.65e308).abs() < 1.0e295,
        "got {}",
        rows[0][3]
    );
    assert!((rows[1][3] + 2.6e307).abs() < 1.0e294, "got {}", rows[1][3]);
}

#[test]
fn a_long_coil_in_a_reflected_support_frame_has_no_placement() {
    let (_, scope, _, _) = fixture();
    let placement = version_sixteen_placement();
    let references = vec![300, 301, 100, 41, 302, 303, 304, 305, 306, 307];
    let mut long = version_twelve(scope, 578, references);
    if let DesignScopePayloadMut::CoilPrimitive(slot) = long.payload_mut() {
        slot.get_or_insert_with(Default::default).transform = Some(DesignCoilTransform {
            transform: SketchPlacementMatrix::IDENTITY,
            transform_offset: 77,
        });
    }
    let mut placed_scope = long.clone();
    assert!(matches!(
        place_stored_matrix(&mut placed_scope, std::slice::from_ref(&placement)),
        LongSupport::Placed(_)
    ));
    let reflected = crate::test_support::placement_construction::reflected(placement);
    assert!(matches!(
        place_stored_matrix(&mut long, std::slice::from_ref(&reflected)),
        LongSupport::Refused
    ));
}

#[test]
fn a_coil_that_no_support_places_is_charged_as_unbound() {
    use cadmpeg_f3d_native::records::feature::coil::DesignCoilExtent;
    const DESIGN: &str = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";
    let (bytes, scope, mut header, _) = fixture();
    let mut scope = version_twelve(scope, 578, vec![100, 300, 301, 302, 41, 303, 304, 305]);
    scope.id = format!("{DESIGN}:design-parameter-scope#1");
    header.id = format!("{DESIGN}:design-record-header#0");
    if let DesignScopePayloadMut::CoilPrimitive(slot) = scope.payload_mut() {
        let coil = slot.get_or_insert_with(Default::default);
        coil.transform = Some(DesignCoilTransform {
            transform: SketchPlacementMatrix::IDENTITY,
            transform_offset: 77,
        });
        coil.extent = Some(MaybeRecordedValue::Located(RecordedValue {
            value: DesignCoilExtent::RevolutionsPitch,
            offset: 30,
        }));
    }
    let losses = bind_losses(&bytes, &mut scope, &header, &[]);
    assert!(scope.coil_transform().is_none());
    let unbound = F3dLossCode::CoilPlacementUnbound.kind();
    assert!(losses.iter().any(|loss| loss.code == unbound), "{losses:?}");
}
