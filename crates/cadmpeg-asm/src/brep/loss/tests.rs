// SPDX-License-Identifier: Apache-2.0

use super::{unmapped_support_charts, AsmLoss, KindCounts, RetainedKind};
use crate::brep::stats::Stats;
use crate::brep::AsmBrep;
use cadmpeg_ir::ids::{EdgeId, UnknownId};
use cadmpeg_ir::unknown::UnknownRecord;

fn retained(id: &str) -> UnknownRecord {
    UnknownRecord::retained(
        UnknownId::mint(id.to_owned()).expect("identity"),
        0,
        Vec::new(),
        Vec::new(),
    )
}

#[test]
fn geometry_kind_counts_keep_sorted_report_text() {
    let counts = std::collections::BTreeMap::from([("plane".into(), 2), ("spline".into(), 3)]);
    assert_eq!(KindCounts(&counts).to_string(), "plane=2, spline=3");
}

/// The identity of a retained record names the head of its source record,
/// under a scope that may name the source stream.
#[test]
fn a_retained_record_states_its_kind() {
    for (id, kind, untyped) in [
        ("sat:brep:tvertex#8", RetainedKind::Vertex, false),
        ("sat:brep:tedge#6", RetainedKind::Edge, false),
        ("alibre:brep:shell#3", RetainedKind::Shell, true),
        ("sat:brep:untyped-record#6", RetainedKind::Unnamed, true),
        ("f3d:Body.smbh:intcurve#7", RetainedKind::Carrier, true),
        ("f3d:face:spline#7", RetainedKind::Carrier, true),
    ] {
        let of = RetainedKind::of(&retained(id));
        assert_eq!(of, kind, "{id}");
        assert_eq!(of.is_untyped(), untyped, "{id}");
    }
}

#[test]
fn a_complete_decode_states_no_loss() {
    assert!(AsmBrep::default().losses().is_empty());
    let summary = Stats {
        nurbs_surfaces: 2,
        nurbs_curves: 3,
        ..Stats::default()
    };
    let brep = AsmBrep {
        stats: summary,
        ..AsmBrep::default()
    };
    assert!(brep.losses().is_empty());
}

/// Each count of residual records that has a meaning of its own is one loss,
/// the rest are records of kinds that the decode does not read, and the
/// tolerance of an edge is stated by its retained record.
#[test]
fn residual_counts_state_one_loss_each() {
    let mut stats = Stats::default();
    for (kind, count) in [
        ("cached-procedural-surface-untyped", 1),
        ("procedural-surface-fields-unprojected", 2),
        ("tcoedge-use-curve-invalid-interval", 3),
        ("tcoedge-extension-unsettled", 4),
        ("tcoedge-extension-tail-unread", 5),
        ("tedge-tolerance-unresolved", 6),
        ("pattern", 7),
        ("annotation", 8),
    ] {
        stats.other_record_kinds.insert(kind.to_owned(), count);
    }
    let brep = AsmBrep {
        stats,
        unknowns: vec![retained("sat:brep:tedge#6")],
        ..AsmBrep::default()
    };
    assert!(matches!(
        brep.losses().as_slice(),
        [
            AsmLoss::RecordRetained(RetainedKind::Edge),
            AsmLoss::SurfaceCacheUntyped { surfaces: 1 },
            AsmLoss::SurfaceFieldsUnprojected { surfaces: 2 },
            AsmLoss::UseCurveIntervalInvalid { coedges: 3 },
            AsmLoss::TolerantCoedgeExtensionUnsettled { coedges: 4 },
            AsmLoss::TolerantCoedgeExtensionTailUnread { coedges: 5 },
            AsmLoss::RecordsUnread { records: 15 },
        ]
    ));
}

#[test]
fn faces_without_a_surface_record_are_one_loss() {
    let mut stats = Stats::default();
    for (kind, count) in [("null-reference", 2), ("dangling-reference", 1)] {
        stats
            .missing_face_surface_kinds
            .insert(kind.to_owned(), count);
    }
    let brep = AsmBrep {
        stats,
        ..AsmBrep::default()
    };
    let losses = brep.losses();
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert_eq!(
        loss.to_string(),
        "3 face record(s) state no surface record; the document holds no face for them. \
         References: dangling-reference=1, null-reference=2"
    );
}

/// The text names each edge once, in order, and the largest residual.
#[test]
fn curve_losses_name_their_edges() {
    let edge = |id: &str| EdgeId::mint(id.to_owned()).expect("identity");
    let mut stats = Stats::default();
    stats.procedural_curve_kinds.insert("intcurve".into(), 2);
    let brep = AsmBrep {
        stats,
        undecoded_procedural_curve_edges: ["sat:brep:entity#9", "sat:brep:entity#4"]
            .map(|id| super::UndecodedProceduralCurveEdge {
                edge: edge(id),
                record_index: 0,
                kind: "intcurve".into(),
            })
            .into(),
        approximated_procedural_curve_edges: [1e-5, 2.5e-4]
            .map(|max_residual| super::ApproximatedProceduralCurveEdge {
                edge: edge("sat:brep:entity#5"),
                record_index: 0,
                max_residual,
            })
            .into(),
        ..AsmBrep::default()
    };
    let losses = brep.losses();
    let [undecoded, approximated] = losses.as_slice() else {
        panic!("two losses: {losses:?}");
    };
    let undecoded = undecoded.to_string();
    assert!(undecoded.starts_with("2 edge(s) "), "{undecoded}");
    assert!(
        undecoded
            .ends_with("Native kinds: intcurve=2. Edges: sat:brep:entity#4, sat:brep:entity#9"),
        "{undecoded}"
    );
    let approximated = approximated.to_string();
    assert!(
        approximated.ends_with("(max residual 2.500e-4 mm): sat:brep:entity#5"),
        "{approximated}"
    );
}

#[test]
fn a_native_support_pcurve_without_a_surface_is_named_by_its_side() {
    for (surface_present, pcurve_present, messages) in [
        (false, false, &[][..]),
        (true, false, &[]),
        (true, true, &[]),
        (
            false,
            true,
            &["Curve test:model:construction#0 support side 0 retains its native pcurve without a neutral surface chart"],
        ),
    ] {
        let ir =
            cadmpeg_test_support::intersection::unbound_support(surface_present, pcurve_present);
        assert!(unmapped_support_charts(&ir.geometry.procedural_curves).eq(messages.iter().copied()));
    }
}
