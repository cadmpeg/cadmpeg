// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::test_support::procedural::curve_bounded_sample;

#[test]
fn sampled_fallback_preserves_implicit_outer() {
    for implicit_outer in [true, false] {
        let (ir, sampled) = curve_bounded_sample(implicit_outer);
        let mut owners = Owners::new(&ir);
        owners.sampled = Some(&sampled);
        let face = &ir.geometry.faces[0];
        let surface = owners.surface(face.surface.as_str()).unwrap();
        let carrier = Carrier::resolve_in(&owners, surface, Placement::identity()).unwrap();
        assert_eq!(carrier.implicit_outer, implicit_outer);
        assert_eq!(carrier.face_surface.id, face.surface);
        if implicit_outer {
            assert!(matches!(
                carrier.chart(),
                Err(MeasureFailure::Unavailable {
                    reason: UnavailableReason::CarrierProceduralUnevaluated,
                    ..
                })
            ));
            let ctx = crate::test_support::builders::service_context();
            let pass = crate::budget::PassAllowance::new(1 << 30);
            let slice = pass.face_slice();
            let eval = crate::context::Eval {
                ctx: &ctx,
                index: &owners.index,
                work: &slice,
            };
            let edges = crate::fast_map();
            let result = crate::face::FaceInput {
                work: crate::context::Work::Row,
                owners: &owners,
                edges: &edges,
                fidelity: None,
                body: None,
                placement: Ok(Placement::identity()),
                flux_origin: None,
            }
            .measure(&eval, face)
            .expect("measurement completes");
            assert!(matches!(
                result.row.measures.area(),
                crate::value::Quantity::Unavailable(value)
                    if value.reason() == UnavailableReason::CarrierProceduralUnevaluated
            ));
            ctx.finish_session().expect("session stays unrefused");
            assert!(!carrier
                .chain
                .iter()
                .any(|item| item == "procedural:sampled"));
        } else {
            assert!(matches!(carrier.chart().unwrap(), Chart::Nurbs(_)));
            assert_eq!(carrier.chain[0], "procedural:sampled");
        }
    }
}
