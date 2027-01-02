// SPDX-License-Identifier: Apache-2.0
//! Tests for `a_perim` body perimeter curve projection across assemblies and
//! single-part models.

use super::{push_f32s, side_line, side_polyline};
use crate::dialect::Grammar;
use crate::hsf::structure::Structure;
use crate::hsf::tree::{ClaimedSide, SegmentTree};
use crate::loss::EdrawingsLossCode;
use crate::test_support::assembly_package;
use crate::test_support::hsf::{quad_strip, translation, Stream};
use crate::EdrawingsCodec;
use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::ExternalDocument;

fn side_poly_polyline_restricted_y(
    out: &mut Stream,
    id: u32,
    y_per_part: &[f32],
    parts: &[&[[f32; 2]]],
) {
    let total_points: u32 = parts.iter().map(|p| u32::try_from(p.len()).unwrap()).sum();
    // flags = 0x0c00: X free (0), Y per-primitive (3), Z free (0).
    out.raw(b"s");
    out.raw(&id.to_le_bytes());
    out.raw(&[0x10, 0x00, 0x0c]);
    out.raw(&total_points.to_le_bytes());
    for part in parts {
        out.raw(&u32::try_from(part.len()).unwrap().to_le_bytes());
    }
    for part in parts {
        for &[x, z] in *part {
            push_f32s(out, &[x, z]);
        }
    }
    for &y in y_per_part {
        out.raw(&y.to_le_bytes());
    }
    out.close();
}

fn side_line_and_circle(out: &mut Stream, id: u32, line: [[f32; 3]; 2], circle: [[f32; 3]; 3]) {
    out.raw(b"s");
    out.raw(&id.to_le_bytes());
    out.raw(b"l");
    push_f32s(out, &line[0]);
    push_f32s(out, &line[1]);
    out.raw(b"C");
    for pt in circle {
        push_f32s(out, &pt);
    }
    out.raw(&[0]);
    out.close();
}

fn collect_tree_and_structure<'a>(
    bytes: &'a [u8],
    arena: &'a DecodeArena,
    policy: &'a DecodePolicy,
) -> (DecodeContext<'a>, SegmentTree<'a>, Structure) {
    let (ctx, view) = DecodeContext::from_root_bytes(bytes, arena, policy).unwrap();
    let tree = SegmentTree::collect(&ctx, view, Grammar::new(19, 10)).unwrap();
    assert!(tree.stop.is_none(), "unexpected walk stop: {:?}", tree.stop);
    let structure = Structure::from_tree_with_header(&ctx, &tree, None, None).unwrap();
    (ctx, tree, structure)
}

/// Two active instances of one body, which `first` and a translation place.
/// The body of the inactive configuration states one face and two `a_perim`
/// slots.
fn shared_body_assembly(first: [f32; 3]) -> Vec<u8> {
    let mut s = Stream::new();
    s.header(0).user_option("model_units=25.4");
    // Inactive config1 defines shared/body0 with two a_perim slots:
    // slot 0: restricted-Y 0x10 poly-polyline; slot 1: closed L polyline.
    s.open("config1")
        .raw(&[b'V', 0xff, 0x00, 0xff, 0xff, 0x00, 0x00, 0x03, 0x00])
        .open("sheet0")
        .open("view0")
        .open("3dmodel")
        .open("includes")
        .open("assempart0")
        .open("part")
        .open("/include library/shared/body0")
        .open("body0sub0")
        .open("b_nonoptim")
        .close()
        .open("a_perim")
        .close()
        .slot()
        .open("a_perim")
        .close()
        .slot()
        .shell_placeholder()
        .slot()
        .close()
        .close()
        .include("/include library/shared/body0")
        .close()
        .close()
        .close()
        .close()
        .close()
        .close()
        .close();
    // Active config0 references shared/body0 twice with distinct matrices.
    s.open("config0")
        .open("sheet0")
        .open("view0")
        .open("3dmodel")
        .open("includes")
        .open("assempart1")
        .open("part")
        .modelling_matrix(&translation(first))
        .include("/include library/shared/body0")
        .close()
        .close()
        .open("assempart2")
        .open("part")
        .modelling_matrix(&translation([0.0, 2.0, 0.0]))
        .include("/include library/shared/body0")
        .close()
        .close()
        .close()
        .close()
        .close()
        .close()
        .close();
    s.separator();
    side_poly_polyline_restricted_y(
        &mut s,
        0,
        &[0.5, 1.5],
        &[&[[0.0, 0.0], [1.0, 0.0]], &[[0.0, 2.0], [1.0, 2.0]]],
    );
    side_polyline(
        &mut s,
        1,
        &[
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 0.0, 0.0],
        ],
    );
    s.shell(
        2,
        &[
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ],
        &[quad_strip()],
    );
    s.separator().trailer_and_end();
    s.into_bytes()
}

