// SPDX-License-Identifier: Apache-2.0

use std::collections::HashSet;

use cadmpeg_ir::design::configuration::{DesignConfiguration, Overrides};
use cadmpeg_ir::design::feature::{FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::design::names::InstanceIndex;
use cadmpeg_ir::design::ops::body::{InstanceChange, InstanceOverride, PatternInstances};
use cadmpeg_ir::math::{Point3, Vector3};

use super::super::super::super::configurations::Configurations;
use super::super::super::super::read::selections::Hops;
use super::super::super::{assert_no_design_findings, no_ids, objects, timeline_feature};
use super::{numerical_csys_lane, run_table_pattern, seed_list, table_pattern_part, unread_for};
use crate::carchive::reader::{TablePatternData, TablePatternSkipped, TableReference};
use crate::loss::SldprtLossCode;
use crate::resolved_features::datums::Datums;
use crate::resolved_features::walked_patterns::WalkedPatterns;

fn skipped_override(row: i32) -> InstanceOverride {
    InstanceOverride {
        index: InstanceIndex(vec![row]),
        change: InstanceChange::Skipped,
    }
}

fn pattern_instances_of(definition: &FeatureDefinition) -> &PatternInstances {
    let FeatureOperation::Pattern(pattern) = &definition.operation else {
        panic!("expected pattern operation");
    };
    &pattern.instances
}

#[test]
fn a_table_pattern_projects_skipped_rows_and_falls_back_to_loss_on_invalid_rows() {
    let frame = (
        Point3::new(0.0, 0.0, 10.0),
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    );

    // Single valid skipped row (row 2 of 3).
    let single = TablePatternData {
        points: vec![[0.045, 0.015], [0.075, 0.015], [0.040, 0.045]],
        coordinate_system: Some(24),
        reference_point: [0.015, 0.015, 0.010],
        reference: TableReference::Centroid,
        skipped_instances: TablePatternSkipped::Rows(vec![2]),
    };
    let single_run = run_table_pattern(Some(frame), Some(single));
    assert_eq!(
        pattern_instances_of(&single_run.feature.definition),
        &PatternInstances::Implicit(vec![skipped_override(2)])
    );
    assert_eq!(
        unread_for(&single_run.unread, &single_run.feature.id),
        HashSet::from(["the layout of a pattern"])
    );

    // Multiple unordered skipped rows normalize to ascending InstanceOverride entries.
    let multiple = TablePatternData {
        points: vec![
            [0.045, 0.015],
            [0.075, 0.015],
            [0.040, 0.045],
            [0.075, 0.045],
        ],
        coordinate_system: Some(24),
        reference_point: [0.015, 0.015, 0.010],
        reference: TableReference::Centroid,
        skipped_instances: TablePatternSkipped::Rows(vec![4, 1]),
    };
    let multi_run = run_table_pattern(Some(frame), Some(multiple));
    assert_eq!(
        pattern_instances_of(&multi_run.feature.definition),
        &PatternInstances::Implicit(vec![skipped_override(1), skipped_override(4)])
    );
    assert_eq!(
        unread_for(&multi_run.unread, &multi_run.feature.id),
        HashSet::from(["the layout of a pattern"])
    );

    // Out-of-bounds, duplicate, empty-table, and unread skip states fall back to explicit loss.
    let three_pts = vec![[0.045, 0.015], [0.075, 0.015], [0.040, 0.045]];
    for (points, skipped) in [
        (three_pts.clone(), TablePatternSkipped::Unread),
        (three_pts.clone(), TablePatternSkipped::Rows(vec![0])),
        (three_pts.clone(), TablePatternSkipped::Rows(vec![4])),
        (three_pts.clone(), TablePatternSkipped::Rows(vec![1, 4])),
        (three_pts, TablePatternSkipped::Rows(vec![2, 2])),
        (Vec::new(), TablePatternSkipped::Rows(vec![1])),
    ] {
        let bad_table = TablePatternData {
            points,
            coordinate_system: Some(24),
            reference_point: [0.015, 0.015, 0.010],
            reference: TableReference::Centroid,
            skipped_instances: skipped,
        };
        let bad_run = run_table_pattern(Some(frame), Some(bad_table));
        assert_eq!(
            pattern_instances_of(&bad_run.feature.definition),
            &PatternInstances::Implicit(Vec::new())
        );
        assert!(unread_for(&bad_run.unread, &bad_run.feature.id)
            .contains("the skipped instances of a table-driven pattern"));
        assert!(bad_run
            .losses
            .iter()
            .any(|note| note.code == SldprtLossCode::DesignOperandUnread.kind()));
    }
}

#[test]
fn a_table_pattern_inherits_and_overrides_skipped_instances_across_configurations() {
    configured_table(false);
}

#[test]
fn a_table_pattern_inherits_and_clears_the_native_point_with_the_skips() {
    configured_table(true);
}

fn configured_table(with_point: bool) {
    let mut ir = if with_point {
        super::super::super::part_with_history(
            br#"<Keywords Name="Part"><Feature Name="Hole1" id="12"/><Feature Name="Csys1" Type="CoordSys" id="24"/><Sketch Name="Sketch1" id="8"/><Feature Name="TablePat1" Type="TablePattern" id="36"/></Keywords>"#,
            &[
                ("moICE_c", "Hole1", 12),
                ("moCoordSys_c", "Csys1", 24),
                ("moProfileFeature_c", "Sketch1", 8),
                ("moTablePattern_c", "TablePat1", 36),
            ],
        )
    } else {
        table_pattern_part()
    };
    let native = crate::test_support::native::sldprt_native(&ir);
    let csys_record_id = native.feature_histories[0].features[1].id.clone();
    let lanes = [
        numerical_csys_lane(
            "Config-0-ResolvedFeatures",
            "Default",
            [0.0, 0.0, 0.010],
            [0.0; 3],
        ),
        numerical_csys_lane(
            "Config-1-ResolvedFeatures",
            "ParentSkipped",
            [0.0, 0.0, 0.010],
            [0.0; 3],
        ),
        numerical_csys_lane(
            "Config-2-ResolvedFeatures",
            "ChildInherited",
            [0.0, 0.0, 0.010],
            [0.0; 3],
        ),
        numerical_csys_lane(
            "Config-3-ResolvedFeatures",
            "ChildChanged",
            [0.0, 0.0, 0.010],
            [0.0; 3],
        ),
        numerical_csys_lane(
            "Config-4-ResolvedFeatures",
            "ChildCleared",
            [0.0, 0.0, 0.010],
            [0.0; 3],
        ),
    ];
    let frame = (
        Point3::new(0.0, 0.0, 10.0),
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    );
    let mut datums = Datums::default();
    datums.frames.insert(csys_record_id, frame);

    let make_table = |skipped: TablePatternSkipped| TablePatternData {
        points: vec![[0.045, 0.015], [0.075, 0.015], [0.040, 0.045]],
        coordinate_system: Some(24),
        reference_point: [0.015, 0.015, 0.010],
        reference: TableReference::Centroid,
        skipped_instances: skipped,
    };

    let parent_table = |rows| TablePatternData {
        reference: if with_point {
            TableReference::SketchPoint { sketch: 8, slot: 0 }
        } else {
            TableReference::Centroid
        },
        ..make_table(TablePatternSkipped::Rows(rows))
    };
    let walked = WalkedPatterns::from([
        (
            lanes[0].id.clone(),
            vec![seed_list(Some(make_table(TablePatternSkipped::Rows(
                Vec::new(),
            ))))],
        ),
        (
            lanes[1].id.clone(),
            vec![seed_list(Some(parent_table(vec![3, 1])))],
        ),
        (
            lanes[2].id.clone(),
            vec![seed_list(Some(parent_table(vec![1, 3])))],
        ),
        (
            lanes[3].id.clone(),
            vec![seed_list(Some(make_table(TablePatternSkipped::Rows(
                vec![2],
            ))))],
        ),
        (
            lanes[4].id.clone(),
            vec![seed_list(Some(make_table(TablePatternSkipped::Rows(
                Vec::new(),
            ))))],
        ),
    ]);

    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let stated = crate::design_read::DesignRead {
        nodes: crate::node_read::read(
            &native.feature_histories,
            &datums,
            &lanes,
            &crate::resolved_features::stream_votes::StreamVotes::default(),
        )
        .unwrap(),
        parameters: crate::history::parameters::project_parameters(&ctx, &native.feature_histories)
            .unwrap(),
        ..Default::default()
    };

    let read_for = |range: std::ops::Range<usize>| {
        let slice = &lanes[range];
        let mut objs = objects(&native.feature_histories, slice);
        objs.witnessed.patterns = &walked;
        super::super::super::super::read::Read::new(
            &native.feature_histories,
            slice,
            &datums,
            &datums,
            Hops::default(),
            objs,
            ir.tolerances,
        )
    };

    let default_id = ConfigurationId::mint("sldprt:model:configuration#Default").unwrap();
    let parent_id = ConfigurationId::mint("sldprt:model:configuration#ParentSkipped").unwrap();
    let inherited_id = ConfigurationId::mint("sldprt:model:configuration#ChildInherited").unwrap();
    let changed_id = ConfigurationId::mint("sldprt:model:configuration#ChildChanged").unwrap();
    let cleared_id = ConfigurationId::mint("sldprt:model:configuration#ChildCleared").unwrap();

    let read_base = read_for(0..5);
    let configured = [
        (default_id.clone(), read_for(0..1)),
        (parent_id.clone(), read_for(1..2)),
        (inherited_id.clone(), read_for(2..3)),
        (changed_id.clone(), read_for(3..4)),
        (cleared_id.clone(), read_for(4..5)),
    ];

    let mut timeline =
        super::super::super::super::tree::timeline(&native.feature_histories).unwrap();
    let entries = super::super::super::super::parameters::Entries::new(
        &native.feature_histories,
        &native.feature_histories,
        &timeline,
    )
    .unwrap();
    let typed = super::super::super::super::typed::project(
        &ir.model.tessellations,
        &stated,
        &read_base,
        &mut timeline,
        &entries,
        &super::super::super::super::typed::Scope {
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

    if with_point {
        let pat = timeline_feature(&timeline, "TablePat1");
        assert_eq!(
            unread_for(&typed.configured_unread, &pat.id),
            HashSet::from(["the selected reference point of a table-driven pattern"])
        );
    } else {
        assert!(typed.configured_unread.is_empty());
    }

    let scope_def = ir.design.scopes[0].definition.clone();
    let make_config = |id: &ConfigurationId, parent: Option<ConfigurationId>| DesignConfiguration {
        parent,
        ..DesignConfiguration::new(id.clone(), scope_def.clone(), Overrides::default())
    };
    let mut configurations = Configurations {
        records: vec![
            make_config(&default_id, None),
            make_config(&parent_id, None),
            make_config(&inherited_id, Some(parent_id.clone())),
            make_config(&changed_id, Some(parent_id.clone())),
            make_config(&cleared_id, Some(parent_id.clone())),
        ],
        active: Some(default_id.clone()),
    };
    let config_loss = super::super::super::super::configurations::definitions::project(
        &mut configurations,
        &mut timeline.features,
        &typed.configured,
        &typed.active,
        &objects(&native.feature_histories, &lanes),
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
    assert_eq!(
        pattern_instances_of(&pat.definition),
        &PatternInstances::Implicit(Vec::new())
    );

    let cfg_of = |id: &ConfigurationId| {
        ir.design
            .configurations
            .iter()
            .find(|c| &c.id == id)
            .expect("configuration")
    };
    let effective_definition = |id: &ConfigurationId| -> &FeatureDefinition {
        let mut cursor = Some(id);
        while let Some(cid) = cursor {
            let cfg = cfg_of(cid);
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

    assert!(!cfg_of(&default_id).overrides.features.contains_key(&pat.id));
    assert_eq!(
        pattern_instances_of(effective_definition(&parent_id)),
        &PatternInstances::Implicit(vec![skipped_override(1), skipped_override(3)])
    );
    // Child with equal skipped set (even in swapped input order) emits no redundant override.
    assert!(!cfg_of(&inherited_id)
        .overrides
        .features
        .contains_key(&pat.id));
    assert_eq!(
        pattern_instances_of(effective_definition(&inherited_id)),
        &PatternInstances::Implicit(vec![skipped_override(1), skipped_override(3)])
    );
    assert_eq!(
        pattern_instances_of(effective_definition(&changed_id)),
        &PatternInstances::Implicit(vec![skipped_override(2)])
    );
    assert!(cfg_of(&cleared_id).overrides.features.contains_key(&pat.id));
    assert_eq!(
        pattern_instances_of(effective_definition(&cleared_id)),
        &PatternInstances::Implicit(Vec::new())
    );

    if with_point {
        for (id, selected) in [
            (&default_id, false),
            (&parent_id, true),
            (&inherited_id, true),
            (&changed_id, false),
            (&cleared_id, false),
        ] {
            let FeatureOperation::Pattern(pattern) = &effective_definition(id).operation else {
                panic!("pattern")
            };
            assert_eq!(
                pattern
                    .native_options
                    .keys()
                    .any(|key| key.as_str() == "sldprt:table_pattern_reference_selection"),
                selected
            );
        }
        return;
    }

    // A derived configuration with unreadable skipped instances resets inherited skips to empty
    // and reports the skipped-instance unread operand.
    let walked_with_unread = WalkedPatterns::from([
        (
            lanes[0].id.clone(),
            vec![seed_list(Some(make_table(TablePatternSkipped::Rows(
                vec![1, 3],
            ))))],
        ),
        (
            lanes[1].id.clone(),
            vec![seed_list(Some(make_table(TablePatternSkipped::Unread)))],
        ),
    ]);
    let read_unread_for = |range: std::ops::Range<usize>| {
        let slice = &lanes[range];
        let mut objs = objects(&native.feature_histories, slice);
        objs.witnessed.patterns = &walked_with_unread;
        super::super::super::super::read::Read::new(
            &native.feature_histories,
            slice,
            &datums,
            &datums,
            Hops::default(),
            objs,
            ir.tolerances,
        )
    };
    let mut timeline_u =
        super::super::super::super::tree::timeline(&native.feature_histories).unwrap();
    let entries_u = super::super::super::super::parameters::Entries::new(
        &native.feature_histories,
        &native.feature_histories,
        &timeline_u,
    )
    .unwrap();
    let configured_u = [
        (default_id.clone(), read_unread_for(0..1)),
        (parent_id.clone(), read_unread_for(1..2)),
    ];
    let typed_u = super::super::super::super::typed::project(
        &ir.model.tessellations,
        &stated,
        &read_unread_for(0..2),
        &mut timeline_u,
        &entries_u,
        &super::super::super::super::typed::Scope {
            ctx: &ctx,
            definition: &ir.design.scopes[0].definition,
            outside_profile: &HashSet::new(),
            geometry: &ir.geometry,
            linear: ir.tolerances.linear.get(),
            configured: &configured_u,
            active: Some(&default_id),
            built: None,
            sheet: crate::design_v11::sheet_metal::Inputs::default(),
        },
        no_ids(),
    )
    .unwrap();
    let mut configs_u = Configurations {
        records: vec![
            make_config(&default_id, None),
            make_config(&parent_id, Some(default_id.clone())),
        ],
        active: Some(default_id),
    };
    let loss_u = super::super::super::super::configurations::definitions::project(
        &mut configs_u,
        &mut timeline_u.features,
        &typed_u.configured,
        &typed_u.active,
        &objects(&native.feature_histories, &lanes[0..2]),
        &stated,
        &[],
    );
    assert!(loss_u.is_none());
    let pat_u = timeline_feature(&timeline_u, "TablePat1").clone();
    assert!(unread_for(&typed_u.configured_unread, &pat_u.id)
        .contains("the skipped instances of a table-driven pattern"));
    let child_override = configs_u.records[1]
        .overrides
        .features
        .get(&pat_u.id)
        .and_then(|ov| ov.definition.as_ref())
        .expect("derived unread configuration resets inherited skips");
    assert_eq!(
        pattern_instances_of(child_override),
        &PatternInstances::Implicit(Vec::new())
    );
}
