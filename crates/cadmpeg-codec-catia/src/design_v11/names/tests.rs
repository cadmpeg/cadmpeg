// SPDX-License-Identifier: Apache-2.0
//! Names over synthetic labels and naming reports (`catia.md` §7.7).

use cadmpeg_core::serde_erase::json::to_value;
use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_ir::design::container::{Container, OrderedKind};
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::PickTarget;
use cadmpeg_ir::pmi::PmiTarget;
use cadmpeg_test_support::EditableDecodeResult;
use serde_json::Value;

use super::*;
use crate::design_v11::tests::{decode, design_findings, entity, has_loss};
use crate::native::display::record_key;
use crate::native::CatiaNative;
use crate::test_support::test_container::{outer_container_catpart, tetrahedron_topology_catpart};
use crate::test_support::test_feature_tree::{named_part, NamedEntity, Property, Stored};
use crate::test_support::test_naming_report::{self as synthetic, MemberRow, ResultRow};
use crate::test_support::with_service_context;

const PAD: u8 = 20;
const DRAFT: u8 = 21;
const FILLET: u8 = 22;
const PATTERN: u8 = 23;
const PAD_SOLID: u8 = 24;
const DRAFT_SOLID: u8 = 25;
const FILLET_SOLID: u8 = 26;
const BODY_SOLID: u8 = 28;
const SKETCH: u8 = 8;
const LINE: u8 = 10;
const EDGE: u8 = 30;
const FIRST: u8 = 35;
const SECOND: u8 = 36;

fn label(entity_id: u8, text: &str, entities: &[u8]) -> NamedEntity {
    NamedEntity::new(entity_id, "ShortBrpLocation")
        .list("_SpecList", entities)
        .property("_Label", Property::Octets(text.as_bytes().to_vec()))
        .property("_SpecList", Property::NoFields)
}

fn part(first: NamedEntity, second: NamedEntity) -> Vec<NamedEntity> {
    vec![
        NamedEntity::new(PAD, "Pad").one("Profile", 9),
        NamedEntity::new(9, "Profile").list("ProfileList", &[SKETCH]),
        NamedEntity::new(SKETCH, "PRTSketch")
            .named("Sketch")
            .owned_by(9)
            .roster("_FtrList", &[6, LINE]),
        NamedEntity::new(6, "SolveManager"),
        NamedEntity::new(LINE, "2DLine")
            .property(
                "DataBloc",
                Property::Reals(vec![0.0, 0.0, 1.0, 0.0, 4.0, 1.0, -1.0]),
            )
            .property("ReportName", Property::Integers(vec![1, 0, 3])),
        NamedEntity::new(DRAFT, "Draft"),
        NamedEntity::new(FILLET, "EdgeFillet").list("RibbonList", &[27]),
        NamedEntity::new(27, "CstEdgeRibbon").list("ObjectList", &[EDGE]),
        NamedEntity::new(EDGE, "FeatureREDGE").one("Label", 31),
        NamedEntity::new(31, "BrpIRedge")
            .one("_LeftSupport", 32)
            .one("_RightSupport", 33),
        NamedEntity::new(32, "BrpRsur").one("_Support", FIRST),
        NamedEntity::new(33, "BrpRsur").one("_Support", SECOND),
        first,
        second,
        NamedEntity::new(PATTERN, "RectPattern").one("Line1", 4),
        NamedEntity::new(PAD_SOLID, "Solid").owned_by(PAD),
        NamedEntity::new(DRAFT_SOLID, "Solid").owned_by(DRAFT),
        NamedEntity::new(FILLET_SOLID, "Solid").owned_by(FILLET),
        NamedEntity::new(BODY_SOLID, "Solid").owned_by(3),
    ]
}

const SIDE: &str = "2(E,0(E,3))";

fn side(entity_id: u8) -> NamedEntity {
    label(entity_id, SIDE, &[PAD_SOLID, SKETCH])
}

fn end(entity_id: u8) -> NamedEntity {
    label(entity_id, "2(E,2)", &[PAD_SOLID])
}

fn result(id: u32, entity: u8, members: &[u32], sources: &[u32]) -> ResultRow {
    ResultRow {
        id,
        entity: u32::from(entity),
        members: members.to_vec(),
        sources: sources.to_vec(),
        tags: Vec::new(),
    }
}

fn member(id: u32, result: u32, key: &'static str, sources: &[u32], tags: &[u32]) -> MemberRow {
    MemberRow {
        id,
        result,
        key,
        sources: sources.to_vec(),
        tags: tags.to_vec(),
    }
}

fn drafted() -> Vec<u8> {
    drafted_beside("3", None)
}

fn drafted_beside(key: &'static str, other: Option<&'static str>) -> Vec<u8> {
    let mut sketch = vec![11];
    let mut pad = vec![12, 13];
    let mut members = vec![
        member(11, 1, key, &[], &[]),
        member(12, 2, "0", &[11], &[1]),
        member(13, 2, "2", &[], &[2]),
        member(14, 3, "", &[12], &[3]),
        member(15, 4, "", &[13, 14], &[4]),
    ];
    if let Some(other) = other {
        sketch.push(16);
        pad.push(17);
        members.push(member(16, 1, other, &[], &[]));
        members.push(member(17, 2, "0", &[16], &[5]));
    }
    synthetic::report(
        12,
        &[
            result(1, SKETCH, &sketch, &[]),
            result(2, PAD_SOLID, &pad, &[1]),
            result(3, DRAFT_SOLID, &[13, 14], &[2]),
            result(4, FILLET_SOLID, &[13, 14, 15], &[3]),
        ],
        &members,
    )
}

fn decoded(records: Vec<NamedEntity>, report: Option<Vec<u8>>) -> EditableDecodeResult {
    let mut stream = named_part(&[PAD, DRAFT, FILLET, PATTERN], records);
    if let Some(report) = report {
        stream.extend(synthetic::segment(&report));
    }
    let result = decode(
        outer_container_catpart(&stream).0,
        &DecodeOptions::default(),
    );
    assert_eq!(design_findings(&result), Vec::<String>::new());
    result
}

fn feature(ir: &CadIr, of: u8) -> FeatureId {
    ir.design
        .features
        .iter()
        .find(|feature| entity(feature.id.as_str()) == u32::from(of))
        .expect("a stated feature")
        .id
        .clone()
}

fn picked(ir: &CadIr) -> (Value, Value) {
    let fillet = ir
        .design
        .features
        .iter()
        .find(|it| entity(it.id.as_str()) == u32::from(FILLET))
        .expect("the fillet");
    let edges =
        to_value(&fillet.definition.operation).unwrap()["value"]["sets"][0]["edges"].clone();
    let picks = edges["picks"]["value"].as_array().expect("named picks");
    assert_eq!(picks.len(), 1);
    assert!(picks[0]["native"].is_object());
    (edges["at"].clone(), picks[0]["target"].clone())
}

fn side_name(ir: &CadIr) -> TopoName {
    let [line] = ir.design.sketch_entities.as_slice() else {
        panic!("one sketch entity");
    };
    generated(
        NameKind::Face,
        &feature(ir, PAD),
        Some(GenerationRole::Side),
        Some(Generator::SketchEntity(line.id.clone())),
    )
}

fn edge_of(first: TopoName, second: TopoName) -> Value {
    let name = TopoName::Bounded {
        faces: BTreeSet::from([first, second]),
        ends: BTreeSet::new(),
        index: None,
    };
    to_value(PickTarget::Entity(name)).unwrap()
}

#[test]
fn a_sketch_reads_the_state_that_its_user_reads() {
    const HOLE: u8 = 50;
    const SUPPORTED: u8 = 51;
    const HOLE_SOLID: u8 = 57;
    let mut records = part(side(FIRST), end(SECOND));
    records.extend([
        NamedEntity::new(HOLE, "Hole").one("Sketch", SUPPORTED),
        NamedEntity::new(SUPPORTED, "PRTSketch")
            .named("Sketch")
            .one("AbsoluteAxis", 53),
        NamedEntity::new(53, "SketchSupport").list("SupportElts", &[54]),
        NamedEntity::new(54, "FeatureFSUR").one("Label", 55),
        NamedEntity::new(55, "BrpRsur").one("_Support", SECOND),
        NamedEntity::new(HOLE_SOLID, "Solid").owned_by(HOLE),
    ]);
    let report = synthetic::report(
        12,
        &[
            result(1, PAD_SOLID, &[11], &[]),
            result(2, HOLE_SOLID, &[12], &[1]),
            result(3, DRAFT_SOLID, &[13], &[2]),
        ],
        &[
            member(11, 1, "2", &[], &[]),
            member(12, 2, "", &[11], &[]),
            member(13, 3, "", &[12], &[]),
        ],
    );
    let mut stream = named_part(&[PAD, HOLE, SUPPORTED, DRAFT], records);
    stream.extend(synthetic::segment(&report));
    let decoded = decode(
        outer_container_catpart(&stream).0,
        &DecodeOptions::default(),
    );
    let ir = decoded.ir();
    let sketch = ir
        .design
        .sketches
        .iter()
        .find(|sketch| entity(sketch.owner.as_str()) == u32::from(SUPPORTED))
        .expect("the sketch of the hole");
    let plane = to_value(&sketch.plane).unwrap();
    let end = generated(
        NameKind::Face,
        &feature(ir, PAD),
        Some(GenerationRole::End),
        None,
    );
    assert_eq!(
        *target(&plane["inputs"][0]["reference"]["value"]),
        to_value(PickTarget::Entity(end)).unwrap()
    );
}

