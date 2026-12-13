// SPDX-License-Identifier: Apache-2.0
//! Emitted NURBS reader tests.

use super::{
    curve_descriptor, curve_descriptor_link, scan_arrays, scan_curve_descriptors, unique_knots,
    unique_surface_knot_span, Arrays, CurveDescriptor,
};
use cadmpeg_ir::geometry::nurbs::NurbsPoles3;
use cadmpeg_ir::units::FinitePoint3;

/// A `00 86` record with attribute 10, node identifier 90 and `fields`
/// after it; then descriptors 40, 90 and 256 (each with its own carrier).
fn b_curve_with_descriptors(fields: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0x00, 0x86];
    bytes.extend_from_slice(&10_u16.to_be_bytes());
    bytes.extend_from_slice(&90_u32.to_be_bytes());
    bytes.extend_from_slice(fields);
    for (wrapper, descriptor) in [(100, 40), (120, 90), (140, 256)] {
        bytes.extend(crate::test_support::parasolid::nurbs_curve_carrier(
            wrapper, descriptor,
        ));
    }
    bytes
}

fn be16s(values: &[u16]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect()
}

fn link(fields: &[u8]) -> Option<(u32, usize)> {
    let bytes = b_curve_with_descriptors(fields);
    let descriptors = scan_curve_descriptors(&bytes, CurveDescriptor::spatial);
    curve_descriptor_link(&bytes, 2, &descriptors)
}

#[test]
fn a_b_curve_takes_its_descriptor_from_its_nurbs_pointer() {
    // The node identifier's low half and the owner both name descriptor 90.
    let mut fields = be16s(&[1, 90, 12, 13, 1]);
    fields.push(b'+');
    fields.extend(be16s(&[40, 1]));
    assert_eq!(link(&fields), Some((40, 2 + 19)));
    let bytes = b_curve_with_descriptors(&fields);
    let descriptors = scan_curve_descriptors(&bytes, CurveDescriptor::spatial);
    assert_eq!(
        curve_descriptor(&bytes, 2, &descriptors).map(|descriptor| descriptor.control_attr),
        Some(41)
    );
}

#[test]
fn a_wide_pointer_shifts_the_sense_byte_and_the_nurbs_pointer() {
    // The owner names descriptor 90, which the search would take.
    let mut fields = be16s(&[1, 90, 0xfffe, 2, 12, 1]);
    fields.push(b'-');
    fields.extend(be16s(&[40, 1]));
    assert_eq!(link(&fields), Some((40, 2 + 21)));
}

#[test]
fn a_tripled_b_curve_takes_its_nurbs_cell_after_its_sense_byte() {
    // The fourth cell's low byte reads as a sense byte at +16, and the
    // two bytes at +17 name descriptor 256.
    let mut fields = Vec::new();
    for pointer in [1_u16, 12, 13, 0x2b, 1] {
        fields.extend(pointer.to_be_bytes());
        fields.push(1);
    }
    fields.push(b'+');
    fields.extend(be16s(&[40, 1]));
    assert_eq!(link(&fields), Some((40, 2 + 24)));
}

#[test]
fn a_framed_b_curve_whose_nurbs_pointer_names_no_descriptor_links_none() {
    // The pointers `00 01 00 12` hold `01 00`, descriptor 256, across two
    // fields; the NURBS pointer 77 names no descriptor.
    let mut fields = be16s(&[1, 18, 13, 14, 1]);
    fields.push(b'+');
    fields.extend(be16s(&[77, 1]));
    assert_eq!(link(&fields), None);
}

#[test]
fn a_b_curve_without_a_sense_byte_never_reads_its_node_identifier() {
    let mut fields = be16s(&[2, 40, 12, 13, 1]);
    fields.extend(be16s(&[0, 1]));
    assert_eq!(link(&fields).map(|(attr, _)| attr), Some(40));
}

#[test]
fn spline_arrays_materialize_each_identity_once() {
    let mut bytes = Vec::new();
    for index in 0..128 {
        let values = if index == 0 { [1.0; 8] } else { [2.0; 8] };
        bytes.extend(crate::test_support::parasolid::f64_array(0x2d, 12, &values));
        bytes.extend(crate::test_support::parasolid::u16_array(13, &[3; 8]));
    }
    let arrays = scan_arrays(&bytes, None, None);
    assert_eq!(arrays.f64s[&12], [1.0; 8]);
    assert_eq!(arrays.u16s[&13], [3; 8]);
}

