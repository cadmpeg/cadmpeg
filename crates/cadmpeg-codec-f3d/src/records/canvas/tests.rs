// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;

#[test]
fn canvas_image_borrowed_wire_matches_owned_wire_bytes() {
    let image = crate::test_support::canvas::canvas_image_fixture();
    let owned = super::DesignCanvasImageWire::from(image.clone());
    assert_eq!(json::to_vec(&image).unwrap(), json::to_vec(&owned).unwrap());
}

#[test]
fn canvas_image_native_retained_limit_refuses_before_record_clone() {
    let image = crate::test_support::canvas::canvas_image_fixture();
    crate::test_support::native_fixture::assert_borrowed_native_retained_limit(
        &image,
        "design_canvas_images",
        &super::CANVAS_IMAGE_CLONE_COUNT,
    );
}

#[test]
fn canvas_geometry_payload_decodes_opacity_and_plane_frame() {
    use crate::records::canvas::DesignCanvasGeometryPayload;
    use cadmpeg_ir::math::{Point3, Vector3};
    let mut payload = [0; 77];
    payload[..4].copy_from_slice(&0.75f32.to_le_bytes());
    for (offset, value) in [
        (5, 1.0f64),
        (13, 2.0),
        (21, 3.0),
        (29, 1.0),
        (37, 0.0),
        (45, 0.0),
        (53, 0.0),
        (61, 0.0),
        (69, 1.0),
    ] {
        payload[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }

    assert_eq!(
        DesignCanvasGeometryPayload::try_from(payload.as_slice())
            .ok()
            .map(|payload| {
                let (opacity, frame) = payload.decoded();
                (
                    opacity,
                    frame.origin().get(),
                    *frame.u_axis().as_raw(),
                    *frame.v_axis().as_raw(),
                )
            }),
        Some((
            0.75,
            Point3::new(10.0, 20.0, 30.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        ))
    );

    payload[4] = 1;
    assert!(DesignCanvasGeometryPayload::try_from(payload.as_slice()).is_err());
    payload[4] = 0;
    payload[53..61].copy_from_slice(&1.0f64.to_le_bytes());
    assert!(DesignCanvasGeometryPayload::try_from(payload.as_slice()).is_err());
    payload[53..61].copy_from_slice(&0.0f64.to_le_bytes());
    payload[29..37].copy_from_slice(&f64::NAN.to_le_bytes());
    assert!(DesignCanvasGeometryPayload::try_from(payload.as_slice()).is_err());
    payload[29..37].copy_from_slice(&1.0f64.to_le_bytes());
    payload[5..13].copy_from_slice(&1.0e308f64.to_le_bytes());
    assert!(DesignCanvasGeometryPayload::try_from(payload.as_slice()).is_err());
}

#[test]
fn canvas_placement_preserves_ordered_corners_in_model_space() {
    use crate::records::canvas::DesignCanvasBounds;
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    use cadmpeg_ir::units::PerpendicularUnitPlaneFrame;
    const EPS_CORNER: f64 = 1.0e-10;
    let plane = PerpendicularUnitPlaneFrame::new(
        Point3::new(10.0, 20.0, 30.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    )
    .unwrap();
    for (e, f) in [
        ((5.0, 0.0), (0.0, 2.0)),
        ((-5.0, 0.0), (0.0, 2.0)),
        ((5.0, 0.0), (0.0, -2.0)),
        ((-5.0, 0.0), (0.0, -2.0)),
        ((0.0, 5.0), (-2.0, 0.0)),
        ((0.0, -5.0), (2.0, 0.0)),
        ((3.0, 4.0), (-8.0, 6.0)),
        ((-3.0, -4.0), (-8.0, 6.0)),
    ] {
        let a = Point2::new(3.0, -1.0);
        let b = Point2::new(a.u + e.0, a.v + e.1);
        let c = Point2::new(a.u + f.0, a.v + f.1);
        let d = Point2::new(b.u + f.0, b.v + f.1);
        let segments = [[a, b], [c, d]];
        let native = DesignCanvasBounds::try_from(segments).unwrap();
        assert_eq!(native.segments(), segments);
        let (frame, bounds) = native.image_placement(plane).unwrap();
        let [minimum, maximum] = bounds.corners().map(cadmpeg_ir::units::FinitePoint2::get);
        assert_eq!(minimum, Point2::new(0.0, 0.0));
        for (uv, expected) in [
            ((0.0, 0.0), a),
            ((maximum.u, 0.0), b),
            ((0.0, maximum.v), c),
            ((maximum.u, maximum.v), d),
        ] {
            let actual = frame
                .origin()
                .get()
                .translated(*frame.u_axis().as_raw(), uv.0)
                .translated(*frame.v_axis().as_raw(), uv.1);
            let expected = Point3::new(10.0, 20.0 + 10.0 * expected.u, 30.0 + 10.0 * expected.v);
            assert!(
                actual.distance(expected) < EPS_CORNER,
                "{actual:?} != {expected:?}"
            );
        }
    }
}

#[test]
fn canvas_bounds_reject_nonrectangles_and_nonfinite_coordinates() {
    use crate::records::canvas::DesignCanvasBounds;
    use cadmpeg_ir::math::Point2;
    for segments in [
        [
            [Point2::new(0.0, 0.0), Point2::new(0.0, 0.0)],
            [Point2::new(0.0, 1.0), Point2::new(0.0, 1.0)],
        ],
        [
            [Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
            [Point2::new(0.5, 1.0), Point2::new(1.5, 1.0)],
        ],
        [
            [Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
            [Point2::new(0.0, 1.0), Point2::new(2.0, 1.0)],
        ],
    ] {
        assert!(DesignCanvasBounds::try_from(segments).is_err());
    }
    for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(DesignCanvasBounds::try_from([
            [Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
            [Point2::new(0.0, 1.0), Point2::new(invalid, 1.0)],
        ])
        .is_err());
    }
}