/// A report before version 12 does not tell the state that a body feature
/// reads.
#[test]
fn a_report_without_sources_has_no_entering_state() {
    let stream = named_part(
        &[PAD, DRAFT, FILLET, PATTERN],
        part(side(FIRST), end(SECOND)),
    );
    let native = CatiaNative::decode(&stream);
    let records = NamedRecords::new(&stream, &native);
    for (version, state) in [
        (11, State::Unread),
        (12, State::Entering(u32::from(FILLET))),
    ] {
        let rows = [
            result(1, PAD_SOLID, &[], &[]),
            result(2, FILLET_SOLID, &[], &[1]),
        ];
        let data = synthetic::segment(&synthetic::report(version, &rows, &[]));
        let segments =
            crate::container::finjpl_segments(&crate::container::BodyExtent::whole(&data));
        let reports = crate::naming_report::read(&data, &segments);
        assert_eq!(reports.read.len(), 1);
        with_service_context(|ctx| {
            let names = Names::new(
                ctx,
                &records,
                native.object_graphs[0].id.as_str(),
                &reports,
                &BTreeMap::new(),
                &HashMap::new(),
                Stated {
                    bodies: vec![vec![u32::from(PAD), u32::from(DRAFT), u32::from(FILLET)]],
                    ..stated()
                },
            );
            assert!(names.state(u32::from(DRAFT)) == state);
            assert!(names.state(u32::from(FILLET)) == state);
            assert!(names.state(u32::from(PATTERN)) == State::Current);
        });
    }
}

#[test]
fn a_fillet_picks_an_edge_by_its_faces_in_the_entering_state() {
    for report in [None, Some(drafted())] {
        let drafts = report.is_some();
        let result = decoded(part(side(FIRST), end(SECOND)), report);
        let ir = result.ir();
        let mut side = side_name(ir);
        if drafts {
            side = TopoName::Modified {
                feature: feature(ir, DRAFT),
                from: Box::new(side),
            };
        }
        let end = generated(
            NameKind::Face,
            &feature(ir, PAD),
            Some(GenerationRole::End),
            None,
        );
        let (at, target) = picked(ir);
        assert_eq!(at["kind"], "input");
        assert_eq!(target, edge_of(side, end));
        for code in [
            CatiaLossCode::DesignNamesUnstated,
            CatiaLossCode::DesignPickLimitsUnread,
        ] {
            assert!(!has_loss(&result, code, ""));
        }
    }
}

#[test]
fn a_label_of_two_changed_faces_has_no_change() {
    let report = synthetic::report(
        12,
        &[
            result(1, SKETCH, &[11], &[]),
            result(2, PAD_SOLID, &[12, 13], &[1]),
            result(3, DRAFT_SOLID, &[12, 13, 14], &[2]),
            result(4, FILLET_SOLID, &[], &[3]),
        ],
        &[
            member(11, 1, "3", &[], &[]),
            member(12, 2, "0", &[11], &[]),
            member(13, 2, "2", &[], &[]),
            member(14, 3, "", &[12], &[]),
        ],
    );
    let result = decoded(part(side(FIRST), end(SECOND)), Some(report));
    let ir = result.ir();
    let end = generated(
        NameKind::Face,
        &feature(ir, PAD),
        Some(GenerationRole::End),
        None,
    );
    assert_eq!(picked(ir).1, edge_of(side_name(ir), end));
}

#[test]
fn a_label_with_an_unknown_sketch_element_can_be_ambiguous() {
    for other in [None, Some("5")] {
        let first = label(FIRST, "2(E,0(E,4))", &[PAD_SOLID, SKETCH]);
        let report = drafted_beside("4", other);
        let result = decoded(part(first, end(SECOND)), Some(report));
        let ir = result.ir();
        let face = |role| generated(NameKind::Face, &feature(ir, PAD), Some(role), None);
        let mut side = face(GenerationRole::Side);
        if other.is_none() {
            side = TopoName::Modified {
                feature: feature(ir, DRAFT),
                from: Box::new(side),
            };
        }
        assert_eq!(picked(ir).1, edge_of(side, face(GenerationRole::End)));
        assert!(has_loss(
            &result,
            CatiaLossCode::DesignNameFormAssumed,
            "1 face(s) or selection(s)"
        ));
    }
}

#[test]
fn a_limited_edge_is_picked_without_its_limits() {
    let mut records = part(side(FIRST), end(SECOND));
    for record in &mut records {
        if record.entity_id == 31 {
            *record = record.clone().list("_BeginLimits", &[SECOND]);
        }
    }
    let result = decoded(records, None);
    assert_eq!(picked(result.ir()).1["kind"], "entity");
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignPickLimitsUnread,
        "1 selection(s)"
    ));
}

#[test]
fn a_label_without_a_reading_stays_a_native_pick() {
    for (first, second) in [
        (label(FIRST, "2(T,2)", &[PAD_SOLID]), end(SECOND)),
        (label(FIRST, "2(T,3(E))", &[PAD_SOLID]), end(SECOND)),
        (label(FIRST, "2(E,*6)", &[PAD_SOLID]), end(SECOND)),
        (label(FIRST, "2(E,2)", &[PAD_SOLID, SKETCH]), end(SECOND)),
        (label(FIRST, "2(E,2)", &[4]), end(SECOND)),
        (label(FIRST, "2(E,2)", &[BODY_SOLID]), end(SECOND)),
        (end(FIRST), end(SECOND)),
        (label(FIRST, "2(E,1)", &[PATTERN]), end(SECOND)),
    ] {
        let result = decoded(part(first, second), None);
        assert_eq!(picked(result.ir()).1["kind"], "native");
        assert!(has_loss(
            &result,
            CatiaLossCode::DesignNamesUnstated,
            "1 face(s) or selection(s)"
        ));
    }
}

#[test]
fn a_reference_adds_a_closed_node() {
    let nodes = parse("2(E,0(E(E,3))(S(E,1-2)#3)#2)").expect("a label");
    let kinds = nodes.iter().map(|node| node.kind).collect::<Vec<_>>();
    let (entity, merged) = (Kind::Entity, Kind::Merged);
    assert_eq!(kinds, [entity, entity, entity, merged, entity]);
    let keys = nodes
        .iter()
        .map(|node| node.key.as_ref())
        .collect::<Vec<_>>();
    assert_eq!(keys, ["0", "", "3", "", "1-2"]);
    let children = nodes
        .iter()
        .map(|node| node.children.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        children,
        [vec![1, 3, 1], vec![2], vec![], vec![4, 2], vec![]]
    );
    assert_eq!(closing_order(&nodes), [2, 1, 4, 3, 0]);
}

#[test]
fn a_label_of_another_form_has_no_nodes() {
    for text in [
        "",
        "1(E)",
        "2",
        "2(E",
        "2(E))",
        "2(E)(E)",
        "2(E#1)",
        "2(E#2(E))",
        "2(E#0(E))",
        "2(X,1)",
        "2(S,1)",
        "2(E1)",
    ] {
        assert_eq!(parse(text), None, "{text}");
    }
    let nested = |depth: usize| format!("2{}{}", "(E".repeat(depth), ")".repeat(depth));
    assert!(parse(&nested(MAX_NAME_DEPTH)).is_some());
    assert_eq!(parse(&nested(MAX_NAME_DEPTH + 1)), None);
}

fn named_as(records: Vec<NamedEntity>, spec: NamedEntity, kind: NameKind) -> Option<TopoName> {
    Some(read_as(records, spec, kind)?.0)
}

fn read_as(
    records: Vec<NamedEntity>,
    spec: NamedEntity,
    kind: NameKind,
) -> Option<(TopoName, bool)> {
    let mut all = records;
    let entity_id = u32::from(spec.entity_id);
    all.push(spec);
    let stream = named_part(&[PAD, DRAFT, FILLET, PATTERN], all);
    let native = CatiaNative::decode(&stream);
    let records = NamedRecords::new(&stream, &native);
    let graph = native.object_graphs[0].id.as_str();
    let mut stated = stated();
    for of in [BODY_SOLID, SWEEP] {
        stated.features.insert(u32::from(of), id(of));
    }
    let cell = with_service_context(|ctx| {
        let reports = NamingReports::default();
        let names = Names::new(
            ctx,
            &records,
            graph,
            &reports,
            &BTreeMap::new(),
            &HashMap::new(),
            stated,
        );
        names
            .location(records.record(graph, entity_id).expect("a label"), kind)
            .expect("the service profile admits the name")
    });
    match cell?.as_ref() {
        Cell::Entity(entity) => Some((entity.name.clone(), entity.assumed)),
        _ => None,
    }
}

fn named(records: Vec<NamedEntity>, spec: NamedEntity) -> Option<TopoName> {
    named_as(records, spec, NameKind::Face)
}

fn id(of: u8) -> FeatureId {
    FeatureId::mint(format!("catia:outer:feature#{of}")).expect("a feature identity")
}

fn stated() -> Stated {
    let features = [PAD, DRAFT, FILLET, PATTERN]
        .into_iter()
        .map(|of| (u32::from(of), id(of)))
        .collect();
    Stated {
        features,
        ..Stated::default()
    }
}

fn cap(key: &str) -> TopoName {
    let role = match key {
        "1" => GenerationRole::Start,
        "2" => GenerationRole::End,
        _ => GenerationRole::Other(
            CodecName::new(&cadmpeg_ir::codec_id!("catia"), &format!("key:{key}")).unwrap(),
        ),
    };
    generated(NameKind::Face, &id(PAD), Some(role), None)
}

#[test]
fn a_node_of_several_faces_is_a_blend_or_a_merged_face() {
    let base = || part(side(FIRST), end(SECOND));
    let two = "2(E(E,1)(E,2))";
    let blend = named(base(), label(40, two, &[FILLET_SOLID, PAD, PAD]));
    assert_eq!(
        blend,
        Some(TopoName::Blend {
            feature: id(FILLET),
            between: vec![cap("1"), cap("2")],
            index: None,
        })
    );
    let from = BTreeSet::from([cap("1"), cap("2")]);
    let union = named(base(), label(40, two, &[DRAFT, PAD, PAD]));
    assert_eq!(
        union,
        Some(TopoName::Merged {
            feature: Some(id(DRAFT)),
            from: from.clone(),
        })
    );
    let anonymous = named(base(), label(40, "2(S(E,1)(E,2))", &[PAD, PAD]));
    assert_eq!(
        anonymous,
        Some(TopoName::Merged {
            feature: None,
            from,
        })
    );
    assert_eq!(named(base(), label(40, "2(E,7)", &[PAD])), Some(cap("7")));
}

