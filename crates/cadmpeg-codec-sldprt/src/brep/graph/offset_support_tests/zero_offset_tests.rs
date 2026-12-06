// SPDX-License-Identifier: Apache-2.0
use super::*;

#[test]
fn compact_zero_offset_validity_controls_emission_and_loss() {
    use crate::test_support::parasolid::{offset_surface_carrier, plane_carrier};
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for status in *b"VI" {
        let mut bytes = offset_surface_carrier(3, 20, 0.0);
        bytes[19] = status;
        bytes.extend(plane_carrier(
            20,
            [0.0; 3],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
        ));
        let carriers = super::super::super::index::scan_carriers(&ctx, &bytes).unwrap();
        let mut out = Brep::default();
        let mut annotations = AnnotationBuilder::new();
        let source = StreamHandle::new(cadmpeg_ir::stream_name!("offset-fixture"));
        let surface = ensure_surface_support(
            &mut BrepSink {
                ctx: &ctx,
                solves: None,
                out: &mut out,
            },
            3,
            &carriers,
            &HashMap::new(),
            &mut annotations,
            &source,
            &mut HashSet::new(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(out.procedural_surfaces.len(), usize::from(status == b'V'));
        if status == b'I' {
            assert!(matches!(
                out.surfaces
                    .iter()
                    .find(|s| s.id == surface)
                    .unwrap()
                    .geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
            ));
        }
        let decoded = super::super::decode_body(
            &ctx,
            &bytes,
            &cadmpeg_ir::stream_name!("offset-fixture"),
            false,
        )
        .unwrap();
        assert_eq!(
            decoded
                .losses
                .iter()
                .any(|loss| loss.code.local_code() == "geometry.offset-validity-unresolved"),
            status == b'I'
        );
    }
}

#[test]
fn valid_zero_offset_keeps_negative_plane_parameters_and_nested_offset() {
    let mut plane = prefix(b'-');
    plane.extend([F::V([0.0; 3]), F::V([0.0, 0.0, 1.0]), F::V([1.0, 0.0, 0.0])]);
    let mut zero = offset(20, 0.0);
    zero[7] = F::C(b'V');
    let (ir, surface) = emit_support(&[(60, 3, zero.clone()), (50, 20, plane)], None);
    let support = &ir
        .geometry
        .surfaces
        .iter()
        .find(|s| s.id != surface)
        .unwrap()
        .id;
    assert_eq!(
        point(&ir, &surface, 0.25, 0.75),
        point(&ir, support, 0.25, 0.75)
    );
    let index = cadmpeg_ir::index::ModelIndex::build(&ir);
    let partials = |id| {
        cadmpeg_ir::eval::model_surface_partials_by_id(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &index,
            id,
            0.25,
            0.75,
        )
        .unwrap()
        .into_raw()
    };
    let base = partials(support);
    let evaluated = partials(&surface);
    assert_eq!(evaluated.du.cross(evaluated.dv), base.du.cross(base.dv));
    let mut plane = prefix(b'+');
    plane.extend([F::V([0.0; 3]), F::V([0.0, 0.0, 1.0]), F::V([1.0, 0.0, 0.0])]);
    let (ir, surface) = emit_support(
        &[(60, 3, offset(4, 0.0025)), (60, 4, zero), (50, 20, plane)],
        None,
    );
    assert_eq!(ir.geometry.procedural_surfaces.len(), 2);
    assert_eq!(
        point(&ir, &surface, 0.25, 0.75),
        Point3::new(0.25, 0.75, 2.5)
    );
}
