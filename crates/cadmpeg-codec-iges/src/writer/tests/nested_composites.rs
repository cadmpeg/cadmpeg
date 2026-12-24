// SPDX-License-Identifier: Apache-2.0
//! A chain of composite curves, each with the next one as its one segment.

use std::collections::BTreeSet;

use cadmpeg_core::decode::ResourceDimension;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::analytic::LineCurve;
use cadmpeg_ir::geometry::{
    CompositeCurveSegment, CompositeCurveTransition, Curve, CurveGeometry, SolvedCurveGeometry,
};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::CadIr;

use crate::writer::mark_curve_descendants;
use crate::IgesVersion;

fn curve_id(at: usize) -> CurveId {
    CurveId::try_from(format!("test:model:curve#{at:06}")).expect("identity grammar")
}

/// A line under `depth` composite curves; the outermost is curve 0.
fn chain(depth: usize) -> CadIr {
    let mut ir = CadIr::empty();
    for at in 0..=depth {
        let geometry = if at == depth {
            let line = LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0));
            SolvedCurveGeometry::Line(line.expect("a line"))
        } else {
            let segment = CompositeCurveSegment {
                curve: curve_id(at + 1),
                same_sense: true,
                transition: CompositeCurveTransition::Continuous,
            };
            SolvedCurveGeometry::Composite {
                segments: vec![segment].try_into().expect("one segment"),
                self_intersect: None,
            }
        };
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: curve_id(at),
            geometry: CurveGeometry::Solved(geometry),
            source_object: None,
        });
    }
    ir.finalize();
    ir
}

#[test]
fn a_chain_of_composites_past_the_depth_limit_is_refused_as_a_resource() {
    let depth = 4000;
    let ir = chain(depth);
    let Err(unwritten) = super::synthesize(&ir, IgesVersion::V5_3) else {
        panic!("a chain past the depth limit was written")
    };
    let CodecError::ResourceLimit(limit) = unwritten.error else {
        panic!("{}", unwritten.error)
    };
    assert_eq!(limit.dimension, ResourceDimension::RecursionDepth);

    let mut consumed = BTreeSet::new();
    mark_curve_descendants(&ir, &curve_id(0), &mut consumed).expect("the marks of a long chain");
    assert_eq!(consumed.len(), depth + 1);
}