#[test]
fn a_pattern_key_is_the_step_of_each_direction() {
    let pattern = |record: NamedEntity, key: &str| {
        let mut records = part(side(FIRST), end(SECOND));
        records.retain(|record| record.entity_id != PATTERN);
        records.push(record);
        records.push(NamedEntity::new(41, "Integer").stores(Stored::Integer(1)));
        records.push(NamedEntity::new(42, "Integer").stores(Stored::Integer(2)));
        let text = format!("2(E,{key}(E,2))");
        match named(records, label(40, &text, &[PATTERN, PAD]))? {
            TopoName::Instance { instance, of, .. } => {
                assert_eq!(*of, cap("2"));
                Some(instance.0)
            }
            other => panic!("{other:?}"),
        }
    };
    let rows = || NamedEntity::new(PATTERN, "RectPattern").one("Line1", 4);
    assert_eq!(pattern(rows(), "2-0"), Some(vec![2]));
    assert_eq!(pattern(rows(), "2-1"), None);
    assert_eq!(pattern(rows(), "0-0"), None);
    assert_eq!(pattern(rows().one("Line2", 4), "2-1"), Some(vec![2, 1]));
    assert_eq!(pattern(rows().one("i", 41), "2-0"), Some(vec![2]));
    assert_eq!(pattern(rows().one("i", 42), "2-0"), None);
    let turn = NamedEntity::new(PATTERN, "CircPattern").one("Direction", 4);
    assert_eq!(pattern(turn, "1-3"), Some(vec![3, 1]));
    let points = NamedEntity::new(PATTERN, "UserPattern");
    assert_eq!(pattern(points, "2-0"), None);
}

#[test]
fn the_names_of_a_report_have_a_common_bound() {
    let stream = named_part(
        &[PAD, DRAFT, FILLET, PATTERN],
        part(side(FIRST), end(SECOND)),
    );
    let native = CatiaNative::decode(&stream);
    let records = NamedRecords::new(&stream, &native);
    let data = synthetic::segment(&drafted());
    let segments = crate::container::finjpl_segments(&crate::container::BodyExtent::whole(&data));
    let reports = crate::naming_report::read(&data, &segments);
    with_service_context(|ctx| {
        let whole_room = NAME_NODE_FLOOR + 5 * MAX_NAME_NODES_PER_MEMBER;
        for (room, blend) in [(whole_room, true), (8, true), (7, false)] {
            let mut names = Names::new(
                ctx,
                &records,
                native.object_graphs[0].id.as_str(),
                &reports,
                &BTreeMap::new(),
                &HashMap::new(),
                stated(),
            );
            assert_eq!(names.room, whole_room);
            names.room = room;
            names.member(15).expect("the service profile admits it");
            assert_eq!(names.named_member(15).is_some(), blend);
            assert!(names.named_member(14).is_some());
            assert!(names.named_member(13).is_some());
        }
    });
}

#[test]
fn the_names_of_a_label_have_a_common_bound() {
    let mut all = part(side(FIRST), end(SECOND));
    all.push(label(40, "2(S(E,1)(E,2))", &[PAD, PAD]));
    let stream = named_part(&[PAD, DRAFT, FILLET, PATTERN], all);
    let native = CatiaNative::decode(&stream);
    let records = NamedRecords::new(&stream, &native);
    let graph = native.object_graphs[0].id.as_str();
    with_service_context(|ctx| {
        let reports = NamingReports::default();
        let names = Names::new(
            ctx,
            &records,
            graph,
            &reports,
            &BTreeMap::new(),
            &HashMap::new(),
            stated(),
        );
        let label = records.record(graph, 40).expect("the label");
        for (mut room, left) in [(6, Some(1)), (5, Some(0)), (4, None)] {
            let cell = names.evaluated(label, NameKind::Face, &mut room);
            assert_eq!(cell.map(|_| room), left);
        }
    });
    let nodes = |count: usize| format!("2(E{})", "(E)".repeat(count - 1));
    assert!(parse(&nodes(MAX_NAME_NODES)).is_some());
    assert_eq!(parse(&nodes(MAX_NAME_NODES + 1)), None);
}

#[test]
fn a_report_that_names_no_face_is_charged() {
    let mut open = drafted();
    open.pop();
    for (reports, count) in [(vec![open], 1), (vec![drafted(), drafted()], 2)] {
        let mut stream = named_part(
            &[PAD, DRAFT, FILLET, PATTERN],
            part(side(FIRST), end(SECOND)),
        );
        for report in &reports {
            stream.extend(synthetic::segment(report));
        }
        let result = decode(
            outer_container_catpart(&stream).0,
            &DecodeOptions::default(),
        );
        assert!(has_loss(
            &result,
            CatiaLossCode::DesignNamesUnstated,
            &format!("{count} naming report(s)")
        ));
        let end = generated(
            NameKind::Face,
            &feature(result.ir(), PAD),
            Some(GenerationRole::End),
            None,
        );
        assert_eq!(picked(result.ir()).1, edge_of(side_name(result.ir()), end));
    }
}

#[test]
fn an_edge_of_a_feature_has_its_number() {
    let records = || {
        let mut records = part(side(FIRST), end(SECOND));
        records.retain(|record| record.entity_id != DRAFT);
        records.push(NamedEntity::new(DRAFT, "GSMTranslate"));
        records
    };
    let role = |key: &str| numbered_role(key);
    for kind in [NameKind::Edge, NameKind::Vertex] {
        let edge = generated(kind, &id(PAD), role("4"), None);
        assert_eq!(
            named_as(records(), label(40, "2(E,4)", &[PAD]), kind),
            Some(edge.clone())
        );
        assert_eq!(
            named_as(records(), label(40, "2(E(E,4))", &[DRAFT, PAD]), kind),
            Some(TopoName::Modified {
                feature: id(DRAFT),
                from: Box::new(edge.clone()),
            })
        );
        let copy = named_as(records(), label(40, "2(E,1-0(E,4))", &[PATTERN, PAD]), kind);
        assert_eq!(
            copy,
            Some(TopoName::Instance {
                feature: id(PATTERN),
                instance: InstanceIndex(vec![1]),
                of: Box::new(edge),
            })
        );
        for (text, of) in [("2(E(E,4))", vec![FILLET, PAD]), ("2(E,*4)", vec![PAD])] {
            assert_eq!(
                named_as(records(), label(40, text, &of), kind),
                None,
                "{text}"
            );
        }
    }
}

const SWEEP: u8 = 41;

fn swept() -> Vec<NamedEntity> {
    let mut records = part(side(FIRST), end(SECOND));
    records.extend([
        NamedEntity::new(SWEEP, "GSMSweep"),
        NamedEntity::new(42, "GSMPositionTransfo"),
        NamedEntity::new(43, "FeatureREDGE"),
    ]);
    records
}

#[test]
fn a_node_of_a_generating_feature_keeps_its_generator() {
    let of = |name: TopoName| Some(Generator::Entity(Box::new(name)));
    for (text, entities, name) in [
        (
            "2(E(E,1)(E(E,2)))",
            vec![SWEEP, PAD, 42, PAD],
            generated(NameKind::Face, &id(SWEEP), None, of(cap("2"))),
        ),
        (
            "2(E,3(E,1)(E,2))",
            vec![SWEEP, PAD, PAD],
            generated(NameKind::Face, &id(SWEEP), numbered_role("3"), None),
        ),
    ] {
        let read = read_as(swept(), label(40, text, &entities), NameKind::Face);
        assert_eq!(read, Some((name, true)), "{text}");
    }
    let edge = |key| generated(NameKind::Edge, &id(PAD), numbered_role(key), None);
    assert_eq!(
        read_as(
            swept(),
            label(40, "2(E,2(E,4))", &[PAD, PAD]),
            NameKind::Edge
        ),
        Some((
            generated(NameKind::Edge, &id(PAD), numbered_role("2"), of(edge("4"))),
            true
        ))
    );
    assert_eq!(
        named(swept(), label(40, "2(E,3(E,1)(E,2))", &[DRAFT, PAD, PAD])),
        None
    );
}

#[test]
fn a_selection_node_stands_for_its_element() {
    let one = label(40, "2(E(E,1))", &[43, PAD]);
    assert_eq!(
        read_as(swept(), one, NameKind::Edge),
        Some((
            generated(NameKind::Edge, &id(PAD), numbered_role("1"), None),
            false
        ))
    );
    let two = label(40, "2(E(E,1)(E,2))", &[43, PAD, PAD]);
    assert_eq!(
        read_as(swept(), two, NameKind::Edge),
        Some((between(BTreeSet::from([cap("1"), cap("2")])), true))
    );
}

#[test]
fn a_keyed_face_of_a_body_is_an_entity_of_its_solid() {
    for (key, index) in [("*1F", 31), ("12", 12)] {
        for entity in [3, BODY_SOLID] {
            let text = format!("2(E,{key})");
            assert_eq!(
                read_as(swept(), label(40, &text, &[entity]), NameKind::Face),
                Some((stored(NameKind::Face, &id(BODY_SOLID), index), false)),
                "{text}"
            );
        }
    }
    assert_eq!(
        read_as(swept(), label(40, "2(E(E,1))", &[3, PAD]), NameKind::Face),
        Some((
            TopoName::Modified {
                feature: id(BODY_SOLID),
                from: Box::new(cap("1")),
            },
            true
        ))
    );
    assert_eq!(named(swept(), label(40, "2(E,1-2)", &[3])), None);
}

