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
    let Ok(crate::geometry::Analytic::Surface(SurfaceGeometry::Solved(
        SolvedSurfaceGeometry::Torus(read),
    ))) = crate::geometry::analytic(crate::records::node_type::TORUS, &values)
    else {
        panic!("the values read back as a reversed torus");
    };
    assert!(read.parameter_frame_reversed());
    assert!((read.major_radius().get() - 40.0).abs() <= 1e-9);
    assert!((read.minor_radius().get() - 8.0).abs() <= 1e-9);
}
