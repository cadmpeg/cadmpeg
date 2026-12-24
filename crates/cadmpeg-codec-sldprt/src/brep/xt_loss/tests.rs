// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::document::CadIr;
use cadmpeg_parasolid::records::AssumedFieldLists;
use cadmpeg_parasolid::xt::driver::XtStats;
use cadmpeg_parasolid::xt::issue::XtLoss;

use super::{completion_losses, xt_loss};
use crate::loss::SldprtLossCode;

/// The code and message of the SLDPRT loss of `fact`.
fn mapped(fact: &XtLoss) -> (SldprtLossCode, String) {
    let note = xt_loss(fact).expect("the fact charges a loss");
    let code = [
        SldprtLossCode::GeometryFamilyNotTransferred,
        SldprtLossCode::GeometryCarrierAssumed,
        SldprtLossCode::GeometryMeshBodyNotTransferred,
        SldprtLossCode::GeometryCompletionBudgetExhausted,
        SldprtLossCode::KernelSchemaBaseUnestablished,
        SldprtLossCode::KernelSchemaFieldsAssumed,
        SldprtLossCode::TopologyEdgeIntervalReanchored,
        SldprtLossCode::TopologyEdgeIntervalOffChart,
        SldprtLossCode::TopologyEdgeIntervalDropped,
        SldprtLossCode::TopologyFinPcurveIncidenceAssumed,
        SldprtLossCode::GeometryIntersectionTerminatorAbsent,
    ]
    .into_iter()
    .find(|code| code.kind() == note.code)
    .expect("a mapped code");
    (code, note.message)
}

#[test]
fn an_unread_node_family_is_a_family_not_transferred() {
    let (code, message) = mapped(&XtLoss::PrimaryFamilyUnread {
        stream: 0,
        kind: 9_999,
        count: 3,
    });
    assert_eq!(code, SldprtLossCode::GeometryFamilyNotTransferred);
    assert_eq!(
        message,
        "the stream frames 3 node type 9999 node(s) with no neutral transfer"
    );
}

#[test]
fn an_absent_intersection_limit_is_a_terminator_absent_loss() {
    let (code, message) = mapped(&XtLoss::IntersectionLimitAbsent {
        stream: 0,
        offset: 40,
    });
    assert_eq!(code, SldprtLossCode::GeometryIntersectionTerminatorAbsent);
    assert!(
        message.starts_with("intersection at stream byte 40 names a LIMIT record"),
        "{message}"
    );
}

#[test]
fn an_unverified_cache_tolerance_is_a_completion_budget_loss() {
    let (code, _) = mapped(&XtLoss::IntersectionCacheToleranceUnverified { count: 3 });
    assert_eq!(code, SldprtLossCode::GeometryCompletionBudgetExhausted);
}

#[test]
fn an_undocumented_blend_subtype_is_an_assumed_carrier() {
    let (code, message) = mapped(&XtLoss::CarrierBlendSubtypeAssumed {
        stream: 0,
        offset: 40,
        subtype: 7,
    });
    assert_eq!(code, SldprtLossCode::GeometryCarrierAssumed);
    assert!(
        message.starts_with("BLEND_SURF at stream byte 40 "),
        "{message}"
    );
}

#[test]
fn an_unestablished_schema_base_is_a_schema_base_loss() {
    let (code, message) = mapped(&XtLoss::SchemaBaseUnestablished {
        stream: 0,
        base: 9_000,
        offset: 12,
    });
    assert_eq!(code, SldprtLossCode::KernelSchemaBaseUnestablished);
    assert_eq!(
        message,
        "the stream declares schema base 9000; schema field lists are not applied from stream \
         byte 12"
    );
}

#[test]
fn assumed_field_lists_are_an_assumed_kernel_schema_loss() {
    let (code, message) = mapped(&XtLoss::SchemaFieldListsAssumed {
        stream: 0,
        schema: 16_100,
        lists: AssumedFieldLists::V16100,
    });
    assert_eq!(code, SldprtLossCode::KernelSchemaFieldsAssumed);
    assert!(
        message.starts_with("the stream declares direct schema 16100;"),
        "{message}"
    );
}

