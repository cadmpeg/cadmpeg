// SPDX-License-Identifier: Apache-2.0
//! Non-boundary edge uses retain geometry and leave face bounds continuous.

use std::io::Cursor;

use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::topology::{BodyKind, LoopBoundary, Sense};
use cadmpeg_ir::{Codec, DecodeOptions, DecodeResult};

use crate::loss::FreecadLossCode;
use crate::test_support::test_archive::{archive_entries, assert_valid_document};
use crate::FcstdCodec;

const CYLINDER: &str = "CASCADE Topology V1, (c) Matra-Datavision
Locations 2
1
1 0 0 10
0 1 0 20
0 0 1 30
2 1 1 1 -1 0
Curve2ds 5
1 0 0 1 0
1 0 2 1 0
1 0 0 0 1
1 6.283185307179586 0 0 1
1 3.141592653589793 0.5 0 1
Curves 4
2 0 0 0 0 0 1 1 0 0 0 1 0 1
2 0 0 2 0 0 1 1 0 0 0 1 0 1
1 1 0 0 0 0 1
1 -1 0 0.5 0 0 1
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 3
1 0 0 0 0 0 -1 1 0 0 0 -1 0
1 0 0 2 0 0 1 1 0 0 0 1 0
2 0 0 0 0 0 1 1 0 0 0 1 0 1
Triangulations 0
TShapes 17
Ve 0.0000001 1 0 0 0 0 1001000 *
Ve 0.0000001 1 0 2 0 0 1001000 *
Ve 0.0000001 -1 0 0.5 0 0 1001000 *
Ve 0.0000001 -1 0 1.5 0 0 1001000 *
Ed 0.0000001 1 1 0 1 1 0 0 6.283185307179586 2 1 3 0 0 6.283185307179586 0 1001000 +17 0 -17 0 *
Ed 0.0000001 1 1 0 1 2 0 0 6.283185307179586 2 2 3 0 0 6.283185307179586 0 1001000 +16 0 -16 0 *
Ed 0.0000001 1 1 0 1 3 0 0 2 3 3 4 C0 3 0 0 2 0 1001000 +17 0 -16 0 *
Ed 0.0000001 1 1 0 1 4 0 0 1 2 5 3 0 0 1 0 1001000 +15 0 -14 0 *
Wi 1001000 -13 0 *
Wi 1001000 +12 0 *
Wi 1001000 +13 0 +11 0 -12 0 -11 0 *
Wi 1001000 i10 0 *
Fa 0 0.0000001 1 0 1001000 +9 0 *
Fa 0 0.0000001 2 0 1001000 +8 0 *
Fa 0 0.0000001 3 0 1001000 +7 0 +6 2 *
Sh 1001000 +5 0 +4 0 +3 0 *
So 1001000 +2 0 *
+1 1 *";

fn decode(brep: &str) -> DecodeResult {
    let document = br#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Feature" name="Cylinder"/></Objects>
<ObjectData Count="1"><Object name="Cylinder"><Properties Count="1">
<Property name="Shape" type="Part::PropertyPartShape"><Part file="Cylinder.brp"/></Property>
</Properties></Object></ObjectData></Document>"#;
    let bytes = archive_entries(&[
        ("Document.xml", document),
        ("Cylinder.brp", brep.as_bytes()),
    ]);
    FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("cylinder with additional edge topology")
}

