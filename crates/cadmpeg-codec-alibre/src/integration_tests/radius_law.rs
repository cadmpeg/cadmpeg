// SPDX-License-Identifier: Apache-2.0
//! The radius law of a variable fillet: the law that each specimen states, and
//! one changed copy of `P04d` for each condition of the proof that can fail.

use std::collections::BTreeMap;

use cadmpeg_core::decode::View;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::dressup::{FilletSet, FilletSize};
use cadmpeg_ir::design::ops::shared::Interpolation;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::blend_rails::BlendRails;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{EdgeId, FaceId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::{EdgeCarrier, ParameterInterval};

use super::history::{has_loss, operation};
use super::{decode, specimens, BOX_HALF_X, BOX_HALF_Y, BOX_HEIGHT, P04D};
use crate::autograph::Autograph;
use crate::design::mint;
use crate::history::{End, Feature, History, Operation};
use crate::loss::AlibreLossCode;
use crate::radius_law::is_linear;
use crate::selections::Selections;

const LAW_FIELD: &str = "definition.operation.value.sets.0.section.size.value.law";

/// The records of the `AUTOGRAPH_DATA` stream of `P04d`.
const RECORDS: [&str; 8] = [
    "#0{512,0,1,0,3,LF,1}",
    "#1{512,0,1,0,3,LF,4}",
    "#2{512,0,1,0,3,LF,3}",
    "#3{512,0,1,0,3,LF,2}",
    "#4{512,0,1,0,3,FF}",
    "#5{512,0,1,0,3,BF}",
    BLEND_RECORD,
    "#0[{513,0,0[#2][#3]}]",
];
const BLEND_RECORD: &str = "#6{512,0,2,0,7,F[{513,0,0[#2][#3]}]}";

#[test]
fn a_specimen_states_a_linear_radius_where_its_blend_proves_it() {
    let mut seen = 0;
    for (name, bytes) in specimens() {
        let law = match name {
            "P04d" | "P04e" | "varfillet_forward" | "varfillet_reversed" => {
                Some(Interpolation::Linear)
            }
            "varfillet_revolve" => None,
            _ => continue,
        };
        seen += 1;
        let result = decode(bytes);
        let FeatureOperation::Fillet(fillet) = operation(result.ir(), "VarFillet3") else {
            panic!("{name}: fillet");
        };
        let [FilletSet::Edges { section, .. }] = fillet.sets.as_slice() else {
            panic!("{name}: one edge set");
        };
        let Some(FilletSize::Variable(stations)) = &section.size else {
            panic!("{name}: variable radius");
        };
        assert_eq!(stations.law, law, "{name}");
        assert_eq!(
            has_loss(&result, AlibreLossCode::HistoryVariableFilletLawUnproven),
            law.is_none(),
            "{name}"
        );
        let annotations =
            cadmpeg_core::serde_erase::json::to_value(&result.source_fidelity().annotations)
                .unwrap();
        assert_eq!(
            annotations.to_string().contains(LAW_FIELD),
            law.is_some(),
            "{name}: the law is a derived field"
        );
    }
    assert_eq!(seen, 5);
}

fn p04d() -> CadIr {
    decode(P04D).ir().clone()
}

/// What the proof states for the fillet of `ir`, with the face records
/// `records` and the edges `signatures`, where the extrusion is a feature
/// before the fillet if `after_extrusion`.
fn proven(ir: &CadIr, records: &[&str], signatures: &[&str], after_extrusion: bool) -> bool {
    let mut stream = Vec::new();
    for record in records {
        stream.extend_from_slice(&u32::try_from(record.len()).unwrap().to_le_bytes());
        stream.extend_from_slice(record.as_bytes());
    }
    let feature = |record, operation| Feature {
        record,
        name: format!("Feature{record}"),
        operation,
    };
    let history = History {
        features: vec![
            feature(
                1,
                Operation::Extrude {
                    cut: Some(false),
                    sketch: 0,
                    end: End::ThroughAll,
                    reversed: false,
                },
            ),
            feature(
                2,
                Operation::Fillet {
                    radius: 0,
                    end_radius: Some(1),
                    edge_signatures: Vec::new(),
                },
            ),
        ],
        indexed: BTreeMap::from([(1, 0), (2, 1)]),
        ..History::default()
    };
    let features = [1_u32, 2].map(|record| mint::<FeatureId>("feature", record).unwrap());
    let autograph = Autograph::parse(View::over_retained(&stream)).unwrap();
    let selections = Selections::new(ir, autograph, &history, &features);
    let signatures = signatures
        .iter()
        .map(|signature| (*signature).to_owned())
        .collect::<Vec<_>>();
    is_linear(
        &BlendRails::new(&ir.geometry),
        &selections,
        &signatures,
        &features[1],
        &features[..usize::from(after_extrusion)],
        ir.tolerances.linear.get(),
    )
    .unwrap()
}

/// What the proof states for `ir` with the records of `P04d`.
fn proven_as_stored(ir: &CadIr) -> bool {
    proven(ir, &RECORDS, &["#0"], true)
}

/// The face that states the face records `text`.
fn face_of(ir: &CadIr, text: &str) -> FaceId {
    let mut attributes = ir.model.attributes.iter();
    attributes
        .find_map(
            |attribute| match (&attribute.target.entity, attribute.values.last()) {
                (AttributeTarget::Face(face), Some(Some(AttributeValue::String(value))))
                    if value == text =>
                {
                    Some(face.clone())
                }
                _ => None,
            },
        )
        .unwrap()
}

/// Gives the face that states the face records `from` the records `to`.
fn restate(ir: &mut CadIr, from: &str, to: &str) {
    let value = ir
        .model
        .attributes
        .iter_mut()
        .filter_map(|attribute| attribute.values.last_mut()?.as_mut())
        .find(|value| matches!(value, AttributeValue::String(text) if text == from))
        .unwrap();
    *value = AttributeValue::String(to.to_owned());
}

/// The edge between the faces `one` and `other`.
fn edge_between(ir: &CadIr, one: &FaceId, other: &FaceId) -> EdgeId {
    let edges = |face: &FaceId| {
        let loops = ir
            .geometry
            .loops
            .iter()
            .filter(|record| record.face == *face);
        let loops = loops.map(|record| &record.id).collect::<Vec<_>>();
        let coedges = ir.geometry.coedges.iter();
        coedges
            .filter(|coedge| loops.contains(&&coedge.owner_loop))
            .map(|coedge| coedge.edge.clone())
            .collect::<Vec<_>>()
    };
    let beside = edges(other);
    edges(one)
        .into_iter()
        .find(|edge| beside.contains(edge))
        .unwrap()
}

/// `P04d` whose rail on the face of record 2 lies `x_face` from the edge, and
/// whose rail on the face of record 3 lies `y_face` from it, by poles that run
/// evenly from the start of the edge to `reach`.
fn with_rails(x_face: &[f64], y_face: &[f64], reach: f64) -> CadIr {
    let mut ir = p04d();
    let blend = face_of(&ir, "[#6]");
    for (records, depths) in [("[#2]", x_face), ("[#3]", y_face)] {
        let rail = edge_between(&ir, &blend, &face_of(&ir, records));
        let degree = u32::try_from(depths.len() - 1).unwrap();
        let poles = depths
            .iter()
            .zip(0..=degree)
            .map(|(depth, step)| {
                let z = reach * f64::from(step) / f64::from(degree);
                if records == "[#2]" {
                    Point3::new(BOX_HALF_X, BOX_HALF_Y - depth, z)
                } else {
                    Point3::new(BOX_HALF_X - depth, BOX_HALF_Y, z)
                }
            })
            .collect::<Vec<_>>();
        let knots = [vec![0.0; poles.len()], vec![1.0; poles.len()]].concat();
        let nurbs = NurbsCurve::from_lanes(degree, knots, poles, None, false).unwrap();
        let mut edges = ir.geometry.edges.iter_mut();
        let edge = edges.find(|edge| edge.id == rail).unwrap();
        let EdgeCarrier::Bounded(id, _) = &edge.carrier else {
            panic!("a bounded rail");
        };
        let id = id.clone();
        edge.carrier =
            EdgeCarrier::Bounded(id.clone(), ParameterInterval::new([0.0, 1.0]).unwrap());
        let mut curves = ir.geometry.curves.iter_mut();
        let curve = curves.find(|curve| curve.id == id).unwrap();
        curve.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs));
    }
    ir
}

