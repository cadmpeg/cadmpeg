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

use crate::writer::{mark_curve_descendants, CurveLookup};
use crate::IgesVersion;

fn curve_id(at: usize) -> CurveId {
    CurveId::try_from(format!("test:model:curve#{at:06}")).expect("identity grammar")
}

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
        ir.geometry
            .curves
            .push(Curve::new(curve_id(at), CurveGeometry::Solved(geometry)));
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
    let lookup = CurveLookup::new(&ir);
    mark_curve_descendants(&lookup, &curve_id(0), &mut consumed)
        .expect("the marks of a long chain");
    assert_eq!(consumed.len(), depth + 1);
}

#[test]
fn composites_that_list_each_other_are_refused() {
    let mut ir = chain(2);
    let CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. }) =
        ir.geometry.curves[0].geometry.clone()
    else {
        panic!("the first curve of the chain is a composite")
    };
    let mut back = segments[0].clone();
    back.curve = curve_id(0);
    ir.geometry.curves[1].geometry = CurveGeometry::Solved(SolvedCurveGeometry::Composite {
        segments: vec![back].try_into().expect("one segment"),
        self_intersect: None,
    });
    let Err(unwritten) = super::synthesize(&ir, IgesVersion::V5_3) else {
        panic!("a cycle of composites was written")
    };
    assert!(
        matches!(unwritten.error, CodecError::Malformed(_)),
        "{}",
        unwritten.error
    );
}