#[test]
fn edge_interval_facts_map_to_their_own_codes() {
    for (fact, expected, counted) in [
        (
            XtLoss::EdgeIntervalReanchored {
                stream: 0,
                count: 2,
            },
            SldprtLossCode::TopologyEdgeIntervalReanchored,
            "2 edge(s) state trim limits whose ends miss the edge vertices",
        ),
        (
            XtLoss::EdgeIntervalOffChart {
                stream: 0,
                count: 3,
                gap: 0.25,
            },
            SldprtLossCode::TopologyEdgeIntervalOffChart,
            "3 edge(s) keep trim limits that evaluate to the intersection chart points",
        ),
        (
            XtLoss::EdgeIntervalDropped {
                stream: 0,
                count: 4,
            },
            SldprtLossCode::TopologyEdgeIntervalDropped,
            "4 edge(s) state trim limits that bind to no range of their curve",
        ),
    ] {
        let (code, message) = mapped(&fact);
        assert_eq!(code, expected);
        assert!(message.starts_with(counted), "{message}");
    }
    let (_, message) = mapped(&XtLoss::EdgeIntervalOffChart {
        stream: 0,
        count: 1,
        gap: 0.25,
    });
    assert!(
        message.contains("up to 0.250000 mm off the chart"),
        "{message}"
    );
}

#[test]
fn an_assumed_fin_pcurve_incidence_is_its_own_code() {
    let (code, message) = mapped(&XtLoss::FinPcurveIncidenceAssumed {
        stream: 0,
        count: 5,
    });
    assert_eq!(code, SldprtLossCode::TopologyFinPcurveIncidenceAssumed);
    assert!(message.starts_with("5 FIN pcurve(s) attach "), "{message}");
}

#[test]
fn an_exhausted_completion_phase_charges_the_budget_loss() {
    let ir = CadIr::empty();
    assert!(completion_losses(&ir, &XtStats::default()).is_empty());
    let mut stats = XtStats {
        adaptive_geometry_exhausted: true,
        ..XtStats::default()
    };
    stats.completion.coupled.samples_exhausted = true;
    let losses = completion_losses(&ir, &stats);
    let [note] = losses.as_slice() else {
        panic!("one budget loss");
    };
    assert_eq!(
        note.code,
        SldprtLossCode::GeometryCompletionBudgetExhausted.kind()
    );
    assert_eq!(
        note.message,
        "checks of curves and surfaces against the topology, fits of support UV values through \
         the opposite support surface stopped at the work limit before every carrier completed"
    );
}

#[test]
fn an_unusable_mesh_carrier_is_a_mesh_body_not_transferred_loss() {
    let (code, message) = mapped(&XtLoss::CarrierMeshNotTransferred {
        stream: 0,
        offset: 64,
        cause: "no PSM_MESH",
    });
    assert_eq!(code, SldprtLossCode::GeometryMeshBodyNotTransferred);
    assert!(message.starts_with("MESH at stream byte 64 "), "{message}");
}

#[test]
fn an_incomplete_intersection_lane_charges_a_pcurve_loss() {
    use cadmpeg_parasolid::xt::carrier::support_uv::LaneAttemptStop;
    let ir = cadmpeg_test_support::intersection::unbound_support(false, false);
    let procedural = ir.geometry.procedural_curves[0].id.clone();
    let stats = XtStats {
        lane_attempts: [((procedural, 0), LaneAttemptStop::Unreached)].into(),
        ..XtStats::default()
    };
    let losses = completion_losses(&ir, &stats);
    let [note] = losses.as_slice() else {
        panic!("one lane loss");
    };
    assert_eq!(
        note.code,
        SldprtLossCode::GeometryPcurveNotTransferred.kind()
    );
    assert!(
        note.message
            .starts_with("1 intersection pcurve lane(s) have no certified parameterization"),
        "{}",
        note.message
    );
}
