// SPDX-License-Identifier: Apache-2.0

use super::{
    analytic_offset_magnitude_agrees, is_referenced_geometry_class, parse_offset_surface,
    surface_alias_target, B5OffsetSurface, B5Record, B5Surface, BTreeMap, HashMap, NurbsSurface,
};

#[test]
fn offset_surface_separates_result_carrier_source_and_bounds() {
    let carrier = B5Surface::Plane {
        origin: crate::test_support::test_b5::point([0.0; 3]),
        frame: crate::test_support::test_b5::plane_frame([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        direction_v: crate::test_support::test_b5::exact_unit([0.0, 1.0, 0.0]),
        u_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
        v_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
    };
    let source = B5Surface::Plane {
        origin: crate::test_support::test_b5::point([0.0, 0.0, 0.5]),
        frame: crate::test_support::test_b5::plane_frame([0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]),
        direction_v: crate::test_support::test_b5::exact_unit([-1.0, 0.0, 0.0]),
        u_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
        v_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
    };
    let surfaces = BTreeMap::from([(2, carrier), (3, source)]);
    let mut payload = vec![0x82, 0x82, 0x83];
    payload.extend_from_slice(&(-0.5f64).to_le_bytes());
    payload.push(0x15);
    for value in [-2.0f64, 3.0, -4.0, 5.0] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    let record = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x30,
        object_id: 9,
        payload,
    };
    assert_eq!(
        parse_offset_surface(&record, &surfaces, &BTreeMap::new(), &HashMap::new()),
        Some(B5OffsetSurface {
            object_id: 9,
            carrier_surface: 2,
            source_surface: 3,
            distance: crate::test_support::test_b5::finite(-0.5),
            carrier_kind: crate::families::b5::graph::B5OffsetCarrierKind::Plane,
            parameter_bounds: crate::test_support::test_b5::increasing_bounds([
                [-2.0, 3.0],
                [-4.0, 5.0]
            ]),
        })
    );
}

#[test]
fn offset_surface_accepts_a_sphere_result_carrier() {
    let carrier = B5Surface::Sphere {
        center: crate::test_support::test_b5::point([0.0; 3]),
        frame: crate::test_support::test_b5::frame([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        direction_y: crate::test_support::test_b5::unit([0.0, 1.0, 0.0]),
        radius: crate::test_support::test_b5::positive_length(2.0),
        azimuth_range: crate::test_support::test_b5::increasing([0.0, 1.0]),
        latitude_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
        construction_radius: crate::test_support::test_b5::positive_length(2.0),
        chart_origin: crate::test_support::test_b5::finite(-2.0),
    };
    let source = B5Surface::Sphere {
        center: crate::test_support::test_b5::point([0.0; 3]),
        frame: crate::test_support::test_b5::frame([0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
        direction_y: crate::test_support::test_b5::unit([-1.0, 0.0, 0.0]),
        radius: crate::test_support::test_b5::positive_length(8.5),
        azimuth_range: crate::test_support::test_b5::increasing([0.0, 1.0]),
        latitude_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
        construction_radius: crate::test_support::test_b5::positive_length(8.5),
        chart_origin: crate::test_support::test_b5::finite(-2.0),
    };
    let surfaces = BTreeMap::from([(2, carrier), (3, source)]);
    let mut payload = vec![0x82, 0x82, 0x83];
    payload.extend_from_slice(&(-6.5_f64).to_le_bytes());
    payload.push(0x09);
    for value in [0.0_f64, 2.0, -2.0, 4.0] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    let record = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x30,
        object_id: 9,
        payload,
    };

    assert_eq!(
        parse_offset_surface(&record, &surfaces, &BTreeMap::new(), &HashMap::new()),
        Some(B5OffsetSurface {
            object_id: 9,
            carrier_surface: 2,
            source_surface: 3,
            distance: crate::test_support::test_b5::finite(-6.5),
            carrier_kind: crate::families::b5::graph::B5OffsetCarrierKind::Sphere,
            parameter_bounds: crate::test_support::test_b5::increasing_bounds([
                [0.0, 2.0],
                [-2.0, 4.0]
            ]),
        })
    );
}

#[test]
fn offset_surface_does_not_infer_cone_construction_from_result_class() {
    let carrier = B5Surface::Cone {
        origin: crate::test_support::test_b5::point([0.0; 3]),
        frame: crate::test_support::test_b5::frame([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        direction_y: crate::test_support::test_b5::unit([0.0, 1.0, 0.0]),
        radial_angle: crate::test_support::test_b5::positive_angle(0.25),
        reference_radius: crate::test_support::test_b5::finite(0.0),
        slant_shift: crate::test_support::test_b5::finite(0.0),
        angular_range: crate::test_support::test_b5::increasing([0.0, std::f64::consts::TAU]),
        slant_range: crate::test_support::test_b5::increasing([-2.0, 4.0]),
        angular_scale: crate::test_support::test_b5::positive(3.0),
        angular_domain: crate::test_support::test_b5::increasing([0.0, std::f64::consts::TAU]),
        surface: None,
    };
    let surfaces = BTreeMap::from([(2, carrier)]);
    let mut payload = vec![0x82, 0x82, 0x83];
    payload.extend_from_slice(&1.5_f64.to_le_bytes());
    payload.push(0x11);
    for value in [-3.0_f64, 3.0, -2.0, 4.0] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    let record = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x30,
        object_id: 9,
        payload,
    };

    assert_eq!(
        parse_offset_surface(&record, &surfaces, &BTreeMap::new(), &HashMap::new()),
        None
    );
}

#[test]
fn analytic_offset_gate_requires_coaxial_equal_family_carriers() {
    let plane = |origin| B5Surface::Plane {
        origin: crate::test_support::test_b5::point(origin),
        frame: crate::test_support::test_b5::plane_frame([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        direction_v: crate::test_support::test_b5::exact_unit([0.0, 1.0, 0.0]),
        u_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
        v_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
    };
    let tiny = 1e-200_f64;
    assert!(analytic_offset_magnitude_agrees(
        &plane([0.0, 0.0, tiny]),
        &plane([0.0; 3]),
        tiny
    ));
    assert!(!analytic_offset_magnitude_agrees(
        &plane([0.0, 0.0, tiny]),
        &plane([0.0; 3]),
        1e-13
    ));

    let cylinder = |origin, radius| B5Surface::Cylinder {
        origin: crate::test_support::test_b5::point(origin),
        frame: crate::test_support::test_b5::frame([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        radius: crate::test_support::test_b5::positive_length(radius),
        u_range: crate::test_support::test_b5::increasing([0.0, std::f64::consts::TAU * radius]),
        v_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
        angular_scale: crate::test_support::test_b5::finite(radius),
        chart_origin: crate::test_support::test_b5::finite(0.0),
    };
    assert!(analytic_offset_magnitude_agrees(
        &cylinder([0.0, 0.0, 4.0], 3.0),
        &cylinder([0.0; 3], 5.0),
        -2.0
    ));
    assert!(!analytic_offset_magnitude_agrees(
        &cylinder([0.25, 0.0, 4.0], 3.0),
        &cylinder([0.0; 3], 5.0),
        -2.0
    ));
    assert!(analytic_offset_magnitude_agrees(
        &cylinder([0.0, 0.0, tiny], 2.0 * tiny),
        &cylinder([0.0; 3], tiny),
        tiny
    ));
    assert!(!analytic_offset_magnitude_agrees(
        &cylinder([0.0, 0.0, tiny], 2.0 * tiny),
        &cylinder([0.0; 3], tiny),
        1e-13
    ));
    assert!(!analytic_offset_magnitude_agrees(
        &cylinder([tiny, 0.0, tiny], 2.0 * tiny),
        &cylinder([0.0; 3], tiny),
        tiny
    ));

    let torus = |center, major_radius, minor_radius| B5Surface::Torus {
        center: crate::test_support::test_b5::point(center),
        frame: crate::test_support::test_b5::frame([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        direction_y: crate::test_support::test_b5::exact_unit([0.0, 1.0, 0.0]),
        major_radius: crate::test_support::test_b5::positive_length(major_radius),
        minor_radius: crate::test_support::test_b5::positive_length(minor_radius),
        major_angular_range: crate::test_support::test_b5::increasing([0.0, std::f64::consts::TAU]),
        major_angular_domain: crate::test_support::test_b5::increasing([
            0.0,
            std::f64::consts::TAU,
        ]),
        minor_angular_range: crate::test_support::test_b5::increasing([0.0, std::f64::consts::TAU]),
        minor_angular_domain: crate::test_support::test_b5::increasing([
            0.0,
            std::f64::consts::TAU,
        ]),
        major_scale: crate::test_support::test_b5::positive(major_radius),
        minor_scale: crate::test_support::test_b5::positive(minor_radius),
    };
    assert!(analytic_offset_magnitude_agrees(
        &torus([0.0; 3], 8.0, 3.0),
        &torus([0.0; 3], 8.0, 2.5),
        0.5
    ));
    assert!(!analytic_offset_magnitude_agrees(
        &torus([0.0; 3], 9.0, 3.0),
        &torus([0.0; 3], 8.0, 2.5),
        0.5
    ));
    assert!(!analytic_offset_magnitude_agrees(
        &torus([0.0; 3], 2.0 * tiny, 2.0 * tiny),
        &torus([0.0; 3], tiny, tiny),
        tiny
    ));

    let sphere = |center, radius| B5Surface::Sphere {
        center: crate::test_support::test_b5::point(center),
        frame: crate::test_support::test_b5::frame([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        direction_y: crate::test_support::test_b5::unit([0.0, 1.0, 0.0]),
        radius: crate::test_support::test_b5::positive_length(radius),
        azimuth_range: crate::test_support::test_b5::increasing([0.0, 1.0]),
        latitude_range: crate::test_support::test_b5::increasing([-1.0, 1.0]),
        construction_radius: crate::test_support::test_b5::positive_length(radius),
        chart_origin: crate::test_support::test_b5::finite(0.0),
    };
    assert!(analytic_offset_magnitude_agrees(
        &sphere([0.0; 3], 2.0 * tiny),
        &sphere([0.0; 3], tiny),
        tiny
    ));
    assert!(!analytic_offset_magnitude_agrees(
        &sphere([1e-13, 0.0, 0.0], 2.0 * tiny),
        &sphere([0.0; 3], tiny),
        tiny
    ));
}

#[test]
fn offset_surface_accepts_an_identity_checked_class_31_cache() {
    assert!(is_referenced_geometry_class(0xb5, 0x31));
    let source = B5Surface::Nurbs(
        NurbsSurface::from_lanes(
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(
                [cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0); 4]
                    .chunks(2_usize)
                    .map(<[_]>::to_vec)
                    .collect(),
                None,
            ),
            false,
        )
        .expect("valid bilinear NURBS"),
    );
    let surfaces = BTreeMap::from([(3, source.clone()), (4, source)]);
    let mut cache_payload = vec![0x81, 0x84];
    for value in [-0.5f64, -2.0, -4.0, 3.0, 5.0] {
        cache_payload.extend_from_slice(&value.to_le_bytes());
    }
    let cache = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x31,
        object_id: 2,
        payload: cache_payload,
    };
    let records = HashMap::from([(2, &cache)]);
    let mut payload = vec![0x82, 0x82, 0x83];
    payload.extend_from_slice(&(-0.5f64).to_le_bytes());
    payload.push(0x01);
    for value in [-2.0f64, 3.0, -4.0, 5.0] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    let record = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x30,
        object_id: 9,
        payload,
    };

    assert_eq!(
        parse_offset_surface(&record, &surfaces, &BTreeMap::new(), &records),
        Some(B5OffsetSurface {
            object_id: 9,
            carrier_surface: 2,
            source_surface: 3,
            distance: crate::test_support::test_b5::finite(-0.5),
            carrier_kind: crate::families::b5::graph::B5OffsetCarrierKind::Cache,
            parameter_bounds: crate::test_support::test_b5::increasing_bounds([
                [-2.0, 3.0],
                [-4.0, 5.0]
            ]),
        })
    );
}

#[test]
fn a_fillet_with_seven_or_eight_references_names_its_result_surface() {
    let record = |count: u8, tail: &[u8]| {
        let mut payload = vec![0x80 + count];
        payload.extend((0..count).map(|reference| 0x84 + reference));
        payload.extend_from_slice(tail);
        B5Record {
            offset: 0,
            family: 0xb5,
            class: 0x37,
            object_id: 9,
            payload,
        }
    };
    let seven = [5, 0x0d, 3, 5, 3, 0, 0, 0, 0, 0, 0, 0, 0, 5, 5];
    let eight = [9, 9, 5, 5, 0, 0, 0, 0, 0, 0, 0, 0, 5, 5];
    assert_eq!(surface_alias_target(&record(7, &seven)), Some(4));
    assert_eq!(surface_alias_target(&record(8, &eight)), Some(4));
    for (count, tail) in [
        (8, &seven[..]),
        (7, &eight[..]),
        (6, &eight[..]),
        (8, &eight[..13]),
        (8, &[9, 9, 5, 5, 0, 0, 0, 0, 0, 0, 0, 1, 5, 5][..]),
    ] {
        assert_eq!(surface_alias_target(&record(count, tail)), None);
    }
}

#[test]
fn the_cache_of_a_nested_offset_states_the_first_support_and_the_sum() {
    let source = B5Surface::Unknown {
        family: 0xa8,
        class: 0x34,
        payload: Vec::new(),
    };
    let surfaces = BTreeMap::from([(3, source)]);
    let record = |class, object_id, mut payload: Vec<u8>, distance: f64, tail: &[f64]| {
        payload.extend_from_slice(&distance.to_le_bytes());
        if class == 0x30 {
            payload.push(0x01);
        }
        payload.extend(tail.iter().flat_map(|value| value.to_le_bytes()));
        B5Record {
            offset: 0,
            family: 0xb5,
            class,
            object_id,
            payload,
        }
    };
    let offset = [-2.0, 3.0, -4.0, 5.0];
    let cached = [-2.0, -4.0, 3.0, 5.0];
    let alias = B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x2e,
        object_id: 5,
        payload: vec![0x81, 0x83],
    };
    let first = record(0x30, 9, vec![0x82, 0x82, 0x85], 2.0, &offset);
    let nested = record(0x30, 10, vec![0x82, 0x86, 0x89], -1.0, &offset);
    for (sum, admitted) in [(1.0, true), (2.0, false), (-1.0, false)] {
        let cache = record(0x31, 6, vec![0x81, 0x83], sum, &cached);
        let records = HashMap::from([(5, &alias), (6, &cache), (9, &first)]);
        let parsed = parse_offset_surface(&nested, &surfaces, &BTreeMap::new(), &records);
        assert_eq!(parsed.is_some(), admitted, "{sum}");
        if let Some(parsed) = parsed {
            assert_eq!(parsed.source_surface, 9);
            assert_eq!(parsed.distance.get().to_bits(), (-1.0_f64).to_bits());
        }
    }
}