#[test]
fn an_instance_with_a_non_finite_matrix_takes_no_a_perim_from_the_others() {
    let bytes = shared_body_assembly([f32::NAN, 0.0, 0.0]);
    let result = EdrawingsCodec
        .decode(
            &mut std::io::Cursor::new(assembly_package(&bytes)),
            &DecodeOptions::default(),
        )
        .unwrap();

    // The finite instance takes the three curves of the two slots.
    let layer = result
        .ir()
        .model
        .presentation_layers
        .iter()
        .find(|layer| layer.name == "a_perim")
        .expect("a_perim layer");
    assert_eq!(layer.items.len(), 3);
    assert!(
        result.report().losses.iter().any(|loss| {
            loss.code == EdrawingsLossCode::StructurePlacementInvalid.kind()
                && loss.message.contains("a_perim")
        }),
        "{:?}",
        result.report().losses
    );
}

#[test]
fn assembly_projects_a_perim_from_inactive_config_body_for_each_active_occurrence() {
    let bytes = shared_body_assembly([1.0, 0.0, 0.0]);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, tree, structure) = collect_tree_and_structure(&bytes, &arena, &policy);
    assert_eq!(structure.nodes.len(), 2);

    let mut ir = CadIr::empty();
    let root_id = crate::ids::definition(0);
    let mut root = ProductDefinition::root(root_id, ExternalDocument::default());
    root.kind = Some(ProductDefinitionKind::Group);
    let part_id = crate::ids::definition(1);
    let part = ProductDefinition::new(part_id.clone(), Storage::Embedded);
    let occ0 = crate::ids::occurrence(0);
    let occ1 = crate::ids::occurrence(1);
    root.occurrences.push(occ0.clone());
    root.occurrences.push(occ1.clone());
    ir.model.product_definitions.push(root);
    ir.model.product_definitions.push(part);
    ir.model.occurrences.push(Occurrence::new(
        occ0,
        part_id.clone(),
        Some(
            Transform::affine([
                [1.0, 0.0, 0.0, 25.4],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ])
            .unwrap(),
        ),
    ));
    ir.model.occurrences.push(Occurrence::new(
        occ1,
        part_id,
        Some(
            Transform::affine([
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 50.8],
                [0.0, 0.0, 1.0, 0.0],
            ])
            .unwrap(),
        ),
    ));

    let mut claimed = ClaimedSide::default();
    let mut losses = Vec::new();
    super::super::apply(&ctx, &tree, &structure, &mut ir, &mut claimed, &mut losses).unwrap();
    ir.finalize();

    // 2 slots * (2 + 1 = 3 curves per body) = 6 curves across 2 active occurrences.
    assert_eq!(ir.geometry.curves.len(), 6);
    assert_eq!(tree.annotation_object_count(&claimed.objects), 0);
    let layer = ir
        .model
        .presentation_layers
        .iter()
        .find(|l| l.name == "a_perim")
        .expect("a_perim layer");
    assert_eq!(layer.items.len(), 6);
    let CurveGeometry::Solved(SolvedCurveGeometry::Polyline(first)) =
        &ir.geometry.curves[0].geometry
    else {
        panic!("expected polyline");
    };
    let p0 = first.points().next().unwrap().get();
    assert!((p0.x - 25.4).abs() < 1e-4, "p0={p0:?}");
    assert!((p0.y - 12.7).abs() < 1e-4, "p0={p0:?}");
    let CurveGeometry::Solved(SolvedCurveGeometry::Polyline(second_occ_first)) =
        &ir.geometry.curves[2].geometry
    else {
        panic!("expected polyline");
    };
    let q0 = second_occ_first.points().next().unwrap().get();
    assert!((q0.x - 0.0).abs() < 1e-4, "q0={q0:?}");
    assert!((q0.y - 63.5).abs() < 1e-4, "q0={q0:?}");
    let report = validate_neutral(&ir).unwrap();
    assert!(report.is_ok(), "{:#?}", report.findings);
}

