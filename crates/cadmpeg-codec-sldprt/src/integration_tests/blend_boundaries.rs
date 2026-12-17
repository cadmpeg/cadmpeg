// SPDX-License-Identifier: Apache-2.0
//! Boundary completion through native EDGE references.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::SolvedCurveGeometry;

use crate::test_support::container::sldprt_with_body;
use crate::SldprtCodec;

#[test]
fn edge_blend_bound_reference_replaces_unknown_curve() {
    for boundary in [0, 1] {
        let result = SldprtCodec
            .decode(
                &mut Cursor::new(sldprt_with_body(
                    &crate::test_support::parasolid::blend_bound_edge_body(boundary),
                )),
                &DecodeOptions::default(),
            )
            .unwrap();
        let ir = result.ir();
        let curve = ir
            .geometry
            .curves
            .iter()
            .find(|c| c.id.as_str().ends_with("#unknown-195"))
            .expect("projected reference carrier");
        assert!(ir
            .geometry
            .edges
            .iter()
            .any(|edge| edge.curve() == Some(&curve.id)));
        assert!(matches!(
            curve.geometry.solved(),
            Some(SolvedCurveGeometry::Nurbs(_))
        ));
        assert_eq!(
            ir.geometry
                .curves
                .iter()
                .filter(|c| c.id == curve.id)
                .count(),
            1
        );
        let report = cadmpeg_ir::validate::validate_neutral(ir).unwrap();
        assert!(!report.findings.iter().any(|f| f.rule.as_str()
            == "carriers_parameterization.orphan-carrier"
            && f.entity.as_deref() == Some(curve.id.as_str())));
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.contains("GEOMETRIC_OWNER")));
    }
}

#[test]
fn geometric_owner_keeps_family_loss_when_all_links_have_carriers() {
    use cadmpeg_parasolid::test_support::parasolid::sequence::{sequence_of, F};
    let mut nodes = crate::test_support::parasolid::triangle_nodes();
    let (records, start) = sequence_of(&[(141, 196, vec![F::P(60), F::P(1), F::P(1), F::P(60)])]);
    nodes.raw(&records[start..records.len() - 4]);
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&nodes.stream_body())),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert!(!result.ir().geometry.points.is_empty());
    let loss = result
        .report()
        .losses
        .iter()
        .find(|loss| loss.message.contains("GEOMETRIC_OWNER"))
        .expect("owner family loss");
    assert_eq!(
        loss.message,
        "the stream frames 1 GEOMETRIC_OWNER node(s) with no neutral transfer"
    );
}
