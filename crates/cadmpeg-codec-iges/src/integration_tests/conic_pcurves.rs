// SPDX-License-Identifier: Apache-2.0
//! Faces whose boundary states circle parameter curves across an IGES write
//! round trip.

use std::f64::consts::TAU;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::pcurve::{CirclePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::ids::PcurveId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::topology::PcurveUse;
use cadmpeg_ir::units::FiniteVector;
use cadmpeg_ir::CadIr;
use cadmpeg_measure::test_support::round_trip::measures_agree;
use cadmpeg_test_support::solids::CYLINDER_RADIUS;

use crate::loss::IgesLossCode;
use crate::test_support::plan_at;
use crate::test_support::test_closed_cylinder::solid_cylinder;
use crate::{IgesCodec, IgesVersion};

/// The solid cylinder whose bottom and top cap boundaries each state the
/// circle of the cap's edge in the cap's plane: centre `(0, 0)`, axes `u`
/// and `v`, the cylinder's radius, and the edge circle's angle as its
/// parameter.
fn cylinder_with_circle_pcurves() -> CadIr {
    let mut ir = solid_cylinder();
    for cap in ["bottom", "top"] {
        let id = PcurveId::mint(format!("test:model:pcurve#{cap}")).expect("identity grammar");
        ir.geometry.pcurves.push(Pcurve {
            id: id.clone(),
            geometry: PcurveGeometry::Circle(
                CirclePcurve::try_new(
                    Point2::new(0.0, 0.0),
                    Point2::new(1.0, 0.0),
                    Point2::new(0.0, 1.0),
                    CYLINDER_RADIUS,
                )
                .expect("a circle"),
            ),
            metadata: PcurveMetadata::general(None, FiniteVector::new([0.0, TAU]), None),
        });
        let coedge = ir
            .geometry
            .coedges
            .iter_mut()
            .find(|coedge| coedge.id.as_str().ends_with(&format!("#{cap}")))
            .expect("the cap coedge");
        coedge.pcurves.push(PcurveUse {
            pcurve: id,
            isoparametric: None,
            parameter_range: None,
        });
    }
    ir.geometry
        .pcurves
        .sort_by(|left, right| left.id.cmp(&right.id));
    ir
}

/// Both caps keep their faces, each closed cap boundary runs its parameter
/// curve in the direction of its edge use, and the cylinder keeps its
/// measured volume, area and centroid.
#[test]
fn caps_bounded_by_circle_pcurves_keep_their_faces() {
    let ir = cylinder_with_circle_pcurves();
    let plan = plan_at(IgesVersion::V5_3, &ir, None).expect("plan the cylinder");
    let mut output = Vec::new();
    let report = plan.write_to(&mut output).expect("write the cylinder");
    assert!(
        !report
            .losses
            .iter()
            .any(|loss| loss.code == IgesLossCode::WriterFaceOmitted.kind()),
        "{:?}",
        report.losses
    );
    let decoded = IgesCodec
        .decode(&mut Cursor::new(output), &DecodeOptions::default())
        .expect("decode the written cylinder");
    assert_eq!(decoded.ir().geometry.faces.len(), 3);
    assert!(
        !decoded.report().losses.iter().any(|loss| {
            loss.code == IgesLossCode::BoundaryPcurveDisagrees.kind()
                || loss.code == IgesLossCode::BoundaryWindingUnresolved.kind()
        }),
        "{:?}",
        decoded.report().losses
    );
    let validation =
        cadmpeg_ir::validate_neutral(decoded.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
    measures_agree("cylinder", &ir, decoded.ir())
        .expect("the round trip keeps its measured geometry");
}
