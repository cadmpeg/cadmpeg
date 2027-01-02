// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::{NativeOwner, PickTarget, Picks};
use cadmpeg_ir::math::{Point3, Vector3};

use super::super::super::{objects, part_with_history, timeline_feature, typed_timeline_with_read};
use super::{seed_list, unread_for};
use crate::carchive::reader::{TablePatternData, TablePatternSkipped, TableReference};
use crate::resolved_features::datums::Datums;
use crate::resolved_features::walked_patterns::WalkedPatterns;

#[test]
fn a_table_pattern_binds_only_the_selected_sketch_point_in_its_plane() {
    use crate::design_read::nodes::Role;
    use crate::design_read::sketches::{
        Sketch, SketchEntity, SketchGeometry, SketchGeometryDefinition, SketchPlacement,
        SketchProfiles,
    };
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::math::Point2;

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Hole1" id="12"/><Sketch Name="Sketch1" id="8"/><Feature Name="TablePat1" Type="TablePattern" id="36"/></Keywords>"#,
        &[
            ("moICE_c", "Hole1", 12),
            ("moProfileFeature_c", "Sketch1", 8),
            ("moTablePattern_c", "TablePat1", 36),
        ],
    );
    let mut native = crate::test_support::native::sldprt_native(&ir);
    let histories = &native.feature_histories;
    let owner = &histories[0]
        .features
        .iter()
        .find(|r| r.name == "Sketch1")
        .unwrap()
        .id;
    let lane = &mut native.feature_input_lanes[0];
    let mut payload = 2_u32.to_le_bytes().to_vec();
    for (index, u) in [(0_u32, 0.009), (1, 0.005)] {
        payload.extend([0; 10]);
        let offset = crate::test_support::sketch_records::coded_point_record(
            &mut payload,
            index + 1,
            u,
            0.007,
        );
        lane.sketch_entities
            .push(crate::test_support::sketch_records::lane_marker(
                &format!("sldprt:native:marker#{index}"),
                owner,
                index,
                u64::try_from(offset).unwrap(),
                crate::records::SketchInputKind::Point,
                Some([u, 0.007]),
            ));
        payload.extend([0; 4]);
    }
    lane.native_payload = payload.into();
    let lanes = &native.feature_input_lanes;
    let mut nodes = crate::node_read::read(
        histories,
        &Datums::default(),
        lanes,
        &crate::resolved_features::stream_votes::StreamVotes::default(),
    )
    .unwrap();
    let sketch = SketchId::mint("synthetic:test:sketch#one").unwrap();
    let mut records = histories[0].features.iter();
    let record = records.find(|record| record.name == "Sketch1").unwrap();
    let node = nodes.iter_mut().find(|node| node.native_ref == record.id);
    node.unwrap().role = Role::Sketch(Some(sketch.clone()));
    let point = SketchEntityId::mint("synthetic:test:entity#point").unwrap();
    let position = SketchGeometryDefinition::Point {
        position: Point2::new(5.0, 7.0),
    };
    let mut entity = SketchEntity::new(
        point.clone(),
        sketch.clone(),
        SketchGeometry::try_from(position).unwrap(),
    );
    entity.native_ref = Some("sldprt:native:marker#1".into());
    let read = crate::design_read::DesignRead {
        nodes,
        sketches: vec![Sketch {
            id: sketch,
            name: None,
            configuration: None,
            placement: SketchPlacement::try_resolved(
                Point3::new(10.0, 20.0, 3.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(0.0, 1.0, 0.0),
            )
            .unwrap(),
            profiles: SketchProfiles::default(),
            native_ref: None,
        }],
        sketch_entities: vec![entity.with_read_construction(false)],
        ..Default::default()
    };

    for (sketch, slot, reference_point, resolved) in [
        (8, 1, [0.003, 0.025, 0.003], true),
        // The world point still matches, but the handle names another point or no point.
        (8, 0, [0.003, 0.025, 0.003], false),
        (8, u16::MAX, [0.003, 0.025, 0.003], false),
        (8, 1, [0.003, 0.025, 0.004], false),
        (8, 1, [0.005, 0.007, 0.003], false),
        (12, 1, [0.003, 0.025, 0.003], false),
        (99, 1, [0.003, 0.025, 0.003], false),
    ] {
        let table = TablePatternData {
            points: vec![[0.041, 0.021]],
            coordinate_system: None,
            reference_point,
            reference: TableReference::SketchPoint { sketch, slot },
            skipped_instances: TablePatternSkipped::default(),
        };
        let walked = WalkedPatterns::from([(lanes[0].id.clone(), vec![seed_list(Some(table))])]);
        let mut objs = objects(histories, lanes);
        objs.witnessed.patterns = &walked;
        let (timeline, _, typed) = typed_timeline_with_read(&ir, &native, None, objs, &read);
        let feature = timeline_feature(&timeline, "TablePat1");
        let FeatureOperation::Pattern(pattern) = &feature.definition.operation else {
            panic!("pattern")
        };
        let option = |name| {
            pattern
                .native_options
                .iter()
                .find(|(k, _)| k.as_str() == name)
                .map(|(_, v)| v)
        };
        let binding = option("sldprt:table_pattern_reference_selection");
        let mode = option("sldprt:table_pattern_reference_mode");
        assert_eq!(
            unread_for(&typed.unread, &feature.id)
                .contains("the selected reference point of a table-driven pattern"),
            !resolved
        );
        if resolved {
            assert!(mode.is_none());
            let Some(NativeOption::OrderedSelection(selection)) = binding else {
                panic!("selection")
            };
            let Picks::Named(picks) = &selection.picks else {
                panic!("named")
            };
            assert_eq!(picks.as_slice().len(), 1);
            assert_eq!(
                picks.as_slice()[0].target,
                PickTarget::SketchEntity(point.clone())
            );
        } else if sketch == 8 {
            let Some(NativeOption::OrderedSelection(selection)) = binding else {
                panic!("native selection")
            };
            let Picks::Named(picks) = &selection.picks else {
                panic!("named")
            };
            assert_eq!(
                picks.as_slice()[0].target,
                PickTarget::Native {
                    within: Some(NativeOwner::Feature(
                        timeline_feature(&timeline, "Sketch1").id.clone()
                    ))
                }
            );
            assert!(mode.is_none());
        } else {
            assert!(binding.is_none() && mode.is_none());
        }
    }
}
