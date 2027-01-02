// SPDX-License-Identifier: Apache-2.0

use super::*;

fn split_spherical_cap() -> DecodedFace<'static> {
    use crate::checked::{ExactHypotUnitVector3, UnitFrame3};
    use cadmpeg_ir::scalar::FinitePoint3;
    use cadmpeg_ir::scalar::PositiveLength;
    let axis_x = ExactHypotUnitVector3::from_scaled([1.0, 0.0, 0.0], 1.0).expect("axis_x");
    let axis_y = ExactHypotUnitVector3::from_scaled([0.0, 1.0, 0.0], 1.0).expect("axis_y");
    let axis_z = ExactHypotUnitVector3::from_scaled([0.0, 0.0, 1.0], 1.0).expect("axis_z");
    let sphere = crate::analytic::charts::SphereChart {
        pos: 1,
        center: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("center"),
        frame: UnitFrame3::right_handed(axis_z, axis_x, axis_y).expect("frame"),
        direction_y: axis_y,
        radius: PositiveLength::new(2.0).expect("radius"),
        construction_radius: PositiveLength::new(2.0).expect("radius"),
        chart_origin: cadmpeg_ir::scalar::FiniteReal::ZERO,
        azimuth_range: IncreasingParameterInterval::new([0.0, 1.0]).expect("azimuth"),
        latitude_range: IncreasingParameterInterval::new([-std::f64::consts::FRAC_PI_2, 0.0])
            .expect("latitude"),
    };
    let mut bytes = vec![5];
    for value in [0.4_f64, 1.2, -std::f64::consts::TAU, std::f64::consts::TAU] {
        bytes.extend(value.to_le_bytes());
    }
    for selector in [[1.0_f64, 0.0, 0.0], [0.0, -1.0, 0.0]] {
        bytes.extend([0x41, 0x11, 0x82]);
        for value in selector {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend([0x41, 0x05, 0x81]);
        for value in [0.6_f64, 1.0, 0.0] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend([0x41, 0x1d]);
        for value in [2.0_f64, 0.75, -0.5, 0.25, 0.0] {
            bytes.extend(value.to_le_bytes());
        }
    }
    let circle = trim_curves::sphere_circle(&bytes, 2.0).expect("reflected great circle");
    let curve = || TrimCurve::scaled(circle.pcurve().expect("circle chart"), circle.radius);
    let at = |u| curve().uv(u).expect("uv");
    let pole = -std::f64::consts::PI;
    let make = |edge, vertices, pcurve: TrimCurve, stations, sphere_circle| Trim {
        edge,
        source: edge,
        vertices,
        pcurve,
        range: [0.0, 1.0],
        mapped_range: None,
        affine_map: false,
        spline_range: None,
        stations,
        primary_stations: [None; 2],
        sphere_circle,
        alternate_line: None,
        bound_origin_alternative: false,
        symmetric_line: false,
        map_encoding: None,
        inferred_accuracy: None,
    };
    let right_meridian = make(
        10,
        [0, 3],
        line_pcurve([0.0, 1.0], [at(1.2), [1.2, pole]])
            .expect("meridian")
            .into(),
        [Some(0.0), Some(1.0)],
        None,
    );
    let left_meridian = make(
        11,
        [1, 3],
        line_pcurve([0.0, 1.0], [at(0.4), [0.4, pole]])
            .expect("meridian")
            .into(),
        [Some(0.0), Some(1.0)],
        None,
    );
    let mut first_arc = make(12, [1, 2], curve(), [Some(0.4), Some(0.8)], Some(circle));
    first_arc.range = circle.range;
    let mut second_arc = make(13, [2, 0], curve(), [Some(0.4), Some(1.2)], Some(circle));
    second_arc.range = circle.range;
    DecodedFace {
        face_pos: 20,
        member: Member {
            body: (0, 1),
            forward: true,
        },
        carrier: Carrier::Sphere(sphere),
        outer: Ring {
            trims: vec![right_meridian, left_meridian, first_arc, second_arc],
            bounds: None,
        },
        inner: vec![],
        failed_sites: BTreeMap::new(),
        alternate_lines_bounded: std::cell::Cell::new(false),
    }
}