#[test]
fn a_record_tree_has_the_nodes_of_a_label() {
    use crate::naming_report::ReportKey;
    let node = |entity, key: &str, children: &[u32]| LocationNode {
        entity,
        key: match key {
            "" => ReportKey::None,
            key => ReportKey::Text(key.to_owned()),
        },
        children: children.to_vec(),
    };
    let read = |id| match id {
        1 => Some(node(Some(20), "0", &[2, 3])),
        2 => Some(node(Some(8), "3", &[])),
        3 => Some(node(None, "", &[4])),
        4 => Some(node(Some(21), "1-2", &[])),
        5 => Some(node(Some(21), "", &[5])),
        6 => Some(node(None, "7", &[])),
        _ => None,
    };
    let parts = |nodes: &[Node<'_>]| {
        nodes
            .iter()
            .map(|node| {
                let key = node.key.clone().into_owned();
                (node.kind, key, node.children.clone(), node.closed)
            })
            .collect::<Vec<_>>()
    };
    let (nodes, entities) = opened(1, read).expect("a tree");
    let text = parse("2(E,0(E,3)(S(E,1-2)))").expect("a label");
    assert_eq!(parts(&nodes), parts(&text));
    assert_eq!(entities, [Some(20), Some(8), None, Some(21)]);
    for root in [5, 6, 7] {
        assert!(opened(root, read).is_none(), "{root}");
    }
}

fn target(value: &Value) -> &Value {
    &value["picks"]["value"][0]["target"]
}

#[test]
fn each_selected_operand_has_its_name() {
    const SECOND_SKETCH: u8 = 50;
    const SHAFT: u8 = 51;
    const PLANE: u8 = 52;
    const SYSTEM: u8 = 53;
    let mut records = part(side(FIRST), end(SECOND));
    records.extend([
        NamedEntity::new(SYSTEM, "AxisSystem"),
        NamedEntity::new(SECOND_SKETCH, "PRTSketch")
            .named("Sketch")
            .one("AbsoluteAxis", 60),
        NamedEntity::new(60, "SketchSupport").list("SupportElts", &[61]),
        NamedEntity::new(61, "FeatureFSUR").one("Label", 62),
        NamedEntity::new(62, "BrpRsur").one("_Support", SECOND),
        NamedEntity::new(SHAFT, "Shaft").one("Axis", 63),
        NamedEntity::new(63, "Axis1").one("Direction", 64),
        NamedEntity::new(64, "FeatureREDGE").one("Label", 65),
        NamedEntity::new(65, "BrpIRedge").list("_Supports", &[66, 67]),
        NamedEntity::new(66, "BrpRsur").one("_Support", 68),
        NamedEntity::new(67, "BrpRsur").one("_Support", 69),
        label(68, "2(E,1)", &[SYSTEM]),
        label(69, "2(E,2)", &[SYSTEM]),
        NamedEntity::new(PLANE, "GSMPlane").one("TypeObject", 70),
        NamedEntity::new(70, "GSMPlaneOffset")
            .one("RefPlane", 61)
            .one("Distance", 71),
        NamedEntity::new(71, "LENGTH").stores(Stored::Real(3.0)),
    ]);
    let stream = named_part(
        &[
            PAD,
            SYSTEM,
            SECOND_SKETCH,
            SHAFT,
            PLANE,
            DRAFT,
            FILLET,
            PATTERN,
        ],
        records,
    );
    let result = decode(
        outer_container_catpart(&stream).0,
        &DecodeOptions::default(),
    );
    assert_eq!(design_findings(&result), Vec::<String>::new());
    let ir = result.ir();
    let end = generated(
        NameKind::Face,
        &feature(ir, PAD),
        Some(GenerationRole::End),
        None,
    );
    let end = to_value(PickTarget::Entity(end)).unwrap();
    let sketch = ir
        .design
        .sketches
        .iter()
        .find(|sketch| entity(sketch.owner.as_str()) == u32::from(SECOND_SKETCH))
        .expect("the second sketch");
    let plane = to_value(&sketch.plane).unwrap();
    let reference = |construction: &Value| construction["inputs"][0]["reference"]["value"].clone();
    assert_eq!(*target(&reference(&plane)), end);
    let operation = |of: u8| {
        let id = feature(ir, of);
        let feature = ir.design.features.iter().find(|it| it.id == id).unwrap();
        to_value(&feature.definition.operation).unwrap()["value"].clone()
    };
    let datum = operation(PLANE);
    assert_eq!(*target(&reference(&datum["element"]["value"])), end);
    let axis = reference(&operation(SHAFT)["axis"]);
    assert_eq!(
        *target(&axis),
        to_value(PickTarget::Datum {
            feature: feature(ir, SYSTEM),
            part: Some(cadmpeg_ir::design::selection::DatumPart::Principal(
                PrincipalEntity::YAxis
            )),
        })
        .unwrap()
    );
}

/// A tetrahedron whose faces have the tags `0x21..=0x24`, and its faces with
/// their surfaces.
fn tagged_tetrahedron() -> (CadIr, Vec<(FaceId, cadmpeg_ir::ids::SurfaceId)>) {
    let mut ir = decode(tetrahedron_topology_catpart(), &DecodeOptions::default())
        .ir()
        .clone();
    let faces = ir
        .geometry
        .faces
        .iter()
        .map(|face| (face.id.clone(), face.surface.clone()))
        .collect::<Vec<_>>();
    for surface in &mut ir.geometry.surfaces {
        let at = faces.iter().position(|(_, id)| *id == surface.id);
        let at = u32::try_from(at.expect("a face")).unwrap();
        let kind = if at == 0 { "face" } else { "carrier" };
        surface.source_object = Some(crate::assemble::cgm_source(kind, 0x21 + at).unwrap());
    }
    (ir, faces)
}

#[test]
fn a_current_face_has_the_name_of_the_last_solid() {
    let mut entities = part(side(FIRST), end(SECOND));
    let selected = |at: u8, text: &str, of: u8| {
        [
            NamedEntity::new(at, "FeatureRSUR").one("Label", at + 1),
            NamedEntity::new(at + 1, "BrpRsur").one("_Support", at + 2),
            label(at + 2, text, &[of]),
        ]
    };
    entities.extend(selected(40, "2(E,2)", PAD_SOLID));
    entities.extend(selected(43, "2(E,*1F)", 3));
    entities.extend(selected(46, "2(E,*31)", 3));
    let stream = named_part(&[PAD, DRAFT, FILLET, PATTERN], entities);
    let native = CatiaNative::decode(&stream);
    let records = NamedRecords::new(&stream, &native);
    let rows = synthetic::report(
        12,
        &[
            result(1, PAD_SOLID, &[11], &[]),
            result(2, DRAFT_SOLID, &[12, 13], &[1]),
            result(3, BODY_SOLID, &[14, 15], &[]),
        ],
        &[
            member(14, 3, "*1F", &[], &[0x23]),
            member(15, 3, "", &[11], &[0x24]),
            member(11, 1, "2", &[], &[0x21]),
            member(12, 2, "", &[11], &[0x21]),
            member(13, 2, "*6", &[], &[0x22]),
        ],
    );
    let data = synthetic::segment(&rows);
    let segments = crate::container::finjpl_segments(&crate::container::BodyExtent::whole(&data));
    let reports = crate::naming_report::read(&data, &segments);
    let (ir, faces) = tagged_tetrahedron();
    let mut losses = Vec::new();
    let (table, selected) = with_service_context(|ctx| {
        let mut names = Names::new(
            ctx,
            &records,
            native.object_graphs[0].id.as_str(),
            &reports,
            &BTreeMap::new(),
            &HashMap::new(),
            stated(),
        );
        names.place(&ir.geometry);
        let selected = names
            .selections(&ir.geometry)
            .expect("the service profile admits the selections");
        let table = names
            .current()
            .expect("the service profile admits the names");
        names.push_to(&mut losses);
        (table, selected)
    });
    let face = |index: usize| vec![faces[index].0.clone()];
    let key = |id| record_key(native.object_graphs[0].byte_offset, id);
    assert_eq!(
        selected.faces,
        BTreeMap::from([
            // The draft and the body both change the face and keep its name.
            (key(40), [face(0), face(3)].concat()),
            (key(43), face(2)),
        ])
    );
    let entry = |face: usize| table.entries().get(&EntityRef::Face(faces[face].0.clone()));
    let first = entry(0).expect("a named face");
    assert_eq!(
        first.name,
        Some(TopoName::Modified {
            feature: id(DRAFT),
            from: Box::new(cap("2")),
        })
    );
    let native = |entry: &NameEntry| entry.native.as_ref().map(|name| name.value.clone());
    assert_eq!(native(first), Some(NativeNameValue::Integers(vec![0x21])));
    let second = entry(1).expect("a face with a native name");
    assert_eq!(second.name, None);
    assert_eq!(native(second), Some(NativeNameValue::Integers(vec![0x22])));
    let imported = entry(2).expect("a face that no feature makes");
    assert_eq!(imported.name, None);
    assert_eq!(
        native(imported),
        Some(NativeNameValue::Integers(vec![0x23]))
    );
    let united = entry(3).expect("a face that a body takes from a feature");
    assert_eq!(united.name, None);
    assert_eq!(native(united), Some(NativeNameValue::Integers(vec![0x24])));
    assert!(losses[0].message.starts_with("2 face(s)"));
    for face in [1, 3] {
        assert!(losses[0].message.contains(faces[face].0.as_str()));
    }

    let mut part = decoded(part(side(FIRST), end(SECOND)), None).ir().clone();
    part.geometry = ir.geometry;
    let table = |feature: FeatureId| {
        NameTable::from(BTreeMap::from([(
            EntityRef::Face(faces[0].0.clone()),
            NameEntry {
                name: Some(generated(NameKind::Face, &feature, None, None)),
                ..first.clone()
            },
        )]))
    };
    part.design.scopes[0].current = vec![CurrentState {
        at: Position::After(Member::Feature(feature(&part, DRAFT))),
        bodies: vec![part.geometry.bodies[0].id.clone()],
        poses: BTreeMap::new(),
        status: EvaluationStatus::Current,
        native_ref: None,
    }];
    for (of, keeps) in [(PAD, true), (DRAFT, true), (FILLET, false)] {
        part.design.names = table(feature(&part, of));
        let loss = settle(&mut part).expect("settled names");
        assert_eq!(loss.is_none(), keeps);
        let [entry] = part.design.names.entries().values().collect::<Vec<_>>()[..] else {
            panic!("one entry");
        };
        assert_eq!(entry.name.is_some(), keeps);
        assert!(entry.native.is_some());
    }

    let (draft, fillet) = (feature(&part, DRAFT), feature(&part, FILLET));
    let body = part
        .design
        .containers
        .iter_mut()
        .find_map(|container| match container {
            Container::Ordered { members, .. }
                if members.contains(&Member::Feature(draft.clone())) =>
            {
                Some(members)
            }
            _ => None,
        })
        .expect("the body of the draft");
    let set: ContainerId =
        ContainerId::mint("catia:design:container#set".to_owned()).expect("an id");
    body.retain(|member| *member != Member::Feature(draft.clone()));
    body.push(Member::Container(set.clone()));
    part.design.containers.push(Container::Ordered {
        id: set,
        name: None,
        kind: OrderedKind::Body,
        members: vec![Member::Feature(draft)],
        folders: Vec::new(),
        rollback: None,
        placement: None,
    });
    part.design.names = table(fillet);
    assert!(settle(&mut part).expect("settled names").is_none());

    part.design.scopes[0].current.clear();
    part.design.names = table(feature(&part, PAD));
    assert!(settle(&mut part).expect("settled names").is_some());
    assert!(part
        .design
        .names
        .entries()
        .values()
        .all(|entry| entry.name.is_none() && entry.native.is_some()));
}

