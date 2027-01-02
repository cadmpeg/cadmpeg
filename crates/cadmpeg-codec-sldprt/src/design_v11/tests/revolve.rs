// SPDX-License-Identifier: Apache-2.0
//! Revolves: the profile sketch, the axis picked as a line of that sketch, the
//! angle, and the boolean.

use crate::test_support::carchive::walk_of;
use crate::test_support::design;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::construction::{AxisValue, InputReference, InputRole, Relation, Subject};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::Revolve;
use cadmpeg_ir::design::options::{BodyForm, Boolean, BooleanOp, SymmetricMeasure};
use cadmpeg_ir::design::selection::{PickTarget, Picks, SetSelection};
use cadmpeg_ir::design::units::{Quantity, UnitSymbol, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::scalar::Angle;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::{FiniteVector, UnitVector3};
use cadmpeg_ir::topology::Unstated;

use super::{
    assert_no_design_findings, noted, objects, part_with_history, timeline_feature,
    typed_timeline_with_read,
};
use crate::design_v11::parameters::Entries;
use crate::design_v11::read::objects::Objects;
use crate::design_v11::tree::Timeline;
use crate::design_v11::typed::Typed;
use crate::loss::SldprtLossCode;
use crate::native::SldprtNative;
use crate::records::{FeatureInputLane, SketchInputEntity, SketchInputKind, SketchRelationKind};
use crate::resolved_features::axes::RevolutionInput;
use crate::resolved_features::turn_sense::TurnSense;
use crate::resolved_features::LEGACY_EXTENDED_SKETCH_MARKER;
use cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;

const SKETCH: &str = "sldprt:model:sketch#spin";

fn entity(key: &str) -> String {
    format!("sldprt:model:sketch-entity#spin:{key}")
}

struct Line {
    key: &'static str,
    start: (f64, f64),
    end: (f64, f64),
    construction: bool,
}

const fn line(key: &'static str, start: (f64, f64), end: (f64, f64)) -> Line {
    Line {
        key,
        start,
        end,
        construction: false,
    }
}

const fn centreline(key: &'static str, start: (f64, f64), end: (f64, f64)) -> Line {
    Line {
        key,
        start,
        end,
        construction: true,
    }
}

fn rectangle(left: f64) -> Vec<Line> {
    let right = left + 20.0;
    vec![
        line("bottom", (left, 0.0), (right, 0.0)),
        line("right", (right, 0.0), (right, 20.0)),
        line("top", (right, 20.0), (left, 20.0)),
        line("left", (left, 20.0), (left, 0.0)),
    ]
}

struct Turn {
    axis: Option<([f64; 3], [f64; 3])>,
    sense: Option<TurnSense>,
    op: Option<BooleanOp>,
    derived: Option<f64>,
    profile: Option<u32>,
    line: Option<u16>,
    end: Option<[f64; 3]>,
}

fn about(origin: [f64; 3], direction: [f64; 3]) -> Turn {
    Turn {
        axis: Some((origin, direction)),
        sense: None,
        op: Some(BooleanOp::Join),
        derived: None,
        profile: Some(8),
        line: None,
        end: None,
    }
}

fn about_y() -> Turn {
    about([0.0, 0.0, 0.0], [0.0, 1.0, 0.0])
}

fn derived(turn: Turn) -> Turn {
    Turn {
        derived: turn.axis.map(|(origin, _)| origin[0]),
        axis: None,
        ..turn
    }
}

fn sensed(turn: Turn, sense: TurnSense) -> Turn {
    Turn {
        sense: Some(sense),
        ..turn
    }
}

fn axis_value((origin, direction): ([f64; 3], [f64; 3])) -> AxisValue {
    AxisValue {
        origin: FinitePoint3::new(Point3::new(origin[0], origin[1], origin[2])).unwrap(),
        direction: UnitVector3::new(Vector3::from(direction)).unwrap(),
    }
}

struct Part {
    ir: CadIr,
    native: SldprtNative,
    read: crate::design_read::DesignRead,
    turns: Vec<Turn>,
}

fn part(dimensions: &str, lines: &[Line], turns: Vec<Turn>) -> Part {
    part_in_order(dimensions, lines, turns, true)
}

fn part_in_order(dimensions: &str, lines: &[Line], turns: Vec<Turn>, sketch_first: bool) -> Part {
    use crate::design_read::nodes::Role;
    use crate::design_read::sketches::{
        Sketch, SketchEntity, SketchGeometry, SketchGeometryDefinition as Geometry,
        SketchPlacement, SketchProfiles,
    };
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::math::Point2;
    let revolves = &turns;
    let revolve_records = (0..revolves.len())
        .map(|index| {
            format!(
                r#"<Revolve Name="Revolve{}" Type="Revolve" id="{}">{dimensions}</Revolve>"#,
                index + 1,
                20 + index
            )
        })
        .collect::<Vec<_>>()
        .concat();
    let sketch_record = r#"<Sketch Name="Sketch1" Type="ProfileFeature" id="8"/>"#;
    let (before, after) = if sketch_first {
        (sketch_record, "")
    } else {
        ("", sketch_record)
    };
    let keywords = format!(
        r#"<Keywords Name="Spin">
            <Feature Name="Front" id="2"/>
            <Feature Name="Top" id="3"/>
            <Feature Name="Right" id="4"/>
            <Feature Name="Axis1" id="5"/>
            <Sketch Name="Origin" Type="OriginProfileFeature" id="106"/>
            {before}
            {revolve_records}
            {after}
        </Keywords>"#
    );
    let names = ["Revolve1", "Revolve2"];
    let mut classes = vec![
        ("moRefPlane_c", "Front", 2),
        ("moRefPlane_c", "Top", 3),
        ("moRefPlane_c", "Right", 4),
        ("moRefAxis_c", "Axis1", 5),
        ("moOriginProfileFeature_c", "Origin", 106),
    ];
    if sketch_first {
        classes.push(("moProfileFeature_c", "Sketch1", 8));
    }
    for (index, name) in names.iter().take(revolves.len()).enumerate() {
        classes.push(("moRevolution_c", *name, 20 + u32::try_from(index).unwrap()));
    }
    if !sketch_first {
        classes.push(("moProfileFeature_c", "Sketch1", 8));
    }
    let ir = part_with_history(keywords.as_bytes(), &classes);
    let mut native = crate::test_support::native::sldprt_native(&ir);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let datums = crate::resolved_features::datums::Datums::default();
    let mut read = crate::design_read::DesignRead {
        nodes: crate::node_read::read(
            &native.feature_histories,
            &datums,
            &native.feature_input_lanes,
            &crate::resolved_features::stream_votes::StreamVotes::default(),
        )
        .unwrap(),
        parameters: crate::history::parameters::project_parameters(&ctx, &native.feature_histories)
            .unwrap(),
        ..Default::default()
    };
    let sketch = SketchId::mint(SKETCH).unwrap();
    read.nodes
        .iter_mut()
        .find(|node| node.name.as_deref() == Some("Sketch1"))
        .unwrap()
        .role = Role::Sketch(Some(sketch.clone()));
    read.sketches.push(Sketch {
        id: sketch.clone(),
        name: Some("Sketch1".into()),
        configuration: None,
        placement: SketchPlacement::try_resolved(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        profiles: SketchProfiles::default(),
        native_ref: None,
    });
    read.sketch_entities = lines
        .iter()
        .map(|line| {
            SketchEntity::new(
                SketchEntityId::mint(entity(line.key)).unwrap(),
                sketch.clone(),
                SketchGeometry::try_from(Geometry::Line {
                    start: Point2::new(line.start.0, line.start.1),
                    end: Point2::new(line.end.0, line.end.1),
                })
                .unwrap(),
            )
            .with_construction(line.construction)
        })
        .collect();
    if let Some(x) = turns.iter().find_map(|turn| turn.derived) {
        let mut records = native.feature_histories.iter();
        let records = records.next().unwrap().features.iter();
        let mut records = records.filter(|record| record.name == "Sketch1");
        let profile = records.next().unwrap().id.clone();
        draw_axis(&mut native.feature_input_lanes[0], &profile, x);
    }
    Part {
        ir,
        native,
        read,
        turns,
    }
}

fn draw_axis(lane: &mut FeatureInputLane, profile: &str, x: f64) {
    let base = lane.native_payload.len();
    let mut payload = lane.native_payload.to_vec();
    payload.resize(base + 300, 0);
    for offset in [0, 100, 200] {
        payload[base + offset..][..5].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    }
    payload[base + 217..][..4].copy_from_slice(&2_u32.to_le_bytes());
    payload[base + 258..][..2].copy_from_slice(&2_u16.to_le_bytes());
    payload[base + 260..][..4].copy_from_slice(&[1, 0, 0, 0]);
    lane.native_payload = payload.into();
    let mut marker = |id: &str, offset: usize, index: Option<u32>, y: Option<f64>, kind| {
        let offset = u64::try_from(base + offset).unwrap();
        let parent = lane.id.clone();
        let mut marker = SketchInputEntity::new(id, parent, index.unwrap_or(3), offset, kind)
            .with_test_identity(index, None);
        marker.feature_ref = Some(profile.to_owned());
        marker.state_value = None;
        marker.coordinates_m = y.and_then(|y| FiniteVector::new([x / 1000.0, y / 1000.0]));
        marker.links = None;
        lane.sketch_entities.push(marker);
    };
    marker("first", 0, Some(1), Some(-5.0), SketchInputKind::Point);
    let relation = SketchInputKind::Relation(SketchRelationKind::Distance);
    marker("relation", 50, None, None, relation);
    marker("second", 100, Some(2), Some(25.0), SketchInputKind::Point);
    marker("axis", 200, None, None, SketchInputKind::LineOrCircle);
}

impl Part {
    fn timeline(&self) -> (Timeline, Entries<'_>, Typed<'static>) {
        typed_timeline_with_read(&self.ir, &self.native, None, self.objects(), &self.read)
    }

    fn objects(&self) -> Objects<'_> {
        let histories = &self.native.feature_histories;
        let mut objects = objects(histories, &self.native.feature_input_lanes);
        for (index, turn) in self.turns.iter().enumerate() {
            let name = format!("Revolve{}", index + 1);
            let record = histories
                .iter()
                .flat_map(|history| &history.features)
                .find(|record| record.name == name)
                .unwrap();
            let mut input = RevolutionInput::default();
            input.profile = turn.profile;
            input.axis = turn.axis.map(axis_value);
            input.sense = turn.sense;
            input.line = turn.line;
            input.axis_end = turn
                .end
                .map(|[x, y, z]| FinitePoint3::new(Point3::new(x, y, z)).unwrap());
            objects.revolutions.inputs.insert(record.id.clone(), input);
            objects.operations.remove(&record.id);
            if let Some(op) = &turn.op {
                objects.operations.insert(record.id.clone(), op.clone());
            }
        }
        objects
    }

    fn revolve(&self, name: &str) -> (Revolve, Vec<String>) {
        let (timeline, _, typed) = self.timeline();
        let feature = timeline_feature(&timeline, name);
        let FeatureOperation::Revolve(revolve) = &feature.definition.operation else {
            panic!("{name} is {:?}", feature.definition.operation);
        };
        let unread = noted(&typed.operations, SldprtLossCode::DesignOperandUnread)
            .map(|note| note.message.clone())
            .filter(|message| message.contains(feature.id.as_str()));
        assert_eq!(feature.unstated, unread.as_ref().map(|_| Unstated::Members));
        (revolve.as_ref().clone(), unread.into_iter().collect())
    }

    fn note(&self, code: SldprtLossCode) -> Option<LossNote> {
        let (_, _, typed) = self.timeline();
        noted(&typed.operations, code).cloned()
    }

    fn feature(&self, name: &str) -> &str {
        design::feature(&self.ir, name).id.as_str()
    }
}

fn read(part: &Part, name: &str) -> Revolve {
    let (revolve, unread) = part.revolve(name);
    assert!(unread.is_empty(), "{unread:?}");
    revolve
}

fn partly_read(part: &Part, name: &str, operand: &str) -> Revolve {
    let (revolve, unread) = part.revolve(name);
    assert!(
        unread.iter().any(|message| message.contains(operand)),
        "{unread:?}"
    );
    revolve
}

const FULL: &str = r#"<Dimension Name="D1">360deg</Dimension>"#;
const QUARTER: &str = r#"<Dimension Name="D1">90deg</Dimension>"#;

fn axis_pick(revolve: &Revolve) -> (Option<String>, Option<bool>) {
    let axis = revolve.axis.as_ref().unwrap();
    assert!(axis.after.is_empty(), "{:?}", axis.after);
    match axis.inputs.as_slice() {
        [] => (None, None),
        [input] => {
            assert!(matches!(
                input.role,
                Some(InputRole {
                    subject: Subject::Whole,
                    relation: Relation::Coincident
                })
            ));
            let Some(InputReference::Picks(selection)) = &input.reference else {
                panic!("the axis input picks");
            };
            let Picks::Named(picks) = &selection.picks else {
                panic!("the axis input names its pick");
            };
            let [pick] = picks.as_slice() else {
                panic!("one pick");
            };
            let PickTarget::SketchEntity(line) = &pick.target else {
                panic!("the axis picks a sketch entity: {:?}", pick.target);
            };
            (Some(line.as_str().to_owned()), input.reversed)
        }
        inputs => panic!("one input at most: {inputs:?}"),
    }
}

fn with_centreline() -> Vec<Line> {
    let mut lines = rectangle(10.0);
    lines.push(centreline("axis", (0.0, -5.0), (0.0, 25.0)));
    lines
}

#[test]
fn an_axis_that_is_the_first_of_several_lines_is_named() {
    let part = part(FULL, &with_centreline(), vec![about_y()]);
    for several in [false, true] {
        let mut objects = part.objects();
        for input in objects.revolutions.inputs.values_mut() {
            input.first_of_several = several;
        }
        let (_, _, typed) =
            typed_timeline_with_read(&part.ir, &part.native, None, objects, &part.read);
        let code = SldprtLossCode::DesignRevolveAxisFirstLineAssumed;
        let note = noted(&typed.operations, code);
        assert_eq!(note.is_some(), several);
        assert!(note.is_none_or(|note| note.message.contains(part.feature("Revolve1"))));
    }
}

#[test]
fn a_full_turn_about_a_centreline_picks_it_and_binds_its_angle() {
    let part = part(FULL, &with_centreline(), vec![about_y()]);
    let (timeline, entries, typed) = part.timeline();
    let mut ir = part.ir.clone();
    let feature = timeline_feature(&timeline, "Revolve1");
    let FeatureOperation::Revolve(revolve) = &feature.definition.operation else {
        panic!(
            "the revolve is typed: {:?} {:?}",
            feature.definition.operation, typed.loss
        );
    };
    let Picks::Named(picks) = &revolve.profile.picks else {
        panic!("the profile names its pick");
    };
    assert!(matches!(picks.as_slice(),
        [pick] if pick.target == PickTarget::Sketch(json::from_value(json!(SKETCH)).unwrap())));
    assert_eq!(axis_pick(revolve), (Some(entity("axis")), None));
    assert_eq!(
        revolve.axis.as_ref().unwrap().resolved,
        Some(
            json::from_value::<AxisValue>(json!({
            "origin": {"x": 0.0, "y": 0.0, "z": 0.0}, "direction": {"x": 0.0, "y": 1.0, "z": 0.0}}))
            .unwrap()
        )
    );
    let angle = entries.owned(&feature.id, "D1").unwrap().clone();
    assert_eq!(
        revolve.span,
        Some(Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(Limit::Amount(Dimension::Parameter(angle.clone()))),
        })
    );
    assert_eq!(
        typed.bound.get(&angle),
        Some(&ValueKind::Quantity(Quantity::ANGLE))
    );
    assert_eq!(revolve.output.boolean, Some(Boolean::NewBody));
    assert_eq!(revolve.output.body, Some(BodyForm::Solid));
    assert!(typed.loss.is_none(), "{:?}", typed.loss);
    let note = noted(
        &typed.operations,
        SldprtLossCode::DesignRevolveAxisLineInferred,
    )
    .expect("the picked line is named");
    assert_eq!(
        note.code,
        SldprtLossCode::DesignRevolveAxisLineInferred.kind()
    );
    assert!(
        note.entity.as_deref() == Some(feature.id.as_str())
            && note.message.contains(&entity("axis"))
            && !note.message.contains("one of"),
        "{}",
        note.message
    );
    let unchecked = noted(
        &typed.operations,
        SldprtLossCode::DesignRevolveProfileUnchecked,
    )
    .expect("no stored loop to compare");
    assert_eq!(
        unchecked.code,
        SldprtLossCode::DesignRevolveProfileUnchecked.kind()
    );

    let definition = ir.design.scopes[0].definition.clone();
    let (parameters, _, _) = entries.parameters(
        &definition,
        &super::super::parameters::Readings {
            turns: std::collections::HashSet::new(),
            decoded: super::super::parameters::Decoded::new(
                &part.read.parameters,
                &[],
                &crate::resolved_features::assembly::ConfigurationMaps::new(),
            ),
            length_unit: Some(UnitSymbol::Mm),
            length_places: None,
            bound: typed.bound,
            conic_ratio: std::collections::HashSet::new(),
            measured: typed.measured,
            driven: typed.references,
            manager: std::collections::HashMap::new(),
            confirmed: std::collections::HashSet::new(),
            exact: std::collections::HashMap::new(),
        },
    );
    ir.design.features = timeline.features;
    ir.design.parameters = parameters;
    ir.design.sketches = typed.sketches.records;
    cadmpeg_ir::changes::projection::name_sketch_owners(
        &mut ir.design,
        &cadmpeg_ir::codec_id!("sldprt"),
    );
    ir.design.sketch_entities = typed.sketches.entities;
    ir.design.sketch_constraints = typed.sketches.constraints;
    assert_no_design_findings(&ir);
}

