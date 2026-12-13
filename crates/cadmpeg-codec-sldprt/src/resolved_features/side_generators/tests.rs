use std::collections::{BTreeSet, HashMap};

use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};

use super::{
    join, polygon_faces, profile_sketches, PathFace, Record, SideGenerators, SurfaceClasses,
};
use crate::design_read::nodes::{Node, Role};
use crate::design_read::sketches::{Sketch, SketchEntityUse, SketchPlacement};
use crate::design_read::DesignRead;
use crate::records::{
    FeatureInputClass, FeatureInputComponentPathEntry, FeatureInputEdgeSelection,
    FeatureInputGeneratedSurfaceIdentity, FeatureInputLane, LineSides,
};

fn entity(name: &str) -> SketchEntityId {
    SketchEntityId::mint(format!("synthetic:test:id#{name}")).expect("identity grammar")
}

/// A record with the words `state` and `next`, and the line from `a` to `b`.
fn record(state: u32, next: u32, line: Option<([f64; 2], [f64; 2])>) -> Record {
    Record {
        sides: LineSides {
            state,
            next_side: Some(next),
        },
        read: line.map(|(a, b)| (a, b, entity("line"))),
    }
}

fn ids(values: &[u32]) -> BTreeSet<u32> {
    values.iter().copied().collect()
}

/// The four sides of a square, in contour order.
fn square() -> [([f64; 2], [f64; 2]); 4] {
    [
        ([0.0, 0.0], [1.0, 0.0]),
        ([1.0, 0.0], [1.0, 1.0]),
        ([1.0, 1.0], [0.0, 1.0]),
        ([0.0, 1.0], [0.0, 0.0]),
    ]
}

#[test]
fn a_record_names_the_face_of_the_next_line_and_the_first_line_takes_the_remaining_one() {
    // Records 0 to 2 store the identifiers of lines 1 to 3; identifier 2 is
    // the one no record names.
    let records = [
        record(0, 3, None),
        record(0, 1, None),
        record(0, 4, None),
        record(0, 0, None),
    ];
    assert_eq!(
        join(&records, &ids(&[1, 2, 3, 4])),
        [Some(2), Some(3), Some(1), Some(4)]
    );
}

#[test]
fn identifiers_may_start_above_one() {
    let records = [
        record(0, 9, None),
        record(0, 7, None),
        record(0, 8, None),
        record(0, 0, None),
    ];
    assert_eq!(
        join(&records, &ids(&[6, 7, 8, 9])),
        [Some(6), Some(9), Some(7), Some(8)]
    );
}

#[test]
fn a_record_with_state_states_no_face_for_the_next_line_and_leaves_the_first_ambiguous() {
    let records = [
        record(0, 3, None),
        record(2, 1, None),
        record(0, 4, None),
        record(0, 0, None),
    ];
    // Lines 0 and 2 are unnamed and two identifiers remain.
    assert_eq!(
        join(&records, &ids(&[1, 2, 3, 4])),
        [None, Some(3), None, Some(4)]
    );
}

#[test]
fn an_unnamed_identifier_outside_the_sides_voids_the_join() {
    let records = [
        record(0, 3, None),
        record(0, 5, None),
        record(0, 4, None),
        record(0, 0, None),
    ];
    assert_eq!(join(&records, &ids(&[1, 2, 3, 4])), [None; 4]);
}

#[test]
fn a_repeated_identifier_voids_the_join() {
    let records = [
        record(0, 3, None),
        record(0, 3, None),
        record(0, 4, None),
        record(0, 0, None),
    ];
    assert_eq!(join(&records, &ids(&[1, 2, 3, 4])), [None; 4]);
}

#[test]
fn a_last_record_that_names_a_face_voids_the_join() {
    let records = [
        record(0, 3, None),
        record(0, 1, None),
        record(0, 4, None),
        record(0, 2, None),
    ];
    assert_eq!(join(&records, &ids(&[1, 2, 3, 4])), [None; 4]);
}

#[test]
fn a_contour_that_closes_is_joined() {
    let lines = square();
    let records = [
        record(0, 3, Some(lines[0])),
        record(0, 1, Some(lines[1])),
        record(0, 4, Some(lines[2])),
        record(0, 0, Some(lines[3])),
    ];
    assert_eq!(
        polygon_faces(&records, &ids(&[1, 2, 3, 4])),
        [Some(2), Some(3), Some(1), Some(4)]
    );
}

