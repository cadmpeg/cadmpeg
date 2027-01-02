// SPDX-License-Identifier: Apache-2.0

use crate::resolved_features::stream_votes::StreamVotes;
use std::collections::HashSet;

use cadmpeg_ir::design::configuration::{DesignConfiguration, Overrides};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::{ConfigurationId, ContainerId, FeatureId};
use cadmpeg_ir::design::ops::body::{PatternInstances, PatternSeeds};
use cadmpeg_ir::design::ops::shared::PatternLayout;
use cadmpeg_ir::design::options::{Boolean, BooleanOp, NativeOption};
use cadmpeg_ir::design::refs::Position;
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::math::{Point3, Vector3};

use super::super::super::configurations::Configurations;
use super::super::super::ops::UNREAD_BOOLEAN;
use super::super::super::read::selections::Hops;
use super::super::super::states::booleans;
use super::super::{
    assert_no_design_findings, no_ids, objects, part_with_history, timeline_feature,
};
use crate::carchive::reader::{TablePatternData, TablePatternSkipped, TableReference};
use crate::carchive::PatternSeeds as SeedList;
use crate::loss::SldprtLossCode;
use crate::resolved_features::datums::{AxesFrame, Datums};
use crate::resolved_features::walked_patterns::WalkedPatterns;

fn close(got: f64, want: f64) -> bool {
    (got - want).abs() <= 1e-6
}

fn seed_list(table: Option<TablePatternData>) -> SeedList {
    SeedList {
        at: 40,
        pattern: Some("TablePat1".into()),
        seeds: vec![Some("Hole1".into())],
        parameters: Vec::new(),
        axis: None,
        axis_line: false,
        other_sources: false,
        copy_word: None,
        body_sources: None,
        axis_reference: None,
        axis_entity: None,
        directions: [None, None],
        body_carrier: None,
        mirror_plane: None,
        reverse: None,
        table_pattern: table,
    }
}

fn table_pattern_part() -> cadmpeg_ir::document::CadIr {
    let history = br#"<Keywords Name="Part">
        <Feature Name="Hole1" id="12"/>
        <Feature Name="Csys1" Type="CoordSys" id="24"/>
        <Feature Name="TablePat1" Type="TablePattern" id="36"/>
    </Keywords>"#;
    part_with_history(
        history,
        &[
            ("moICE_c", "Hole1", 12),
            ("moCoordSys_c", "Csys1", 24),
            ("moTablePattern_c", "TablePat1", 36),
        ],
    )
}