fn assert_closed_cylinder(brep: &str) {
    let decoded = decode(brep);
    let ir = decoded.ir();
    assert_valid_document(ir);
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(ir.geometry.faces.len(), 3);
    assert_eq!(ir.geometry.loops.len(), 3);
    assert_eq!(ir.geometry.edges.len(), 4);
    assert_eq!(ir.geometry.coedges.len(), 6);
    let [shell] = ir.geometry.shells.as_slice() else {
        panic!("one closed shell");
    };
    assert_eq!(ir.geometry.stated_shell_faces(&shell.id).count(), 3);
    let [wire_edge] = shell.wire_edges().collect::<Vec<_>>()[..] else {
        panic!("additional edge remains shell wire geometry");
    };
    let edge = ir
        .geometry
        .edges
        .iter()
        .find(|edge| &edge.id == wire_edge)
        .unwrap();
    assert_ne!(
        edge.ends.as_ref().unwrap().start,
        edge.ends.as_ref().unwrap().end
    );
    assert!(edge.curve().is_some());
    assert!(ir
        .geometry
        .coedges
        .iter()
        .all(|coedge| &coedge.edge != wire_edge));
    for face_loop in &ir.geometry.loops {
        let LoopBoundary::Ring(ring) = &face_loop.boundary else {
            panic!("boundary ring");
        };
        let ends: Vec<_> = ring
            .coedges()
            .iter()
            .map(|id| {
                let coedge = ir
                    .geometry
                    .coedges
                    .iter()
                    .find(|coedge| &coedge.id == id)
                    .unwrap();
                let edge = ir
                    .geometry
                    .edges
                    .iter()
                    .find(|edge| edge.id == coedge.edge)
                    .unwrap();
                match coedge.sense {
                    Sense::Forward => (
                        &edge.ends.as_ref().unwrap().start,
                        &edge.ends.as_ref().unwrap().end,
                    ),
                    Sense::Reversed => (
                        &edge.ends.as_ref().unwrap().end,
                        &edge.ends.as_ref().unwrap().start,
                    ),
                }
            })
            .collect();
        assert!(ends
            .iter()
            .zip(ends.iter().cycle().skip(1))
            .all(|(a, b)| a.1 == b.0));
    }
    let incidence_loss = FreecadLossCode::TopologyNonBoundaryIncidenceRetained
        .note("")
        .code;
    let losses: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == incidence_loss)
        .collect();
    assert!(losses.is_empty());
    let wires: Vec<_> = ir
        .geometry
        .faces
        .iter()
        .flat_map(|face| &face.non_boundary_wires)
        .collect();
    assert_eq!(wires.len(), 1);
    assert!(!wires[0].edges.is_empty());
    assert!(wires[0].edges.iter().all(|use_| &use_.edge == wire_edge));
    assert!(wires[0]
        .edges
        .iter()
        .enumerate()
        .all(|(index, use_)| index == 0
            || wires[0].edges[index - 1].source_order < use_.source_order));
    let plan = cadmpeg_codec_step::StepCodec::default()
        .plan(EncodeInput::new(ir, None).with_target(TargetRequest::Explicit("ap214")))
        .expect("closed cylinder STEP plan");
    assert!(plan
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.to_string() == "export/face.non-boundary-uses-omitted"));
    assert!(plan
        .report()
        .losses
        .iter()
        .all(|loss| loss.code.to_string() != "step/topology.loop-no-continuous-ordering"));
    let mut step = Vec::new();
    plan.write_to(&mut step).unwrap();
    let step = String::from_utf8(step).unwrap();
    assert_eq!(step.matches("ADVANCED_FACE(").count(), 3);
    assert_eq!(step.matches("CLOSED_SHELL(").count(), 1);
    assert_eq!(step.matches("MANIFOLD_SOLID_BREP(").count(), 1);
    assert_eq!(step.matches("EDGE_CURVE(").count(), 4);
}

#[test]
fn internal_edge_in_a_separate_located_wire_keeps_the_closed_face() {
    assert_closed_cylinder(CYLINDER);
}

#[test]
fn external_edge_keeps_the_closed_face_and_its_wire_geometry() {
    assert_closed_cylinder(&CYLINDER.replace("i10 0", "e10 0"));
}

#[test]
fn internal_wire_orientation_applies_to_its_forward_edge() {
    assert_closed_cylinder(&CYLINDER.replace("i10 0", "+10 0").replace("+6 2", "i6 2"));
}

#[test]
fn mixed_wire_keeps_boundary_and_internal_edge_roles() {
    assert_closed_cylinder(
        &CYLINDER
            .replace("-12 0 -11 0 *", "-12 0 i10 0 -11 0 *")
            .replace("+7 0 +6 2", "+7 0"),
    );
}

#[test]
fn forward_open_edge_still_fails_boundary_ordering() {
    let decoded = decode(&CYLINDER.replace("i10 0", "+10 0"));
    assert_eq!(decoded.ir().geometry.bodies[0].kind, BodyKind::Sheet);
    assert_eq!(decoded.ir().geometry.loops.len(), 4);
    let plan = cadmpeg_codec_step::StepCodec::default()
        .plan(EncodeInput::new(decoded.ir(), None).with_target(TargetRequest::Explicit("ap214")))
        .unwrap();
    assert!(plan
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.to_string() == "step/topology.loop-no-continuous-ordering"));
}

#[test]
fn repeated_internal_edge_uses_share_one_shell_wire_edge() {
    assert_closed_cylinder(&CYLINDER.replace("i10 0 *", "i10 0 i10 0 *"));
}