#[test]
fn records_whose_lines_share_no_corner_state_nothing() {
    let lines = square();
    // Lines 0 and 2 follow each other: they share no corner.
    let records = [
        record(0, 3, Some(lines[0])),
        record(0, 1, Some(lines[2])),
        record(0, 4, Some(lines[1])),
        record(0, 0, Some(lines[3])),
    ];
    assert_eq!(polygon_faces(&records, &ids(&[1, 2, 3, 4])), [None; 4]);
}

#[test]
fn a_line_whose_geometry_is_not_read_does_not_break_the_contour() {
    let lines = square();
    let records = [
        record(0, 3, Some(lines[0])),
        record(0, 1, None),
        record(0, 4, Some(lines[2])),
        record(0, 0, Some(lines[3])),
    ];
    let faces = polygon_faces(&records, &ids(&[1, 2, 3, 4]));
    assert_eq!(faces, [Some(2), Some(3), Some(1), Some(4)]);
    // Only a record with a read line carries a generator.
    assert!(records[1].read.is_none());
}

/// A record whose `+84` word is the direct-form selector.
fn direct_form(line: Option<([f64; 2], [f64; 2])>) -> Record {
    Record {
        sides: LineSides {
            state: 0,
            next_side: None,
        },
        read: line.map(|(a, b)| (a, b, entity("line"))),
    }
}

#[test]
fn a_direct_form_word_names_side_face_one_where_no_other_record_does() {
    // A centre rectangle: bottom, left, top, right. The left record stores
    // `1` beside its identity, and a fillet between faces 1 and 4 rounds the
    // corner of the top and right lines.
    let records = [
        record(0, 2, None),
        direct_form(None),
        record(0, 4, None),
        record(0x20000, 0, None),
    ];
    assert_eq!(
        join(&records, &ids(&[1, 2, 3, 4])),
        [Some(3), Some(2), Some(1), Some(4)]
    );
}

#[test]
fn a_direct_form_word_names_no_face_where_one_is_no_side_or_is_named() {
    let records = [
        record(0, 2, None),
        direct_form(None),
        record(0, 4, None),
        record(0, 0, None),
    ];
    assert_eq!(
        join(&records, &ids(&[2, 3, 4, 5])),
        [None, Some(2), None, Some(4)]
    );
    let records = [
        record(0, 1, None),
        direct_form(None),
        record(0, 4, None),
        record(0, 0, None),
    ];
    assert_eq!(
        join(&records, &ids(&[1, 2, 3, 4])),
        [None, Some(1), None, Some(4)]
    );
}

#[test]
fn fewer_than_three_records_are_no_polygon() {
    let records = [record(0, 1, None), record(0, 0, None)];
    assert_eq!(polygon_faces(&records, &ids(&[1, 2])), [None; 2]);
}

fn identity(
    offset: u64,
    instance: Option<u16>,
    local: u32,
) -> FeatureInputGeneratedSurfaceIdentity {
    FeatureInputGeneratedSurfaceIdentity {
        id: format!("identity-{offset}"),
        parent: "lane".into(),
        ordinal: 0,
        offset,
        type_prefix: [0; 4].into(),
        feature_source_id: 45.try_into().expect("source id"),
        local_identity: local,
        components: vec![FeatureInputComponentPathEntry {
            instance,
            type_signature: [0; 12].into(),
            local_id: Some(local),
        }],
    }
}

fn class(offset: u64, name: &str) -> FeatureInputClass {
    FeatureInputClass {
        id: format!("class-{offset}"),
        parent: "lane".into(),
        ordinal: 0,
        offset,
        name: name.into(),
    }
}

/// An end-face class declared at 100 and a side-face class at 200, each with
/// its first identity inline, then identities that carry the classes' cells.
fn surface_lane(side: u16, end: u16) -> FeatureInputLane {
    let mut lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: Vec::new().into(),
        classes: Vec::new(),
        names: Vec::new(),
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };
    // A declaration is 6 bytes, its name, then 2 bytes before the identity.
    lane.classes = vec![
        class(100, "moEndFaceSurfIdRep_c"),
        class(200, "moFromSktEntSurfIdRep_c"),
    ];
    lane.generated_surface_identities = vec![
        identity(128, None, 0),
        identity(231, None, 6),
        identity(300, Some(side), 4),
        identity(320, Some(side), 2),
        identity(400, Some(end), 1),
    ];
    lane
}