#[test]
fn reflected_sphere_uses_a_shared_vertex_over_an_indirect_range_endpoint() {
    let face = split_spherical_cap();
    assert!(face.patch(None).is_none());
    let point = |u| {
        let uv = face.outer.trims[2].uv(u).expect("chart point");
        face.carrier
            .evaluate(face.carrier.point(uv))
            .expect("sphere point")
    };
    let vertices = BTreeMap::from([(0, point(1.2)), (1, point(0.4)), (2, point(0.8))]);
    let patch = face
        .patch(Some(&vertices))
        .expect("independently witnessed split");
    assert_eq!(patch.sides.len(), 4);
    for side in &patch.sides {
        for (id, p) in side.vertices {
            if let Some(&anchor) = vertices.get(&id) {
                assert!(p.distance(anchor) <= GAP_MM);
            }
        }
    }
    let (_, notes) = transfer(patch);
    assert!(notes
        .iter()
        .any(|note| note.code.local_code() == "geometry.spherical-station-reading-inferred"));
    let mut conflicting = vertices.clone();
    let off_carrier = point(0.8).translated(Vector3::new(0.01, 0.0, 0.0), 1.0);
    conflicting.insert(2, off_carrier);
    assert!(face.patch(Some(&conflicting)).is_none());
    let mut primary = split_spherical_cap();
    primary.outer.trims[3].primary_stations[0] = Some(0.4);
    assert!(primary.patch(Some(&vertices)).is_none());
}

#[test]
fn a_retry_needs_a_new_site_of_an_own_vertex() {
    let mut face = split_spherical_cap();
    assert!(face.patch(None).is_none());
    let point = |face: &DecodedFace<'_>, u| {
        let uv = face.outer.trims[2].uv(u).expect("chart point");
        let uv = face.carrier.point(uv);
        face.carrier.evaluate(uv).expect("sphere point")
    };
    let sites = [(0, 1.2), (1, 0.4), (2, 0.8)].map(|(id, u)| (id, point(&face, u)));
    let vertices = BTreeMap::from(sites);

    let foreign = BTreeMap::from([(99, sites[0].1)]);
    assert!(face.retry(&foreign).is_none());
    assert!(face.failed_sites.is_empty());

    let mut conflicting = vertices.clone();
    conflicting.insert(2, sites[2].1.translated(Vector3::new(0.01, 0.0, 0.0), 1.0));
    assert!(face.retry(&conflicting).is_none());
    assert_eq!(face.failed_sites.len(), 3);
    let patch = face.retry(&vertices).expect("witnessed split");
    assert_eq!(patch.sides.len(), 4);
}