#[test]
fn single_part_projects_a_perim_line_and_circle_in_node_frame() {
    let mut s = Stream::new();
    s.header(0)
        .user_option("model_units=1000")
        .open("config0")
        .open("sheet0")
        .open("view0")
        .open("3dmodel")
        .open("includes")
        .open("instance0")
        .open("part")
        .modelling_matrix(&translation([0.01, 0.02, 0.03]))
        .open("/include library/shared/body0")
        .open("body0sub0")
        .open("a_perim")
        .close()
        .slot()
        .close()
        .close()
        .include("/include library/shared/body0")
        .close()
        .close()
        .close()
        .close()
        .close()
        .close()
        .close();
    s.separator();
    side_line_and_circle(
        &mut s,
        0,
        [[0.0, 0.0, 0.0], [0.005, 0.0, 0.0]],
        [[0.002, 0.0, 0.0], [0.0, 0.002, 0.0], [-0.002, 0.0, 0.0]],
    );
    s.separator().trailer_and_end();

    let bytes = s.into_bytes();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, tree, structure) = collect_tree_and_structure(&bytes, &arena, &policy);
    let mut ir = CadIr::empty();
    let mut root = ProductDefinition::root(crate::ids::definition(0), ExternalDocument::default());
    root.kind = Some(ProductDefinitionKind::Part);
    ir.model.product_definitions.push(root);

    let mut claimed = ClaimedSide::default();
    let mut losses = Vec::new();
    super::super::apply(&ctx, &tree, &structure, &mut ir, &mut claimed, &mut losses).unwrap();
    ir.finalize();

    assert_eq!(tree.annotation_object_count(&claimed.objects), 0);
    assert_eq!(ir.geometry.curves.len(), 2);
    let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) =
        &ir.geometry.curves[1].geometry
    else {
        panic!("expected circle");
    };
    let center = circle.center().get();
    assert!((center.x - 10.0).abs() < 1e-4, "center={center:?}");
    assert!((center.y - 20.0).abs() < 1e-4, "center={center:?}");
    assert!((center.z - 30.0).abs() < 1e-4, "center={center:?}");
    assert!((circle.radius().get() - 2.0).abs() < 1e-4);
    let report = validate_neutral(&ir).unwrap();
    assert!(report.is_ok(), "{:#?}", report.findings);
}

#[test]
fn leaves_unreferenced_or_invalid_a_perim_unclaimed() {
    let mut s = Stream::new();
    s.header(0)
        // Inactive config defines body0 with an a_perim line that active config0 never references.
        .open("config1")
        .raw(&[b'V', 0xff, 0x00, 0xff, 0xff, 0x00, 0x00, 0x03, 0x00])
        .open("includes")
        .open("assempart0")
        .open("part")
        .open("/include library/shared/body0")
        .open("a_perim")
        .close()
        .slot()
        .close()
        .include("/include library/shared/body0")
        .close()
        .close()
        .close()
        .close()
        // Active config0 references body1 whose a_perim mixes a line and an unsupported marker.
        .open("config0")
        .open("includes")
        .open("instance1")
        .open("part")
        .open("/include library/shared/body1")
        .open("a_perim")
        .close()
        .slot()
        .close()
        .include("/include library/shared/body1")
        .close()
        .close()
        .close()
        .close();
    s.separator();
    side_line(&mut s, 0, [0.0, 0.0, 0.0], [0.01, 0.0, 0.0]);
    s.raw(b"s");
    s.raw(&1_u32.to_le_bytes());
    s.raw(b"l");
    push_f32s(&mut s, &[0.0, 0.0, 0.0, 0.01, 0.0, 0.0]);
    s.raw(b"X");
    push_f32s(&mut s, &[0.0, 0.0, 0.0]);
    s.close();
    s.separator().trailer_and_end();

    let bytes = s.into_bytes();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, tree, structure) = collect_tree_and_structure(&bytes, &arena, &policy);
    let mut ir = CadIr::empty();
    let mut root = ProductDefinition::root(crate::ids::definition(0), ExternalDocument::default());
    root.kind = Some(ProductDefinitionKind::Part);
    ir.model.product_definitions.push(root);

    let mut claimed = ClaimedSide::default();
    let mut losses = Vec::new();
    super::super::apply(&ctx, &tree, &structure, &mut ir, &mut claimed, &mut losses).unwrap();
    ir.finalize();

    assert!(ir.geometry.curves.is_empty());
    assert_eq!(tree.annotation_object_count(&claimed.objects), 2);
}
