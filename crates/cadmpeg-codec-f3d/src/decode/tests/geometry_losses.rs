// SPDX-License-Identifier: Apache-2.0
//! The losses that the counts and the edges of a decoded BREP charge.

use crate::loss::named_records::NamedRecords;
use crate::loss::F3dLossCode;

/// The losses of `brep` beyond the losses of an empty BREP.
fn charged(brep: &crate::brep::Brep) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let empty = super::super::geometry_losses(&crate::brep::Brep::default());
    super::super::geometry_losses(brep)
        .into_iter()
        .filter(|loss| !empty.contains(loss))
        .collect()
}

/// Whether a BREP with the statistics that `set` states charges `code` alone,
/// with a message that holds each of `parts`.
#[track_caller]
fn assert_charges(
    set: impl FnOnce(&mut cadmpeg_asm::brep::stats::Stats),
    code: F3dLossCode,
    parts: &[&str],
) {
    let mut brep = crate::brep::Brep::default();
    set(&mut brep.asm.stats);
    let losses = charged(&brep);
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert_eq!(loss.code, code.kind());
    for part in parts {
        assert!(loss.message.contains(part), "{}", loss.message);
    }
}

fn kinds(kind: &str, count: usize) -> std::collections::BTreeMap<String, usize> {
    std::collections::BTreeMap::from([(kind.to_owned(), count)])
}

#[test]
fn nurbs_carriers_of_surfaces_and_curves_are_two_losses() {
    assert_charges(
        |stats| stats.nurbs_surfaces = 3,
        F3dLossCode::NurbsSurfaceCarrier,
        &["3 spline surface record(s)"],
    );
    assert_charges(
        |stats| stats.nurbs_curves = 2,
        F3dLossCode::NurbsCurveCarrier,
        &["2 procedural curve record(s)"],
    );
}

#[test]
fn a_face_on_a_mesh_surface_sentinel_is_one_loss() {
    assert_charges(
        |stats| stats.mesh_surface_faces = 1,
        F3dLossCode::MeshSurfaceSentinel,
        &["1 face(s)", "mesh_surface"],
    );
}

#[test]
fn unread_surfaces_curves_and_pcurves_name_their_native_kinds() {
    assert_charges(
        |stats| stats.unknown_surface_kinds = kinds("sweep_sur", 2),
        F3dLossCode::SurfaceShapeNotDecoded,
        &["2 face(s)", "sweep_sur=2"],
    );
    assert_charges(
        |stats| stats.procedural_curve_kinds = kinds("intcurve", 4),
        F3dLossCode::ProceduralCurveUndecoded,
        &["4 edge(s)", "intcurve=4"],
    );
    assert_charges(
        |stats| stats.undecoded_pcurve_kinds = kinds("pcurve", 5),
        F3dLossCode::PcurveUndecoded,
        &["5 coedge(s)", "pcurve=5"],
    );
    assert_charges(
        |stats| stats.other_record_kinds = kinds("vendor_attrib", 6),
        F3dLossCode::SolvedRecordUntyped,
        &["6 solved-record", "vendor_attrib=6"],
    );
}

#[test]
fn a_blend_with_one_resolved_support_is_one_loss() {
    assert_charges(
        |stats| stats.partial_procedural_supports = 1,
        F3dLossCode::BlendSupportPartial,
        &["1 rolling-ball blend definition(s)"],
    );
}

#[test]
fn a_fitted_edge_curve_names_its_edge_and_the_largest_residual() {
    let mut brep = crate::brep::Brep::default();
    for (edge, record_index, max_residual) in
        [("f3d:brep:edge#7", 7, 0.002), ("f3d:brep:edge#9", 9, 0.001)]
    {
        brep.asm.approximated_procedural_curve_edges.push(
            cadmpeg_asm::brep::ApproximatedProceduralCurveEdge {
                edge: cadmpeg_ir::ids::EdgeId::mint(edge).expect("identity grammar"),
                record_index,
                max_residual,
            },
        );
    }
    let losses = charged(&brep);
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert_eq!(loss.code, F3dLossCode::ProceduralCurveApproximated.kind());
    assert!(
        loss.message.contains("f3d:brep:edge#7, f3d:brep:edge#9"),
        "{}",
        loss.message
    );
    assert!(loss.message.contains("2.000e-3 mm"), "{}", loss.message);
}

#[test]
fn a_face_without_a_loop_on_an_unbounded_surface_is_one_loss_per_face() {
    let mut brep = crate::brep::Brep::default();
    for (face, record_index, surface_kind) in [
        ("f3d:brep:face#7", 7, "plane"),
        ("f3d:brep:face#9", 9, "cylinder"),
    ] {
        brep.asm
            .unbounded_faces
            .push(cadmpeg_asm::brep::UnboundedFace {
                face: cadmpeg_ir::ids::FaceId::mint(face).expect("identity grammar"),
                record_index,
                surface_kind,
            });
    }
    let losses = charged(&brep);
    let [plane, cylinder] = losses.as_slice() else {
        panic!("one loss per face: {losses:?}");
    };
    for (loss, parts) in [
        (plane, ["record 7", "plane", "f3d:brep:face#7"]),
        (cylinder, ["record 9", "cylinder", "f3d:brep:face#9"]),
    ] {
        assert_eq!(loss.code, F3dLossCode::TopologyFaceBoundaryUnstated.kind());
        for part in parts {
            assert!(loss.message.contains(part), "{}", loss.message);
        }
    }
}

#[test]
fn an_undecoded_brep_blob_is_named() {
    assert!(super::super::undecoded_blobs_loss(&NamedRecords::default()).is_none());
    let blob = "FusionAssetName[Active]/Breps.BlobParts/BREP.second.smb";
    let loss = super::super::undecoded_blobs_loss(&NamedRecords::from_iter([blob]))
        .expect("one undecoded blob");
    assert_eq!(loss.code, F3dLossCode::BrepBlobUndecoded.kind());
    assert!(loss.message.starts_with("1 "), "{}", loss.message);
    assert!(loss.message.contains(blob), "{}", loss.message);
}