#[test]
fn the_source_id_of_a_profile_names_one_record() {
    let named = |turn| Turn {
        profile: Some(99),
        ..turn
    };
    let mut part = part(FULL, &with_centreline(), vec![named(about_y())]);
    let history = &mut part.native.feature_histories[0];
    for record in &mut history.features {
        if ["Sketch1", "Origin"].contains(&record.name.as_str()) {
            record.source_id = None;
        }
    }
    for (assigned, stated) in [(&["Sketch1"][..], true), (&["Sketch1", "Origin"], false)] {
        let mut objects = part.objects();
        for record in &part.native.feature_histories[0].features {
            if assigned.contains(&record.name.as_str()) {
                objects.revolutions.sources.insert(record.id.as_str(), 99);
            }
        }
        let (timeline, _, _) =
            typed_timeline_with_read(&part.ir, &part.native, None, objects, &part.read);
        let feature = timeline_feature(&timeline, "Revolve1");
        let FeatureOperation::Revolve(revolve) = &feature.definition.operation else {
            panic!("{:?}", feature.definition.operation);
        };
        assert_eq!(matches!(revolve.profile.picks, Picks::Named(_)), stated);
    }
}

#[test]
fn a_profile_line_on_the_axis_is_picked_where_no_centreline_lies_on_it() {
    let bare = part(FULL, &rectangle(0.0), vec![about_y()]);
    let revolve = read(&bare, "Revolve1");
    assert_eq!(axis_pick(&revolve), (Some(entity("left")), Some(true)));

    let mut lines = rectangle(0.0);
    lines.push(centreline("axis", (0.0, -5.0), (0.0, 25.0)));
    let message = part(FULL, &lines, vec![about_y()])
        .note(SldprtLossCode::DesignRevolveAxisLineInferred)
        .unwrap()
        .message;
    assert!(
        message.contains(&entity("axis")) && message.contains("one of 2 lines on the axis"),
        "{message}"
    );
}