#[test]
fn each_member_of_a_report_is_read_one_time() {
    let stream = named_part(
        &[PAD, DRAFT],
        vec![
            NamedEntity::new(PAD, "Pad"),
            NamedEntity::new(DRAFT, "Draft"),
            NamedEntity::new(PAD_SOLID, "Solid").owned_by(PAD),
            NamedEntity::new(DRAFT_SOLID, "Solid").owned_by(DRAFT),
        ],
    );
    let native = CatiaNative::decode(&stream);
    let records = NamedRecords::new(&stream, &native);
    let data = synthetic::segment(&synthetic::report(
        12,
        &[
            result(1, PAD_SOLID, &[11, 12, 11, 11], &[]),
            result(2, DRAFT_SOLID, &[12, 13, 13], &[1]),
            result(3, SKETCH, &[14, 13, 14], &[]),
        ],
        &[11, 12, 13, 14].map(|id| member(id, 1, "", &[], &[0x21])),
    ));
    let segments = crate::container::finjpl_segments(&crate::container::BodyExtent::whole(&data));
    let reports = crate::naming_report::read(&data, &segments);
    with_service_context(|ctx| {
        let names = Names::new(
            ctx,
            &records,
            native.object_graphs[0].id.as_str(),
            &reports,
            &BTreeMap::new(),
            &HashMap::new(),
            stated(),
        );
        let report = names.report.as_ref().expect("a report with solids");
        let read = report.by_precedence().into_iter().map(|(id, _)| id);
        assert_eq!(read.collect::<Vec<_>>(), [13, 12, 11, 14]);
    });
}

#[test]
fn pass_through_nodes_share_one_cell_without_cloning_names() {
    let leaves = "(E,1)".repeat(10);
    let refs = "(E#2)".repeat(4);
    let text = format!("2(E(S{leaves}){refs})");
    assert_eq!(text.len(), 77);
    let mut entities = vec![43];
    entities.extend(std::iter::repeat_n(PAD, 10));
    entities.extend(std::iter::repeat_n(43, 4));
    let mut all = swept();
    all.push(label(40, &text, &entities));
    let stream = named_part(&[PAD, DRAFT, FILLET, PATTERN], all);
    let native = CatiaNative::decode(&stream);
    let records = NamedRecords::new(&stream, &native);
    let graph = native.object_graphs[0].id.as_str();
    with_service_context(|ctx| {
        let reports = NamingReports::default();
        let names = Names::new(
            ctx,
            &records,
            graph,
            &reports,
            &BTreeMap::new(),
            &HashMap::new(),
            stated(),
        );
        let spec = records.record(graph, 40).expect("the label");
        let mut room = MAX_LABEL_NAME_NODES;
        let _ = names.evaluated(spec, NameKind::Edge, &mut room);
        assert_eq!(MAX_LABEL_NAME_NODES - room, 21);

        let only = Rc::new(Cell::Entity(Entity {
            name: cap("1"),
            origin: cap("1"),
            kind: Some(NameKind::Face),
            partial: false,
            assumed: false,
            nodes: 256,
            depth: 2,
        }));
        for _ in 0..766 {
            let shared =
                passed("FeatureREDGE", &[&only], NameKind::Face, &mut room).expect("shared");
            assert!(Rc::ptr_eq(&shared, &only));
        }
        let placed = passed(POSITION, &[&only], NameKind::Face, &mut room).expect("placed");
        match placed.as_ref() {
            Cell::Placed(inner) => assert!(Rc::ptr_eq(inner, &only)),
            _ => panic!("expected Cell::Placed"),
        }
        assert_eq!(MAX_LABEL_NAME_NODES - room, 21);
    });
}

#[test]
fn a_selection_does_not_adopt_an_assumed_solid_member() {
    let mut entities = part(side(FIRST), end(SECOND));
    entities.push(NamedEntity::new(40, "FeatureRSUR").one("Label", 41));
    entities.push(NamedEntity::new(41, "BrpRsur").one("_Support", 42));
    entities.push(label(42, "2(E,1)", &[PAD_SOLID]));
    let stream = named_part(&[PAD, DRAFT, FILLET, PATTERN], entities);
    let native = CatiaNative::decode(&stream);
    let records = NamedRecords::new(&stream, &native);
    let graph = native.object_graphs[0].id.as_str();
    let rows = synthetic::report(
        12,
        &[
            result(1, PAD_SOLID, &[11], &[]),
            result(2, BODY_SOLID, &[12], &[1]),
        ],
        &[
            member(11, 1, "1", &[], &[1]),
            member(12, 2, "", &[11], &[2]),
        ],
    );
    let data = synthetic::segment(&rows);
    let segments = crate::container::finjpl_segments(&crate::container::BodyExtent::whole(&data));
    let reports = crate::naming_report::read(&data, &segments);
    with_service_context(|ctx| {
        let mut names = Names::new(
            ctx,
            &records,
            graph,
            &reports,
            &BTreeMap::new(),
            &HashMap::new(),
            stated(),
        );
        let picked = names
            .pick(40, u32::from(DRAFT))
            .expect("admitted")
            .expect("picked face");
        let Selected::Entity { name, maker } = picked else {
            panic!("expected entity");
        };
        assert_eq!(name, cap("1"));
        assert_eq!(maker, Some(id(PAD)));
        assert!(names.assumed.is_empty());
        assert!(names.named_member(12).is_none());
    });
}

#[test]
fn face_side_keeps_maker_for_unusable_member_and_drops_it_on_conflict() {
    let mut entities = part(side(FIRST), end(SECOND));
    entities.push(NamedEntity::new(40, "FeatureRSUR").one("Label", 41));
    entities.push(NamedEntity::new(41, "BrpRsur").one("_Support", 42));
    entities.push(label(42, "2(E,1)", &[PAD_SOLID]));
    let stream = named_part(&[PAD, DRAFT, FILLET, PATTERN], entities);
    let native = CatiaNative::decode(&stream);
    let records = NamedRecords::new(&stream, &native);
    let graph = native.object_graphs[0].id.as_str();
    let cases = [
        ("single-unusable", vec![3], Some(id(PAD)), false, "unusable"),
        ("one-then-unusable", vec![1, 3], Some(id(PAD)), false, "one"),
        ("unusable-then-one", vec![3, 1], Some(id(PAD)), false, "one"),
        (
            "two-conflicting-unassumed",
            vec![1, 2],
            None,
            true,
            "conflict",
        ),
        (
            "unusable-then-two-conflicting-unassumed",
            vec![3, 1, 2],
            None,
            true,
            "conflict",
        ),
        (
            "two-conflicting-then-unusable",
            vec![1, 2, 3],
            None,
            true,
            "conflict",
        ),
    ];
    for (label_name, fillet_sources, expected_maker, expect_conflict, expected_state) in cases {
        let rows = synthetic::report(
            12,
            &[
                result(1, PAD_SOLID, &[11], &[]),
                result(2, DRAFT_SOLID, &[12], &[1]),
                result(3, BODY_SOLID, &[10], &[1]),
                result(4, FILLET_SOLID, &[], &fillet_sources),
            ],
            &[
                member(10, 3, "", &[11], &[3]),
                member(11, 1, "1", &[], &[1]),
                member(12, 2, "", &[11], &[2]),
            ],
        );
        let data = synthetic::segment(&rows);
        let segments =
            crate::container::finjpl_segments(&crate::container::BodyExtent::whole(&data));
        let reports = crate::naming_report::read(&data, &segments);
        with_service_context(|ctx| {
            let mut st = stated();
            st.features.insert(u32::from(BODY_SOLID), id(BODY_SOLID));
            let mut names = Names::new(
                ctx,
                &records,
                graph,
                &reports,
                &BTreeMap::new(),
                &HashMap::new(),
                st,
            );
            let picked = names
                .pick(40, u32::from(FILLET))
                .expect("admitted")
                .expect("picked face");
            let Selected::Entity { name, maker } = picked else {
                panic!("expected entity for {label_name}");
            };
            assert_eq!(name, cap("1"), "{label_name}");
            assert_eq!(maker, expected_maker, "{label_name}");
            if fillet_sources.contains(&3) {
                assert!(names.origin_of.contains_key(&10), "{label_name}");
                assert!(names.named_member(10).is_none(), "{label_name}");
            }
            let shared = names
                .faces
                .as_ref()
                .expect("entered faces")
                .members
                .values()
                .collect::<Vec<_>>();
            match expected_state {
                "conflict" => {
                    assert!(expect_conflict);
                    assert!(
                        matches!(shared.as_slice(), [Shared::Conflict]),
                        "{label_name}"
                    );
                }
                "one" => {
                    assert!(
                        matches!(shared.as_slice(), [Shared::Unusable(Some(11))]),
                        "{label_name}"
                    );
                }
                _ => {
                    assert!(
                        matches!(shared.as_slice(), [Shared::Unusable(None)]),
                        "{label_name}"
                    );
                }
            }
        });
    }
}