#[test]
fn the_declared_classes_take_the_cells_in_ascending_order() {
    let lane = surface_lane(0x814e, 0x814b);
    let classes = SurfaceClasses::of(&lane, None).expect("classes");
    assert_eq!((classes.side, classes.end), (0x814e, 0x814b));
    assert_eq!(classes.face(Some(0x814e), Some(4)), Some(PathFace::Side(4)));
    assert_eq!(classes.face(Some(0x814b), Some(1)), Some(PathFace::End));
    assert_eq!(classes.face(Some(0x814b), Some(2)), None);
    assert_eq!(classes.face(Some(0x814b), None), None);
    assert_eq!(classes.face(Some(0x8150), Some(1)), None);
    assert_eq!(classes.face(None, Some(1)), None);
}

#[test]
fn the_first_inline_identity_of_the_side_class_is_a_side_face() {
    let lane = surface_lane(0x814e, 0x814b);
    let classes = SurfaceClasses::of(&lane, None).expect("classes");
    let sides = lane
        .generated_surface_identities
        .iter()
        .filter(|identity| classes.is_side(identity))
        .map(|identity| identity.local_identity)
        .collect::<BTreeSet<_>>();
    assert_eq!(sides, ids(&[2, 4, 6]));
}

#[test]
fn a_class_with_no_inline_identity_still_takes_its_cell() {
    // The end-face class holds no inline identity, so the inline identities
    // are one fewer than the cells; the two declared classes take the two
    // cells in order.
    let mut lane = surface_lane(0x814e, 0x814b);
    lane.generated_surface_identities.remove(0);
    let classes = SurfaceClasses::of(&lane, None).expect("classes");
    assert_eq!((classes.side, classes.end), (0x814e, 0x814b));
}

#[test]
fn a_cell_with_no_declared_class_states_no_classes() {
    let mut lane = surface_lane(0x814e, 0x814b);
    lane.generated_surface_identities
        .push(identity(500, Some(0x8150), 3));
    assert_eq!(SurfaceClasses::of(&lane, None), None);
}

#[test]
fn a_cell_first_used_before_its_declaration_states_no_classes() {
    let mut lane = surface_lane(0x814e, 0x814b);
    lane.generated_surface_identities[2].offset = 150;
    assert_eq!(SurfaceClasses::of(&lane, None), None);
}

fn path(entries: [(u16, u32); 4]) -> FeatureInputEdgeSelection {
    FeatureInputEdgeSelection {
        id: "edge".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: 0,
        object_name_ref: "name".into(),
        feature_ref: "fillet".into(),
        local_edge_ids: entries.iter().map(|(_, local)| *local).collect(),
        components: entries
            .iter()
            .map(|(instance, local)| FeatureInputComponentPathEntry {
                instance: Some(*instance),
                type_signature: [0; 12].into(),
                local_id: Some(*local),
            })
            .collect(),
        references: Vec::new(),
        producer_feature_refs: Vec::new(),
        terminal_feature_ref: Some("extrude".into()),
        mark_reference: false,
    }
}

#[test]
fn a_path_settles_when_each_side_face_it_names_has_a_generator() {
    let classes = SurfaceClasses::for_test(0x814e, 0x814b);
    let generators = SideGenerators::default()
        .with_face(45, 4, entity("four"))
        .with_face(45, 2, entity("two"));
    // The edge between sides 4 and 2, ending on the end faces 1 and 0.
    let vertical = path([(0x814e, 4), (0x814e, 2), (0x814b, 1), (0x814b, 0)]);
    assert!(generators
        .unresolved_components(&vertical, &classes, 45)
        .is_empty());
    assert!(!generators
        .unresolved_components(&vertical, &classes, 46)
        .is_empty());
    // Side 3 has no generator.
    let other = path([(0x814e, 4), (0x814e, 3), (0x814b, 1), (0x814b, 0)]);
    assert!(!generators
        .unresolved_components(&other, &classes, 45)
        .is_empty());
}