fn naming(turn: Turn, position: u16) -> Turn {
    Turn {
        line: Some(position),
        ..turn
    }
}

fn stored_in_order(mut part: Part) -> Part {
    for (index, entity) in part.read.sketch_entities.iter_mut().enumerate() {
        let offset = 100 * (index + 1);
        entity.native_ref = Some(format!("sldprt:feature-input:sketch-entity#spin:{offset}"));
    }
    part
}

#[test]
fn the_named_line_on_the_axis_is_picked_without_an_assumption() {
    let mut lines = rectangle(0.0);
    lines.push(centreline("axis", (0.0, -5.0), (0.0, 25.0)));
    let part = stored_in_order(part(FULL, &lines, vec![naming(about_y(), 3)]));
    let revolve = read(&part, "Revolve1");
    assert_eq!(axis_pick(&revolve), (Some(entity("left")), Some(true)));
    for code in [
        SldprtLossCode::DesignRevolveAxisLineInferred,
        SldprtLossCode::DesignRevolveAxisLineIndexDisagrees,
    ] {
        assert!(part.note(code).is_none(), "{code:?}");
    }
}

#[test]
fn a_deleted_line_on_the_axis_is_no_axis() {
    let mut lines = rectangle(0.0);
    lines.push(centreline("axis", (0.0, -5.0), (0.0, 25.0)));
    let mut part = part(FULL, &lines, vec![about_y()]);
    let drawn = part.read.sketch_entities.iter_mut();
    for line in drawn.filter(|line| line.id().as_str() == entity("axis")) {
        line.helper = Some(crate::design_read::sketches::Helper::Deleted);
    }
    let revolve = read(&part, "Revolve1");
    assert_eq!(axis_pick(&revolve), (Some(entity("left")), Some(true)));
}

