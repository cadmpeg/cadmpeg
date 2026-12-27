// SPDX-License-Identifier: Apache-2.0
//! Complete semantic-writer vertex records through the decoder.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

const EPS_VALUE: f64 = 1.0e-12;

#[test]
fn emitted_vertex_records_keep_body_ownership_and_optional_tolerance() {
    for tolerance in [
        None,
        Some(cadmpeg_ir::scalar::PositiveLength::new(0.125).unwrap()),
    ] {
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        for vertex in &mut ir.geometry.vertices {
            vertex.tolerance = tolerance;
        }
        let stream = cadmpeg_parasolid::xt::encode::write_transmit_stream(
            &ir,
            &crate::writer::emitter_profile(
                cadmpeg_parasolid::xt::encode::SchemaDiscriminant::SchSw33103,
                0.001,
            ),
        )
        .unwrap();
        let mut native = crate::test_support::container::outer_header();
        native.extend(crate::test_support::container::make_block(
            0x20,
            "Contents/Config-0-Partition",
            &stream,
        ));
        let decoded = crate::SldprtCodec
            .decode(&mut Cursor::new(native), &DecodeOptions::default())
            .unwrap();
        let geometry = &decoded.ir().geometry;
        assert_eq!(geometry.bodies.len(), 1, "{:?}", decoded.report().losses);
        assert_eq!(geometry.faces.len(), 6);
        assert_eq!(geometry.edges.len(), 12);
        assert_eq!(geometry.vertices.len(), 8);
        assert!(cadmpeg_check::validate::validate_neutral(decoded.ir())
            .unwrap()
            .is_ok());
        for vertex in &geometry.vertices {
            match (vertex.tolerance, tolerance) {
                (None, None) => {}
                (Some(actual), Some(expected)) => {
                    assert!((actual.get() - expected.get()).abs() < EPS_VALUE);
                }
                other => panic!("vertex tolerance changed: {other:?}"),
            }
        }
    }
}