#[test]
fn a_path_entry_of_no_known_class_leaves_the_path_unsettled() {
    let classes = SurfaceClasses::for_test(0x814e, 0x814b);
    let generators = SideGenerators::default().with_face(45, 4, entity("four"));
    let unknown = path([(0x814e, 4), (0x8150, 2), (0x814b, 1), (0x814b, 0)]);
    assert!(!generators
        .unresolved_components(&unknown, &classes, 45)
        .is_empty());
}

#[test]
fn a_face_with_two_generators_has_none() {
    let generators = SideGenerators::default()
        .with_face(45, 4, entity("a"))
        .with_face(45, 4, entity("b"));
    assert_eq!(generators.generator(45, 4), None);
    assert!(generators.into_stated(|_| true).is_empty());
}

/// A 92-byte record at 0 with the words `state` at +80 and `next` at +84,
/// followed by the next sketch marker.
fn record_bytes(state: u32, next: u32) -> Vec<u8> {
    let mut bytes = vec![0u8; 97];
    bytes[..5].copy_from_slice(&[0xff, 0xff, 0x1f, 0x00, 0x03]);
    bytes[80..84].copy_from_slice(&state.to_le_bytes());
    bytes[84..88].copy_from_slice(&next.to_le_bytes());
    bytes[92..97].copy_from_slice(&[0xff, 0xff, 0x1f, 0x00, 0x03]);
    bytes
}

#[test]
fn the_side_words_are_the_u32_at_80_and_84_of_a_record_that_ends_at_the_next_marker() {
    let bytes = record_bytes(0x20000, 7);
    assert_eq!(
        crate::resolved_features::markers::marker_line_sides(&bytes, 0),
        Some(LineSides {
            state: 0x20000,
            next_side: Some(7)
        })
    );
    // No marker 92 bytes on: not a 92-byte record.
    let mut open = bytes.clone();
    open[92] = 0;
    assert_eq!(
        crate::resolved_features::markers::marker_line_sides(&open, 0),
        None
    );
}

#[test]
fn a_direct_form_record_states_no_side_word() {
    // Value 1 at +84 with a nonzero identity at +88 is the direct-form
    // selector of the profile line, not a side identifier.
    let mut bytes = record_bytes(0, 1);
    bytes[88..92].copy_from_slice(&5u32.to_le_bytes());
    let sides = crate::resolved_features::markers::marker_line_sides(&bytes, 0).unwrap();
    assert_eq!(
        sides,
        LineSides {
            state: 0,
            next_side: None
        }
    );
    // Without the identity the word is a side identifier.
    for identity in [0, u32::MAX] {
        bytes[88..92].copy_from_slice(&identity.to_le_bytes());
        let sides = crate::resolved_features::markers::marker_line_sides(&bytes, 0).unwrap();
        assert_eq!(sides.next_side, Some(1));
    }
}

fn direct_record() -> Record {
    Record {
        sides: LineSides {
            state: 0,
            next_side: None,
        },
        read: None,
    }
}

#[test]
fn a_direct_form_record_in_a_polygon_names_side_face_one_for_its_successor() {
    // Side identifier 1 exists and no other record names it, so the
    // direct-form record in the middle names it for its successor and the
    // first line takes the one identifier left.
    let records = [
        record(0, 3, None),
        direct_record(),
        record(0, 4, None),
        record(0, 0, None),
    ];
    assert_eq!(
        join(&records, &ids(&[1, 2, 3, 4])),
        [Some(2), Some(3), Some(1), Some(4)]
    );
    // As the last record it names no successor and does not void the join.
    let records = [
        record(0, 3, None),
        record(0, 2, None),
        record(0, 4, None),
        direct_record(),
    ];
    assert_eq!(
        join(&records, &ids(&[1, 2, 3, 4])),
        [Some(1), Some(3), Some(2), Some(4)]
    );
}

