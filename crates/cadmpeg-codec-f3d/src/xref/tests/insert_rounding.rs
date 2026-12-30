// SPDX-License-Identifier: Apache-2.0
//! Insertions whose carrier stores the scope placement with another rounding.

use super::super::{
    component_insert_reference, occurrence_transforms_with_precedence, OccurrencePlacement,
};
use crate::test_support::component_insert_frames::{
    compact_carrier, fixture, tail_form, typed_fixture, ROLE, SHIFTED_MATRIX, TRANSFORM,
};
use crate::test_support::native_fixture::f3d_native;
use cadmpeg_ir::codec::{Codec, DecodeOptions};

fn nudged() -> [[f64; 4]; 4] {
    let mut matrix = TRANSFORM;
    matrix[0][3] = matrix[0][3].next_up();
    matrix
}

#[test]
fn an_insertion_joins_the_reference_whose_matrix_differs_in_its_last_bit() {
    for matrix in [TRANSFORM, nudged()] {
        let carrier = compact_carrier(2, matrix);
        let carrier_length = carrier.len();
        let (untyped, untyped_scope, _) = fixture(&carrier, 57, SHIFTED_MATRIX);
        let (typed, typed_scope) = typed_fixture(true, true, Some(matrix), 30);
        let typed_carrier_length =
            crate::test_support::repeated_target_placement::repeated_target_occurrence_record(
                ROLE,
                10,
                6,
                Some(matrix),
            )
            .len();
        for (bytes, scope, carrier_length) in [
            (untyped, untyped_scope, carrier_length),
            (typed, typed_scope, typed_carrier_length),
        ] {
            let (construction, _) = tail_form(&bytes, &scope).expect("tail form");
            let document = super::document_with_placement(ROLE, bytes[..carrier_length].to_vec());
            let decoded = crate::F3dCodec
                .decode(
                    &mut std::io::Cursor::new(document),
                    &DecodeOptions::default(),
                )
                .unwrap();
            let references = f3d_native(decoded.ir()).xref_references;
            let stream = &references[0].placement_source.as_ref().unwrap().stream;
            assert!(
                component_insert_reference(&references, stream, &construction)
                    .unique()
                    .is_some()
            );
        }
    }
}

#[test]
fn a_placement_that_differs_in_its_last_bit_keeps_the_direct_transform_once() {
    let placement = OccurrencePlacement {
        frame_bytes: Vec::new(),
        occurrence_guid: None,
        carrier_record_index: 10,
        owner: None,
        link_names: vec![ROLE.to_owned()],
        transform: Some(nudged()),
    };
    let direct = vec![(10, TRANSFORM)];
    let (selected, repeated) = occurrence_transforms_with_precedence(direct, &[placement], ROLE);
    assert_eq!(repeated, 1);
    assert_eq!(
        selected
            .iter()
            .map(|placement| placement.transform)
            .collect::<Vec<_>>(),
        [Some(nudged())]
    );
}

#[test]
fn two_matching_insert_references_return_ambiguous() {
    let carrier = compact_carrier(2, TRANSFORM);
    let carrier_length = carrier.len();
    let (untyped, untyped_scope, _) = fixture(&carrier, 57, SHIFTED_MATRIX);
    let (construction, _) = tail_form(&untyped, &untyped_scope).expect("tail form");
    let document = super::document_with_placement(ROLE, untyped[..carrier_length].to_vec());
    let decoded = crate::F3dCodec
        .decode(
            &mut std::io::Cursor::new(document),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut references = f3d_native(decoded.ir()).xref_references;
    references.push(references[0].clone());
    let stream = &references[0].placement_source.as_ref().unwrap().stream;
    assert!(matches!(
        component_insert_reference(&references, stream, &construction),
        super::super::InsertReferenceMatch::Ambiguous(_)
    ));
}

#[test]
fn the_key_of_an_attributed_carrier_keeps_its_place_and_that_of_a_compact_one_yields() {
    use crate::test_support::component_insert_frames::Form;
    let attributed =
        crate::test_support::legacy_attributed_external_placement(ROLE, true, Some(TRANSFORM));
    let read_as_404 = Form {
        tail: 78,
        ..SHIFTED_MATRIX
    };
    for (carrier, relation_length, form, frame_length, yields) in [
        (attributed, 58, read_as_404, 394, false),
        (compact_carrier(2, TRANSFORM), 57, SHIFTED_MATRIX, 403, true),
    ] {
        let (bytes, scope, _) = fixture(&carrier, relation_length, form);
        let (construction, entry) = tail_form(&bytes, &scope).expect("tail form");
        assert_eq!(entry.frame_length, frame_length);
        assert_eq!(
            construction.occurrence_key.unwrap().value.as_str(),
            "66666666-7777-8888-9999-aaaaaaaaaaaa"
        );
        assert_eq!(construction.key_yields, yields);
    }
}