#[test]
fn the_unchanged_specimen_and_straight_rails_prove_a_linear_radius() {
    assert!(proven_as_stored(&p04d()));
    assert!(proven_as_stored(&with_rails(
        &[1.0, 3.0],
        &[1.0, 3.0],
        BOX_HEIGHT
    )));
}

#[test]
fn a_smooth_rail_proves_no_law() {
    let smooth = [1.0, 1.0, 3.0, 3.0];
    assert!(!proven_as_stored(&with_rails(&smooth, &smooth, BOX_HEIGHT)));
}

#[test]
fn one_bent_rail_proves_no_law() {
    let ir = with_rails(&[1.0, 2.0, 3.0], &[1.0, 1.5, 3.0], BOX_HEIGHT);
    assert!(!proven_as_stored(&ir));
}

#[test]
fn rails_that_open_unlike_each_other_prove_no_law() {
    let ir = with_rails(&[1.0, 3.0], &[3.0, 1.0], BOX_HEIGHT);
    assert!(!proven_as_stored(&ir));
}

#[test]
fn one_radius_along_the_edge_proves_no_law() {
    let ir = with_rails(&[2.0, 2.0], &[2.0, 2.0], BOX_HEIGHT);
    assert!(!proven_as_stored(&ir));
}

#[test]
fn rails_that_stop_short_of_the_end_prove_no_law() {
    let ir = with_rails(&[1.0, 3.0], &[1.0, 3.0], BOX_HEIGHT - 1.0);
    assert!(!proven_as_stored(&ir));
}