#[test]
fn spline_arrays_materialize_only_referenced_attributes() {
    let mut bytes = crate::test_support::parasolid::f64_array(0x2d, 12, &[1.0, 2.0, 3.0]);
    let unrelated_values = vec![4.0; 4096];
    bytes.extend(crate::test_support::parasolid::f64_array(
        0x2d,
        13,
        &unrelated_values,
    ));
    let attributes = std::collections::HashSet::from([12]);
    let arrays = scan_arrays(&bytes, Some(&attributes), None);
    assert_eq!(arrays.f64s[&12], [1.0, 2.0, 3.0]);
    assert!(!arrays.f64s.contains_key(&13));
}

#[test]
fn parasolid_scalar_array_values_decode() {
    let bytes = crate::test_support::parasolid::f64_array(0x2d, 12, &[0.0, 1.0, 2.0]);
    assert_eq!(
        scan_arrays(&bytes, None, None).f64s.get(&12).map(Vec::len),
        Some(3)
    );
}

#[test]
fn patch_shape_counts_do_not_narrow_to_the_native_multiplicity_width() {
    let count = usize::from(u16::MAX) + 1;
    let knots = std::iter::repeat_n(0.0, count)
        .chain(std::iter::once(1.0))
        .collect::<Vec<_>>();
    let (values, multiplicities) = unique_knots(&knots);
    assert_eq!(values, [0.0, 1.0]);
    assert_eq!(multiplicities, [count, 1]);
}

/// A rational pole whose coordinate times its weight overflows declines
/// the patch, where its homogeneous coordinate was written as an
/// infinity.
#[test]
fn a_pole_whose_weighted_coordinate_overflows_declines_the_patch() {
    let point = FinitePoint3::new(cadmpeg_ir::math::Point3::new(1.0e300, 0.0, 0.0)).unwrap();
    assert_eq!(
        super::homogeneous_poles(
            &NurbsPoles3::Rational {
                points: vec![cadmpeg_ir::geometry::nurbs::WeightedPole3 {
                    point,
                    weight: cadmpeg_ir::scalar::NonZeroReal::new(1.0e300).unwrap()
                }]
            },
            0.001
        ),
        None
    );
    assert_eq!(
        super::homogeneous_poles(
            &NurbsPoles3::Rational {
                points: vec![cadmpeg_ir::geometry::nurbs::WeightedPole3 {
                    point,
                    weight: cadmpeg_ir::scalar::NonZeroReal::new(2.0).unwrap()
                }]
            },
            0.001
        ),
        Some(vec![1.0e300 * 0.001 * 2.0, 0.0, 0.0, 2.0])
    );
}

#[test]
fn missing_surface_knot_arrays_decline_the_patch() {
    assert_eq!(
        unique_surface_knot_span(&[], &Arrays::default(), (2, 3), 1, &[0.0], &[1]),
        None
    );
}

fn pointer(out: &mut Vec<u8>, value: u32) {
    crate::pointer::write(out, value).unwrap();
}

#[test]
fn wide_b_curve_resolves_its_nurbs_pointer_without_selecting_other_fields() {
    let mut descriptors =
        scan_curve_descriptors(&b_curve_with_descriptors(&[]), CurveDescriptor::spatial);
    let descriptor = descriptors.remove(&90).unwrap();
    descriptors.insert(0x1_0000, descriptor);
    for own in [0x7fff, 0x8000, 0xffff, 0x1_0000] {
        for nurbs in [0x1_0000, 0x1_0001] {
            let mut bytes = Vec::new();
            pointer(&mut bytes, own);
            bytes.extend(0x0028_0028_u32.to_be_bytes());
            for reference in [1, 40, 1, 1, 1] {
                pointer(&mut bytes, reference);
            }
            bytes.push(b'+');
            pointer(&mut bytes, nurbs);
            let expected = (nurbs == 0x1_0000).then_some((nurbs, bytes.len()));
            assert_eq!(curve_descriptor_link(&bytes, 0, &descriptors), expected);
        }
    }
}

#[test]
fn tripled_b_curve_with_wide_identity_reads_its_nurbs_cell() {
    let descriptors =
        scan_curve_descriptors(&b_curve_with_descriptors(&[]), CurveDescriptor::spatial);
    for own in [0x7fff, 0x8000, 0x1_0000] {
        let mut bytes = Vec::new();
        pointer(&mut bytes, own);
        bytes.extend(0x005a_005a_u32.to_be_bytes());
        for reference in [1_u16, 12, 13, 0x2b, 1] {
            bytes.extend(reference.to_be_bytes());
            bytes.push(1);
        }
        bytes.push(b'+');
        bytes.extend(40_u16.to_be_bytes());
        assert_eq!(
            curve_descriptor_link(&bytes, 0, &descriptors),
            Some((40, bytes.len()))
        );
    }
}
