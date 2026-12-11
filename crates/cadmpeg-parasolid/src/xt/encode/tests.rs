// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the host-parameterized XT emitter.
//!
//! These exercise the shared encode owners directly: homogeneous pole and knot
//! expansion, carrier value mapping, the XMT pointer and attribute-cell ranges,
//! and unsupported carrier refusals. The host keeps the tests that read emitted
//! bytes back through its own parser.

use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::{
    PlacedSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
    MAX_GEOMETRY_NESTING,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::transform::Transform;

use super::carrier::{curve_values, surface_reference, surface_values, unique_knots};
use super::record::take_attr;

/// The direction `surface_reference` states for a carrier whose own frame it
/// does not read.
const DEFAULT_REFERENCE: Vector3 = Vector3 {
    x: 1.0,
    y: 0.0,
    z: 0.0,
};

/// A plane whose `u_axis` is not [`DEFAULT_REFERENCE`], so a walk of the basis
/// and a refusal to walk it are distinguishable.
fn placed_plane(placements: usize) -> Result<SolvedSurfaceGeometry, &'static str> {
    let mut geometry = SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(0.0, 1.0, 0.0),
        )
        .expect("a unit-axis plane"),
    );
    for _ in 0..placements {
        geometry = SolvedSurfaceGeometry::Transformed(PlacedSurface::try_new(
            Box::new(geometry),
            Transform::identity(),
        )?);
    }
    Ok(geometry)
}

#[test]
fn a_plane_states_its_own_reference_direction() {
    let plane = placed_plane(0).expect("a leaf plane");
    assert_eq!(
        surface_reference(&plane),
        Vector3::new(0.0, 1.0, 0.0),
        "a plane states its u axis"
    );
}

#[test]
fn a_transformed_surface_is_unwritable_at_every_admitted_depth() {
    for placements in [1, 2, MAX_GEOMETRY_NESTING] {
        let geometry = placed_plane(placements).expect("admitted nesting");
        assert_eq!(
            surface_reference(&geometry),
            DEFAULT_REFERENCE,
            "a transformed carrier states the default direction and no basis is read"
        );
        let refusal = surface_values(
            &SurfaceGeometry::Solved(geometry),
            Vector3::new(0.0, 1.0, 0.0),
            1.0,
            "SLDPRT",
        )
        .expect_err("a transformed surface carrier is unwritable");
        assert!(
            matches!(refusal, CodecError::NotImplemented(_)),
            "the refusal is the writer's unsupported-carrier route, not {refusal:?}"
        );
    }
}

#[test]
fn semantic_writer_rejects_unsupported_conic_curves() {
    let axis = cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0);
    let major_direction = cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0);
    for geometry in [
        cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Parabola(
            cadmpeg_ir::geometry::analytic::ParabolaCurve::try_new(
                cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                axis,
                major_direction,
                1.0,
            )
            .unwrap(),
        )),
        cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(
            cadmpeg_ir::geometry::analytic::HyperbolaCurve::try_new(
                cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                axis,
                major_direction,
                2.0,
                1.0,
            )
            .unwrap(),
        )),
    ] {
        assert!(matches!(
            curve_values(&geometry, 0.001, "SLDPRT"),
            Err(cadmpeg_core::CodecError::NotImplemented(_))
        ));
    }
}

#[test]
fn attribute_space_ends_at_the_one_word_cell_range() {
    let mut next = 0x7fff;
    assert_eq!(
        take_attr(&mut next, "SLDPRT").expect("one-word attr"),
        0x7fff
    );
    assert!(matches!(
        take_attr(&mut next, "SLDPRT"),
        Err(CodecError::NotImplemented(message)) if message.contains("attribute space")
    ));
}

#[test]
fn rejects_knot_multiplicity_overflow() {
    let multiplicity_error = unique_knots(
        &vec![0.0; usize::from(u16::MAX) + 1],
        "test:curve#high-multiplicity",
        "SLDPRT",
    )
    .expect_err("expected error");

    assert!(matches!(
        multiplicity_error,
        CodecError::NotImplemented(message)
            if message.contains("test:curve#high-multiplicity")
                && message.contains("knot multiplicity")
    ));
}

/// A cylinder-like surface, periodic in both parameter directions. The `u`
/// axis carries four degree-two poles on a full circle; the `v` axis carries
/// three degree-one poles along the height.
fn periodic_surface(periodic: [bool; 2]) -> cadmpeg_ir::geometry::nurbs::NurbsSurface {
    use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
    let rows = (0..4)
        .map(|u| {
            let angle = std::f64::consts::FRAC_PI_2 * f64::from(u);
            (0..3)
                .map(|v| cadmpeg_ir::math::Point3::new(angle.cos(), angle.sin(), f64::from(v)))
                .collect()
        })
        .collect();
    NurbsSurface::new(
        NurbsSurfaceAxis::new(2, vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0], periodic[0]),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 2.0, 3.0], periodic[1]),
        NurbsPoleGrid::Polynomial { rows },
        false,
    )
    .expect("the periodic surface admits")
}

#[test]
fn a_non_periodic_nurbs_surface_keeps_its_periodic_bytes_zero() {
    use super::carrier::write_nurbs_surface;

    let surface = periodic_surface([false, false]);
    let mut bytes = Vec::new();
    write_nurbs_surface(
        &mut bytes,
        2,
        &surface,
        &mut 3,
        0.001,
        "test:surface#open",
        "test",
    )
    .expect("a non-periodic surface writes");
    assert_eq!(bytes.get(23..25), Some(&[0x00, 0x7e][..]));
    assert_eq!(
        bytes.get(27..29),
        Some(&[0, 0][..]),
        "an open surface states both periodic logics as zero"
    );
}

#[test]
fn a_reversed_torus_states_a_negative_major_radius_that_reads_back_reversed() {
    use cadmpeg_ir::geometry::analytic::TorusSurface;

    let standard = TorusSurface::try_new(
        Point3::new(10.0, -20.0, 5.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        40.0,
        8.0,
    )
    .expect("a torus");
    let reversed = TorusSurface::with_parameter_frame_reversed(
        standard.center(),
        *standard.frame(),
        standard.major_radius(),
        standard.minor_radius(),
        true,
    );
    let geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(reversed));
    let (_, values) = surface_values(
        &geometry,
        surface_reference(&SolvedSurfaceGeometry::Torus(reversed)),
        0.001,
        "SLDPRT",
    )
    .expect("a compact torus");
    assert!(values[6] < 0.0, "{values:?}");
    let Ok(crate::geometry::Analytic::Surface {
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(read)),
        negative_major: true,
    }) = crate::geometry::analytic(crate::records::node_type::TORUS, &values)
    else {
        panic!("the values read back as a reversed torus");
    };
    assert!(read.parameter_frame_reversed());
    assert!((read.major_radius().get() - 40.0).abs() <= 1e-9);
    assert!((read.minor_radius().get() - 8.0).abs() <= 1e-9);
}