#[test]
fn an_internal_use_of_a_boundary_edge_keeps_one_edge_owner() {
    let decoded = decode(&CYLINDER.replace("i10 0", "i11 0"));
    assert_valid_document(decoded.ir());
    assert_eq!(decoded.ir().geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(decoded.ir().geometry.edges.len(), 3);
    let use_ = &decoded
        .ir()
        .geometry
        .faces
        .iter()
        .find(|face| !face.non_boundary_wires.is_empty())
        .unwrap()
        .non_boundary_wires[0]
        .edges[0];
    assert!(decoded
        .ir()
        .geometry
        .coedges
        .iter()
        .any(|coedge| coedge.edge == use_.edge));
    assert!(decoded.ir().geometry.shells[0]
        .wire_edges()
        .next()
        .is_none());
}

#[test]
fn a_face_root_keeps_its_internal_edge_as_shell_wire_geometry() {
    let decoded = decode(&CYLINDER.replace("\n+1 1 *", "\n+3 1 *"));
    assert_valid_document(decoded.ir());
    assert_eq!(decoded.ir().geometry.bodies[0].kind, BodyKind::Sheet);
    assert_eq!(decoded.ir().geometry.faces.len(), 1);
    assert_eq!(decoded.ir().geometry.loops.len(), 1);
    assert_eq!(decoded.ir().geometry.shells[0].wire_edges().count(), 1);
    assert_eq!(
        decoded.ir().geometry.faces[0].non_boundary_wires[0]
            .edges
            .len(),
        1
    );
}

#[test]
fn non_boundary_uses_keep_roles_order_pcurves_and_mixed_loop_links() {
    use cadmpeg_ir::topology::{NonBoundaryRole, UseOrientation};
    let decoded = decode(CYLINDER);
    let face = decoded
        .ir()
        .geometry
        .faces
        .iter()
        .find(|face| !face.non_boundary_wires.is_empty())
        .unwrap();
    let wire = &face.non_boundary_wires[0];
    assert_eq!(wire.source_order, 1);
    assert_eq!(wire.orientation, UseOrientation::Forward);
    assert!(wire.boundary_loop.is_none());
    let edge = &wire.edges[0];
    assert_eq!(edge.source_order, 0);
    assert_eq!(edge.orientation, UseOrientation::Internal);
    assert_eq!(edge.role, NonBoundaryRole::Internal);
    assert_eq!(edge.pcurves.len(), 1);
    let range = edge.pcurves[0]
        .parameter_range
        .as_ref()
        .unwrap()
        .endpoints();
    assert_eq!(range, [0.0, 1.0]);
    let external = decode(&CYLINDER.replace("i10 0", "e10 0"));
    let use_ = external
        .ir()
        .geometry
        .faces
        .iter()
        .flat_map(|face| &face.non_boundary_wires)
        .flat_map(|wire| &wire.edges)
        .next()
        .unwrap();
    assert_eq!(use_.role, NonBoundaryRole::External);
    assert_eq!(use_.orientation, UseOrientation::External);
    let repeated = decode(&CYLINDER.replace("i10 0 *", "i10 0 i10 0 *"));
    let wire = repeated
        .ir()
        .geometry
        .faces
        .iter()
        .flat_map(|face| &face.non_boundary_wires)
        .next()
        .unwrap();
    assert_eq!(wire.edges.len(), 2);
    assert_eq!(wire.edges[0].edge, wire.edges[1].edge);
    assert_eq!(wire.edges[1].source_order, 1);
    let mixed = decode(
        &CYLINDER
            .replace("-12 0 -11 0 *", "-12 0 i10 0 -11 0 *")
            .replace("+7 0 +6 2", "+7 0"),
    );
    let face = mixed
        .ir()
        .geometry
        .faces
        .iter()
        .find(|face| !face.non_boundary_wires.is_empty())
        .unwrap();
    let wire = &face.non_boundary_wires[0];
    assert_eq!(wire.source_order, 0);
    assert_eq!(wire.edges[0].source_order, 3);
    assert!(face
        .loops
        .stated()
        .any(|id| Some(id) == wire.boundary_loop.as_ref()));
}

#[test]
fn shared_internal_edge_has_one_wire_owner_across_shells() {
    use std::fmt::Write as _;

    let (header, topology) = CYLINDER.split_once("TShapes 17\n").unwrap();
    let mut brep = format!("{header}TShapes 18\n");
    for line in topology.lines() {
        if line.starts_with("So ") {
            brep.push_str("Sh 1001000 +6 0 +5 0 +4 0 *\n");
            brep.push_str("So 1001000 +3 0 +2 0 *\n");
        } else if let Some((geometry, children)) = line.split_once("1001000") {
            brep.push_str(geometry);
            brep.push_str("1001000");
            for token in children.split_whitespace() {
                brep.push(' ');
                if token.starts_with(['+', '-', 'i', 'e']) {
                    let index = token[1..].parse::<usize>().unwrap();
                    write!(brep, "{}{}", &token[..1], index + 1).unwrap();
                } else {
                    brep.push_str(token);
                }
            }
            brep.push('\n');
        } else {
            brep.push_str(line);
            brep.push('\n');
        }
    }
    let decoded = decode(&brep);
    assert_valid_document(decoded.ir());
    assert_eq!(decoded.ir().geometry.shells.len(), 2);
    assert_eq!(decoded.ir().geometry.faces.len(), 6);
    assert_eq!(decoded.ir().geometry.edges.len(), 4);
    assert_eq!(
        decoded
            .ir()
            .geometry
            .shells
            .iter()
            .flat_map(cadmpeg_ir::topology::Shell::wire_edges)
            .count(),
        1
    );
    let code = FreecadLossCode::TopologyWireOwnershipRetained.note("").code;
    assert_eq!(
        decoded
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == code)
            .count(),
        1
    );
}
