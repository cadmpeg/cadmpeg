// SPDX-License-Identifier: Apache-2.0
//! Placed bodies with carriers that a construction states.

use cadmpeg_ir::codec::write::target::TargetRequest;
use cadmpeg_ir::codec::write::EncodeInput;
use cadmpeg_ir::geometry::pcurve::{
    LinePcurve, Pcurve, PcurveGeneralForm, PcurveGeometry, PcurveMetadata,
};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::ExactSurfacePayload;
use cadmpeg_ir::geometry::{
    CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, PcurveId, ProceduralCurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{Coedge, CoedgeUseCurve, ParameterInterval, PcurveUse, Sense};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::model::id;

use crate::test_support::decode_bytes;

/// The coedge that runs along the first edge of the cube.
fn first_coedge(ir: &mut CadIr) -> &mut Coedge {
    let edge = &ir.geometry.edges[0].id;
    let mut coedges = ir.geometry.coedges.iter_mut();
    coedges
        .find(|coedge| coedge.edge == *edge && coedge.sense == Sense::Forward)
        .expect("each edge has a forward coedge")
}

/// Gives the first coedge its own constructed curve, with its solved line
/// where `solved`.
fn own_curve(ir: &mut CadIr, solved: bool) {
    let construction = id(ProceduralCurveId::mint, "procedural-curve", "own");
    let mut curve = ir.geometry.curves[0].clone();
    let CurveGeometry::Solved(line) = curve.geometry else {
        panic!("the cube has solved curves");
    };
    curve.id = id(CurveId::mint, "curve", "own");
    curve.geometry = CurveGeometry::Procedural {
        construction: construction.clone(),
        cache: solved.then_some(line),
    };
    ir.geometry.curves.push(curve);
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        construction,
        ProceduralCurveDefinition::Exact { cache: None },
    ));
    first_coedge(ir).use_curve = Some(CoedgeUseCurve {
        curve: id(CurveId::mint, "curve", "own"),
        parameter_range: ParameterInterval::new([0.0, 10.0]).unwrap(),
    });
}

/// Gives the first coedge a parameter curve whose support has no shape.
fn unknown_support(ir: &mut CadIr) {
    let mut support = ir.geometry.surfaces[0].clone();
    support.id = id(SurfaceId::mint, "surface", "support");
    support.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
    ir.geometry.surfaces.push(support);
    let mut form = PcurveGeneralForm::new(None, None, None);
    form.support_surface = Some(id(SurfaceId::mint, "surface", "support"));
    ir.geometry.pcurves.push(Pcurve {
        id: id(PcurveId::mint, "pcurve", "own"),
        geometry: PcurveGeometry::Line(
            LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).unwrap(),
        ),
        metadata: PcurveMetadata::General { form },
    });
    first_coedge(ir).pcurves.push(PcurveUse {
        pcurve: id(PcurveId::mint, "pcurve", "own"),
        isoparametric: None,
        parameter_range: None,
    });
}

/// States the plane of the first face by a construction that fits it.
fn constructed_face(ir: &mut CadIr) {
    let construction = id(ProceduralSurfaceId::mint, "procedural-surface", "face");
    let face = ir.geometry.faces[0].surface.clone();
    let mut surfaces = ir.geometry.surfaces.iter_mut();
    let surface = surfaces.find(|surface| surface.id == face).unwrap();
    let SurfaceGeometry::Solved(plane) = surface.geometry.clone() else {
        panic!("the cube has solved surfaces");
    };
    surface.geometry = SurfaceGeometry::Procedural {
        construction: construction.clone(),
        cache: Some(plane),
    };
    let mut procedural = ProceduralSurface::new(
        construction,
        ProceduralSurfaceDefinition::Exact(
            ExactSurfacePayload::try_new(Some([[0.0, 10.0]; 2]), None).unwrap(),
        ),
        None,
    );
    procedural.set_cache_fit_tolerance(Some(1.0e-4)).unwrap();
    ir.geometry.procedural_surfaces.push(procedural);
}

/// The losses of a write of `ir`, and the corners of the bodies that the file
/// holds in x, with the number of its faces.
fn written(ir: &CadIr) -> (Vec<LossNote>, [f64; 2], usize) {
    let mut encoded = Vec::new();
    let report = crate::test_support::plan_fixture_with_native_envelope(
        EncodeInput::new(ir, None),
        TargetRequest::Unnamed,
    )
    .and_then(|plan| plan.write_to(&mut encoded))
    .unwrap();
    let decoded = decode_bytes(encoded);
    let geometry = &decoded.ir().geometry;
    let x = geometry.points.iter().map(|point| point.position().get().x);
    (
        report.losses.clone(),
        [
            x.clone().fold(f64::INFINITY, f64::min),
            x.fold(f64::NEG_INFINITY, f64::max),
        ],
        geometry.faces.len(),
    )
}

/// `ir` with its body moved by 30 mm along x.
fn placed(mut ir: CadIr) -> CadIr {
    ir.geometry.bodies[0].transform = Some(
        Transform::affine([
            [1.0, 0.0, 0.0, 30.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .unwrap(),
    );
    ir
}

/// A placement moves the solved form of a constructed carrier, and a support
/// that only a parameter curve states keeps no body out. The write of the
/// placed body reports what the write of the same body in place does.
#[test]
fn a_placed_body_on_constructed_carriers_is_written_with_the_losses_of_one_in_place() {
    type Change = fn(&mut CadIr);
    let models: [(&str, Change); 3] = [
        ("the own curve of a coedge", |ir| own_curve(ir, true)),
        ("the support of a parameter curve", unknown_support),
        ("the surface of a face", constructed_face),
    ];
    for (name, state) in models {
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        state(&mut ir);
        let codes = |losses: Vec<LossNote>| -> Vec<_> {
            losses.into_iter().map(|loss| loss.code).collect()
        };
        let (losses, span, faces) = written(&ir);
        assert_eq!((span, faces), ([0.0, 10.0], 6), "{name}: {losses:#?}");
        let in_place = codes(losses);
        let (losses, span, faces) = written(&placed(ir));
        assert_eq!((span, faces), ([30.0, 40.0], 6), "{name}: {losses:#?}");
        assert_eq!(codes(losses), in_place, "{name}");
    }
}

#[test]
fn a_placed_coedge_loses_its_own_curve_where_that_has_no_solved_form() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    own_curve(&mut ir, false);
    let coedge = first_coedge(&mut ir).id.clone();
    let (losses, span, faces) = written(&placed(ir));
    assert_eq!((span, faces), ([30.0, 40.0], 6), "{losses:#?}");
    assert!(
        super::loss(&losses, "value.unwritable")
            .is_some_and(|loss| loss.message.contains(coedge.as_str())),
        "{losses:#?}"
    );
}
