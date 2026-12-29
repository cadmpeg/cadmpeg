// SPDX-License-Identifier: Apache-2.0
//! Geometry decode carrier give-up contracts.

use crate::test_support::decode_prt;
use cadmpeg_parasolid::test_support::fixed_record::cone_record;
use cadmpeg_parasolid::xt::node_kind::NodeKind;

const TEST_PROLOGUE: &[u8] =
    b"PS\x00\x00\x00/: TRANSMIT FILE (partition) created by modeller\x00\x00\x00\x0fSCH_TEST_1_9999\x00";

fn decode_partition(stream: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
    let file = crate::test_support::test_prt::prt_with_partition(stream);
    decode_prt(file)
}

fn record_charge(
    losses: &[cadmpeg_ir::report::loss::LossNote],
    pos: usize,
    length: usize,
) -> &cadmpeg_ir::report::loss::LossNote {
    losses
        .iter()
        .find(|loss| {
            loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind()
                && loss
                    .message
                    .starts_with("part parasolid-record stream=\"nx:parasolid#0:")
                && loss
                    .message
                    .contains(&format!("\" offset={pos} length={length} record="))
        })
        .unwrap_or_else(|| panic!("the record at {pos} is given up: {losses:#?}"))
}

fn node_span(stream: &[u8], kind: NodeKind, xmt: u32) -> (usize, usize) {
    let graph = cadmpeg_parasolid::xt::topology::Graph::parse(
        stream,
        &cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout,
    );
    let node = graph.get(kind, xmt).expect("fixture node");
    (node.pos(), node.end() - node.pos())
}

#[test]
fn a_refused_carrier_of_a_stream_that_admits_no_carrier_is_given_up() {
    let root_half = std::f64::consts::FRAC_1_SQRT_2;
    let mut stream = TEST_PROLOGUE.to_vec();
    stream.extend(cone_record(2, -root_half, root_half));
    let (pos, length) = node_span(&stream, NodeKind::Cone, 2);

    let result = decode_partition(&stream);
    assert!(result.ir().geometry.surfaces.is_empty());
    let losses = &result.report().losses;
    assert!(losses
        .iter()
        .any(|loss| loss.code == crate::loss::NxLossCode::GeometryNotTransferred.kind()));
    let charge = record_charge(losses, pos, length);
    assert!(
        charge
            .message
            .contains("stores a negative half-angle sine or cosine"),
        "{charge:#?}"
    );
}

#[test]
fn a_face_on_a_refused_surface_stays_on_an_unknown_carrier() {
    let root_half = std::f64::consts::FRAC_1_SQRT_2;
    let mut stream = cadmpeg_parasolid::test_support::fixed_streams::topology_partition_stream();
    let (face, _) = node_span(&stream, NodeKind::Face, 4);
    cadmpeg_parasolid::test_support::fixed_record::put_ref(&mut stream, face + 26, 13);
    stream.extend(cone_record(13, -root_half, root_half));
    let (pos, length) = node_span(&stream, NodeKind::Cone, 13);

    let result = decode_partition(&stream);
    let model = &result.ir().geometry;
    let face = model
        .faces
        .iter()
        .find(|face| face.id.as_str() == "nx:s0:face#4")
        .expect("the face stays");
    let surface = model
        .surfaces
        .iter()
        .find(|surface| surface.id == face.surface)
        .expect("the face's carrier");
    assert!(matches!(
        surface.geometry,
        cadmpeg_ir::geometry::SurfaceGeometry::Solved(
            cadmpeg_ir::geometry::SolvedSurfaceGeometry::Unknown { .. }
        )
    ));
    let charge = record_charge(&result.report().losses, pos, length);
    assert!(!charge.message.contains("nx:s0:face#4"), "{charge:#?}");
}

#[test]
fn spindle_torus_face_states_its_sheet() {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;

    let mut nodes = XtNodes::new();
    nodes
        .body(2, 3, 3, 5)
        .region(5, 2, 3, (1, 1), b'S')
        .shell(3, 2, 5, 10);
    nodes.torus(4, [0.0; 3], [0.0, 0.0, 1.0], 0.003, 0.005, [1.0, 0.0, 0.0]);
    nodes.face(10, 3, 11, 4, true, (1, 1), 1);
    nodes.loop_(11, 12, 10, 1);
    nodes.fin(12, 11, 12, 12, 13, 1, 1, true).byte_at(22, b'?');
    nodes.vertex(13, 12, 14).point(14, [0.008, 0.0, 0.0]);
    let mut stream = b"PS".to_vec();
    for text in [&b": TRANSMIT FILE (partition)"[..], b"SCH_999_999_13006"] {
        stream.extend_from_slice(&u32::try_from(text.len()).unwrap().to_be_bytes());
        stream.extend_from_slice(text);
    }
    stream.extend_from_slice(&nodes.stream_body());
    let result = decode_partition(&stream);
    let [construction] = result.ir().geometry.procedural_surfaces.as_slice() else {
        panic!(
            "expected one degenerate torus construction, got {:?}",
            result.ir().geometry.procedural_surfaces
        );
    };
    assert!(matches!(
        construction.definition(),
        ProceduralSurfaceDefinition::DegenerateTorus { select_outer: true }
    ));
}
