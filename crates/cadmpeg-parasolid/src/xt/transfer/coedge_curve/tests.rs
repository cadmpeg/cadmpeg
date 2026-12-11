// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the coedge-local curve transfer.

use super::{attach_coedge_curves, stream_coedge_curves, CoedgeCurveFact, StreamCoedgeCurves};
use crate::xt::graph::ParsedStreams;
use crate::xt::identity::{ParasolidAnnotationProfile, ParasolidIdentityProfile, XtProfiles};
use crate::xt::issue::XtLoss;
use crate::xt::layout_profile::ParasolidFixedLayout;
use crate::xt::transfer::extras::primary_extras;
use crate::xt::{XtKind, XtOrigin, XtStream};
use crate::Carrier;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::CurveGeometry;
use cadmpeg_ir::ids::{CoedgeId, CurveId};

const JT_PROFILES: XtProfiles<'static> = XtProfiles::new(
    &ParasolidIdentityProfile::new("jt"),
    &ParasolidAnnotationProfile,
);

fn transmit_header() -> Vec<u8> {
    let description = b": TRANSMIT FILE (partition)";
    let schema = b"SCH_999_999_13006";
    let mut stream = b"PS".to_vec();
    stream.extend_from_slice(&u32::try_from(description.len()).unwrap().to_be_bytes());
    stream.extend_from_slice(description);
    stream.extend_from_slice(&u32::try_from(schema.len()).unwrap().to_be_bytes());
    stream.extend_from_slice(schema);
    stream.extend_from_slice(&250_u16.to_be_bytes());
    stream.extend_from_slice(&0_u32.to_be_bytes());
    stream
}

fn tx_pointer(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_be_bytes());
}

fn tx_real(out: &mut Vec<u8>, value: f64) {
    out.extend_from_slice(&value.to_be_bytes());
}

fn finish_transmit_stream(mut stream: Vec<u8>) -> Vec<u8> {
    stream.extend_from_slice(&1_u16.to_be_bytes());
    stream.extend_from_slice(&1_u16.to_be_bytes());
    stream
}

/// One transmit stream with a FIN, a `TRIMMED_CURVE`, and its LINE basis.
fn local_curve_stream() -> Vec<u8> {
    let mut stream = transmit_header();
    // FIN: attributes, loop, forward, backward, vertex, other, edge, curve,
    // next-at-vertex, sense.
    stream.extend_from_slice(&17_u16.to_be_bytes());
    stream.push(0xff);
    tx_pointer(&mut stream, 7);
    for _ in 0..7 {
        tx_pointer(&mut stream, 1);
    }
    tx_pointer(&mut stream, 6);
    tx_pointer(&mut stream, 1);
    stream.push(b'+');
    // TRIMMED_CURVE: node_id, five references, sense, basis, two points,
    // two parameters.
    stream.extend_from_slice(&133_u16.to_be_bytes());
    stream.push(0xff);
    tx_pointer(&mut stream, 6);
    stream.extend_from_slice(&6_u32.to_be_bytes());
    for _ in 0..5 {
        tx_pointer(&mut stream, 1);
    }
    stream.push(b'+');
    tx_pointer(&mut stream, 3);
    for _ in 0..6 {
        tx_real(&mut stream, 0.0);
    }
    tx_real(&mut stream, 0.0);
    tx_real(&mut stream, 1.0);
    // LINE: node_id, five references, sense, point vector, direction vector.
    stream.extend_from_slice(&30_u16.to_be_bytes());
    stream.push(0xff);
    tx_pointer(&mut stream, 3);
    stream.extend_from_slice(&3_u32.to_be_bytes());
    for _ in 0..5 {
        tx_pointer(&mut stream, 1);
    }
    stream.push(b'+');
    for value in [0.0, 0.0, 0.0, 1.0, 0.0, 0.0] {
        tx_real(&mut stream, value);
    }
    stream
}

#[test]
fn a_trimmed_local_curve_resolves_to_a_coedge_curve_fact() {
    let stream = finish_transmit_stream(local_curve_stream());
    let extras = primary_extras(&stream);
    assert_eq!(extras.coedge_curves, [(7, 6)]);
    let carrier = Carrier::new("jt:xt#test".to_owned());
    let streams = [XtStream {
        mesh_file: None,
        bytes: &stream,
        origin: XtOrigin {
            carrier,
            offset: 0,
            compressed: false,
        },
        kind: XtKind::Plain,
        schema: None,
    }];
    let parsed = ParsedStreams::parse(&streams, &ParasolidFixedLayout)
        .expect("the local curve stream parses");
    let facts = stream_coedge_curves(&parsed, 0, 0, &extras, JT_PROFILES, &ParasolidFixedLayout)
        .expect("the local curve resolves");
    assert_eq!(facts.facts.len(), 1);
    let fact = &facts.facts[0];
    assert_eq!(fact.fin_xmt, 7);
    assert_eq!(fact.curve.as_str(), "jt:s0:crv#0");
    assert_eq!(fact.parameters, [0.0, 1.0]);
    assert_eq!(facts.unresolved, 0);
}

#[test]
fn a_coedge_curve_fact_fills_the_neutral_use_curve() {
    use cadmpeg_ir::geometry::analytic::LineCurve;
    use cadmpeg_ir::geometry::SolvedCurveGeometry;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::{Coedge, Sense};

    let mut ir = CadIr::empty();
    let coedge_id: CoedgeId = "jt:s0:fin#7".try_into().expect("identity");
    ir.geometry.coedges.push(Coedge {
        id: coedge_id.clone(),
        owner_loop: "jt:s0:loop#1".try_into().expect("identity"),
        edge: "jt:s0:edge#6".try_into().expect("identity"),
        radial_next: coedge_id.clone(),
        sense: Sense::Forward,
        pcurves: Vec::new(),
        use_curve: None,
    });
    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Line(
        LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0))
            .expect("line carrier"),
    ));
    let curve_id: CurveId = "jt:s0:crv#0".try_into().expect("identity");
    let streams = vec![StreamCoedgeCurves {
        ordinal: 0,
        facts: vec![CoedgeCurveFact {
            fin_xmt: 7,
            curve: curve_id.clone(),
            geometry,
            parameters: [0.0, 1.0],
        }],
        unresolved: 0,
        unserialized_pcurves: 0,
    }];
    let facts =
        attach_coedge_curves(&mut ir, JT_PROFILES, streams).expect("the use curve attaches");
    let coedge = ir
        .geometry
        .coedges
        .iter()
        .find(|coedge| coedge.id == coedge_id)
        .expect("the coedge exists");
    let use_curve = coedge.use_curve.as_ref().expect("the use curve attaches");
    assert_eq!(use_curve.curve, curve_id);
    assert_eq!(use_curve.parameter_range.endpoints(), [0.0, 1.0]);
    assert!(ir.geometry.curves.iter().any(|curve| curve.id == curve_id));
    assert!(facts.is_empty());
}

#[test]
fn an_unserialized_surface_curve_yields_its_count() {
    let mut ir = CadIr::empty();
    let facts = attach_coedge_curves(
        &mut ir,
        JT_PROFILES,
        vec![StreamCoedgeCurves {
            ordinal: 0,
            facts: Vec::new(),
            unresolved: 0,
            unserialized_pcurves: 2,
        }],
    )
    .expect("the surface-curve fact is stated");
    assert!(
        matches!(
            facts.as_slice(),
            [XtLoss::SurfaceCurveUnserialized {
                stream: 0,
                count: 2
            }]
        ),
        "{facts:?}"
    );
}
