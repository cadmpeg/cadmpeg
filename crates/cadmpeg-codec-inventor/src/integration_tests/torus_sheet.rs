// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;

use crate::loss::InventorLossCode;
use crate::test_support::test_fixtures::{
    primary_envelope_fixture_with_kernel, EnvelopeDeclarations,
};
use crate::InventorCodec;

struct SabBuilder {
    bytes: Vec<u8>,
}

impl SabBuilder {
    fn new(save_format_version: u32) -> Self {
        let mut bytes = b"ACIS BinaryFile".to_vec();
        for value in [save_format_version, 0, 2, 2] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for value in ["Inventor", "synthetic ACIS", "2000-01-01"] {
            bytes.push(0x07);
            bytes.push(u8::try_from(value.len()).expect("fixture value fits u8"));
            bytes.extend_from_slice(value.as_bytes());
        }
        for value in [1.0_f64, 1.0e-6, 1.0e-10] {
            bytes.push(0x06);
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        let mut out = Self { bytes };
        // 0: asmheader
        out.ident(0x0d, "asmheader");
        out.ref_(-1);
        out.long(-1);
        out.str("232.4.0.65535");
        out.end();
        out
    }

    fn ident(&mut self, tag: u8, name: &str) {
        self.bytes.push(tag);
        self.bytes
            .push(u8::try_from(name.len()).expect("fixture value fits u8"));
        self.bytes.extend_from_slice(name.as_bytes());
    }

    fn str(&mut self, text: &str) {
        self.bytes.push(0x07);
        self.bytes
            .push(u8::try_from(text.len()).expect("fixture value fits u8"));
        self.bytes.extend_from_slice(text.as_bytes());
    }

    fn ref_(&mut self, value: i32) {
        self.bytes.push(0x0c);
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn long(&mut self, value: i32) {
        self.bytes.push(0x04);
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn double(&mut self, value: f64) {
        self.bytes.push(0x06);
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn pos(&mut self, p: [f64; 3]) {
        self.bytes.push(0x13);
        for v in p {
            self.bytes.extend_from_slice(&v.to_le_bytes());
        }
    }

    fn vec3(&mut self, v: [f64; 3]) {
        self.bytes.push(0x14);
        for c in v {
            self.bytes.extend_from_slice(&c.to_le_bytes());
        }
    }

    fn flag(&mut self, value: bool) {
        self.bytes.push(if value { 0x0a } else { 0x0b });
    }

    fn end(&mut self) {
        self.bytes.push(0x11);
    }

    /// Starts the topology record `name` with the references `refs`.
    fn topology(&mut self, name: &str, refs: &[i32]) {
        self.ident(0x0d, name);
        self.ref_(-1);
        self.long(-1);
        for value in refs {
            self.ref_(*value);
        }
    }

    fn body(&mut self, lump: i32) {
        self.topology("body", &[-1, lump, -1, -1]);
        self.end();
    }

    fn lump(&mut self, shell: i32, body: i32) {
        self.topology("lump", &[-1, -1, shell, body]);
        self.end();
    }

    fn shell(&mut self, first_face: i32, lump: i32) {
        self.topology("shell", &[-1, -1, -1, first_face, -1, lump]);
        self.end();
    }

    fn face(&mut self, next: i32, first_loop: i32, shell: i32, surface: i32) {
        self.topology("face", &[-1, next, first_loop, shell, -1, surface]);
        self.flag(false); // forward
        self.flag(false); // single
        self.end();
    }

    fn loop_(&mut self, next: i32, first_coedge: i32, face: i32) {
        self.topology("loop", &[-1, next, first_coedge, face]);
        self.end();
    }

    fn coedge(&mut self, self_idx: i32, edge: i32, owner_loop: i32) {
        self.topology("coedge", &[-1, self_idx, self_idx, self_idx, edge]);
        self.flag(false); // forward
        self.ref_(owner_loop);
        self.long(-1); // reserved
        self.ref_(-1); // pcurve
        self.end();
    }

    fn edge(&mut self, vertex: i32, coedge: i32) {
        self.ident(0x0d, "edge");
        self.ref_(-1);
        self.long(-1);
        self.ref_(-1);
        self.ref_(vertex);
        self.double(0.0);
        self.ref_(vertex);
        self.double(0.0);
        self.ref_(coedge);
        self.ref_(-1); // curve
        self.flag(false); // forward
        self.str("@");
        self.end();
    }

    fn vertex(&mut self, edge: i32, point: i32) {
        self.ident(0x0d, "vertex");
        self.ref_(-1);
        self.long(-1);
        self.ref_(-1);
        self.ref_(edge);
        self.long(-1);
        self.ref_(point);
        self.end();
    }

    fn point(&mut self, pos_cm: [f64; 3]) {
        self.ident(0x0d, "point");
        self.ref_(-1);
        self.long(-1);
        self.ref_(-1);
        self.pos(pos_cm);
        self.end();
    }

    fn torus_surface(&mut self, major_cm: f64, minor_cm: f64) {
        self.ident(0x0e, "torus");
        self.ident(0x0d, "surface");
        self.ref_(-1);
        self.long(-1);
        self.ref_(-1);
        self.pos([0.0, 0.0, 0.0]);
        self.vec3([0.0, 0.0, 1.0]);
        self.double(major_cm);
        self.double(minor_cm);
        self.vec3([1.0, 0.0, 0.0]);
        for _ in 0..5 {
            self.flag(false);
        }
        self.end();
    }

    fn finish(self) -> Vec<u8> {
        self.bytes
    }
}

/// Build a synthetic Inventor part holding one torus (major radius `major_cm`,
/// minor radius `minor_cm`, unit = cm) and one face per point in `points_cm`.
/// Each face is bounded by a collapsed vertex loop at its point.
fn decode_torus(
    major_cm: f64,
    minor_cm: f64,
    points_cm: &[[f64; 3]],
) -> cadmpeg_ir::codec::DecodeResult {
    let mut sab = SabBuilder::new(21_800);
    // 1: body, 2: lump, 3: shell, 4: torus-surface
    sab.body(2);
    sab.lump(3, 1);
    sab.shell(5, 2);
    sab.torus_surface(major_cm, minor_cm);
    for (i, pos_cm) in points_cm.iter().enumerate() {
        let base = 5 + i32::try_from(i).unwrap() * 6;
        let next = if i + 1 == points_cm.len() {
            -1
        } else {
            base + 6
        };
        // base+0: face, base+1: loop, base+2: coedge, base+3: edge, base+4: vertex, base+5: point
        sab.face(next, base + 1, 3, 4);
        sab.loop_(-1, base + 2, base);
        sab.coedge(base + 2, base + 3, base + 1);
        sab.edge(base + 4, base + 2);
        sab.vertex(base + 3, base + 5);
        sab.point(*pos_cm);
    }
    let bytes =
        primary_envelope_fixture_with_kernel(EnvelopeDeclarations::default(), &sab.finish());
    InventorCodec
        .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
        .expect("synthetic torus IPT decodes")
}

fn has_loss(decoded: &cadmpeg_ir::codec::DecodeResult, code: InventorLossCode) -> bool {
    let target = code.note("").code;
    decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == target)
}

#[test]
fn spindle_torus_selects_outer_and_inner_sheets_for_signed_radii() {
    for (major_cm, minor_cm) in [(0.3, 0.5), (-0.3, 0.5), (0.3, -0.5), (-0.3, -0.5)] {
        for (point_cm, expected) in [([0.8, 0.0, 0.0], true), ([0.2, 0.0, 0.0], false)] {
            let decoded = decode_torus(major_cm, minor_cm, &[point_cm]);
            let ir = decoded.ir();
            assert_eq!(ir.geometry.faces.len(), 1, "{:?}", decoded.report().losses);
            let constructions = &ir.geometry.procedural_surfaces;
            assert_eq!(constructions.len(), 1, "{:?}", decoded.report().losses);
            assert!(matches!(
                constructions[0].definition(),
                ProceduralSurfaceDefinition::DegenerateTorus { select_outer }
                    if *select_outer == expected
            ));
            assert!(!has_loss(
                &decoded,
                InventorLossCode::SurfaceTorusSheetUnresolved
            ));
            assert!(!has_loss(
                &decoded,
                InventorLossCode::SurfaceTorusSheetAssumed
            ));
        }
    }
}

#[test]
fn spindle_torus_outside_both_tolerances_reports_assumed_sheet() {
    let decoded = decode_torus(0.3, 0.5, &[[0.81, 0.0, 0.0]]);
    let constructions = &decoded.ir().geometry.procedural_surfaces;
    assert_eq!(constructions.len(), 1, "{:?}", decoded.report().losses);
    assert!(matches!(
        constructions[0].definition(),
        ProceduralSurfaceDefinition::DegenerateTorus { select_outer: true }
    ));
    assert!(has_loss(
        &decoded,
        InventorLossCode::SurfaceTorusSheetAssumed
    ));
}

#[test]
fn spindle_torus_faces_on_different_sheets_report_unresolved() {
    let decoded = decode_torus(0.3, 0.5, &[[0.8, 0.0, 0.0], [0.2, 0.0, 0.0]]);
    assert_eq!(
        decoded.ir().geometry.faces.len(),
        2,
        "{:?}",
        decoded.report().losses
    );
    assert!(decoded.ir().geometry.procedural_surfaces.is_empty());
    assert!(has_loss(
        &decoded,
        InventorLossCode::SurfaceTorusSheetUnresolved
    ));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("outer sheet") && loss.message.contains("inner sheet")));
}

#[test]
fn spindle_torus_with_only_pole_boundary_reports_unresolved() {
    let decoded = decode_torus(0.3, 0.5, &[[0.0, 0.0, 0.4]]);
    assert_eq!(
        decoded.ir().geometry.faces.len(),
        1,
        "{:?}",
        decoded.report().losses
    );
    assert!(decoded.ir().geometry.procedural_surfaces.is_empty());
    assert!(has_loss(
        &decoded,
        InventorLossCode::SurfaceTorusSheetUnresolved
    ));
    assert!(decoded.report().losses.iter().any(|loss| loss
        .message
        .contains("no boundary point away from the poles")));
}

#[test]
fn ordinary_ring_torus_stays_plain_without_sheet_losses() {
    let decoded = decode_torus(0.7, 0.5, &[[1.2, 0.0, 0.0]]);
    assert_eq!(
        decoded.ir().geometry.faces.len(),
        1,
        "{:?}",
        decoded.report().losses
    );
    assert!(decoded.ir().geometry.procedural_surfaces.is_empty());
    assert!(!has_loss(
        &decoded,
        InventorLossCode::SurfaceTorusSheetUnresolved
    ));
    assert!(!has_loss(
        &decoded,
        InventorLossCode::SurfaceTorusSheetAssumed
    ));
}

#[test]
fn history_states_share_the_sheet_construction_and_repeat_no_loss() {
    use crate::feature::history_bodies::StateRecords;

    // Two faces on different sheets leave the torus plain, so each geometry
    // below starts without a construction.
    let mut ir = decode_torus(0.3, 0.5, &[[0.8, 0.0, 0.0], [0.2, 0.0, 0.0]])
        .ir()
        .clone();
    let unresolved = ir.geometry.clone();
    ir.geometry.faces.truncate(1);
    let state = |geometry: &cadmpeg_ir::document::Topology| StateRecords {
        geometry: geometry.clone(),
        ..Default::default()
    };
    let mut states = std::collections::BTreeMap::from([
        (1, state(&ir.geometry)),
        (2, state(&unresolved)),
        (3, state(&unresolved)),
    ]);
    let mut losses = Vec::new();
    crate::test_support::test_fixtures::parse(&[], |ctx, _| {
        crate::decode::state_sheets(ctx, &mut ir, &mut states, &mut losses)
    })
    .expect("state the sheets");

    assert_eq!(ir.geometry.faces.len(), 1);
    assert_eq!(ir.geometry.procedural_surfaces.len(), 1);
    assert_eq!(states[&1].geometry, ir.geometry);
    assert_eq!(states[&2].geometry, unresolved);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert_eq!(
        losses[0].code,
        InventorLossCode::SurfaceTorusSheetUnresolved.note("").code
    );
}