#[test]
fn a_partial_label_waits_for_a_complete_report() {
    let first = label(FIRST, "2(E,0(E,4))", &[PAD_SOLID, SKETCH]);
    let mut records = part(first, end(SECOND));
    records.push(NamedEntity::new(70, "GSMBiDim"));
    let mut stream = named_part(&[PAD, DRAFT, FILLET, PATTERN], records);
    let report = synthetic::report(
        12,
        &[
            result(1, SKETCH, &[11], &[]),
            result(2, PAD_SOLID, &[12, 13], &[1]),
            result(3, DRAFT_SOLID, &[13, 14], &[2]),
            result(4, FILLET_SOLID, &[13, 14, 15], &[3]),
            result(5, 70, &[16], &[]),
        ],
        &[
            member(11, 1, "4", &[], &[]),
            member(12, 2, "0", &[11], &[1]),
            member(13, 2, "2", &[], &[2]),
            member(14, 3, "", &[12], &[3]),
            member(15, 4, "", &[13, 14], &[4]),
            member(16, 5, "*1", &[], &[]),
        ],
    );
    stream.extend(synthetic::segment(&report));
    let result = decode(
        outer_container_catpart(&stream).0,
        &DecodeOptions::default(),
    );
    let ir = result.ir();
    let face = |role| generated(NameKind::Face, &feature(ir, PAD), Some(role), None);
    assert_eq!(
        picked(ir).1,
        edge_of(face(GenerationRole::Side), face(GenerationRole::End))
    );
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignNameFormAssumed,
        "1 face(s) or selection(s)"
    ));
}

#[test]
fn stored_keys_follow_the_class_and_canonical_form() {
    const SURFACE_SOLID: u8 = 44;
    const BIDIM: u8 = 45;
    const MONODIM: u8 = 46;
    const ZERODIM: u8 = 47;
    assert_eq!(stored_index("*0"), Some(0));
    assert_eq!(stored_index("*1F"), Some(31));
    assert_eq!(stored_index("0"), Some(0));
    assert_eq!(stored_index("12"), Some(12));
    for rejected in ["", "*", "*1f", "*001F", "*00", "00", "0012", "1a"] {
        assert_eq!(stored_index(rejected), None, "{rejected}");
    }

    let mut all = swept();
    all.extend([
        NamedEntity::new(SURFACE_SOLID, "SurfaceSolid").owned_by(3),
        NamedEntity::new(BIDIM, "GSMBiDim"),
        NamedEntity::new(MONODIM, "GSMMonoDim"),
        NamedEntity::new(ZERODIM, "GSMZeroDim"),
    ]);
    let stream = named_part(&[PAD, DRAFT, FILLET, PATTERN], all);
    let native = CatiaNative::decode(&stream);
    let records = NamedRecords::new(&stream, &native);
    let graph = native.object_graphs[0].id.as_str();
    let mut st = stated();
    for of in [BODY_SOLID, SURFACE_SOLID, BIDIM, MONODIM, ZERODIM] {
        st.features.insert(u32::from(of), id(of));
    }
    with_service_context(|ctx| {
        let reports = NamingReports::default();
        let names = Names::new(
            ctx,
            &records,
            graph,
            &reports,
            &BTreeMap::new(),
            &HashMap::new(),
            st,
        );
        let mut room = MAX_LABEL_NAME_NODES;
        let surf_cell = names.cell(
            u32::from(SURFACE_SOLID),
            "*1F",
            &[],
            &[],
            NameKind::Face,
            &mut room,
        );
        assert!(matches!(surf_cell.as_deref(), Some(Cell::Unmade)));
        let pad_face = Rc::new(Cell::Entity(Entity {
            name: cap("1"),
            origin: cap("1"),
            kind: Some(NameKind::Face),
            partial: false,
            assumed: false,
            nodes: 1,
            depth: 1,
        }));
        assert!(names
            .cell(
                u32::from(SURFACE_SOLID),
                "",
                &[&pad_face],
                &[],
                NameKind::Face,
                &mut room
            )
            .is_none());

        for (ent, ok_kinds) in [
            (
                BIDIM,
                &[NameKind::Face, NameKind::Edge, NameKind::Vertex][..],
            ),
            (MONODIM, &[NameKind::Edge, NameKind::Vertex][..]),
            (ZERODIM, &[NameKind::Vertex][..]),
        ] {
            for kind in [NameKind::Face, NameKind::Edge, NameKind::Vertex] {
                let cell = names.cell(u32::from(ent), "*4", &[], &[], kind, &mut room);
                assert_eq!(
                    cell.is_some(),
                    ok_kinds.contains(&kind),
                    "ent={ent} kind={kind:?}"
                );
            }
        }
    });
}

/// A version-11 report closes with its four-byte member count and resolves
/// modifications through the public decode path.
#[test]
fn a_version_11_report_resolves_through_decode() {
    let report = synthetic::report(
        11,
        &[
            result(1, SKETCH, &[11], &[]),
            result(2, PAD_SOLID, &[12, 13], &[]),
            result(3, DRAFT_SOLID, &[13, 14], &[]),
        ],
        &[
            member(11, 1, "3", &[], &[]),
            member(12, 2, "0", &[11], &[1]),
            member(13, 2, "2", &[], &[2]),
            member(14, 3, "", &[12], &[3]),
        ],
    );
    let result = decoded(part(side(FIRST), end(SECOND)), Some(report));
    assert!(!has_loss(
        &result,
        CatiaLossCode::DesignNamesUnstated,
        "naming report(s)"
    ));
    assert_eq!(picked(result.ir()).1["kind"], "entity");
}

/// A single naming report with no `Solid` results is admitted and names the
/// picks of its non-solid features through the public decode path.
#[test]
fn a_report_without_solid_results_is_admitted_through_decode() {
    const WALL: u8 = 60;
    const SHM_SIDE: u8 = 61;
    let mut records = part(
        label(FIRST, "2(T,0(E(E,3)))", &[SHM_SIDE, SKETCH]),
        label(SECOND, "2(T,1(E))", &[SHM_SIDE]),
    );
    records.extend([
        NamedEntity::new(WALL, "CATSmd_Wall").roster("_FtrList", &[SHM_SIDE]),
        NamedEntity::new(SHM_SIDE, "CATSHM_FeatForTopoStorage"),
    ]);
    let report = synthetic::report(
        12,
        &[
            result(1, SKETCH, &[11], &[]),
            result(2, SHM_SIDE, &[12, 13], &[1]),
        ],
        &[
            member(11, 1, "3", &[], &[]),
            member(12, 2, "0", &[11], &[1]),
            member(13, 2, "1", &[], &[2]),
        ],
    );
    let mut stream = named_part(&[PAD, WALL, DRAFT, FILLET, PATTERN], records);
    stream.extend(synthetic::segment(&report));
    let decoded = decode(
        outer_container_catpart(&stream).0,
        &DecodeOptions::default(),
    );
    assert_eq!(design_findings(&decoded), Vec::<String>::new());
    assert!(!has_loss(
        &decoded,
        CatiaLossCode::DesignNamesUnstated,
        "naming report(s)"
    ));
    let ir = decoded.ir();
    let wall = feature(ir, WALL);
    let [line] = ir.design.sketch_entities.as_slice() else {
        panic!("one sketch entity");
    };
    let expected_side = generated(
        NameKind::Face,
        &wall,
        Some(GenerationRole::Side),
        Some(Generator::SketchEntity(line.id.clone())),
    );
    let expected_start = generated(NameKind::Face, &wall, Some(GenerationRole::Start), None);
    assert_eq!(picked(ir).1, edge_of(expected_side, expected_start));
}

/// A part with one valid report that has a `Solid` result and one without uses
/// the report that has the `Solid` result, regardless of order.
#[test]
fn one_solid_report_and_one_without_uses_the_solid_report() {
    let single = decoded(part(side(FIRST), end(SECOND)), Some(drafted()));
    let expected = picked(single.ir()).1;
    let no_report = decoded(part(side(FIRST), end(SECOND)), None);
    assert_ne!(expected, picked(no_report.ir()).1);
    let non_solid = synthetic::report(
        12,
        &[result(1, SKETCH, &[11], &[])],
        &[member(11, 1, "3", &[], &[])],
    );
    for reports in [
        vec![non_solid.clone(), drafted()],
        vec![drafted(), non_solid],
    ] {
        let mut stream = named_part(
            &[PAD, DRAFT, FILLET, PATTERN],
            part(side(FIRST), end(SECOND)),
        );
        for report in &reports {
            stream.extend(synthetic::segment(report));
        }
        let result = decode(
            outer_container_catpart(&stream).0,
            &DecodeOptions::default(),
        );
        assert_eq!(design_findings(&result), Vec::<String>::new());
        assert!(!has_loss(
            &result,
            CatiaLossCode::DesignNamesUnstated,
            "naming report(s)"
        ));
        assert_eq!(picked(result.ir()).1, expected);
    }
}

