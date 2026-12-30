// SPDX-License-Identifier: Apache-2.0
//! Fixed scalar records whose role only another record can name.

use super::super::fixed_parameters::exact_fixed_chamfer_parameters;
use super::super::solid_primitive::exact_solid_primitive;
use super::push_fixed_scalar;
use crate::design::test_support::indexed_record_offsets_for_test;
use crate::test_support::{indexed_header, push_marked_reference};
use cadmpeg_f3d_native::records::feature::chamfer_set::DesignChamferSetSpec;
use cadmpeg_f3d_native::records::feature::fixed_parameters::DesignFixedChamferParameters;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

const SCOPE: u32 = 90;

#[test]
fn two_fixed_chamfer_lanes_take_their_roles_only_from_a_specification() {
    let mut bytes = Vec::new();
    push_fixed_scalar(&mut bytes, 91, SCOPE, 0, 0.2);
    push_fixed_scalar(&mut bytes, 92, SCOPE, 1, 0.5);
    let records = indexed_record_offsets_for_test(&bytes);
    let mut scope =
        DesignParameterScope::try_empty("generated:chamfer#90", DesignFeatureKind::Chamfer, SCOPE)
            .unwrap();
    scope
        .try_edit(|draft| {
            draft.reference_members =
                cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(vec![91, 92]);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    let read = |spec: Option<DesignChamferSetSpec>| {
        exact_fixed_chamfer_parameters(&bytes, &records, &scope, &[], spec.into_iter())
            .expect("two lanes")
    };
    let Some(DesignFixedChamferParameters::Unnamed { first, second }) = Some(read(None)) else {
        panic!("lanes without a role")
    };
    assert_eq!((first.record_index, second.record_index), (91, 92));
    let named = read(Some(DesignChamferSetSpec::DistanceAngle {
        distance_owner_record_index: 92,
        angle_owner_record_index: 91,
    }));
    let DesignFixedChamferParameters::DistanceAngle { distance, angle } = named else {
        panic!("a distance and an angle: {named:?}")
    };
    assert_eq!((distance.record_index, angle.record_index), (92, 91));
}

/// The frame that only `sphere::decode` reads, because it alone reports what a
/// sphere assumes.
#[test]
fn the_primitive_reader_leaves_a_sphere_to_its_own_reader() {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"300", SCOPE);
    bytes.resize(20, 0);
    bytes.extend(4_u32.to_le_bytes());
    bytes.extend([0, 1, 0, 0, 0, 1]);
    for record in [7, 91] {
        push_marked_reference(&mut bytes, record);
    }
    bytes.push(1);
    bytes.resize(64, 0);
    for (row, values) in crate::test_support::translation(1.0, 2.0, 3.0)
        .iter()
        .enumerate()
    {
        assert_eq!(bytes.len(), 64 + row * 32);
        for value in values {
            bytes.extend(value.to_le_bytes());
        }
    }
    bytes.resize(462, 0);
    indexed_header(&mut bytes, *b"262", SCOPE);
    push_fixed_scalar(&mut bytes, 91, SCOPE, 0, 1.5);
    let records = indexed_record_offsets_for_test(&bytes);
    let mut scope = DesignParameterScope::try_empty(
        "generated:sphere#90",
        DesignFeatureKind::SpherePrimitive,
        SCOPE,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.frame_length = 462;
            draft.reference_count_offset = 250;
            draft.paired_byte_offset = 462;
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    assert!(exact_solid_primitive(&bytes, &records, &scope, &[], &[]).is_none());
}