fn unread_for(unread: &[(FeatureId, &'static str)], feature: &FeatureId) -> HashSet<&'static str> {
    unread
        .iter()
        .filter(|(id, _)| id == feature)
        .map(|(_, operand)| *operand)
        .collect()
}

struct TableRun {
    feature: cadmpeg_ir::design::feature::Feature,
    hole_id: FeatureId,
    csys_id: FeatureId,
    unread: Vec<(FeatureId, &'static str)>,
    losses: Vec<cadmpeg_ir::report::loss::LossNote>,
}

fn run_table_pattern(csys_frame: Option<AxesFrame>, table: Option<TablePatternData>) -> TableRun {
    let ir = table_pattern_part();
    let native = crate::test_support::native::sldprt_native(&ir);
    let lanes = native.feature_input_lanes.as_slice();
    let lane_id = lanes[0].id.clone();
    let walked = WalkedPatterns::from([(lane_id, vec![seed_list(table)])]);
    let mut objs = objects(&native.feature_histories, lanes);
    objs.witnessed.patterns = &walked;
    let mut datums = Datums::default();
    if let Some(frame) = csys_frame {
        let csys_record_id = native.feature_histories[0].features[1].id.clone();
        datums.frames.insert(csys_record_id, frame);
    }
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let stated = crate::design_read::DesignRead {
        nodes: crate::node_read::read(
            &native.feature_histories,
            &datums,
            lanes,
            &crate::resolved_features::stream_votes::StreamVotes::default(),
        )
        .unwrap(),
        parameters: crate::history::parameters::project_parameters(&ctx, &native.feature_histories)
            .unwrap(),
        ..Default::default()
    };
    let read = super::super::super::read::Read::new(
        &native.feature_histories,
        lanes,
        &datums,
        &datums,
        Hops::default(),
        objs,
        ir.tolerances,
    );
    let mut timeline = super::super::super::tree::timeline(&native.feature_histories).unwrap();
    let entries = super::super::super::parameters::Entries::new(
        &native.feature_histories,
        &native.feature_histories,
        &timeline,
    )
    .unwrap();
    let typed = super::super::super::typed::project(
        &ir.model.tessellations,
        &stated,
        &read,
        &mut timeline,
        &entries,
        &super::super::super::typed::Scope {
            ctx: &ctx,
            definition: &ir.design.scopes[0].definition,
            outside_profile: &HashSet::new(),
            geometry: &ir.geometry,
            linear: ir.tolerances.linear.get(),
            configured: &[],
            active: None,
            built: None,
            sheet: crate::design_v11::sheet_metal::Inputs::default(),
        },
        no_ids(),
    )
    .unwrap();
    let hole_id = timeline_feature(&timeline, "Hole1").id.clone();
    let csys_id = timeline_feature(&timeline, "Csys1").id.clone();
    let feature = timeline_feature(&timeline, "TablePat1").clone();
    TableRun {
        feature,
        hole_id,
        csys_id,
        unread: typed.unread,
        losses: typed.operations,
    }
}

#[test]
fn a_table_pattern_states_seeds_ordered_points_coordinate_system_and_reference() {
    let angle = std::f64::consts::FRAC_PI_6;
    let frame = (
        Point3::new(22.0, 14.0, 8.0),
        Vector3::new(angle.cos(), angle.sin(), 0.0),
        Vector3::new(-angle.sin(), angle.cos(), 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    );
    let table = TablePatternData {
        points: vec![[0.032, -0.014], [0.058, 0.021], [0.011, 0.047]],
        coordinate_system: Some(24),
        reference_point: [0.012, 0.016, 0.008],
        reference: TableReference::Centroid,
        skipped_instances: TablePatternSkipped::Rows(Vec::new()),
    };
    let TableRun {
        feature,
        hole_id,
        csys_id,
        unread,
        ..
    } = run_table_pattern(Some(frame), Some(table));
    assert_eq!(
        unread_for(&unread, &feature.id),
        HashSet::from(["the layout of a pattern"])
    );
    let FeatureOperation::Pattern(pattern) = &feature.definition.operation else {
        panic!("expected pattern operation");
    };
    assert!(matches!(&pattern.layout, PatternLayout::Native(_)));
    assert_eq!(pattern.instances, PatternInstances::Implicit(Vec::new()));
    let PatternSeeds::Features { features, .. } = &pattern.seeds else {
        panic!("expected feature seeds");
    };
    let Picks::Named(seed_picks) = &features.picks else {
        panic!("expected named seeds");
    };
    let seed_picks = seed_picks.as_slice();
    assert_eq!(seed_picks.len(), 1);
    assert_eq!(seed_picks[0].target, PickTarget::FeatureResult(hole_id));

    let option = |name: &str| {
        pattern
            .native_options
            .iter()
            .find(|(k, _)| k.to_string() == name)
            .map(|(_, v)| v)
    };

    let Some(NativeOption::List(rows)) = option("sldprt:table_pattern_points") else {
        panic!("expected table_pattern_points list");
    };
    let want = [(32.0, -14.0), (58.0, 21.0), (11.0, 47.0)];
    assert_eq!(rows.len(), want.len());
    for (row, (wx, wy)) in rows.iter().zip(want) {
        let NativeOption::Point(pt) = row else {
            panic!("expected local point");
        };
        let raw = pt.as_raw();
        assert!(close(raw.x, wx) && close(raw.y, wy) && close(raw.z, 0.0));
    }

    let Some(NativeOption::OrderedSelection(csys_sel)) =
        option("sldprt:table_pattern_coordinate_system")
    else {
        panic!("expected coordinate system selection");
    };
    let Picks::Named(csys_picks) = &csys_sel.picks else {
        panic!("expected named coordinate system pick");
    };
    let csys_picks = csys_picks.as_slice();
    assert_eq!(csys_picks.len(), 1);
    assert_eq!(csys_picks[0].target, PickTarget::FeatureResult(csys_id));

    let Some(NativeOption::Frame(stated_frame)) =
        option("sldprt:table_pattern_coordinate_system_frame")
    else {
        panic!("expected resolved coordinate system frame");
    };
    assert!(close(stated_frame.origin.as_raw().x, 22.0));
    assert!(close(stated_frame.x_axis.as_raw().x, angle.cos()));
    assert!(close(stated_frame.y_axis.as_raw().x, -angle.sin()));

    let Some(NativeOption::Point(ref_pt)) = option("sldprt:table_pattern_reference_point") else {
        panic!("expected reference point");
    };
    assert!(
        close(ref_pt.as_raw().x, 12.0)
            && close(ref_pt.as_raw().y, 16.0)
            && close(ref_pt.as_raw().z, 8.0)
    );
    let Some(NativeOption::Text(Dimension::Literal(mode))) =
        option("sldprt:table_pattern_reference_mode")
    else {
        panic!("expected centroid mode");
    };
    assert_eq!(mode.as_str(), "centroid");
}

#[test]
fn a_table_pattern_reports_selected_reference_skipped_instances_and_unresolved_frame_independently()
{
    let frame = (
        Point3::new(0.0, 0.0, 8.0),
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    );

    // Selected reference point only.
    let selected_only = TablePatternData {
        points: vec![[0.02, 0.01], [0.05, 0.01]],
        coordinate_system: Some(24),
        reference_point: [0.009, 0.011, 0.008],
        reference: TableReference::Unread,
        skipped_instances: TablePatternSkipped::Rows(Vec::new()),
    };
    let TableRun {
        feature, unread, ..
    } = run_table_pattern(Some(frame), Some(selected_only));
    let FeatureOperation::Pattern(pattern) = &feature.definition.operation else {
        panic!("expected pattern operation");
    };
    assert!(
        !pattern
            .native_options
            .keys()
            .any(|k| k.to_string() == "sldprt:table_pattern_reference_mode"),
        "selected reference point must not claim centroid mode"
    );
    assert_eq!(
        unread_for(&unread, &feature.id),
        HashSet::from([
            "the layout of a pattern",
            "the selected reference point of a table-driven pattern",
        ])
    );

    // Unreadable skipped instances only.
    let skipped_only = TablePatternData {
        points: vec![[0.02, 0.01], [0.05, 0.01]],
        coordinate_system: Some(24),
        reference_point: [0.009, 0.011, 0.008],
        reference: TableReference::Centroid,
        skipped_instances: TablePatternSkipped::Unread,
    };
    let TableRun {
        feature, unread, ..
    } = run_table_pattern(Some(frame), Some(skipped_only));
    let FeatureOperation::Pattern(pattern) = &feature.definition.operation else {
        panic!("expected pattern operation");
    };
    assert!(pattern
        .native_options
        .keys()
        .any(|k| k.to_string() == "sldprt:table_pattern_reference_mode"));
    assert_eq!(pattern.instances, PatternInstances::Implicit(Vec::new()));
    assert_eq!(
        unread_for(&unread, &feature.id),
        HashSet::from([
            "the layout of a pattern",
            "the skipped instances of a table-driven pattern",
        ])
    );

    // Unresolved coordinate system frame (feature exists, frame missing).
    let unresolved_frame = TablePatternData {
        points: vec![[0.02, 0.01]],
        coordinate_system: Some(24),
        reference_point: [0.009, 0.011, 0.008],
        reference: TableReference::Centroid,
        skipped_instances: TablePatternSkipped::Rows(Vec::new()),
    };
    let TableRun {
        feature, unread, ..
    } = run_table_pattern(None, Some(unresolved_frame));
    let FeatureOperation::Pattern(pattern) = &feature.definition.operation else {
        panic!("expected pattern operation");
    };
    assert!(pattern
        .native_options
        .keys()
        .any(|k| k.to_string() == "sldprt:table_pattern_coordinate_system"));
    assert!(!pattern
        .native_options
        .keys()
        .any(|k| k.to_string() == "sldprt:table_pattern_coordinate_system_frame"));
    assert_eq!(
        unread_for(&unread, &feature.id),
        HashSet::from([
            "the layout of a pattern",
            "the coordinate system frame of a table-driven pattern",
        ])
    );
}

#[test]
fn a_table_pattern_reports_unread_when_walked_data_or_csys_is_missing() {
    let TableRun {
        feature,
        unread,
        losses,
        ..
    } = run_table_pattern(None, None);
    let FeatureOperation::Pattern(pattern) = &feature.definition.operation else {
        panic!("expected pattern operation");
    };
    assert!(pattern.native_options.is_empty());
    assert_eq!(
        unread_for(&unread, &feature.id),
        HashSet::from([
            "the layout of a pattern",
            "the coordinates of a table-driven pattern",
            "the coordinate system of a table-driven pattern",
            "the reference point of a table-driven pattern",
        ])
    );
    assert!(losses
        .iter()
        .any(|loss| loss.code == SldprtLossCode::DesignOperandUnread.kind()));

    let unresolved_csys_table = TablePatternData {
        points: vec![[0.02, 0.01]],
        coordinate_system: Some(999),
        reference_point: [0.01, 0.01, 0.005],
        reference: TableReference::Centroid,
        skipped_instances: TablePatternSkipped::Rows(Vec::new()),
    };
    let TableRun {
        feature, unread, ..
    } = run_table_pattern(None, Some(unresolved_csys_table));
    let FeatureOperation::Pattern(pattern) = &feature.definition.operation else {
        panic!("expected pattern operation");
    };
    assert!(!pattern
        .native_options
        .keys()
        .any(|k| k.to_string() == "sldprt:table_pattern_coordinate_system"));
    assert_eq!(
        unread_for(&unread, &feature.id),
        HashSet::from([
            "the layout of a pattern",
            "the coordinate system of a table-driven pattern",
        ])
    );
}

#[test]
fn a_table_pattern_preserves_configuration_specific_losses() {
    let ir = table_pattern_part();
    let native = crate::test_support::native::sldprt_native(&ir);
    let lanes = native.feature_input_lanes.as_slice();
    let lane_id = lanes[0].id.clone();
    let csys_record_id = native.feature_histories[0].features[1].id.clone();
    let frame = (
        Point3::new(0.0, 0.0, 10.0),
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    );

    let clean_table = TablePatternData {
        points: vec![[0.045, 0.015], [0.075, 0.015]],
        coordinate_system: Some(24),
        reference_point: [0.015, 0.015, 0.010],
        reference: TableReference::Centroid,
        skipped_instances: TablePatternSkipped::Rows(Vec::new()),
    };
    let other_table = TablePatternData {
        points: vec![[0.045, 0.015], [0.075, 0.015]],
        coordinate_system: Some(24),
        reference_point: [0.010, 0.012, 0.010],
        reference: TableReference::Unread,
        skipped_instances: TablePatternSkipped::Unread,
    };

    let walked_clean =
        WalkedPatterns::from([(lane_id.clone(), vec![seed_list(Some(clean_table))])]);
    let walked_other = WalkedPatterns::from([(lane_id, vec![seed_list(Some(other_table))])]);

    let mut datums_resolved = Datums::default();
    datums_resolved.frames.insert(csys_record_id, frame);
    let datums_unresolved = Datums::default();

    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let stated = crate::design_read::DesignRead {
        nodes: crate::node_read::read(
            &native.feature_histories,
            &datums_resolved,
            lanes,
            &crate::resolved_features::stream_votes::StreamVotes::default(),
        )
        .unwrap(),
        parameters: crate::history::parameters::project_parameters(&ctx, &native.feature_histories)
            .unwrap(),
        ..Default::default()
    };

    let mut objs_base = objects(&native.feature_histories, lanes);
    objs_base.witnessed.patterns = &walked_clean;
    let read_base = super::super::super::read::Read::new(
        &native.feature_histories,
        lanes,
        &datums_resolved,
        &datums_resolved,
        Hops::default(),
        objs_base,
        ir.tolerances,
    );

    let mut objs_active = objects(&native.feature_histories, lanes);
    objs_active.witnessed.patterns = &walked_clean;
    let read_active = super::super::super::read::Read::new(
        &native.feature_histories,
        lanes,
        &datums_resolved,
        &datums_resolved,
        Hops::default(),
        objs_active,
        ir.tolerances,
    );

    let mut objs_other = objects(&native.feature_histories, lanes);
    objs_other.witnessed.patterns = &walked_other;
    let read_other = super::super::super::read::Read::new(
        &native.feature_histories,
        lanes,
        &datums_unresolved,
        &datums_unresolved,
        Hops::default(),
        objs_other,
        ir.tolerances,
    );

    let active_id = ConfigurationId::mint("sldprt:model:configuration#Default").unwrap();
    let other_id = ConfigurationId::mint("sldprt:model:configuration#Other").unwrap();
    let configured = [(active_id.clone(), read_active), (other_id, read_other)];

    let mut timeline = super::super::super::tree::timeline(&native.feature_histories).unwrap();
    let entries = super::super::super::parameters::Entries::new(
        &native.feature_histories,
        &native.feature_histories,
        &timeline,
    )
    .unwrap();
    let typed = super::super::super::typed::project(
        &ir.model.tessellations,
        &stated,
        &read_base,
        &mut timeline,
        &entries,
        &super::super::super::typed::Scope {
            ctx: &ctx,
            definition: &ir.design.scopes[0].definition,
            outside_profile: &HashSet::new(),
            geometry: &ir.geometry,
            linear: ir.tolerances.linear.get(),
            configured: &configured,
            active: Some(&active_id),
            built: None,
            sheet: crate::design_v11::sheet_metal::Inputs::default(),
        },
        no_ids(),
    )
    .unwrap();

    let pat = timeline_feature(&timeline, "TablePat1");
    assert_eq!(
        unread_for(&typed.unread, &pat.id),
        HashSet::from(["the layout of a pattern"])
    );
    assert_eq!(
        unread_for(&typed.configured_unread, &pat.id),
        HashSet::from([
            "the coordinate system frame of a table-driven pattern",
            "the selected reference point of a table-driven pattern",
            "the skipped instances of a table-driven pattern",
        ])
    );
    let unread_note = typed
        .operations
        .iter()
        .find(|note| note.code == SldprtLossCode::DesignOperandUnread.kind())
        .expect("unread operand loss note");
    assert!(unread_note
        .message
        .contains("the coordinate system frame of a table-driven pattern"));
    assert!(unread_note
        .message
        .contains("the selected reference point of a table-driven pattern"));
    assert!(unread_note
        .message
        .contains("the skipped instances of a table-driven pattern"));

    // Also verify losses occurring only in the active configuration lane are preserved
    // without polluting the base unread list.
    let mut objs_base_2 = objects(&native.feature_histories, lanes);
    objs_base_2.witnessed.patterns = &walked_clean;
    let read_base_2 = super::super::super::read::Read::new(
        &native.feature_histories,
        lanes,
        &datums_resolved,
        &datums_resolved,
        Hops::default(),
        objs_base_2,
        ir.tolerances,
    );
    let mut objs_active_2 = objects(&native.feature_histories, lanes);
    objs_active_2.witnessed.patterns = &walked_other;
    let read_active_2 = super::super::super::read::Read::new(
        &native.feature_histories,
        lanes,
        &datums_unresolved,
        &datums_unresolved,
        Hops::default(),
        objs_active_2,
        ir.tolerances,
    );
    let configured_2 = [(active_id.clone(), read_active_2)];
    let mut timeline_2 = super::super::super::tree::timeline(&native.feature_histories).unwrap();
    let entries_2 = super::super::super::parameters::Entries::new(
        &native.feature_histories,
        &native.feature_histories,
        &timeline_2,
    )
    .unwrap();
    let typed_2 = super::super::super::typed::project(
        &ir.model.tessellations,
        &stated,
        &read_base_2,
        &mut timeline_2,
        &entries_2,
        &super::super::super::typed::Scope {
            ctx: &ctx,
            definition: &ir.design.scopes[0].definition,
            outside_profile: &HashSet::new(),
            geometry: &ir.geometry,
            linear: ir.tolerances.linear.get(),
            configured: &configured_2,
            active: Some(&active_id),
            built: None,
            sheet: crate::design_v11::sheet_metal::Inputs::default(),
        },
        no_ids(),
    )
    .unwrap();
    let pat_2 = timeline_feature(&timeline_2, "TablePat1");
    assert_eq!(
        unread_for(&typed_2.unread, &pat_2.id),
        HashSet::from(["the layout of a pattern"])
    );
    assert_eq!(
        unread_for(&typed_2.configured_unread, &pat_2.id),
        HashSet::from([
            "the coordinate system frame of a table-driven pattern",
            "the selected reference point of a table-driven pattern",
            "the skipped instances of a table-driven pattern",
        ])
    );
}

fn table_pattern_points_mm(definition: &FeatureDefinition) -> Vec<(f64, f64)> {
    let FeatureOperation::Pattern(pattern) = &definition.operation else {
        panic!("expected pattern operation");
    };
    let Some(NativeOption::List(rows)) = pattern
        .native_options
        .iter()
        .find(|(k, _)| k.to_string() == "sldprt:table_pattern_points")
        .map(|(_, v)| v)
    else {
        panic!("expected table_pattern_points");
    };
    rows.iter()
        .map(|row| {
            let NativeOption::Point(pt) = row else {
                panic!("expected local point");
            };
            let raw = pt.as_raw();
            assert!(close(raw.z, 0.0));
            (raw.x, raw.y)
        })
        .collect()
}

#[test]
fn a_table_pattern_emits_configuration_override_when_xy_row_differs() {
    let mut ir = table_pattern_part();
    let native = crate::test_support::native::sldprt_native(&ir);
    let lanes = native.feature_input_lanes.as_slice();
    let lane_id = lanes[0].id.clone();
    let csys_record_id = native.feature_histories[0].features[1].id.clone();
    let frame = (
        Point3::new(0.0, 0.0, 10.0),
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    );
    let mut datums = Datums::default();
    datums.frames.insert(csys_record_id, frame);

    let base_table = TablePatternData {
        points: vec![[0.045, 0.015], [0.075, 0.015], [0.040, 0.045]],
        coordinate_system: Some(24),
        reference_point: [0.015, 0.015, 0.010],
        reference: TableReference::Centroid,
        skipped_instances: TablePatternSkipped::Rows(Vec::new()),
    };
    let shifted_table = TablePatternData {
        points: vec![[0.045, 0.015], [0.082, 0.015], [0.040, 0.045]],
        coordinate_system: Some(24),
        reference_point: [0.015, 0.015, 0.010],
        reference: TableReference::Centroid,
        skipped_instances: TablePatternSkipped::Rows(Vec::new()),
    };

    let walked_base = WalkedPatterns::from([(lane_id.clone(), vec![seed_list(Some(base_table))])]);
    let walked_shifted =
        WalkedPatterns::from([(lane_id.clone(), vec![seed_list(Some(shifted_table))])]);
    let walked_missing = WalkedPatterns::from([(lane_id, vec![seed_list(None)])]);

    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let stated = crate::design_read::DesignRead {
        nodes: crate::node_read::read(
            &native.feature_histories,
            &datums,
            lanes,
            &crate::resolved_features::stream_votes::StreamVotes::default(),
        )
        .unwrap(),
        parameters: crate::history::parameters::project_parameters(&ctx, &native.feature_histories)
            .unwrap(),
        ..Default::default()
    };

    let mut objs_base = objects(&native.feature_histories, lanes);
    objs_base.witnessed.patterns = &walked_base;
    let read_base = super::super::super::read::Read::new(
        &native.feature_histories,
        lanes,
        &datums,
        &datums,
        Hops::default(),
        objs_base,
        ir.tolerances,
    );
    let mut objs_active = objects(&native.feature_histories, lanes);
    objs_active.witnessed.patterns = &walked_base;
    let read_active = super::super::super::read::Read::new(
        &native.feature_histories,
        lanes,
        &datums,
        &datums,
        Hops::default(),
        objs_active,
        ir.tolerances,
    );
    let mut objs_shifted = objects(&native.feature_histories, lanes);
    objs_shifted.witnessed.patterns = &walked_shifted;
    let read_shifted = super::super::super::read::Read::new(
        &native.feature_histories,
        lanes,
        &datums,
        &datums,
        Hops::default(),
        objs_shifted,
        ir.tolerances,
    );

    let default_id = ConfigurationId::mint("sldprt:model:configuration#Default").unwrap();
    let shifted_id = ConfigurationId::mint("sldprt:model:configuration#Shifted").unwrap();
    let configured = [
        (default_id.clone(), read_active),
        (shifted_id.clone(), read_shifted),
    ];

    let mut timeline = super::super::super::tree::timeline(&native.feature_histories).unwrap();
    let entries = super::super::super::parameters::Entries::new(
        &native.feature_histories,
        &native.feature_histories,
        &timeline,
    )
    .unwrap();
    let typed = super::super::super::typed::project(
        &ir.model.tessellations,
        &stated,
        &read_base,
        &mut timeline,
        &entries,
        &super::super::super::typed::Scope {
            ctx: &ctx,
            definition: &ir.design.scopes[0].definition,
            outside_profile: &HashSet::new(),
            geometry: &ir.geometry,
            linear: ir.tolerances.linear.get(),
            configured: &configured,
            active: Some(&default_id),
            built: None,
            sheet: crate::design_v11::sheet_metal::Inputs::default(),
        },
        no_ids(),
    )
    .unwrap();

    let scope_def = ir.design.scopes[0].definition.clone();
    let make_config = |id: &ConfigurationId| {
        DesignConfiguration::new(id.clone(), scope_def.clone(), Overrides::default())
    };
    let mut configurations = Configurations {
        records: vec![make_config(&default_id), make_config(&shifted_id)],
        active: Some(default_id.clone()),
    };
    let config_loss = super::super::super::configurations::definitions::project(
        &mut configurations,
        &mut timeline.features,
        &typed.configured,
        &typed.active,
        &objects(&native.feature_histories, lanes),
        &stated,
        &[],
    );
    assert!(
        config_loss.is_none(),
        "unexpected configuration loss: {config_loss:?}"
    );

    ir.design.features = timeline.features;
    ir.design.configurations = configurations.records;
    ir.design.scopes[0].active_configuration = configurations.active;
    assert_no_design_findings(&ir);

    let pat = ir
        .design
        .features
        .iter()
        .find(|f| f.name.as_deref() == Some("TablePat1"))
        .expect("base TablePat1");
    let base_pts = table_pattern_points_mm(&pat.definition);
    assert_eq!(base_pts.len(), 3);
    assert!(close(base_pts[0].0, 45.0) && close(base_pts[0].1, 15.0));
    assert!(close(base_pts[1].0, 75.0) && close(base_pts[1].1, 15.0));
    assert!(close(base_pts[2].0, 40.0) && close(base_pts[2].1, 45.0));

    let default_cfg = ir
        .design
        .configurations
        .iter()
        .find(|c| c.id == default_id)
        .unwrap();
    assert!(!default_cfg.overrides.features.contains_key(&pat.id));

    let shifted_cfg = ir
        .design
        .configurations
        .iter()
        .find(|c| c.id == shifted_id)
        .unwrap();
    let shifted_def = shifted_cfg
        .overrides
        .features
        .get(&pat.id)
        .and_then(|ov| ov.definition.as_ref())
        .expect("configuration override for TablePat1");
    let shifted_pts = table_pattern_points_mm(shifted_def);
    assert_eq!(shifted_pts.len(), 3);
    assert!(close(shifted_pts[0].0, 45.0) && close(shifted_pts[0].1, 15.0));
    assert!(close(shifted_pts[1].0, 82.0) && close(shifted_pts[1].1, 15.0));
    assert!(close(shifted_pts[2].0, 40.0) && close(shifted_pts[2].1, 45.0));

    // When the alternate lane has no decoded table options, keep base options intact and
    // report the unstated configuration difference.
    let mut objs_missing = objects(&native.feature_histories, lanes);
    objs_missing.witnessed.patterns = &walked_missing;
    let read_missing = super::super::super::read::Read::new(
        &native.feature_histories,
        lanes,
        &datums,
        &datums,
        Hops::default(),
        objs_missing,
        ir.tolerances,
    );
    let mut objs_active_2 = objects(&native.feature_histories, lanes);
    objs_active_2.witnessed.patterns = &walked_base;
    let read_active_2 = super::super::super::read::Read::new(
        &native.feature_histories,
        lanes,
        &datums,
        &datums,
        Hops::default(),
        objs_active_2,
        ir.tolerances,
    );
    let configured_missing = [
        (default_id.clone(), read_active_2),
        (shifted_id.clone(), read_missing),
    ];
    let mut timeline_m = super::super::super::tree::timeline(&native.feature_histories).unwrap();
    let entries_m = super::super::super::parameters::Entries::new(
        &native.feature_histories,
        &native.feature_histories,
        &timeline_m,
    )
    .unwrap();
    let typed_m = super::super::super::typed::project(
        &ir.model.tessellations,
        &stated,
        &read_base,
        &mut timeline_m,
        &entries_m,
        &super::super::super::typed::Scope {
            ctx: &ctx,
            definition: &ir.design.scopes[0].definition,
            outside_profile: &HashSet::new(),
            geometry: &ir.geometry,
            linear: ir.tolerances.linear.get(),
            configured: &configured_missing,
            active: Some(&default_id),
            built: None,
            sheet: crate::design_v11::sheet_metal::Inputs::default(),
        },
        no_ids(),
    )
    .unwrap();
    let mut configs_m = Configurations {
        records: vec![make_config(&default_id), make_config(&shifted_id)],
        active: Some(default_id),
    };
    let missing_loss = super::super::super::configurations::definitions::project(
        &mut configs_m,
        &mut timeline_m.features,
        &typed_m.configured,
        &typed_m.active,
        &objects(&native.feature_histories, lanes),
        &stated,
        &[],
    );
    assert_eq!(
        missing_loss.as_ref().map(|note| &note.code),
        Some(&SldprtLossCode::DesignConfigurationDefinitionUnstated.kind())
    );
    assert!(configs_m.records[1].overrides.features.is_empty());
}

#[test]
fn a_configuration_only_unread_boolean_does_not_overwrite_a_known_base_boolean() {
    let history = br#"<Keywords Name="Part">
        <Extrusion Name="Boss" Type="BossExtrude" id="12"/>
        <Feature Name="Rev1" Type="Revolution" id="24"/>
    </Keywords>"#;
    let ir = part_with_history(
        history,
        &[
            ("moExtrusion_c", "Boss", 12),
            ("moRevolution_c", "Rev1", 24),
        ],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let lanes = native.feature_input_lanes.as_slice();
    let rev_record_id = native.feature_histories[0].features[1].id.clone();
    let datums = Datums::default();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let stated = crate::design_read::DesignRead {
        nodes: crate::node_read::read(
            &native.feature_histories,
            &datums,
            lanes,
            &crate::resolved_features::stream_votes::StreamVotes::default(),
        )
        .unwrap(),
        parameters: crate::history::parameters::project_parameters(&ctx, &native.feature_histories)
            .unwrap(),
        ..Default::default()
    };

    let mut objs_base = objects(&native.feature_histories, lanes);
    objs_base
        .operations
        .insert(rev_record_id.clone(), BooleanOp::Join);
    let read_base = super::super::super::read::Read::new(
        &native.feature_histories,
        lanes,
        &datums,
        &datums,
        Hops::default(),
        objs_base,
        ir.tolerances,
    );

    let mut objs_active = objects(&native.feature_histories, lanes);
    objs_active
        .operations
        .insert(rev_record_id, BooleanOp::Join);
    let read_active = super::super::super::read::Read::new(
        &native.feature_histories,
        lanes,
        &datums,
        &datums,
        Hops::default(),
        objs_active,
        ir.tolerances,
    );

    let objs_other = objects(&native.feature_histories, lanes);
    let read_other = super::super::super::read::Read::new(
        &native.feature_histories,
        lanes,
        &datums,
        &datums,
        Hops::default(),
        objs_other,
        ir.tolerances,
    );

    let default_id = ConfigurationId::mint("sldprt:model:configuration#Default").unwrap();
    let other_id = ConfigurationId::mint("sldprt:model:configuration#Other").unwrap();
    let configured = [(default_id.clone(), read_active), (other_id, read_other)];

    let mut timeline = super::super::super::tree::timeline(&native.feature_histories).unwrap();
    let entries = super::super::super::parameters::Entries::new(
        &native.feature_histories,
        &native.feature_histories,
        &timeline,
    )
    .unwrap();
    let typed = super::super::super::typed::project(
        &ir.model.tessellations,
        &stated,
        &read_base,
        &mut timeline,
        &entries,
        &super::super::super::typed::Scope {
            ctx: &ctx,
            definition: &ir.design.scopes[0].definition,
            outside_profile: &HashSet::new(),
            geometry: &ir.geometry,
            linear: ir.tolerances.linear.get(),
            configured: &configured,
            active: Some(&default_id),
            built: None,
            sheet: crate::design_v11::sheet_metal::Inputs::default(),
        },
        no_ids(),
    )
    .unwrap();

    let rev_id = timeline_feature(&timeline, "Rev1").id.clone();
    assert!(!unread_for(&typed.unread, &rev_id).contains(UNREAD_BOOLEAN));
    assert!(!unread_for(&typed.configured_unread, &rev_id).contains(UNREAD_BOOLEAN));
    assert!(typed.operations.iter().all(|note| {
        note.code != SldprtLossCode::DesignOperandUnread.kind()
            || !note.message.contains(UNREAD_BOOLEAN)
    }));

    let start = Position::Start(ContainerId::mint("sldprt:model:container#timeline").unwrap());
    let mut base_unread = typed.unread.clone();
    let settled = booleans::settle(
        &mut timeline.features,
        &booleans::Settled {
            scope: &ir.design.scopes[0].definition,
            evaluations: Vec::new(),
            configuration: Some(&default_id),
            current: (&start, &[]),
            current_status: cadmpeg_ir::design::evaluation::EvaluationStatus::Current,
            faces: &ir.geometry.faces,
            alone: HashSet::from([rev_id]),
        },
        &ctx.policy().limits,
        &mut base_unread,
        |_| true,
    );
    assert!(settled.is_empty());
    let rev = timeline_feature(&timeline, "Rev1");
    let FeatureOperation::Revolve(rev_op) = &rev.definition.operation else {
        panic!("expected revolve operation");
    };
    assert!(matches!(
        &rev_op.output.boolean,
        Some(Boolean::Apply {
            op: BooleanOp::Join,
            ..
        })
    ));
}

fn numerical_csys_lane(
    lane_id: &str,
    configuration: &str,
    origin_m: [f64; 3],
    angles_rad: [f64; 3],
) -> crate::records::FeatureInputLane {
    use crate::records::{FeatureInputLane, FeatureInputName, ObjectId};
    let name = "Csys1";
    let mut payload = crate::test_support::name_record(name);
    let name_end = payload.len();
    payload.resize(name_end + 366, 0);
    payload[name_end + 7] = 0x40;
    payload[name_end + 8..name_end + 12].copy_from_slice(&24_u32.to_le_bytes());
    for (i, v) in origin_m.into_iter().enumerate() {
        let at = name_end + 259 + 8 * i;
        payload[at..at + 8].copy_from_slice(&v.to_le_bytes());
    }
    payload[name_end + 283..name_end + 287].copy_from_slice(&4_u32.to_le_bytes());
    payload[name_end + 299..name_end + 301].copy_from_slice(&1_u16.to_le_bytes());
    payload[name_end + 301..name_end + 303].copy_from_slice(&2_u16.to_le_bytes());
    for (i, v) in origin_m.into_iter().enumerate() {
        let at = name_end + 310 + 8 * i;
        payload[at..at + 8].copy_from_slice(&v.to_le_bytes());
    }
    payload[name_end + 334..name_end + 338].copy_from_slice(&1_u32.to_le_bytes());
    payload[name_end + 338..name_end + 342].copy_from_slice(&1_u32.to_le_bytes());
    for (i, v) in angles_rad.into_iter().enumerate() {
        let at = name_end + 342 + 8 * i;
        payload[at..at + 8].copy_from_slice(&v.to_le_bytes());
    }
    FeatureInputLane {
        id: lane_id.into(),
        configuration: Some(configuration.into()),
        native_payload: payload.into(),
        classes: Vec::new(),
        names: vec![FeatureInputName {
            id: format!("{lane_id}-csys-name"),
            parent: lane_id.into(),
            ordinal: 0,
            offset: 0,
            object_id: ObjectId::from_value(24),
            value: name.into(),
        }],
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    }
}

#[test]
fn a_table_pattern_retains_supported_frames_across_configurations_when_another_lane_is_unsupported()
{
    let mut ir = table_pattern_part();
    let native = crate::test_support::native::sldprt_native(&ir);
    let csys_record_id = native.feature_histories[0].features[1].id.clone();

    let angle = std::f64::consts::FRAC_PI_6;
    let lane_active = numerical_csys_lane(
        "Config-0-ResolvedFeatures",
        "Default",
        [0.020, 0.010, 0.010],
        [0.0, 0.0, angle],
    );
    let lane_second = numerical_csys_lane(
        "Config-1-ResolvedFeatures",
        "Second",
        [0.020, 0.010, 0.010],
        [0.0, 0.0, angle],
    );
    let lane_other = numerical_csys_lane(
        "Config-2-ResolvedFeatures",
        "Unsupported",
        [0.020, 0.010, 0.010],
        [0.25, 0.0, 0.0],
    );
    let lane_derived_unsupported = numerical_csys_lane(
        "Config-3-ResolvedFeatures",
        "DerivedUnsupported",
        [0.020, 0.010, 0.010],
        [0.25, 0.0, 0.0],
    );
    let lanes = [
        lane_active,
        lane_second,
        lane_other,
        lane_derived_unsupported,
    ];

    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let shared_datums = Datums::read(
        &native.feature_histories,
        &lanes,
        None,
        &mut StreamVotes::default(),
    )
    .unwrap();
    let active_datums = Datums::read(
        &native.feature_histories,
        &lanes[0..1],
        None,
        &mut StreamVotes::default(),
    )
    .unwrap();
    let second_datums = Datums::read(
        &native.feature_histories,
        &lanes[1..2],
        None,
        &mut StreamVotes::default(),
    )
    .unwrap();
    let other_datums = Datums::read(
        &native.feature_histories,
        &lanes[2..3],
        None,
        &mut StreamVotes::default(),
    )
    .unwrap();
    let derived_datums = Datums::read(
        &native.feature_histories,
        &lanes[3..4],
        None,
        &mut StreamVotes::default(),
    )
    .unwrap();
    assert!(!shared_datums.frames.contains_key(&csys_record_id));
    assert!(active_datums.frames.contains_key(&csys_record_id));
    assert!(second_datums.frames.contains_key(&csys_record_id));
    assert!(!other_datums.frames.contains_key(&csys_record_id));
    assert!(!derived_datums.frames.contains_key(&csys_record_id));

    let table = TablePatternData {
        points: vec![[0.045, 0.015], [0.075, 0.015]],
        coordinate_system: Some(24),
        reference_point: [0.015, 0.015, 0.010],
        reference: TableReference::Centroid,
        skipped_instances: TablePatternSkipped::Rows(Vec::new()),
    };
    let walked = WalkedPatterns::from([
        (lanes[0].id.clone(), vec![seed_list(Some(table.clone()))]),
        (lanes[1].id.clone(), vec![seed_list(Some(table.clone()))]),
        (lanes[2].id.clone(), vec![seed_list(Some(table.clone()))]),
        (lanes[3].id.clone(), vec![seed_list(Some(table))]),
    ]);

    let stated = crate::design_read::DesignRead {
        nodes: crate::node_read::read(
            &native.feature_histories,
            &shared_datums,
            &lanes,
            &crate::resolved_features::stream_votes::StreamVotes::default(),
        )
        .unwrap(),
        parameters: crate::history::parameters::project_parameters(&ctx, &native.feature_histories)
            .unwrap(),
        ..Default::default()
    };

    let mut objs_base = objects(&native.feature_histories, &lanes);
    objs_base.witnessed.patterns = &walked;
    let read_base = super::super::super::read::Read::new(
        &native.feature_histories,
        &lanes,
        &shared_datums,
        &shared_datums,
        Hops::default(),
        objs_base,
        ir.tolerances,
    );

    let mut objs_active = objects(&native.feature_histories, &lanes[0..1]);
    objs_active.witnessed.patterns = &walked;
    let read_active = super::super::super::read::Read::new(
        &native.feature_histories,
        &lanes[0..1],
        &active_datums,
        &shared_datums,
        Hops::default(),
        objs_active,
        ir.tolerances,
    );

    let mut objs_second = objects(&native.feature_histories, &lanes[1..2]);
    objs_second.witnessed.patterns = &walked;
    let read_second = super::super::super::read::Read::new(
        &native.feature_histories,
        &lanes[1..2],
        &second_datums,
        &shared_datums,
        Hops::default(),
        objs_second,
        ir.tolerances,
    );

    let mut objs_other = objects(&native.feature_histories, &lanes[2..3]);
    objs_other.witnessed.patterns = &walked;
    let read_other = super::super::super::read::Read::new(
        &native.feature_histories,
        &lanes[2..3],
        &other_datums,
        &shared_datums,
        Hops::default(),
        objs_other,
        ir.tolerances,
    );

    let mut objs_derived = objects(&native.feature_histories, &lanes[3..4]);
    objs_derived.witnessed.patterns = &walked;
    let read_derived = super::super::super::read::Read::new(
        &native.feature_histories,
        &lanes[3..4],
        &derived_datums,
        &shared_datums,
        Hops::default(),
        objs_derived,
        ir.tolerances,
    );

    let default_id = ConfigurationId::mint("sldprt:model:configuration#Default").unwrap();
    let second_id = ConfigurationId::mint("sldprt:model:configuration#Second").unwrap();
    let other_id = ConfigurationId::mint("sldprt:model:configuration#Unsupported").unwrap();
    let derived_id =
        ConfigurationId::mint("sldprt:model:configuration#DerivedUnsupported").unwrap();
    let configured = [
        (default_id.clone(), read_active),
        (second_id.clone(), read_second),
        (other_id.clone(), read_other),
        (derived_id.clone(), read_derived),
    ];

    let mut timeline = super::super::super::tree::timeline(&native.feature_histories).unwrap();
    let entries = super::super::super::parameters::Entries::new(
        &native.feature_histories,
        &native.feature_histories,
        &timeline,
    )
    .unwrap();
    let typed = super::super::super::typed::project(
        &ir.model.tessellations,
        &stated,
        &read_base,
        &mut timeline,
        &entries,
        &super::super::super::typed::Scope {
            ctx: &ctx,
            definition: &ir.design.scopes[0].definition,
            outside_profile: &HashSet::new(),
            geometry: &ir.geometry,
            linear: ir.tolerances.linear.get(),
            configured: &configured,
            active: Some(&default_id),
            built: None,
            sheet: crate::design_v11::sheet_metal::Inputs::default(),
        },
        no_ids(),
    )
    .unwrap();

    let scope_def = ir.design.scopes[0].definition.clone();
    let make_config = |id: &ConfigurationId, parent: Option<ConfigurationId>| DesignConfiguration {
        parent,
        ..DesignConfiguration::new(id.clone(), scope_def.clone(), Overrides::default())
    };
    let mut configurations = Configurations {
        records: vec![
            make_config(&default_id, None),
            make_config(&second_id, None),
            make_config(&other_id, None),
            make_config(&derived_id, Some(default_id.clone())),
        ],
        active: Some(default_id.clone()),
    };
    let config_loss = super::super::super::configurations::definitions::project(
        &mut configurations,
        &mut timeline.features,
        &typed.configured,
        &typed.active,
        &objects(&native.feature_histories, &lanes),
        &stated,
        &[],
    );

    ir.design.features = timeline.features;
    ir.design.configurations = configurations.records;
    ir.design.scopes[0].active_configuration = configurations.active;
    assert_no_design_findings(&ir);

    let pat = ir
        .design
        .features
        .iter()
        .find(|f| f.name.as_deref() == Some("TablePat1"))
        .expect("base TablePat1");
    if let Some(loss) = &config_loss {
        assert!(
            !loss.message.contains(pat.id.as_str()),
            "table pattern should not be reported unstated: {}",
            loss.message
        );
    }

    let frame_of = |definition: &FeatureDefinition| {
        let FeatureOperation::Pattern(pattern) = &definition.operation else {
            panic!("expected pattern operation");
        };
        pattern
            .native_options
            .iter()
            .find(|(k, _)| k.to_string() == "sldprt:table_pattern_coordinate_system_frame")
            .and_then(|(_, v)| match v {
                NativeOption::Frame(frame) => Some(frame.clone()),
                _ => None,
            })
    };

    let effective_definition = |id: &ConfigurationId| -> &FeatureDefinition {
        let mut cursor = Some(id);
        while let Some(cid) = cursor {
            let cfg = ir
                .design
                .configurations
                .iter()
                .find(|c| &c.id == cid)
                .unwrap();
            if let Some(def) = cfg
                .overrides
                .features
                .get(&pat.id)
                .and_then(|ov| ov.definition.as_ref())
            {
                return def;
            }
            cursor = cfg.parent.as_ref();
        }
        &pat.definition
    };

    // Shared base definition leaves the frame unresolved.
    assert!(frame_of(&pat.definition).is_none());

    // Both independent supported configurations (active Default and non-active Second)
    // retain the resolved +30 deg Z-rotated frame.
    for cfg_id in [&default_id, &second_id] {
        let resolved_frame = frame_of(effective_definition(cfg_id)).expect("resolved frame");
        assert!(
            close(resolved_frame.origin.as_raw().x, 20.0)
                && close(resolved_frame.origin.as_raw().y, 10.0)
                && close(resolved_frame.origin.as_raw().z, 10.0)
        );
        assert!(
            close(resolved_frame.x_axis.as_raw().x, angle.cos())
                && close(resolved_frame.x_axis.as_raw().y, angle.sin())
        );
        assert!(
            close(resolved_frame.y_axis.as_raw().x, -angle.sin())
                && close(resolved_frame.y_axis.as_raw().y, angle.cos())
        );
    }

    // Independent unsupported configuration remains unresolved (no override needed).
    let other_cfg = ir
        .design
        .configurations
        .iter()
        .find(|c| c.id == other_id)
        .unwrap();
    assert!(!other_cfg.overrides.features.contains_key(&pat.id));
    assert!(frame_of(effective_definition(&other_id)).is_none());

    // Derived unsupported child overrides its parent's resolved frame back to unresolved.
    assert!(frame_of(effective_definition(&derived_id)).is_none());

    assert!(typed.operations.iter().any(|note| {
        note.code == SldprtLossCode::DesignOperandUnread.kind()
            && note
                .message
                .contains("the coordinate system frame of a table-driven pattern")
    }));
}

#[test]
fn multi_configuration_one_sided_extrude_cut_does_not_report_side_unread() {
    use crate::design_read::sketches::{
        SketchEntity, SketchGeometry, SketchGeometryDefinition as Geometry, SketchPlacement,
    };
    use crate::resolved_features::terminations::{EndSpec, Termination};
    use crate::test_support::tessellation::open_top_mesh;
    use cadmpeg_ir::design::ids::SketchEntityId;
    use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::topology::Unstated;

    let history = br#"<Keywords Name="Part">
        <RefPlane Name="Front" id="2"/>
        <RefPlane Name="Top" id="3"/>
        <RefPlane Name="Right" id="4"/>
        <Sketch Name="Origin" Type="OriginProfileFeature" id="106"/>
        <Sketch Name="Sketch1" Type="ProfileFeature" id="8"><Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension><Dimension Name="D3">10</Dimension></Sketch>
        <Extrusion Name="Boss" Type="CutExtrude" id="7"><Dimension Name="D1">10</Dimension></Extrusion>
    </Keywords>"#;
    let ir = part_with_history(
        history,
        &[
            ("moRefPlane_c", "Front", 2),
            ("moRefPlane_c", "Top", 3),
            ("moRefPlane_c", "Right", 4),
            ("moOriginProfileFeature_c", "Origin", 106),
            ("moProfileFeature_c", "Sketch1", 8),
            ("moExtrusion_c", "Boss", 7),
        ],
    );
    let (mut ir, mut stated) = super::super::state_zero::read_fixture_for(ir);
    ir.geometry = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
    ir.model.tessellations.push(open_top_mesh(
        &ir.geometry,
        "synthetic:cut:mesh#opening",
        [(2.0, 2.0), (8.0, 2.0), (8.0, 8.0), (2.0, 8.0)],
    ));
    stated.sketches[0].placement = SketchPlacement::try_resolved(
        Point3::new(0.0, 0.0, 10.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    let sketch = stated.sketches[0].id.clone();
    let corners = [(2.0, 2.0), (8.0, 2.0), (8.0, 8.0), (2.0, 8.0)];
    let ends = corners.iter().zip(corners.iter().cycle().skip(1));
    stated.sketch_constraints.clear();
    stated.sketch_entities = ends
        .enumerate()
        .map(|(index, (start, end))| {
            SketchEntity::new(
                SketchEntityId::mint(format!("sldprt:model:sketch-entity#cut:side{index}"))
                    .unwrap(),
                sketch.clone(),
                SketchGeometry::try_from(Geometry::Line {
                    start: Point2::new(start.0, start.1),
                    end: Point2::new(end.0, end.1),
                })
                .unwrap(),
            )
        })
        .collect();

    let native = crate::test_support::native::sldprt_native(&ir);
    let lanes = native.feature_input_lanes.as_slice();
    let cut_record_id = native.feature_histories[0]
        .features
        .iter()
        .find(|f| f.name == "Boss")
        .unwrap()
        .id
        .clone();
    let datums = Datums::default();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();

    let make_read = || {
        let mut objs = objects(&native.feature_histories, lanes);
        objs.operations
            .insert(cut_record_id.clone(), BooleanOp::Cut);
        objs.end_specs.insert(
            cut_record_id.clone(),
            EndSpec {
                outside: false,
                start: None,
                termination: Some(Termination::ThroughAll),
                reversed: None,
                travel: None,
                direction: None,
                start_offset: None,
                start_face: None,
                start_entity: None,
                second: None,
            },
        );
        super::super::super::read::Read::new(
            &native.feature_histories,
            lanes,
            &datums,
            &datums,
            Hops::default(),
            objs,
            ir.tolerances,
        )
    };

    let default_id = ConfigurationId::mint("sldprt:model:configuration#Default").unwrap();
    let other_id = ConfigurationId::mint("sldprt:model:configuration#Other").unwrap();
    let read_base = make_read();
    let configured = [
        (default_id.clone(), make_read()),
        (other_id.clone(), make_read()),
    ];

    let mut timeline = super::super::super::tree::timeline(&native.feature_histories).unwrap();
    let entries = super::super::super::parameters::Entries::new(
        &native.feature_histories,
        &native.feature_histories,
        &timeline,
    )
    .unwrap();
    let typed = super::super::super::typed::project(
        &ir.model.tessellations,
        &stated,
        &read_base,
        &mut timeline,
        &entries,
        &super::super::super::typed::Scope {
            ctx: &ctx,
            definition: &ir.design.scopes[0].definition,
            outside_profile: &HashSet::new(),
            geometry: &ir.geometry,
            linear: ir.tolerances.linear.get(),
            configured: &configured,
            active: Some(&default_id),
            built: None,
            sheet: crate::design_v11::sheet_metal::Inputs::default(),
        },
        no_ids(),
    )
    .unwrap();

    let cut = timeline_feature(&timeline, "Boss");
    let FeatureOperation::Extrude(extrude) = &cut.definition.operation else {
        panic!("expected extrude operation");
    };
    assert_eq!(
        extrude.direction,
        Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(true)),
        })
    );
    // Confirm the non-active pass actually hit `&no_solid` and could not resolve the cut side.
    let other_cut = typed.configured[1]
        .features
        .iter()
        .find(|f| f.name.as_deref() == Some("Boss"))
        .unwrap();
    let FeatureOperation::Extrude(other_extrude) = &other_cut.definition.operation else {
        panic!("expected extrude operation in non-active configuration");
    };
    assert_eq!(other_extrude.direction, None);
    assert_eq!(other_cut.unstated, Some(Unstated::Members));

    assert!(typed.configured_unread.is_empty());
    assert!(!unread_for(&typed.unread, &cut.id).contains("the side of a cut"));
    assert!(typed.operations.iter().all(|note| {
        note.code != SldprtLossCode::DesignOperandUnread.kind()
            || !note.message.contains("the side of a cut")
    }));
}

#[test]
fn multi_configuration_circular_pattern_unstated_axis_does_not_report_axis_unread() {
    use crate::brep::attrib::NativeIdentity;
    use cadmpeg_ir::geometry::analytic::CylinderSurface;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use cadmpeg_ir::ids::{FaceId, ShellId, SurfaceId};
    use cadmpeg_ir::scalar::UnitVector3;
    use cadmpeg_ir::topology::{Face, FaceLoops, Sense};

    let history = concat!(
        r#"<Keywords Name="Part"><Sketch Name="Sketch1" id="8"/>"#,
        r#"<Feature Name="Pattern1" id="30"><Dimension Name="D1">4</Dimension>"#,
        r#"<Dimension Name="D3">360°</Dimension></Feature></Keywords>"#,
    );
    let mut ir = part_with_history(
        history.as_bytes(),
        &[
            ("moProfileFeature_c", "Sketch1", 8),
            ("moCirPattern_c", "Pattern1", 30),
        ],
    );
    let centre = [0.0, 12.0];
    let seed = [74, 8, 100, 0, 1];
    let mut identities = Vec::new();
    for instance in 0..4u32 {
        let turn = std::f64::consts::TAU * f64::from(instance) / 4.0;
        let surface = SurfaceId::mint(format!("sldprt:test:surface#cir{instance}")).unwrap();
        let face = FaceId::mint(format!("sldprt:test:face#cir{instance}")).unwrap();
        ir.geometry.surfaces.push(Surface::new(
            surface.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                CylinderSurface::try_new(
                    Point3::new(
                        centre[0] + 10.0 * turn.cos(),
                        centre[1] + 10.0 * turn.sin(),
                        0.0,
                    ),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    1.0,
                )
                .unwrap(),
            )),
        ));
        ir.geometry.faces.push(Face::new(
            face.clone(),
            ShellId::mint("sldprt:test:shell#0").unwrap(),
            surface,
            Sense::Reversed,
            FaceLoops::unspecified(Vec::new()),
        ));
        let mut values = Vec::new();
        if instance > 0 {
            values.extend([52, 30, 200, 0, instance]);
        }
        values.extend(seed);
        identities.push(NativeIdentity {
            target: face,
            values,
        });
    }
    let native = crate::test_support::native::sldprt_native(&ir);
    let lanes = native.feature_input_lanes.as_slice();
    let list = SeedList {
        at: 40,
        pattern: Some("Pattern1".into()),
        seeds: vec![Some("Sketch1".into())],
        parameters: Vec::new(),
        axis: None,
        body_sources: None,
        body_carrier: None,
        axis_line: false,
        axis_reference: None,
        axis_entity: None,
        directions: [None, None],
        mirror_plane: None,
        reverse: None,
        table_pattern: None,
        other_sources: false,
        copy_word: None,
    };
    let walked = WalkedPatterns::from([(lanes[0].id.clone(), vec![list])]);
    let datums = Datums::default();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let stated = crate::design_read::DesignRead {
        nodes: crate::node_read::read(
            &native.feature_histories,
            &datums,
            lanes,
            &crate::resolved_features::stream_votes::StreamVotes::default(),
        )
        .unwrap(),
        parameters: crate::history::parameters::project_parameters(&ctx, &native.feature_histories)
            .unwrap(),
        ..Default::default()
    };
    let (wrapped, native_lists): (Vec<_>, Vec<_>) = identities
        .into_iter()
        .partition(|identity| identity.values.len() > 7);
    let persistent = super::super::super::names::Persistent {
        faces: &native_lists,
        wrapped: &wrapped,
        bodies: &[],
    };

    let make_read = || {
        let mut objs = objects(&native.feature_histories, lanes);
        objs.witnessed.patterns = &walked;
        super::super::super::read::Read::new(
            &native.feature_histories,
            lanes,
            &datums,
            &datums,
            Hops::default(),
            objs,
            ir.tolerances,
        )
    };

    let default_id = ConfigurationId::mint("sldprt:model:configuration#Default").unwrap();
    let other_id = ConfigurationId::mint("sldprt:model:configuration#Other").unwrap();
    let read_base = make_read();
    let configured = [
        (default_id.clone(), make_read()),
        (other_id.clone(), make_read()),
    ];

    let mut timeline = super::super::super::tree::timeline(&native.feature_histories).unwrap();
    let entries = super::super::super::parameters::Entries::new(
        &native.feature_histories,
        &native.feature_histories,
        &timeline,
    )
    .unwrap();
    let typed = super::super::super::typed::project(
        &ir.model.tessellations,
        &stated,
        &read_base,
        &mut timeline,
        &entries,
        &super::super::super::typed::Scope {
            ctx: &ctx,
            definition: &ir.design.scopes[0].definition,
            outside_profile: &HashSet::new(),
            geometry: &ir.geometry,
            linear: ir.tolerances.linear.get(),
            configured: &configured,
            active: Some(&default_id),
            built: None,
            sheet: crate::design_v11::sheet_metal::Inputs::default(),
        },
        persistent,
    )
    .unwrap();

    let pat = timeline_feature(&timeline, "Pattern1");
    let FeatureOperation::Pattern(pattern) = &pat.definition.operation else {
        panic!("expected pattern operation");
    };
    let PatternLayout::Circular(layout) = &pattern.layout else {
        panic!("expected circular pattern");
    };
    let placed = layout
        .axis
        .resolved
        .as_ref()
        .expect("copies_state resolves the unstated axis");
    assert!(placed.origin.get().distance(Point3::new(0.0, 12.0, 0.0)) <= 1e-9);
    assert_eq!(placed.direction, UnitVector3::Z_AXIS);

    // Confirm the non-active pass ran under `&no_solid` and could not place the axis.
    let other_pat = typed.configured[1]
        .features
        .iter()
        .find(|f| f.name.as_deref() == Some("Pattern1"))
        .unwrap();
    let FeatureOperation::Pattern(other_pattern) = &other_pat.definition.operation else {
        panic!("expected pattern in non-active configuration");
    };
    let PatternLayout::Circular(other_layout) = &other_pattern.layout else {
        panic!("expected circular pattern in non-active configuration");
    };
    assert!(other_layout.axis.resolved.is_none());

    assert!(typed.configured_unread.is_empty());
    assert!(!unread_for(&typed.unread, &pat.id).contains("the axis of a circular pattern"));
    assert!(typed.operations.iter().all(|note| {
        note.code != SldprtLossCode::DesignOperandUnread.kind()
            || !note.message.contains("the axis of a circular pattern")
    }));
}

#[test]
fn multi_configuration_settled_swept_boolean_does_not_remain_unread() {
    let history = br#"<Keywords Name="Part">
        <Extrusion Name="Boss" Type="BossExtrude" id="12"/>
        <Feature Name="Rev1" Type="Revolution" id="24"/>
        <Feature Name="Csys1" Type="CoordSys" id="30"/>
        <Feature Name="TablePat1" Type="TablePattern" id="36"/>
    </Keywords>"#;
    let ir = part_with_history(
        history,
        &[
            ("moExtrusion_c", "Boss", 12),
            ("moRevolution_c", "Rev1", 24),
            ("moCoordSys_c", "Csys1", 30),
            ("moTablePattern_c", "TablePat1", 36),
        ],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let lanes = native.feature_input_lanes.as_slice();
    let lane_id = lanes[0].id.clone();
    let csys_record_id = native.feature_histories[0].features[2].id.clone();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();

    let mut datums_resolved = Datums::default();
    datums_resolved.frames.insert(
        csys_record_id,
        (
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        ),
    );
    let datums_unresolved = Datums::default();
    let stated = crate::design_read::DesignRead {
        nodes: crate::node_read::read(
            &native.feature_histories,
            &datums_resolved,
            lanes,
            &crate::resolved_features::stream_votes::StreamVotes::default(),
        )
        .unwrap(),
        parameters: crate::history::parameters::project_parameters(&ctx, &native.feature_histories)
            .unwrap(),
        ..Default::default()
    };

    let table = TablePatternData {
        points: vec![[0.01, 0.02]],
        coordinate_system: Some(30),
        reference_point: [0.0, 0.0, 0.0],
        reference: TableReference::Centroid,
        skipped_instances: TablePatternSkipped::Rows(Vec::new()),
    };
    let walked = WalkedPatterns::from([(lane_id, vec![seed_list(Some(table))])]);

    let make_read = |datums| {
        let mut objs = objects(&native.feature_histories, lanes);
        objs.witnessed.patterns = &walked;
        super::super::super::read::Read::new(
            &native.feature_histories,
            lanes,
            datums,
            datums,
            Hops::default(),
            objs,
            ir.tolerances,
        )
    };

    let default_id = ConfigurationId::mint("sldprt:model:configuration#Default").unwrap();
    let other_id = ConfigurationId::mint("sldprt:model:configuration#Other").unwrap();
    let read_base = make_read(&datums_resolved);
    let configured = [
        (default_id.clone(), make_read(&datums_resolved)),
        (other_id.clone(), make_read(&datums_unresolved)),
    ];

    let mut timeline = super::super::super::tree::timeline(&native.feature_histories).unwrap();
    let entries = super::super::super::parameters::Entries::new(
        &native.feature_histories,
        &native.feature_histories,
        &timeline,
    )
    .unwrap();
    let typed = super::super::super::typed::project(
        &ir.model.tessellations,
        &stated,
        &read_base,
        &mut timeline,
        &entries,
        &super::super::super::typed::Scope {
            ctx: &ctx,
            definition: &ir.design.scopes[0].definition,
            outside_profile: &HashSet::new(),
            geometry: &ir.geometry,
            linear: ir.tolerances.linear.get(),
            configured: &configured,
            active: Some(&default_id),
            built: None,
            sheet: crate::design_v11::sheet_metal::Inputs::default(),
        },
        no_ids(),
    )
    .unwrap();

    let rev_id = timeline_feature(&timeline, "Rev1").id.clone();
    let pat_id = timeline_feature(&timeline, "TablePat1").id.clone();
    assert!(unread_for(&typed.unread, &rev_id).contains(UNREAD_BOOLEAN));
    assert!(!unread_for(&typed.configured_unread, &rev_id).contains(UNREAD_BOOLEAN));
    assert_eq!(
        unread_for(&typed.configured_unread, &pat_id),
        HashSet::from(["the coordinate system frame of a table-driven pattern"])
    );

    let start = Position::Start(ContainerId::mint("sldprt:model:container#timeline").unwrap());
    let mut unread = typed.unread.clone();
    let settled = booleans::settle(
        &mut timeline.features,
        &booleans::Settled {
            scope: &ir.design.scopes[0].definition,
            evaluations: Vec::new(),
            configuration: Some(&default_id),
            current: (&start, &[]),
            current_status: cadmpeg_ir::design::evaluation::EvaluationStatus::Current,
            faces: &ir.geometry.faces,
            alone: HashSet::from([rev_id.clone()]),
        },
        &ctx.policy().limits,
        &mut unread,
        |_| true,
    );
    assert_eq!(settled, vec![rev_id.clone()]);

    let before = super::super::super::ops::merge_unread(&typed.unread, &typed.configured_unread);
    let after = super::super::super::ops::merge_unread(&unread, &typed.configured_unread);
    let noted = super::super::super::ops::operand_note(&before);
    let mut losses = typed.operations.clone();
    losses.retain(|loss| Some(loss) != noted.as_ref());
    losses.extend(super::super::super::ops::operand_note(&after));

    assert!(!unread_for(&after, &rev_id).contains(UNREAD_BOOLEAN));
    let unread_note = losses
        .iter()
        .find(|note| note.code == SldprtLossCode::DesignOperandUnread.kind())
        .expect("table-pattern configured unread loss remains");
    assert!(!unread_note.message.contains(UNREAD_BOOLEAN));
    assert!(unread_note
        .message
        .contains("the coordinate system frame of a table-driven pattern"));
}

mod reference;
mod skipped;