#[test]
fn a_record_that_repeats_a_sketch_feature_names_its_sketch() {
    let feature = |key: &str| FeatureId::mint(format!("synthetic:test:id#{key}")).unwrap();
    let node = |key: &str, role, repeats| Node {
        id: feature(key),
        name: None,
        suppressed: false,
        native_ref: key.to_owned(),
        role,
        component: None,
        references: Vec::new(),
        repeats,
    };
    let sketch = SketchId::mint("synthetic:test:sketch#s").unwrap();
    let base = node("base", Role::Sketch(Some(sketch.clone())), None);
    let alias = node("alias", Role::Sketch(None), Some(feature("base")));
    let other = node("other", Role::Sketch(None), None);
    let read = |profiles: Vec<Vec<SketchEntityUse>>| DesignRead {
        nodes: vec![base.clone(), alias.clone(), other.clone()],
        sketches: vec![Sketch {
            id: sketch.clone(),
            name: None,
            configuration: None,
            placement: SketchPlacement::Unresolved {},
            profiles: profiles.try_into().unwrap(),
            native_ref: None,
        }],
        ..DesignRead::default()
    };
    let closed = read(vec![vec![SketchEntityUse {
        entity: entity("line"),
        reversed: false,
    }]]);
    assert_eq!(
        profile_sketches(&closed),
        HashMap::from([("base", &sketch), ("alias", &sketch)])
    );
    assert!(profile_sketches(&read(Vec::new())).is_empty());
}

#[test]
fn unresolved_path_reports_only_the_unresolved_component() {
    let classes = SurfaceClasses::for_test(0x814e, 0x814b);
    let generators = SideGenerators::default().with_face(45, 4, entity("four"));
    let edge = path([(0x814e, 4), (0x814e, 2), (0x814b, 1), (0x814b, 0)]);
    assert_eq!(
        generators.unresolved_components(&edge, &classes, 45),
        ["component 1: side face 2 has no unique sketch generator"]
    );
}

#[test]
fn unresolved_path_reports_unknown_class_and_incomplete_path() {
    let classes = SurfaceClasses::for_test(0x814e, 0x814b);
    let generators = SideGenerators::default().with_face(45, 4, entity("four"));
    let mut edge = path([(0x814e, 4), (0x8150, 2), (0x814b, 1), (0x814b, 0)]);
    assert_eq!(
        generators.unresolved_components(&edge, &classes, 45),
        ["component 1: unresolved face class or local identifier (instance Some(33104), local Some(2))"]
    );
    edge.components.remove(1);
    assert_eq!(
        generators.unresolved_components(&edge, &classes, 45),
        ["component path does not have four face entries"]
    );
}

#[test]
fn unstated_generator_is_removed_before_path_reporting() {
    let classes = SurfaceClasses::for_test(0x814e, 0x814b);
    let generators = SideGenerators::default()
        .with_face(45, 4, entity("four"))
        .retain_stated(|_| false);
    let edge = path([(0x814e, 4), (0x814b, 0), (0x814b, 1), (0x814b, 0)]);
    assert_eq!(
        generators.unresolved_components(&edge, &classes, 45),
        ["component 0: side face 4 has no unique sketch generator"]
    );
    assert!(generators.into_stated(|_| true).is_empty());
}

#[test]
fn four_face_entries_with_references_report_references() {
    let classes = SurfaceClasses::for_test(0x814e, 0x814b);
    let generators = SideGenerators::default().with_face(45, 4, entity("four"));
    let mut edge = path([(0x814e, 4), (0x814b, 0), (0x814b, 1), (0x814b, 0)]);
    edge.references.push(edge.components.clone());
    assert_eq!(
        generators.unresolved_components(&edge, &classes, 45),
        ["component path carries edge references"]
    );
}

#[test]
fn object_links_join_a_polygon_in_creation_order() {
    let lines = square();
    let records = [
        record(0, 4, Some(lines[0])),
        record(0, 3, Some(lines[2])),
        record(0, 2, Some(lines[1])),
        record(0, 0, Some(lines[3])),
    ];
    let links = [(1, 2), (2, 3), (3, 4), (4, 0)];
    // Side identifier 1 is never a stored side word (a +84 value of 1 is the
    // direct-form selector); the first record takes it as the one left over.
    assert_eq!(
        super::linked_polygon_faces(&records, &ids(&[1, 2, 3, 4]), &links),
        Some(vec![Some(1), Some(4), Some(3), Some(2)])
    );
    let mut broken = links;
    broken[1].1 = 4;
    assert_eq!(
        super::linked_polygon_faces(&records, &ids(&[1, 2, 3, 4]), &broken),
        None
    );
    let mut open = records.clone();
    open[3].read = Some(([4.0, 4.0], [5.0, 4.0], entity("open")));
    assert_eq!(
        super::linked_polygon_faces(&open, &ids(&[1, 2, 3, 4]), &links),
        None
    );
    assert_eq!(
        super::linked_polygon_faces(&records, &ids(&[1, 2, 3, 4, 5]), &links),
        None
    );
}

