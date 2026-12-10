// SPDX-License-Identifier: Apache-2.0
//! A loop on a periodic surface whose pcurves state no interval, and whose
//! trims do not meet in the surface parameters as stated, is written with
//! each such pcurve run from its coedge's start and moved by whole periods to
//! start where the trim before it ends.

use std::f64::consts::TAU;

use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::ids::PcurveId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::topology::{EdgeCarrier, PcurveUse};
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::solids::{solid_cylinder, CYLINDER_HEIGHT};

use super::written;

/// Distance in the surface parameters within which two written trims meet.
const TRIM_JOIN: f64 = 1e-9;

/// The shared solid cylinder, its circle edges ranged over one turn, whose
/// side coedges carry line pcurves that state no interval and run their
/// edges' way: the two seam pcurves lie at `seam_u`.
fn cylinder_with_edge_pcurves(seam_u: f64) -> CadIr {
    let mut ir = solid_cylinder();
    for edge in &mut ir.geometry.edges {
        if edge.param_range().is_none() {
            edge.carrier =
                EdgeCarrier::new(edge.curve().cloned(), Some([0.0, TAU])).expect("a bounded edge");
        }
    }
    let lines = [
        ("side-bottom", Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)),
        (
            "side-seam-up",
            Point2::new(seam_u, 0.0),
            Point2::new(0.0, 1.0),
        ),
        (
            "side-top",
            Point2::new(0.0, CYLINDER_HEIGHT),
            Point2::new(1.0, 0.0),
        ),
        (
            "side-seam-down",
            Point2::new(seam_u, 0.0),
            Point2::new(0.0, 1.0),
        ),
    ];
    for (key, origin, direction) in lines {
        let pcurve = Pcurve {
            id: PcurveId::mint(format!("test:model:pcurve#{key}")).expect("identity grammar"),
            geometry: PcurveGeometry::Line(
                LinePcurve::try_new(origin, direction).expect("a line pcurve"),
            ),
            metadata: PcurveMetadata::general(None, None, None),
        };
        let coedge = ir
            .geometry
            .coedges
            .iter_mut()
            .find(|coedge| coedge.id.as_str() == format!("test:model:coedge#{key}"))
            .expect("the side coedge");
        coedge.pcurves = vec![PcurveUse {
            pcurve: pcurve.id.clone(),
            isoparametric: None,
            parameter_range: None,
        }];
        ir.geometry.pcurves.push(pcurve);
    }
    ir.finalize();
    ir
}

/// The surface parameters at the start and end of `coedge`'s first pcurve
/// use, in the coedge's direction.
fn trim_ends(ir: &CadIr, coedge: &cadmpeg_ir::topology::Coedge) -> [Point2; 2] {
    let use_ = coedge.pcurves.first().expect("a written trim");
    let pcurve = ir
        .geometry
        .pcurves
        .iter()
        .find(|pcurve| pcurve.id == use_.pcurve)
        .expect("the trim's pcurve");
    let [start, end] = use_
        .parameter_range
        .map(cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::endpoints)
        .or_else(|| {
            pcurve
                .parameter_range()
                .map(cadmpeg_ir::units::FiniteVector::get)
        })
        .expect("a written trim interval");
    [start, end].map(|parameter| {
        cadmpeg_ir::eval::decode::pcurve_uv(
            EvaluationAdmission::Standard,
            &pcurve.geometry,
            parameter,
        )
        .expect("a trim point")
        .get()
    })
}

/// Each trim of each written loop ends where the next one starts.
fn assert_loops_meet(label: &str, ir: &CadIr) {
    for loop_ in &ir.geometry.loops {
        let ends = loop_
            .coedges()
            .iter()
            .map(|id| {
                let coedge = ir
                    .geometry
                    .coedges
                    .iter()
                    .find(|coedge| &coedge.id == id)
                    .expect("the loop's coedge");
                trim_ends(ir, coedge)
            })
            .collect::<Vec<_>>();
        for (index, [_, end]) in ends.iter().enumerate() {
            let [start, _] = ends[(index + 1) % ends.len()];
            assert!(
                (end.u - start.u).abs() <= TRIM_JOIN && (end.v - start.v).abs() <= TRIM_JOIN,
                "{label}: loop {} trim {index} ends at {end:?}, the next starts at {start:?}",
                loop_.id
            );
        }
    }
}

/// Both seam pcurves at u = 0, each running up the seam, and the top
/// circle's pcurve running the edge's way on a reversed coedge: the written
/// side loop runs the top circle and the downward seam against their edges,
/// with the upward seam one period over.
#[test]
fn seam_pcurves_at_one_u_are_written_a_period_apart() {
    let ir = cylinder_with_edge_pcurves(0.0);
    let (decoded, losses) = written(&ir);
    assert!(
        !losses.iter().any(|loss| loss.contains("misses")),
        "{losses:#?}"
    );
    assert_eq!(decoded.geometry.faces.len(), 3, "{losses:#?}");
    assert_loops_meet("seam at u = 0", &decoded);
    cadmpeg_measure::test_support::round_trip::measures_agree("seam at u = 0", &ir, &decoded)
        .expect("the round trip keeps its measured geometry");
}

/// Seam pcurves off the seam leave the loop open after any whole-period
/// shift, so the pcurves are written as stated, and the writer reports the
/// trims that miss their edge.
#[test]
fn seam_pcurves_off_the_seam_are_written_as_stated() {
    let ir = cylinder_with_edge_pcurves(1.0);
    let (_, losses) = written(&ir);
    assert!(
        losses
            .iter()
            .any(|loss| loss.contains("test:model:pcurve#side-seam-up") && loss.contains("misses")),
        "{losses:#?}"
    );
}