#[test]
fn a_text_in_the_sketch_leaves_the_named_line_read() {
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::math::Point2;
    for anchor in [Some(Point2::new(5.0, 5.0)), None] {
        let mut lines = rectangle(0.0);
        lines.push(centreline("axis", (0.0, -5.0), (0.0, 25.0)));
        let mut part = stored_in_order(part(FULL, &lines, vec![naming(about_y(), 3)]));
        part.read
            .sketch_texts
            .push(crate::design_read::sketches::SketchText {
                id: SketchEntityId::mint(entity("text")).unwrap(),
                sketch: SketchId::mint(SKETCH).unwrap(),
                content: "A".to_owned(),
                format: None,
                anchor,
                path: None,
                outline: None,
            });
        let revolve = read(&part, "Revolve1");
        assert_eq!(
            axis_pick(&revolve),
            (Some(entity("left")), Some(true)),
            "{anchor:?}"
        );
        assert!(part
            .note(SldprtLossCode::DesignRevolveAxisLineInferred)
            .is_none());
    }
}

#[test]
fn a_named_line_off_the_axis_falls_back_to_the_line_on_it() {
    let named_off = stored_in_order(part(FULL, &with_centreline(), vec![naming(about_y(), 0)]));
    let unplaced = part(FULL, &with_centreline(), vec![naming(about_y(), 4)]);
    for (part, off) in [(named_off, true), (unplaced, false)] {
        let revolve = read(&part, "Revolve1");
        assert_eq!(axis_pick(&revolve), (Some(entity("axis")), None));
        assert_eq!(
            part.note(SldprtLossCode::DesignRevolveAxisLineInferred)
                .is_some(),
            !off
        );
        let disagrees = part.note(SldprtLossCode::DesignRevolveAxisLineIndexDisagrees);
        assert_eq!(disagrees.is_some(), off);
        if let Some(note) = disagrees {
            assert_eq!(note.entity.as_deref(), Some(part.feature("Revolve1")));
            let message = note.message;
            assert!(message.contains(&entity("axis")), "{message}");
        }
    }
}