#[test]
fn inline_identity_reuse_leaves_one_end_face_cell() {
    let mut lane = surface_lane(0x814e, 0x814b);
    lane.generated_surface_identities = vec![
        identity(231, None, 6),
        identity(300, Some(0x814e), 6),
        identity(320, Some(0x814e), 2),
        identity(400, Some(0x814b), 1),
    ];
    // The two declared classes pair with the two cells in turn, so the end
    // cell is stated, not assumed.
    let classes = SurfaceClasses::of(&lane, None).expect("declared classes pair with cells");
    assert_eq!((classes.side, classes.end), (0x814e, 0x814b));
    assert!(!classes.assumed);
    lane.generated_surface_identities
        .push(identity(420, Some(0x8150), 3));
    assert!(SurfaceClasses::of(&lane, None).is_none());
}

#[test]
fn an_end_class_without_its_inline_identity_takes_the_one_unbound_cell_as_assumed() {
    // Four declared classes and two cells do not pair, so the end class,
    // whose first identity the lane does not hold inline, takes the one cell
    // no other class binds.
    let mut lane = surface_lane(0x814e, 0x814b);
    lane.classes.push(class(500, "moSimpleSurfIdRep_c"));
    lane.classes.push(class(600, "moFilletSurfIdRep_c"));
    lane.generated_surface_identities = vec![
        identity(231, None, 6),
        identity(300, Some(0x814e), 6),
        identity(320, Some(0x814e), 2),
        identity(400, Some(0x814b), 1),
        identity(527, None, 9),
        identity(627, None, 10),
    ];
    let classes = SurfaceClasses::of(&lane, None).expect("one unbound end cell");
    assert_eq!((classes.side, classes.end), (0x814e, 0x814b));
    assert!(classes.assumed);
    lane.generated_surface_identities
        .push(identity(700, Some(0x8150), 3));
    assert!(SurfaceClasses::of(&lane, None).is_none());
}

#[test]
fn a_direct_form_record_gives_an_object_linked_list_no_side_word() {
    let direct = LineSides {
        state: 0,
        next_side: None,
    };
    assert_eq!(super::linked_next_side(Some(direct), Some(1)), None);
    let stated = LineSides {
        state: 0,
        next_side: Some(2),
    };
    assert_eq!(super::linked_next_side(Some(stated), Some(2)), Some(2));
    assert_eq!(super::linked_next_side(None, Some(3)), Some(3));
    assert_eq!(super::linked_next_side(None, None), None);
}

#[test]
fn cached_result_classes_do_not_take_repeated_cells() {
    let mut lane = surface_lane(0x8120, 0x8110);
    lane.generated_surface_identities.extend([
        identity(420, Some(0x8110), 0),
        identity(440, Some(0x8120), 6),
    ]);
    let result = class(500, "moFilletSurfIdRep_c");
    let first = result.offset + 8 + u64::try_from(result.name.len()).expect("name length fits");
    lane.classes.push(result);
    lane.generated_surface_identities
        .push(identity(first, None, 9));
    let classes = SurfaceClasses::of(&lane, None).expect("inline identity joins");
    assert_eq!((classes.side, classes.end), (0x8120, 0x8110));
    assert!(!classes.assumed);
}

#[test]
fn one_reference_per_face_preserves_the_complete_generator_path() {
    let classes = SurfaceClasses::for_test(0x8120, 0x8110);
    let generators = SideGenerators::default().with_face(45, 7, entity("side"));
    let mut edge = path([(0x8120, 7), (0x8110, 0), (0x8110, 1), (0x8110, 0)]);
    edge.references = edge
        .components
        .iter()
        .cloned()
        .map(|entry| vec![entry])
        .collect();
    assert!(generators
        .unresolved_components(&edge, &classes, 45)
        .is_empty());
    edge.references.swap(0, 1);
    assert_eq!(
        generators.unresolved_components(&edge, &classes, 45),
        ["component path carries edge references"]
    );
}