#[test]
fn an_edge_beside_a_curved_face_proves_no_law() {
    let mut ir = p04d();
    let [blend, side] = ["[#6]", "[#2]"].map(|records| {
        let id = face_of(&ir, records);
        let mut faces = ir.geometry.faces.iter();
        faces.find(|face| face.id == id).unwrap().surface.clone()
    });
    let mut surfaces = ir.geometry.surfaces.iter();
    let cone = surfaces.find(|surface| surface.id == blend).unwrap();
    let cone = cone.geometry.clone();
    let mut surfaces = ir.geometry.surfaces.iter_mut();
    surfaces
        .find(|surface| surface.id == side)
        .unwrap()
        .geometry = cone;
    assert!(!proven_as_stored(&ir));
}

#[test]
fn a_face_that_the_records_do_not_bind_to_the_fillet_proves_no_law() {
    let ir = p04d();
    for record in [
        // The face of another state.
        "#6{512,0,1,0,7,F[{513,0,0[#2][#3]}]}",
        // The face of another edge.
        "#6{512,0,2,0,7,F[{513,0,0[#2][#0]}]}",
        // A face that no fillet made.
        "#6{512,0,2,0,3,LF,9}",
    ] {
        let records = RECORDS.map(|stored| {
            if stored == BLEND_RECORD {
                record
            } else {
                stored
            }
        });
        assert!(!proven(&ir, &records, &["#0"], true), "{record}");
    }
}

#[test]
fn a_blend_record_that_names_no_single_face_proves_no_law() {
    // A later feature split the blend.
    let mut ir = p04d();
    restate(&mut ir, "[#6]", "[#6#7]");
    assert!(!proven_as_stored(&ir));
    // Two faces state the record.
    let mut ir = p04d();
    restate(&mut ir, "[#0]", "[#6]");
    assert!(!proven_as_stored(&ir));
}

#[test]
fn a_blend_whose_end_face_is_not_of_an_earlier_feature_proves_no_law() {
    let ir = p04d();
    assert!(!proven(&ir, &RECORDS, &["#0"], false));
}

#[test]
fn a_fillet_of_two_edges_proves_no_law() {
    let ir = p04d();
    assert!(!proven(&ir, &RECORDS, &["#0", "#0"], true));
}