/// A reference whose line was not evaluated stores one metre along x from the origin, wherever its
/// sketch lies. The position of the line still names it.
#[test]
fn the_named_line_is_the_axis_where_the_stored_one_was_not_set() {
    let unset = || about([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
    let end = |x| [x, 0.0, 0.0];
    for (turn, z, line) in [
        (ending(naming(unset(), 4), end(1000.0)), 10.0, Some("axis")),
        // The sketch has no such line.
        (ending(naming(unset(), 9), end(1000.0)), 10.0, None),
        // Another segment is a stored axis, which lies outside the plane.
        (ending(naming(unset(), 4), end(500.0)), 10.0, None),
    ] {
        let mut part = stored_in_order(part(FULL, &with_centreline(), vec![turn]));
        part.read.sketches[0].placement =
            crate::design_read::sketches::SketchPlacement::try_resolved(
                Point3::new(0.0, 0.0, z),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap();
        let (revolve, unread) = part.revolve("Revolve1");
        let read = !unread
            .iter()
            .any(|note| note.contains("the axis of a revolve"));
        assert_eq!(read, line.is_some());
        let off_plane = part.note(SldprtLossCode::FeatureRevolveAxisOffProfilePlane);
        assert_eq!(off_plane.is_some(), line.is_none());
        let disagrees = part.note(SldprtLossCode::DesignRevolveAxisLineIndexDisagrees);
        assert_eq!(disagrees.is_some(), line.is_some());
        if let Some(line) = line {
            assert_eq!(axis_pick(&revolve), (Some(entity(line)), None));
            assert_eq!(revolve.axis.unwrap().resolved, None);
        }
    }
}

fn ending(turn: Turn, end: [f64; 3]) -> Turn {
    Turn {
        end: Some(end),
        ..turn
    }
}

fn left_and_centreline() -> Vec<Line> {
    let mut lines = rectangle(0.0);
    lines.push(centreline("axis", (0.0, -5.0), (0.0, 25.0)));
    lines
}

#[test]
fn the_one_line_with_the_segment_ends_is_picked_without_an_assumption() {
    let left = ending(about_y(), [0.0, 20.0, 0.0]);
    let left_down = ending(about([0.0, 20.0, 0.0], [0.0, -1.0, 0.0]), [0.0, 0.0, 0.0]);
    let axis = ending(about([0.0, -5.0, 0.0], [0.0, 1.0, 0.0]), [0.0, 25.0, 0.0]);
    for (turn, picked) in [
        (left, (Some(entity("left")), Some(true))),
        (left_down, (Some(entity("left")), None)),
        (axis, (Some(entity("axis")), None)),
    ] {
        let part = part(FULL, &left_and_centreline(), vec![turn]);
        let revolve = read(&part, "Revolve1");
        assert_eq!(axis_pick(&revolve), picked);
        for code in [
            SldprtLossCode::DesignRevolveAxisLineInferred,
            SldprtLossCode::DesignRevolveAxisLineIndexDisagrees,
        ] {
            assert!(part.note(code).is_none(), "{code:?}");
        }
    }
}

#[test]
fn no_line_or_two_lines_with_the_segment_ends_keep_the_assumption() {
    let mut twice = rectangle(0.0);
    twice.push(centreline("axis", (0.0, 0.0), (0.0, 20.0)));
    let past = ending(about([0.0, -5.0, 0.0], [0.0, 1.0, 0.0]), [0.0, 30.0, 0.0]);
    for (lines, turn) in [
        (twice, ending(about_y(), [0.0, 20.0, 0.0])),
        (left_and_centreline(), past),
    ] {
        let part = part(FULL, &lines, vec![turn]);
        let revolve = read(&part, "Revolve1");
        assert_eq!(axis_pick(&revolve), (Some(entity("axis")), None));
        let message = part
            .note(SldprtLossCode::DesignRevolveAxisLineInferred)
            .unwrap()
            .message;
        assert!(
            message.contains(&entity("axis")) && message.contains("one of 2 lines on the axis"),
            "{message}"
        );
    }
}

#[test]
fn a_named_line_off_the_stored_segment_is_kept_with_a_charge() {
    let named_left = |end| {
        let turn = about([0.0, 20.0, 0.0], [0.0, -1.0, 0.0]);
        stored_in_order(part(
            FULL,
            &left_and_centreline(),
            vec![naming(ending(turn, end), 3)],
        ))
    };
    for (end, off) in [([0.0, 0.0, 0.0], false), ([0.0, -5.0, 0.0], true)] {
        let part = named_left(end);
        let revolve = read(&part, "Revolve1");
        assert_eq!(axis_pick(&revolve), (Some(entity("left")), None));
        let disagrees = part.note(SldprtLossCode::DesignRevolveAxisLineIndexDisagrees);
        assert_eq!(disagrees.is_some(), off);
        if let Some(note) = disagrees {
            assert!(
                note.message.contains(&entity("left"))
                    && note.message.contains("the ends of the segment"),
                "{}",
                note.message
            );
        }
        assert!(part
            .note(SldprtLossCode::DesignRevolveAxisLineInferred)
            .is_none());
    }
}

#[test]
fn an_axis_on_no_line_of_the_sketch_states_only_its_value() {
    let part = part(
        FULL,
        &rectangle(10.0),
        vec![about([-5.0, 0.0, 0.0], [0.0, 1.0, 0.0])],
    );
    let revolve = read(&part, "Revolve1");
    assert_eq!(axis_pick(&revolve), (None, None));
    assert!(revolve.axis.unwrap().resolved.is_some());
    assert!(part
        .note(SldprtLossCode::DesignRevolveAxisLineInferred)
        .is_none());
}

fn axis_unread(revolve: &Revolve) -> bool {
    let axis = revolve.axis.as_ref().unwrap();
    axis.resolved.is_none()
        && matches!(&axis.inputs[..], [input]
            if matches!(&input.reference, Some(InputReference::Picks(selection))
                if selection.picks == Picks::Unread))
}

fn cylinder(key: &str, origin: [f64; 3], direction: [f64; 3]) -> cadmpeg_ir::geometry::Surface {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    let axis = Vector3::from(direction);
    let reference = if axis.x.abs() < 0.5 {
        Vector3::new(1.0, 0.0, 0.0)
    } else {
        Vector3::new(0.0, 1.0, 0.0)
    };
    cadmpeg_ir::geometry::Surface::new(
        cadmpeg_ir::ids::SurfaceId::mint(format!("test:model:entity#{key}")).unwrap(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(origin[0], origin[1], origin[2]),
                axis,
                reference,
                5.0,
            )
            .unwrap(),
        )),
    )
}

#[test]
fn an_unstored_axis_on_no_line_is_the_one_surface_axis_on_a_profile_line() {
    let turn = || derived(about([-5.0, 0.0, 0.0], [0.0, 1.0, 0.0]));
    let mut part = part(FULL, &rectangle(0.0), vec![turn()]);
    part.ir.geometry.surfaces = vec![
        cylinder("about-left", [0.0, 3.0, 0.0], [0.0, 1.0, 0.0]),
        cylinder("about-left-again", [0.0, -2.0, 0.0], [0.0, -1.0, 0.0]),
        cylinder("inside", [10.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        cylinder("across", [0.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
    ];
    let revolve = read(&part, "Revolve1");
    assert_eq!(axis_pick(&revolve).0, Some(entity("left")));

    let mut ambiguous = self::part(FULL, &rectangle(0.0), vec![turn()]);
    ambiguous.ir.geometry.surfaces = vec![
        cylinder("about-left", [0.0, 3.0, 0.0], [0.0, 1.0, 0.0]),
        cylinder("about-bottom", [4.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
    ];
    let revolve = partly_read(&ambiguous, "Revolve1", "the axis of a revolve");
    assert!(axis_unread(&revolve));
}

#[test]
fn the_drawn_part_of_each_profile_curve_decides_the_side_of_a_surface_axis() {
    use crate::design_read::sketches::{
        EllipseRadii, SketchEntity, SketchGeometry, SketchGeometryDefinition as Geometry,
    };
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::{Angle, Length};
    let angle = |degrees: f64| Angle::new(degrees.to_radians()).unwrap();
    let length = |value: f64| Length::new(value).unwrap();
    let arc = |start: f64, end: f64| {
        SketchGeometry::try_from(Geometry::Arc {
            center: Point2::new(2.0, 10.0),
            radius: length(5.0),
            start_angle: angle(start),
            end_angle: angle(end),
        })
        .unwrap()
    };
    let ellipse = |u: f64| {
        SketchGeometry::try_from(Geometry::Ellipse {
            center: Point2::new(u, 10.0),
            major_angle: angle(0.0),
            radii: EllipseRadii {
                major_radius: length(4.0),
                minor_radius: length(2.0),
            },
            bounds: None,
        })
        .unwrap()
    };
    let spline = |middle: f64| {
        SketchGeometry::nurbs(
            PcurveNurbs::from_lanes(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                vec![
                    Point2::new(0.0, 0.0),
                    Point2::new(middle, 10.0),
                    Point2::new(0.0, 20.0),
                ],
                None,
                false,
            )
            .unwrap(),
        )
    };
    for (curve, one_sided) in [
        (arc(-60.0, 60.0), true),
        (arc(120.0, 240.0), false),
        (ellipse(5.0), true),
        (ellipse(3.0), false),
        (spline(8.0), true),
        (spline(-8.0), false),
    ] {
        let turn = derived(about([-5.0, 0.0, 0.0], [0.0, 1.0, 0.0]));
        let mut part = part(FULL, &rectangle(0.0), vec![turn]);
        part.ir.geometry.surfaces = vec![cylinder("about-left", [0.0; 3], [0.0, 1.0, 0.0])];
        part.read.sketch_entities.push(SketchEntity::new(
            SketchEntityId::mint(entity("curve")).unwrap(),
            SketchId::mint(SKETCH).unwrap(),
            curve,
        ));
        if one_sided {
            let revolve = read(&part, "Revolve1");
            assert_eq!(axis_pick(&revolve).0, Some(entity("left")));
        } else {
            let revolve = partly_read(&part, "Revolve1", "the axis of a revolve");
            assert!(axis_unread(&revolve));
        }
    }
}

#[test]
fn a_generated_surface_axis_is_refused_when_an_arc_bulges_across_it() {
    use crate::design_read::sketches::{
        SketchEntity, SketchGeometry, SketchGeometryDefinition as Geometry,
    };
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::{Angle, Length};
    let mut part = part(FULL, &rectangle(0.0), vec![derived(about_y())]);
    // Replace the selected construction line marker with a non-construction
    // slanted marker whose endpoints both lie on the positive side (u > 0), so
    // profile_roster_construction_axis falls through to profile_generated_surface_axis.
    let lane = &mut part.native.feature_input_lanes[0];
    let profile_ref = lane.sketch_entities[0].feature_ref.clone().unwrap();
    lane.sketch_entities.clear();
    let base = lane.native_payload.len();
    let mut payload = lane.native_payload.to_vec();
    payload.resize(base + 300, 0);
    for offset in [0, 100, 200] {
        payload[base + offset..][..5].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    }
    payload[base + 217..][..4].copy_from_slice(&1_u32.to_le_bytes());
    payload[base + 258..][..2].copy_from_slice(&1_u16.to_le_bytes());
    payload[base + 260..][..4].copy_from_slice(&[1, 0, 0, 0]);
    lane.native_payload = payload.into();
    let mut marker = |id: &str, offset: usize, index: Option<u32>, xy: Option<(f64, f64)>, kind| {
        let offset = u64::try_from(base + offset).unwrap();
        let parent = lane.id.clone();
        let mut marker = SketchInputEntity::new(id, parent, index.unwrap_or(3), offset, kind)
            .with_test_identity(index, None);
        marker.feature_ref = Some(profile_ref.clone());
        marker.state_value = None;
        marker.coordinates_m = xy.and_then(|(x, y)| FiniteVector::new([x / 1000.0, y / 1000.0]));
        marker.links = None;
        lane.sketch_entities.push(marker);
    };
    marker(
        "first",
        0,
        Some(1),
        Some((5.0, 0.0)),
        SketchInputKind::Point,
    );
    marker(
        "second",
        100,
        Some(2),
        Some((10.0, 20.0)),
        SketchInputKind::Point,
    );
    marker("edge", 200, None, None, SketchInputKind::LineOrCircle);
    // Two coaxial generated cylinders establish a common generated surface axis
    // along u = 0.
    part.ir.geometry.surfaces = vec![
        cylinder("cyl-a", [0.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        cylinder("cyl-b", [0.0, 10.0, 0.0], [0.0, 1.0, 0.0]),
    ];
    // Add a circular arc whose endpoints at 60 deg and 300 deg both lie at
    // u = +0.5 > 0 while the arc bulges through 180 deg to u = -4.0 < 0.
    let bulging_arc = SketchGeometry::try_from(Geometry::Arc {
        center: Point2::new(-1.0, 10.0),
        radius: Length::new(3.0).unwrap(),
        start_angle: Angle::new(60.0_f64.to_radians()).unwrap(),
        end_angle: Angle::new(300.0_f64.to_radians()).unwrap(),
    })
    .unwrap();
    part.read.sketch_entities.push(SketchEntity::new(
        SketchEntityId::mint(entity("bulging-arc")).unwrap(),
        SketchId::mint(SKETCH).unwrap(),
        bulging_arc,
    ));
    let revolve = partly_read(&part, "Revolve1", "the axis of a revolve");
    assert!(axis_unread(&revolve));
}

#[test]
fn a_partial_turn_without_a_stored_sense_states_no_span() {
    let derived = derived(sensed(about_y(), TurnSense::Stored));
    for turn in [about_y(), derived] {
        let part = part(QUARTER, &with_centreline(), vec![turn]);
        let revolve = partly_read(&part, "Revolve1", "the sense of a partial turn");
        assert_eq!(revolve.span, None);
        assert_eq!(axis_pick(&revolve), (Some(entity("axis")), None));
        assert!(part
            .note(SldprtLossCode::DesignRevolveSenseAssumed)
            .is_none());
    }
}

#[test]
fn a_revolve_that_adds_material_after_a_body_states_no_boolean() {
    let unstated = || Turn {
        op: None,
        ..about_y()
    };
    let part = part(FULL, &with_centreline(), vec![unstated(), unstated()]);
    let (timeline, _, _) = part.timeline();
    let first = timeline_feature(&timeline, "Revolve1");
    let FeatureOperation::Revolve(revolve) = &first.definition.operation else {
        panic!("expected revolve")
    };
    assert_eq!(first.unstated, None);
    assert_eq!(revolve.output.boolean, Some(Boolean::NewBody));
    let second = partly_read(&part, "Revolve2", "how the result combines with the bodies");
    assert_eq!(second.output.boolean, None);
}

#[test]
fn a_revolve_after_only_planes_an_axis_an_origin_and_a_sketch_is_a_new_body() {
    for sketch_first in [true, false] {
        let unstated = Turn {
            op: None,
            ..about_y()
        };
        let part = part_in_order(FULL, &with_centreline(), vec![unstated], sketch_first);
        let (timeline, _, typed) = part.timeline();
        timeline_feature(&timeline, "Axis1");
        let revolve = timeline_feature(&timeline, "Revolve1");
        let FeatureOperation::Revolve(read) = &revolve.definition.operation else {
            panic!("expected revolve")
        };
        assert_eq!(read.output.boolean, Some(Boolean::NewBody));
        assert_eq!(revolve.unstated, None);
        assert!(noted(&typed.operations, SldprtLossCode::DesignOperandUnread).is_none());
    }
}

#[test]
fn an_absent_profile_is_unread_and_a_later_profile_names_its_feature() {
    use cadmpeg_ir::design::selection::NativeOwner;
    let absent = Turn {
        profile: None,
        ..about_y()
    };
    let part = part(FULL, &with_centreline(), vec![absent]);
    let revolve = partly_read(&part, "Revolve1", "the profile of a revolve");
    assert_eq!(revolve.profile.picks, Picks::Unread);
    assert!(revolve.axis.unwrap().resolved.is_some());

    let later = part_in_order(FULL, &with_centreline(), vec![about_y()], false);
    let revolve = read(&later, "Revolve1");
    assert!(
        matches!(&revolve.profile.picks, Picks::Named(picks) if matches!(picks.as_slice(), [pick] if matches!(&pick.target, PickTarget::Native { within: Some(NativeOwner::Feature(_)) })))
    );
    assert!(revolve.axis.unwrap().resolved.is_some());
}

#[test]
fn a_derived_axis_on_the_selected_construction_line_states_that_line_and_its_chord() {
    let part = part(FULL, &with_centreline(), vec![derived(about_y())]);
    let revolve = read(&part, "Revolve1");
    assert_eq!(axis_pick(&revolve), (Some(entity("axis")), None));
    assert!(part
        .note(SldprtLossCode::DesignRevolveAxisLineInferred)
        .is_none());
    assert!(part
        .note(SldprtLossCode::DesignRevolveAxisDerived)
        .is_none());
    let resolved = revolve
        .axis
        .unwrap()
        .resolved
        .expect("the chord is the axis");
    let origin = resolved.origin.get();
    let direction = *resolved.direction.as_raw();
    let at = |point: Vector3, other: Vector3| (point - other).norm() <= LINEAR_RESOLUTION_MM;
    let origin = Vector3::new(origin.x, origin.y, origin.z);
    let (start, end) = if at(origin, Vector3::new(0.0, -5.0, 0.0)) {
        (Vector3::new(0.0, -5.0, 0.0), Vector3::new(0.0, 25.0, 0.0))
    } else {
        assert!(
            at(origin, Vector3::new(0.0, 25.0, 0.0)),
            "the axis starts at an end of the marked centreline: {origin:?}"
        );
        (Vector3::new(0.0, 25.0, 0.0), Vector3::new(0.0, -5.0, 0.0))
    };
    let along = (end - start).unit().expect("the chord has a direction");
    assert!(
        at(direction, along),
        "the axis runs along the chord of the marked centreline: {direction:?}"
    );
}

#[test]
fn an_angle_without_angle_or_d1_binds_the_first_positive_angle_dimension() {
    let part = part(
        r#"<Dimension Name="D3">360deg</Dimension>"#,
        &with_centreline(),
        vec![about_y()],
    );
    let (timeline, entries, typed) = part.timeline();
    let feature = timeline_feature(&timeline, "Revolve1");
    let FeatureOperation::Revolve(revolve) = &feature.definition.operation else {
        panic!("typed: {:?}", feature.definition.operation);
    };
    let angle = entries.owned(&feature.id, "D3").unwrap().clone();
    assert_eq!(
        revolve.span,
        Some(Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(Limit::Amount(Dimension::Parameter(angle.clone()))),
        })
    );
    assert_eq!(
        typed.bound.get(&angle),
        Some(&ValueKind::Quantity(Quantity::ANGLE))
    );
}

#[test]
fn a_partial_turn_whose_record_stores_its_sense_is_typed_with_a_warning() {
    for (sense, reversed) in [(TurnSense::Stored, Some(true)), (TurnSense::Reversed, None)] {
        let turn = sensed(about([0.0, 0.0, 0.0], [0.0, -1.0, 0.0]), sense);
        let part = part(QUARTER, &with_centreline(), vec![turn]);
        let revolve = read(&part, "Revolve1");
        assert_eq!(axis_pick(&revolve), (Some(entity("axis")), reversed));
        let Some(Span::Between { start, end }) = &revolve.span else {
            panic!("a one-sided span: {:?}", revolve.span);
        };
        assert!(matches!(**start, Limit::AtOrigin));
        assert!(matches!(**end, Limit::Amount(Dimension::Parameter(_))));
        let note = part
            .note(SldprtLossCode::DesignRevolveSenseAssumed)
            .expect("the partial turn is named");
        assert_eq!(note.severity, Severity::Warning);
        assert!(
            note.message.contains(part.feature("Revolve1")) && note.message.contains("EV-25"),
            "{}",
            note.message
        );
    }
}

fn state_end_condition(part: &mut Part, condition: &str) {
    let record = part
        .native
        .feature_histories
        .iter_mut()
        .flat_map(|history| &mut history.features)
        .find(|record| record.name == "Revolve1")
        .unwrap();
    record.properties.insert(
        cadmpeg_core::nonblank_literal!("EndCondition"),
        condition.into(),
    );
}

#[test]
fn an_angle_of_zero_is_the_extent_of_the_revolve() {
    let part = part(
        r#"<Dimension Name="Angle">0deg</Dimension>"#,
        &with_centreline(),
        vec![about_y()],
    );
    let (revolve, unread) = part.revolve("Revolve1");
    assert!(matches!(revolve.span, Some(Span::Between { end, .. })
        if matches!(*end, Limit::Amount(Dimension::Parameter(_)))));
    assert!(!unread
        .iter()
        .any(|note| note.contains("the angle of a revolve")));
}

#[test]
fn a_second_angle_alone_turns_the_revolve_both_ways() {
    let part = part(
        r#"<Dimension Name="D1">90deg</Dimension><Dimension Name="D2">30deg</Dimension>"#,
        &with_centreline(),
        vec![sensed(about_y(), TurnSense::Stored)],
    );
    let (revolve, unread) = part.revolve("Revolve1");
    assert!(matches!(revolve.span, Some(Span::Between { start, end })
        if matches!(*start, Limit::Amount(Dimension::Parameter(_)))
            && matches!(*end, Limit::Amount(Dimension::Parameter(_)))));
    assert!(!unread.iter().any(|note| note.contains("second direction")));
    let objects = part.objects();
    let (_, _, typed) = typed_timeline_with_read(&part.ir, &part.native, None, objects, &part.read);
    let code = SldprtLossCode::DesignRevolveSecondAngleAssumed;
    assert!(noted(&typed.operations, code).is_some());
}

#[test]
fn a_side_of_zero_does_not_take_the_angle_of_the_other_side() {
    for (first, second) in [(0.0_f64, 30.0_f64), (30.0, 0.0)] {
        let dimensions = format!(
            r#"<Dimension Name="D1">{first}deg</Dimension><Dimension Name="D2">{second}deg</Dimension>"#
        );
        let part = part(
            &dimensions,
            &with_centreline(),
            vec![sensed(about_y(), TurnSense::Stored)],
        );
        let (revolve, unread) = part.revolve("Revolve1");
        let Some(Span::Between { start, end }) = revolve.span else {
            panic!("{:?}", revolve.span)
        };
        let named = |limit: &Limit<Angle>, name: &str| {
            let Limit::Amount(Dimension::Parameter(id)) = limit else {
                panic!("{limit:?}")
            };
            assert!(id.as_str().ends_with(name), "{id:?}");
        };
        named(&end, ":0");
        named(&start, ":1");
        assert!(!unread.iter().any(|note| note.contains("revolve")));
        assert!(part
            .note(SldprtLossCode::DesignRevolveSenseAssumed)
            .is_some());
    }
}

#[test]
fn a_two_sided_turn_keeps_a_first_side_whose_value_is_not_read() {
    let mut part = part(
        r#"<Dimension Name="D1">"turn" * 2</Dimension><Dimension Name="D2">30deg</Dimension>"#,
        &with_centreline(),
        vec![sensed(about_y(), TurnSense::Stored)],
    );
    state_end_condition(&mut part, "TwoSided");
    let (revolve, unread) = part.revolve("Revolve1");
    let Some(Span::Between { start, end }) = revolve.span else {
        panic!("{:?}", revolve.span)
    };
    let parameter = |limit: &Limit<Angle>| match limit {
        Limit::Amount(Dimension::Parameter(id)) => id.as_str().to_owned(),
        limit => panic!("{limit:?}"),
    };
    assert!(parameter(&end).ends_with(":0"));
    assert!(parameter(&start).ends_with(":1"));
    assert!(!unread
        .iter()
        .any(|note| note.contains("the angle of a revolve")));
    assert!(part
        .note(SldprtLossCode::DesignRevolveSenseAssumed)
        .is_some());
}

#[test]
fn a_symmetric_turn_states_its_whole_angle() {
    for turn in [about_y(), sensed(about_y(), TurnSense::Stored)] {
        let mut part = part(QUARTER, &with_centreline(), vec![turn]);
        state_end_condition(&mut part, "Symmetric");
        let (revolve, unread) = part.revolve("Revolve1");
        assert!(matches!(
            revolve.span,
            Some(Span::Symmetric {
                amount: Some(Dimension::Parameter(_)),
                measure: Some(SymmetricMeasure::Total),
                limit: None,
            })
        ));
        assert!(!unread.iter().any(|note| note.contains("revolve")));
        assert!(part
            .note(SldprtLossCode::DesignRevolveSenseAssumed)
            .is_none());
    }
}

#[test]
fn an_axis_outside_the_profile_plane_is_named_and_not_stated() {
    let resolution = cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;
    for (z, named) in [
        (0.0, false),
        (0.5 * resolution, false),
        (2.0 * resolution, true),
        (6.0, true),
    ] {
        let part = part(
            FULL,
            &with_centreline(),
            vec![about([6.0, 0.0, z], [0.0, 1.0, 0.0])],
        );
        let (revolve, unread) = part.revolve("Revolve1");
        let note = part.note(SldprtLossCode::FeatureRevolveAxisOffProfilePlane);
        assert_eq!(note.is_some(), named, "{z}");
        assert!(note.is_none_or(|note| note.message.contains(part.feature("Revolve1"))));
        assert_eq!(revolve.axis.unwrap().resolved.is_none(), named, "{z}");
        assert_eq!(!unread.is_empty(), named, "{z}");
    }
}

#[test]
fn an_inherited_partial_revolve_keeps_profile_axis_boolean_and_angle() {
    let part = part(
        QUARTER,
        &with_centreline(),
        vec![sensed(about_y(), TurnSense::Reversed)],
    );
    let base = part.objects();
    let mut inherited = objects(
        &part.native.feature_histories,
        &part.native.feature_input_lanes,
    );
    for id in base.revolutions.inputs.keys() {
        inherited
            .revolutions
            .inputs
            .insert(id.clone(), RevolutionInput::default());
    }
    inherited.inherit(&base);
    let (timeline, _, typed) =
        typed_timeline_with_read(&part.ir, &part.native, None, inherited, &part.read);
    let feature = timeline_feature(&timeline, "Revolve1");
    let FeatureOperation::Revolve(revolve) = &feature.definition.operation else {
        panic!("typed revolve");
    };
    assert!(matches!(revolve.profile.picks, Picks::Named(_)));
    let axis = revolve.axis.as_ref().unwrap().resolved.as_ref().unwrap();
    assert!((axis.direction.as_raw().y + 1.0).abs() < 1e-9);
    assert!(matches!(revolve.span, Some(Span::Between { .. })));
    assert_eq!(revolve.output.boolean, Some(Boolean::NewBody));
    assert!(noted(&typed.operations, SldprtLossCode::DesignOperandUnread).is_none());
}

/// The end condition `4` of a revolution's object turns the profile up to the
/// face that the end names. The feature then stores no angle.
#[test]
fn a_revolve_without_an_angle_ends_at_the_face_of_its_end() {
    use crate::carchive::reader::WalkedEntity;

    let face_unread = "the face at which a revolve ends";
    let turn = || sensed(about_y(), TurnSense::Stored);
    let side = || WalkedEntity::Face(vec![74, 5, 1, 0, 3]);
    let edge = WalkedEntity::Edge(vec![vec![74, 5, 1, 0, 3], vec![74, 5, 1, 0, 4]]);
    for (condition, face, turn, unread) in [
        (4, Some(side()), turn(), None),
        (4, Some(WalkedEntity::Datum(2)), turn(), None),
        // An axis is no end.
        (4, Some(WalkedEntity::Datum(5)), turn(), Some(face_unread)),
        (4, None, turn(), Some(face_unread)),
        (4, Some(edge), turn(), Some(face_unread)),
        (
            4,
            Some(side()),
            about_y(),
            Some("the sense of a partial turn"),
        ),
        (0, Some(side()), turn(), Some("the angle of a revolve")),
    ] {
        let part = part("", &rectangle(10.0), vec![turn]);
        let lane = &part.native.feature_input_lanes[0];
        let name = lane.names.iter().find(|name| name.value == "Revolve1");
        let at = usize::try_from(name.unwrap().offset).unwrap();
        let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
        walk_of(&mut exact, &lane.id).turn_ends = vec![(at, condition)];
        walk_of(&mut exact, &lane.id).turn_faces = vec![(at, face.clone())];
        let mut objects = part.objects();
        objects.witnessed.exact_profiles = &exact;
        let (timeline, _, typed) =
            typed_timeline_with_read(&part.ir, &part.native, None, objects, &part.read);
        let feature = timeline_feature(&timeline, "Revolve1");
        let FeatureOperation::Revolve(revolve) = &feature.definition.operation else {
            panic!("a revolve")
        };
        let end = match &revolve.span {
            Some(Span::Between { end, .. }) => Some(end.as_ref()),
            _ => None,
        };
        let plane = matches!(face, Some(WalkedEntity::Datum(_)));
        let fits = match (condition, unread) {
            (4, None) if plane => matches!(end, Some(Limit::ToPlane(_))),
            (4, None) => {
                let named = |target: &SetSelection| matches!(target.picks, Picks::Named(_));
                matches!(end, Some(Limit::ToGeometry { target, .. }) if named(target))
            }
            (4, Some(clause)) if clause == face_unread => {
                let unread = |target: &SetSelection| target.picks == Picks::Unread;
                matches!(end, Some(Limit::ToGeometry { target, .. }) if unread(target))
            }
            (4, Some(_)) => end.is_none(),
            _ => matches!(end, Some(Limit::Unread)),
        };
        assert!(fits, "{end:?}");
        let note = noted(&typed.operations, SldprtLossCode::DesignOperandUnread);
        let states = |clause| note.is_some_and(|note| note.message.contains(clause));
        assert_eq!(unread.map(states), unread.map(|_| true));
        assert!(unread == Some(face_unread) || !states(face_unread));
    }
}