/// Sheet-metal `T` label wrappers resolve wall and flange faces through
/// `CATSHM_FeatForTopoStorage` without consuming `_SpecList` entries.
#[test]
fn a_sheet_metal_t_label_resolves_wall_and_flange_picks() {
    const WALL: u8 = 60;
    const SHM_WALL: u8 = 61;
    const FLANGE: u8 = 62;
    const SHM_FLANGE: u8 = 63;
    let mut records = part(
        label(FIRST, "2(T,0(E(E,3)))", &[SHM_WALL, SKETCH]),
        label(SECOND, "2(T,2(E))", &[SHM_WALL]),
    );
    records.extend([
        NamedEntity::new(WALL, "CATSmd_Wall").roster("_FtrList", &[SHM_WALL]),
        NamedEntity::new(SHM_WALL, "CATSHM_FeatForTopoStorage"),
        NamedEntity::new(FLANGE, "CATSmd_NewWallOnEdge").roster("_FtrList", &[SHM_FLANGE]),
        NamedEntity::new(SHM_FLANGE, "CATSHM_FeatForTopoStorage"),
        NamedEntity::new(64, "FeatureRSUR").one("Label", 65),
        NamedEntity::new(65, "BrpRsur").one("_Support", 66),
        label(
            66,
            "2(T,1(E(T,0(E(E,3)))))",
            &[SHM_FLANGE, SHM_WALL, SKETCH],
        ),
        label(67, "2(T,0(E,4))", &[SHM_FLANGE]),
        label(68, "2(T,0(T,1(E))(E,3))", &[SHM_WALL, SKETCH]),
    ]);
    let stream = named_part(&[PAD, WALL, FLANGE, DRAFT, FILLET, PATTERN], records);
    let result = decode(
        outer_container_catpart(&stream).0,
        &DecodeOptions::default(),
    );
    assert_eq!(design_findings(&result), Vec::<String>::new());
    let ir = result.ir();
    let wall = feature(ir, WALL);
    let flange = feature(ir, FLANGE);
    let [line] = ir.design.sketch_entities.as_slice() else {
        panic!("one sketch entity");
    };
    let expected_side = generated(
        NameKind::Face,
        &wall,
        Some(GenerationRole::Side),
        Some(Generator::SketchEntity(line.id.clone())),
    );
    let expected_end = generated(NameKind::Face, &wall, Some(GenerationRole::End), None);
    assert_eq!(picked(ir).1, edge_of(expected_side.clone(), expected_end));
    assert!(!has_loss(&result, CatiaLossCode::DesignNamesUnstated, ""));

    let native = CatiaNative::decode(&stream);
    let named_records = NamedRecords::new(&stream, &native);
    let graph = native.object_graphs[0].id.as_str();
    let mut st = stated();
    st.features.insert(u32::from(WALL), wall.clone());
    st.features.insert(u32::from(FLANGE), flange.clone());
    let mut elements_map = HashMap::new();
    elements_map.insert(
        (u32::from(SKETCH), 3),
        Element {
            sketch: u32::from(SKETCH),
            entity: u32::from(LINE),
            pick: SketchPick {
                sketch: ir.design.sketches[0].id.clone(),
                target: PickTarget::SketchEntity(line.id.clone()),
            },
        },
    );
    with_service_context(|ctx| {
        let reports = NamingReports::default();
        let mut names = Names::new(
            ctx,
            &named_records,
            graph,
            &reports,
            &BTreeMap::new(),
            &HashMap::new(),
            st,
        );
        names.elements = elements_map;
        let nested = named_records.record(graph, 66).expect("flange label");
        let mut room = MAX_LABEL_NAME_NODES;
        let cell = names
            .evaluated(nested, NameKind::Face, &mut room)
            .expect("flange cell");
        let Cell::Entity(entity) = cell.as_ref() else {
            panic!("expected entity");
        };
        assert_eq!(
            entity.name,
            generated(
                NameKind::Face,
                &flange,
                numbered_role("1"),
                Some(Generator::Entity(Box::new(expected_side))),
            )
        );
        assert!(!entity.assumed);

        let keyed = named_records.record(graph, 67).expect("keyed label");
        let cell = names
            .evaluated(keyed, NameKind::Face, &mut room)
            .expect("keyed cell");
        let Cell::Entity(entity) = cell.as_ref() else {
            panic!("expected entity");
        };
        assert_eq!(
            entity.name,
            generated(NameKind::Face, &flange, numbered_role("4"), None)
        );
        assert!(entity.assumed);

        let multi = named_records.record(graph, 68).expect("multi-child T");
        assert!(names.evaluated(multi, NameKind::Face, &mut room).is_none());
    });
}

/// An empty-key sketch node with one projected set resolves uniquely when the
/// set holds one decoded element, and stays partial when it holds two.
#[test]
fn an_empty_key_sketch_node_resolves_a_unique_projected_set() {
    for count in [1_u8, 2] {
        let mut entities = vec![
            NamedEntity::new(PAD, "Pad").one("Profile", 9),
            NamedEntity::new(9, "Profile").list("ProfileList", &[SKETCH]),
            NamedEntity::new(SKETCH, "PRTSketch")
                .named("Sketch")
                .owned_by(9)
                .roster("_FtrList", &[6, 70]),
            NamedEntity::new(6, "SolveManager"),
            NamedEntity::new(71, "R7Imported3DGeometry")
                .property("DataType", Property::Integer(2))
                .property(
                    "DataBloc",
                    Property::Reals(vec![0.0, 0.0, 1.0, 0.0, 0.0, 5.0, 1.0]),
                ),
            NamedEntity::new(72, "R7Imported3DGeometry")
                .property("DataType", Property::Integer(2))
                .property(
                    "DataBloc",
                    Property::Reals(vec![0.0, 2.0, 1.0, 0.0, 0.0, 5.0, 1.0]),
                ),
            NamedEntity::new(70, "R7ProjectedGeometrySet")
                .one("ImportedGeometry", 73)
                .roster("_FtrList", if count == 1 { &[71] } else { &[71, 72] }),
            NamedEntity::new(73, "GSMPlane"),
            NamedEntity::new(DRAFT, "Draft"),
            NamedEntity::new(FILLET, "EdgeFillet").list("RibbonList", &[27]),
            NamedEntity::new(27, "CstEdgeRibbon").list("ObjectList", &[EDGE]),
            NamedEntity::new(EDGE, "FeatureREDGE").one("Label", 31),
            NamedEntity::new(31, "BrpIRedge")
                .one("_LeftSupport", 32)
                .one("_RightSupport", 33),
            NamedEntity::new(32, "BrpRsur").one("_Support", FIRST),
            NamedEntity::new(33, "BrpRsur").one("_Support", SECOND),
            label(FIRST, "2(E,0(E(E)))", &[PAD_SOLID, SKETCH, 70]),
            end(SECOND),
            NamedEntity::new(PATTERN, "RectPattern").one("Line1", 4),
            NamedEntity::new(PAD_SOLID, "Solid").owned_by(PAD),
            NamedEntity::new(DRAFT_SOLID, "Solid").owned_by(DRAFT),
            NamedEntity::new(FILLET_SOLID, "Solid").owned_by(FILLET),
            NamedEntity::new(BODY_SOLID, "Solid").owned_by(3),
        ];
        if count == 1 {
            entities.retain(|e| e.entity_id != 72);
        }
        let result = decoded(entities, None);
        let ir = result.ir();
        let expected_gen = if count == 1 {
            assert_eq!(ir.design.sketch_entities.len(), 1);
            Some(Generator::SketchEntity(
                ir.design.sketch_entities[0].id.clone(),
            ))
        } else {
            None
        };
        let side = generated(
            NameKind::Face,
            &feature(ir, PAD),
            Some(GenerationRole::Side),
            expected_gen,
        );
        let end = generated(
            NameKind::Face,
            &feature(ir, PAD),
            Some(GenerationRole::End),
            None,
        );
        assert_eq!(picked(ir).1, edge_of(side, end), "count={count}");
        assert_eq!(
            has_loss(&result, CatiaLossCode::DesignNameFormAssumed, ""),
            count == 2,
            "count={count}"
        );
    }
}

#[test]
fn a_surface_selection_node_keeps_face_kind() {
    let mut all = swept();
    all.extend([
        NamedEntity::new(48, "FeatureFSUR"),
        NamedEntity::new(49, "FeatureRSUR"),
        label(50, "2(E(E,1))", &[43, 48, PAD]),
        label(51, "2(E(E,1))", &[43, 49, PAD]),
    ]);
    let stream = named_part(&[PAD, DRAFT, FILLET, PATTERN], all);
    let native = CatiaNative::decode(&stream);
    let records = NamedRecords::new(&stream, &native);
    let graph = native.object_graphs[0].id.as_str();
    with_service_context(|ctx| {
        let reports = NamingReports::default();
        let names = Names::new(
            ctx,
            &records,
            graph,
            &reports,
            &BTreeMap::new(),
            &HashMap::new(),
            stated(),
        );
        assert_eq!(names.own_kind(48), Some(NameKind::Face));
        assert_eq!(names.own_kind(49), Some(NameKind::Face));
        for spec_id in [50, 51] {
            let spec = records.record(graph, spec_id).expect("label");
            let mut room = MAX_LABEL_NAME_NODES;
            assert!(names.evaluated(spec, NameKind::Edge, &mut room).is_none());
        }
    });
}

