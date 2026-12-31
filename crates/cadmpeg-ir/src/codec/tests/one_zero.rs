// SPDX-License-Identifier: Apache-2.0

use super::decoded;
use crate::codec::DecodeResult;
use crate::examples::unit_cube;
use crate::report::strictness::Strictness;
use cadmpeg_core::decode::{DecodeContext, DecodePolicy};

#[test]
fn finalized_decode_holds_one_zero_in_point_coordinates() {
    use crate::ids::TessellationId;
    use crate::math::{Point3, Vector3};
    use crate::scalar::FinitePoint3;
    use crate::tessellation::{Tessellation, TessellationMesh};
    use cadmpeg_core::decode::DecodeArena;

    for zero in [0.0, -0.0] {
        let mut ir = unit_cube().expect("valid unit cube fixture");
        let id = ir.geometry.points[0].id.clone();
        ir.geometry.points[0].set_position(
            FinitePoint3::new(Point3::new(zero, zero, zero)).expect("finite coordinates"),
        );
        let mesh = TessellationMesh::from_list_lanes(
            vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
            ],
            vec![[0, 1, 2]],
            Some(vec![Vector3::new(zero, -1.0, zero); 3]),
        )
        .unwrap();
        ir.model.tessellations.push(
            Tessellation::new(
                TessellationId::mint("test:mesh:tessellation#zero").unwrap(),
                mesh,
                Vec::new(),
            )
            .unwrap(),
        );
        let mut before = ir.clone();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let result = DecodeResult::from_decoded(
            &ctx,
            decoded(ir),
            crate::format_id!("test"),
            &Strictness::default(),
            crate::codec::ContentDigest::Record,
        )
        .unwrap();
        ctx.finish_session().unwrap();

        let point = result
            .ir()
            .geometry
            .points
            .iter()
            .find(|point| point.id == id)
            .unwrap();
        let position = point.position();
        assert_eq!(position.x.to_bits(), 0.0_f64.to_bits());
        assert_eq!(position.y.to_bits(), 0.0_f64.to_bits());
        assert_eq!(position.z.to_bits(), 0.0_f64.to_bits());
        for normal in result.ir().model.tessellations[0].vertex_normals() {
            assert_eq!(normal.x.to_bits(), 0.0_f64.to_bits());
            assert_eq!(normal.y.to_bits(), (-1.0_f64).to_bits());
            assert_eq!(normal.z.to_bits(), 0.0_f64.to_bits());
        }
        before.set_scope(result.ir().scope());
        assert_eq!(result.ir(), &before);
    }
}