#[test]
fn sphere_circle_trim_rejects_offset_v0_and_out_of_range_u_bounds() {
    use crate::test_support::test_b2::append_b2_frame;
    use crate::wire::bytes::AllocationReferenceEncoding;
    use crate::wire::records::consolidated_records;

    let trim_for = |u_bounds: [f64; 2], v0: f64| {
        let mut payload = vec![5];
        for value in [
            u_bounds[0],
            u_bounds[1],
            v0,
            v0 + 2.0 * std::f64::consts::TAU,
        ] {
            payload.extend(value.to_le_bytes());
        }
        for selector in [[1.0_f64, 0.0, 0.0], [0.0, -1.0, 0.0]] {
            payload.extend([0x41, 0x11, 0x82]);
            for value in selector {
                payload.extend(value.to_le_bytes());
            }
            payload.extend([0x41, 0x05, 0x81]);
            for value in [0.6_f64, 1.0, 0.0] {
                payload.extend(value.to_le_bytes());
            }
            payload.extend([0x41, 0x1d]);
            for value in [2.0_f64, 0.75, -0.5, 0.25, 0.0] {
                payload.extend(value.to_le_bytes());
            }
        }
        let mut bytes = Vec::new();
        append_b2_frame(&mut bytes, 0x5d, &[1]);
        append_b2_frame(&mut bytes, 0x5d, &[1]);
        append_b2_frame(&mut bytes, 0x5e, &[5, 9, 5, 1, 1, 1]);
        append_b2_frame(&mut bytes, 0x1d, &payload);
        let records = consolidated_records(&bytes);
        let source = Source {
            referenced_tensors: std::cell::RefCell::default(),
            bytes: &bytes,
            records: &records,
            tensors: &BTreeMap::new(),
            physical: Some,
            rolling: RollingSupports::default(),
            resolve: |index: usize, reference: AllocationReference| {
                let value = usize::try_from(reference.value).ok()?;
                match reference.encoding {
                    AllocationReferenceEncoding::OwnedChild => {
                        index.checked_add(1)?.checked_add(value)
                    }
                    AllocationReferenceEncoding::BackwardDistance => index.checked_sub(value),
                    _ => None,
                }
            },
        };
        let mut carrier = split_spherical_cap().carrier;
        if let Carrier::Sphere(ref mut sphere) = carrier {
            sphere.chart_origin =
                cadmpeg_ir::scalar::FiniteReal::new(-std::f64::consts::TAU).expect("origin");
        }
        let refs = [5_u8, 9_u8];
        let mut at = 0;
        let mut refusal = LaneRefusals::new();
        source
            .trim(4, &refs, &mut at, &carrier, &mut refusal, None)
            .map(|trim| trim.sphere_circle.is_some())
    };

    assert_eq!(trim_for([0.4, 1.2], -std::f64::consts::TAU), Some(true));
    assert_eq!(
        trim_for([0.4, 1.2], -std::f64::consts::TAU + 0.1),
        None,
        "offset v0 must be rejected by Source::trim"
    );
    assert_eq!(
        trim_for([0.4, 2.5], -std::f64::consts::TAU),
        None,
        "out-of-range u bounds must be rejected by Source::trim"
    );
}

fn cap_with_line_meridians() -> DecodedFace<'static> {
    let mut face = split_spherical_cap();
    for trim in &mut face.outer.trims[..2] {
        let ends = trim.range.map(|t| trim.uv(t).expect("meridian end"));
        trim.pcurve = PcurveGeometry::Line(line_geometry(ends).expect("line")).into();
    }
    face
}

#[test]
fn meridian_at_a_rounded_chart_limit_extends_the_circle() {
    let extend = |lower| {
        let mut face = cap_with_line_meridians();
        face.outer.trims[2].range[0] = 0.5;
        extend_sphere_circles(&mut face.outer.trims, [lower, 2.0]);
        face.outer.trims[2].range[0]
    };
    assert!((extend(0.4 + 1.0e-13) - 0.4).abs() < 1.0e-12);
    assert!((extend(0.4 + 2.0 * CHART_SLACK) - 0.5).abs() < 1.0e-12);
}

#[test]
fn spherical_triangle_requires_both_meridian_witnesses() {
    let mut face = cap_with_line_meridians();
    face.outer.trims.pop();
    let arc = &mut face.outer.trims[2];
    arc.vertices = [1, 0];
    arc.stations = [Some(0.4), Some(1.2)];
    let fitted = face.patch(None).expect("cap");
    face.outer.trims[2].stations[0] = Some(0.45);
    assert!(face.patch(None).is_none());
    let mut edges = fitted
        .sides
        .iter()
        .map(|s| (s.edge, s))
        .collect::<BTreeMap<_, _>>();
    let mut refusal = crate::nurbs::LaneRefusals::new();
    let recovered = face
        .recover_from_shell_edges(&edges, &mut refusal)
        .expect("meridian witnesses");
    assert!(recovered.recovery.spherical_station_shift_mm > GAP_MM);
    edges.remove(&10);
    assert!(face
        .recover_from_shell_edges(&edges, &mut refusal)
        .is_none());
}