#[test]
fn an_edge_or_vertex_with_an_unknown_sketch_element_is_partial_not_assumed() {
    let stream = named_part(
        &[PAD, DRAFT, FILLET, PATTERN],
        part(side(FIRST), end(SECOND)),
    );
    let native = CatiaNative::decode(&stream);
    let records = NamedRecords::new(&stream, &native);
    let graph = native.object_graphs[0].id.as_str();
    with_service_context(|ctx| {
        let reports = NamingReports::default();
        let names = Names::new(
            ctx,
            &records,
            graph,
            &reports,
            &BTreeMap::new(),
            &HashMap::new(),
            stated(),
        );
        let pad_record = records.record(graph, u32::from(PAD)).expect("pad");
        let unknown = Cell::Element(None);
        for kind in [NameKind::Edge, NameKind::Vertex] {
            let made = Making {
                record: pad_record,
                feature: &id(PAD),
                key: "4",
                kind,
            };
            let mut room = MAX_LABEL_NAME_NODES;
            let cell = names
                .edge_or_vertex(&made, &[&unknown], &mut room)
                .expect("partial cell");
            match cell {
                Cell::Entity(entity) => {
                    assert_eq!(entity.kind, Some(kind));
                    assert!(entity.partial);
                    assert!(!entity.assumed);
                }
                _ => panic!("expected Cell::Entity"),
            }
        }
    });
}

const ROOT: u8 = 40;
const WIRE: u8 = 50;
const PLANE: u8 = 51;

/// The selection `ROOT` of the face that `text` names.
fn face_selection(text: &str, of: &[u8]) -> Vec<NamedEntity> {
    vec![
        NamedEntity::new(ROOT, "FeatureRSUR").one("Label", 41),
        NamedEntity::new(41, "BrpRsur").one("_Support", 42),
        label(42, text, of),
    ]
}

/// The targets of the selection `ROOT` on a tetrahedron. The pad makes the
/// faces with `keys`. The faces of each pair in `apart` do not meet.
fn targets_of(
    selection: Vec<NamedEntity>,
    keys: [&'static str; 4],
    apart: &[[usize; 2]],
) -> Vec<PmiTarget> {
    let members = keys
        .iter()
        .zip(0..)
        .map(|(key, at)| member(11 + at, 2, key, &[], &[0x21 + at]))
        .collect::<Vec<_>>();
    let results = [result(2, PAD_SOLID, &[11, 12, 13, 14], &[])];
    targets_in(selection, &synthetic::report(12, &results, &members), apart)
}

fn targets_in(selection: Vec<NamedEntity>, report: &[u8], apart: &[[usize; 2]]) -> Vec<PmiTarget> {
    let mut records = part(side(FIRST), end(SECOND));
    records.extend(selection);
    let stream = named_part(&[PAD, DRAFT, FILLET, PATTERN], records);
    let native = CatiaNative::decode(&stream);
    let records = NamedRecords::new(&stream, &native);
    let data = synthetic::segment(report);
    let segments = crate::container::finjpl_segments(&crate::container::BodyExtent::whole(&data));
    let reports = crate::naming_report::read(&data, &segments);
    let (mut ir, faces) = tagged_tetrahedron();
    let geometry = &mut ir.geometry;
    for pair in apart {
        let pair = pair.map(|at| &faces[at].0);
        let owners = geometry
            .loops
            .iter()
            .map(|it| (it.id.clone(), it.face.clone()));
        let owners = owners.collect::<BTreeMap<_, _>>();
        let common = geometry.edges.iter().find(|edge| {
            let mut beside = geometry.coedges.iter().filter(|it| it.edge == edge.id);
            beside.all(|it| pair.contains(&&owners[&it.owner_loop]))
        });
        let common = common.expect("an edge of the two faces").id.clone();
        geometry.coedges.retain(|it| it.edge != common);
        geometry.edges.retain(|it| it.id != common);
    }
    let mut features = stated();
    features.features.insert(u32::from(PLANE), id(PLANE));
    let selections = with_service_context(|ctx| {
        let mut names = Names::new(
            ctx,
            &records,
            native.object_graphs[0].id.as_str(),
            &reports,
            &BTreeMap::new(),
            &HashMap::new(),
            features,
        );
        names.place(&ir.geometry);
        names
            .selections(&ir.geometry)
            .expect("the service profile admits the selections")
    });
    let key = record_key(native.object_graphs[0].byte_offset, ROOT.into());
    let targets = selections.targets.get(&key).cloned().unwrap_or_default();
    let faces = targets.iter().filter_map(|target| match target {
        PmiTarget::Face { face } => Some(face.clone()),
        _ => None,
    });
    let faces = faces.collect::<Vec<_>>();
    assert_eq!(
        selections.faces.get(&key),
        (!faces.is_empty()).then_some(&faces)
    );
    targets
}

fn faces(of: &[usize]) -> Vec<PmiTarget> {
    let faces = tagged_tetrahedron().1;
    let face = |at: &usize| PmiTarget::Face {
        face: faces[*at].0.clone(),
    };
    of.iter().map(face).collect()
}

#[test]
fn the_limits_of_a_face_label_select_its_piece_of_a_divided_face() {
    let limited = |limit: &str| {
        let mut selection = face_selection("2(E,2)", &[PAD_SOLID]);
        selection[1] = selection[1].clone().list("_Limits", &[43]);
        selection.push(label(43, limit, &[PAD_SOLID]));
        selection
    };
    let keys = ["2", "3", "4", "2"];
    let whole = face_selection("2(E,2)", &[PAD_SOLID]);
    assert_eq!(targets_of(whole, keys, &[[0, 3]]), faces(&[0, 3]));
    // Only the piece at face 0 meets the limit.
    let divided = &[[0, 3], [1, 3]];
    assert_eq!(targets_of(limited("2(E,3)"), keys, divided), faces(&[0]));
    // Both pieces meet the limit.
    assert_eq!(targets_of(limited("2(E,3)"), keys, &[[0, 3]]), []);
    // No piece meets the limit, or the limit has no current face.
    let clear = &[[0, 3], [1, 3], [0, 1]];
    assert_eq!(targets_of(limited("2(E,3)"), keys, clear), []);
    assert_eq!(targets_of(limited("2(E,9)"), keys, divided), []);
}

#[test]
fn an_edge_label_selects_the_one_chain_between_its_faces() {
    let edge = |label_record: NamedEntity| {
        vec![
            NamedEntity::new(ROOT, "BRepFtrWithContract").one("Label", 41),
            label_record.list("_Supports", &[42, 43]),
            NamedEntity::new(42, "BrpRsur").one("_Support", 44),
            NamedEntity::new(43, "BrpRsur").one("_Support", 45),
            label(44, "2(E,2)", &[PAD_SOLID]),
            label(45, "2(E,3)", &[PAD_SOLID]),
        ]
    };
    let label_record = NamedEntity::new(41, "BrpIRedge");
    let edges = |keys, apart: &[[usize; 2]]| {
        let targets = targets_of(edge(label_record.clone()), keys, apart);
        assert!(targets
            .iter()
            .all(|it| matches!(it, PmiTarget::Edge { .. })));
        targets.len()
    };
    assert_eq!(edges(["2", "3", "4", "5"], &[]), 1);
    // The two parts of a divided face continue the edge.
    assert_eq!(edges(["2", "3", "4", "2"], &[]), 2);
    // Opposite edges of the tetrahedron have no common vertex.
    assert_eq!(edges(["2", "3", "3", "2"], &[[0, 2], [1, 3]]), 0);
    assert_eq!(edges(["2", "3", "4", "5"], &[[0, 1]]), 0);
    assert_eq!(edges(["2", "4", "5", "6"], &[]), 0);
    let limited = edge(label_record.list("_BeginLimits", &[45]));
    assert_eq!(targets_of(limited, ["2", "3", "4", "5"], &[]), []);
}

#[test]
fn a_stored_name_finds_its_face_where_a_part_of_it_has_no_reading() {
    let report = |key| {
        synthetic::report(
            12,
            &[
                result(1, WIRE, &[11], &[]),
                result(2, PAD_SOLID, &[12], &[1]),
            ],
            &[
                member(11, 1, key, &[], &[]),
                member(12, 2, "", &[11], &[0x22]),
            ],
        )
    };
    let selection = || {
        let mut selection = face_selection("2(E(E,3))", &[PAD_SOLID, WIRE]);
        selection.push(NamedEntity::new(WIRE, "Skt2DWire"));
        selection
    };
    assert_eq!(targets_in(selection(), &report("3"), &[]), faces(&[1]));
    assert_eq!(targets_in(selection(), &report("4"), &[]), []);
}

#[test]
fn a_merged_name_is_the_set_of_the_names_of_its_faces() {
    let report = synthetic::report(
        12,
        &[
            result(1, PAD_SOLID, &[11, 12, 13], &[]),
            result(2, DRAFT_SOLID, &[14, 15], &[1]),
            result(3, FILLET_SOLID, &[14, 16], &[2]),
        ],
        &[
            member(11, 1, "1", &[], &[]),
            member(12, 1, "2", &[], &[]),
            member(13, 1, "3", &[], &[]),
            member(14, 2, "", &[12, 11], &[0x21]),
            member(15, 2, "", &[13], &[]),
            member(16, 3, "", &[14, 15], &[0x23]),
        ],
    );
    let of = |text, entities: &[u8]| targets_in(face_selection(text, entities), &report, &[]);
    let pad = [PAD_SOLID; 4];
    assert_eq!(of("2(S(E,1)(E,2))", &pad[..2]), faces(&[0]));
    // A merged face of a merged face has the faces of both.
    assert_eq!(of("2(S(E,3)(E,1)(E,2))", &pad[..3]), faces(&[2]));
    assert_eq!(of("2(S(S(E,1)(E,2))(E,3))", &pad[..3]), faces(&[2]));
    assert_eq!(of("2(S(E,1)(E,3))", &pad[..2]), []);
}

#[test]
fn a_face_label_of_a_plane_selects_the_plane_feature() {
    let select = |class| {
        let mut selection = face_selection("2(E)", &[PLANE]);
        selection.push(NamedEntity::new(PLANE, class));
        targets_of(selection, ["2", "3", "4", "5"], &[])
    };
    let plane = PmiTarget::Feature { feature: id(PLANE) };
    assert_eq!(select("GSMPlane"), [plane]);
    assert_eq!(select("GSMPoint"), []);
}
