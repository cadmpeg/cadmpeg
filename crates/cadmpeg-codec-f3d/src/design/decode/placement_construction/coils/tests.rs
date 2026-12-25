// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::test_support::{indexed_header, lp_utf16};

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
    let mut scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#1",
        DesignFeatureKind::CoilPrimitive,
        1,
    );
    scope
        .try_edit(|draft| {
            draft.frame_length = 431;
            draft.paired_byte_offset = draft.byte_offset + 431;
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(vec![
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
fn compact_coil_binds_registered_version_eight_frame() {
    let (bytes, scope, header, placement) = fixture();
    for identity in [false, true] {
        let mut placement = placement.clone();
        if identity {
            placement.fields.matrix = None;
            placement.fields.identity.as_mut().unwrap().value = true;
        }
        let resolved = placed(resolved_placement(
            &bytes,
            &scope,
            std::slice::from_ref(&header),
            &[placement],
        ));
        assert_eq!(resolved.explicit_transform.is_none(), identity);
        assert_eq!(resolved.selection_record_index, 100);
        assert_eq!(resolved.transform_record_index, 41);
        assert!(matches!(
            resolved.selection,
            DesignCoilSelection::Persistent {
                identity_record_index: 103,
                primary_identity: 1331,
                ..
            }
        ));
        assert_eq!(
            resolved.transform().rows(),
            if identity {
                crate::records::sketch_placement::SketchPlacementMatrix::IDENTITY.rows()
            } else {
                crate::test_support::placement_construction::GRAMMAR_FRAME_ROWS
            }
        );
    }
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
        assert!(
            resolved_placement(&bytes, &scope, std::slice::from_ref(&header), &placements)
                .is_none()
        );
    }
    assert!(resolved_placement(&bytes, &scope, &[header.clone(), header], &[placement]).is_none());
    let (bytes, scope, header, placement) = fixture();
    assert!(resolved_placement(
        &[],
        &scope,
        std::slice::from_ref(&header),
        std::slice::from_ref(&placement)
    )
    .is_none());
    let mut foreign = header.clone();
    foreign.id = "f3d:Other/BulkStream.dat:design-record-header#0".into();
    assert!(resolved_placement(&bytes, &scope, &[foreign], &[placement]).is_none());
}

#[test]
fn short_compact_coil_binds_version_nine_at_its_ordered_references() {
    let (bytes, mut scope, header, _) = fixture();
    scope
        .try_edit(|draft| {
            draft.frame_length = 454;
            draft.paired_byte_offset = 454;
            draft.reference_count_offset = 228;
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(vec![
                300, 301, 100, 41, 302, 303, 304, 305, 306, 307,
            ]);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    if let DesignScopePayloadMut::CoilPrimitive(slot) = scope.payload_mut() {
        slot.get_or_insert_with(Default::default).operation =
            Some(crate::records::identity::RecordedValue {
                value: crate::records::feature::extrude::DesignExtrudeOperation::Cut,
                offset: 26,
            });
    }
    let placement = crate::test_support::placement_construction::grammar_placement(9, 0);
    let resolved = placed(resolved_placement(
        &bytes,
        &scope,
        std::slice::from_ref(&header),
        std::slice::from_ref(&placement),
    ));
    assert_eq!(resolved.selection_record_index, 100);
    assert_eq!(resolved.transform_record_index, 41);
    assert_eq!(
        resolved.transform().rows(),
        crate::test_support::placement_construction::GRAMMAR_FRAME_ROWS
    );
    let mut wrong_version = placement.clone();
    wrong_version.type_version = 8;
    let mut foreign = placement.clone();
    foreign.id = "f3d:Other/BulkStream.dat:design-placement-construction#0".into();
    let mut inferred = placement.clone();
    inferred.fields.inferred_x_axis.value = 1;
    for placements in [
        vec![],
        vec![wrong_version],
        vec![foreign],
        vec![inferred],
        vec![placement.clone(), placement.clone()],
    ] {
        assert!(
            resolved_placement(&bytes, &scope, std::slice::from_ref(&header), &placements)
                .is_none()
        );
    }
    for end in 0..bytes.len() {
        if end < 232 {
            assert!(resolved_placement(
                &bytes[..end],
                &scope,
                std::slice::from_ref(&header),
                std::slice::from_ref(&placement)
            )
            .is_none());
        }
    }
    assert!(resolved_placement(&bytes, &scope, &[header.clone(), header], &[placement]).is_none());
}

fn version_twelve_placement() -> DesignPlacementConstruction {
    let mut placement = crate::test_support::placement_construction::grammar_placement(9, 0);
    placement.type_version = 12;
    placement
}

/// `scope` reshaped to a version-12 form of `frame_length` bytes with
/// `references`.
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
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(references);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    if ten {
        if let DesignScopePayloadMut::CoilPrimitive(slot) = scope.payload_mut() {
            slot.get_or_insert_with(Default::default).operation =
                Some(crate::records::identity::RecordedValue {
                    value: crate::records::feature::extrude::DesignExtrudeOperation::Join,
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
            std::slice::from_ref(&header),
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
        std::slice::from_ref(&header),
        &[placement.clone(), second]
    )
    .is_none());
    let eight = crate::test_support::placement_construction::grammar_placement(8, 0);
    let scope = version_twelve(scope, 444, vec![100, 41, 300, 301, 302, 303, 304, 305]);
    assert!(resolved_placement(&bytes, &scope, std::slice::from_ref(&header), &[eight]).is_none());
}

#[test]
fn a_version_twelve_coil_without_a_persistent_selection_binds_its_frame_alone() {
    let (_, scope, header, _) = fixture();
    let placement = version_twelve_placement();
    let scope = version_twelve(scope, 444, vec![100, 41, 300, 301, 302, 303, 304, 305]);
    let Some((Bound::Frame(frame), _)) = resolved_placement(
        &[],
        &scope,
        std::slice::from_ref(&header),
        std::slice::from_ref(&placement),
    ) else {
        panic!("expected the frame alone")
    };
    assert_eq!(
        frame.transform.rows(),
        crate::test_support::placement_construction::GRAMMAR_FRAME_ROWS
    );
}

fn version_sixteen_placement() -> DesignPlacementConstruction {
    let mut placement = crate::test_support::placement_construction::grammar_placement(9, 0);
    placement.type_version = 16;
    placement
}

#[test]
fn version_sixteen_coils_bind_the_placement_after_their_leading_support_selection() {
    let (bytes, scope, header, _) = fixture();
    let placement = version_sixteen_placement();
    let compact = version_twelve(
        scope.clone(),
        432,
        vec![100, 41, 300, 301, 302, 303, 304, 305],
    );
    let mut short = scope;
    short
        .try_edit(|draft| {
            draft.frame_length = 454;
            draft.paired_byte_offset = 454;
            draft.reference_count_offset = 228;
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(vec![
                100, 41, 300, 301, 302, 303, 304, 305, 306, 307,
            ]);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    if let DesignScopePayloadMut::CoilPrimitive(slot) = short.payload_mut() {
        slot.get_or_insert_with(Default::default).operation =
            Some(crate::records::identity::RecordedValue {
                value: crate::records::feature::extrude::DesignExtrudeOperation::Join,
                offset: 26,
            });
    }
    for scope in [&compact, &short] {
        let resolved = placed(resolved_placement(
            &bytes,
            scope,
            std::slice::from_ref(&header),
            std::slice::from_ref(&placement),
        ));
        assert_eq!(resolved.selection_record_index, 100);
        assert_eq!(resolved.transform_record_index, 41);
        assert_eq!(
            resolved.transform().rows(),
            crate::test_support::placement_construction::GRAMMAR_FRAME_ROWS
        );
        let Some((Bound::Frame(frame), _)) = resolved_placement(
            &[],
            scope,
            std::slice::from_ref(&header),
            std::slice::from_ref(&placement),
        ) else {
            panic!("expected the frame alone")
        };
        assert_eq!(
            frame.transform.rows(),
            crate::test_support::placement_construction::GRAMMAR_FRAME_ROWS
        );
        let nine = crate::test_support::placement_construction::grammar_placement(9, 0);
        assert!(
            resolved_placement(&bytes, scope, std::slice::from_ref(&header), &[nine]).is_none()
        );
    }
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
        let (placed, _) = supported_long_frame(&long, std::slice::from_ref(&placement))
            .expect("the composed frame");
        assert_eq!(placed.rows(), expected);
        assert!(supported_long_frame(&long, &[]).is_none());
    }
}

fn version_four_placement() -> DesignPlacementConstruction {
    let mut placement = crate::test_support::placement_construction::grammar_placement(8, 0);
    placement.type_version = 4;
    placement
}

#[test]
fn a_matrix_beside_an_extent_word_needs_the_frame_of_its_support() {
    use crate::records::feature::coil::DesignCoilExtent;
    use crate::records::identity::RecordedValue;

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
        assert_eq!(support.is_some(), !placements.is_empty());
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
    for (frame_length, references) in [(426, eight.clone()), (1186, eight.clone()), (448, ten)] {
        let scope = version_twelve(scope.clone(), frame_length, references);
        let read = |bytes: &[u8], placement: &DesignPlacementConstruction| {
            resolved_placement(
                bytes,
                &scope,
                std::slice::from_ref(&header),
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

/// The losses of [`bind`] for `scope` in a design whose stream holds `stream`.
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

/// [`version_four_placement`] with the given inferred-axis bytes.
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

/// A Coil that keeps its own matrix takes no frame of the placements that its
/// references list.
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
    let mut second = inferred(1, 0);
    second.record_index = 101;
    let mut plain = version_four_placement();
    plain.record_index = 101;
    let used = vec![100, 41, 300, 301, 302, 303, 304, 305];
    let both = vec![100, 41, 300, 101, 302, 303, 304, 305];
    let elsewhere = vec![100, 300, 301, 302, 41, 303, 304, 305];
    // The frame of the placement at ordinal 1 is used beside a listed one.
    let beside = vec![100, 101, 300, 301, 41, 303, 304, 305];
    for (references, placements, placed, charged) in [
        (used.clone(), vec![inferred(1, 0)], true, true),
        (used, vec![flipped], false, false),
        (both, vec![inferred(1, 0), second], false, false),
        (elsewhere, vec![inferred(1, 0)], false, false),
        (beside, vec![inferred(1, 0), plain], true, false),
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
        let code = F3dLossCode::CoilInferredAxisAssumed.kind();
        assert_eq!(
            codes,
            charged.then_some(code).into_iter().collect::<Vec<_>>(),
            "{label}"
        );
    }
}