#[test]
fn a_zero_tail_geometry_line_keeps_all_extrusion_generators() {
    use crate::design_read::sketches::{SketchEntity, SketchGeometry, SketchGeometryDefinition};
    use crate::layout::current_extended_zero_tail_92_profile_curve as tail;
    use crate::records::{SketchInputEntity, SketchInputKind};
    use cadmpeg_ir::{math::Point2, units::FinitePoint2};

    let mut lane = surface_lane(0x8120, 0x8110);
    lane.generated_surface_identities = vec![
        identity(128, None, 0),
        identity(231, None, 6),
        identity(300, Some(0x8120), 7),
        identity(320, Some(0x8120), 8),
        identity(340, Some(0x8120), 9),
        identity(400, Some(0x8110), 1),
    ];
    let terminal = 3 * tail::LEN;
    let mut bytes = vec![0; 4 * tail::LEN];
    let payload = &mut bytes[terminal..];
    payload[..5].copy_from_slice(super::super::SKETCH_MARKER);
    payload[tail::HEADER..tail::NATIVE_KIND].copy_from_slice(&tail::HEADER_VALUE);
    payload[tail::NATIVE_KIND..tail::NATIVE_KIND + 4].copy_from_slice(&1u32.to_le_bytes());
    payload[tail::PROFILE_LOCUS..tail::ROLE].copy_from_slice(&[5, 0, 1, 0]);
    payload[tail::ROLE..tail::STATE].copy_from_slice(&tail::ROLE_VALUE.to_le_bytes());
    payload[tail::STATE..tail::SELECTOR].copy_from_slice(&tail::STATE_VALUE.to_le_bytes());
    payload[tail::SELECTOR..tail::SELECTOR + 8].copy_from_slice(&tail::SELECTOR_VALUE);
    payload[tail::STATE_SCALAR..tail::ZERO_ENDPOINT_PREFIX]
        .copy_from_slice(&tail::STATE_SCALAR_VALUE.to_le_bytes());
    payload[tail::ENDPOINT_SECOND..tail::ENDPOINT_SELECTOR].copy_from_slice(&1u16.to_le_bytes());
    payload[tail::ENDPOINT_SELECTOR..tail::SIGNED_SELECTOR]
        .copy_from_slice(&tail::ENDPOINT_SELECTOR_VALUE.to_le_bytes());
    payload[tail::SIGNED_SELECTOR..tail::ZERO_TAIL]
        .copy_from_slice(&tail::SIGNED_SELECTOR_VALUE.to_le_bytes());
    lane.native_payload = bytes.into();
    let sketch = SketchId::mint("synthetic:test:sketch#polygon").unwrap();
    let mut entities = Vec::new();
    for (index, (start, end)) in (0u32..).zip(square()) {
        let name = format!("line-{index}");
        let mut marker = SketchInputEntity::new(
            name.clone(),
            "lane",
            0,
            u64::from(index) * u64::try_from(tail::LEN).expect("record length fits"),
            SketchInputKind::LineOrCircle,
        );
        marker.feature_ref = Some("profile".into());
        if index < 3 {
            marker.line_sides = Some(LineSides {
                state: 0,
                next_side: Some(7 + index),
            });
        }
        lane.sketch_entities.push(marker);
        let point = |[u, v]: [f64; 2]| FinitePoint2::new(Point2::new(u, v)).unwrap();
        let geometry = SketchGeometry::from_parts(SketchGeometryDefinition::Line {
            start: point(start),
            end: point(end),
        })
        .unwrap();
        entities.push(
            SketchEntity::new(entity(&name), sketch.clone(), geometry).with_native_ref(Some(name)),
        );
    }
    let markers = lane
        .sketch_entities
        .iter()
        .map(|marker| (marker.id(), (&lane, marker)))
        .collect();
    let refs = entities.iter().collect::<Vec<_>>();
    let mut generators = SideGenerators::default();
    generators.extrusion(45, &refs, &markers, &super::LaneTagClasses::new());
    for (index, entity) in (0u32..).zip(entities.iter()) {
        assert_eq!(generators.generator(45, 6 + index), Some(entity.id()));
    }
}
