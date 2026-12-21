use std::collections::{BTreeSet, HashMap};

use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};

use super::{join, polygon_faces, profile_sketches, Record, SideGenerators, SurfaceClasses};
use crate::design_read::nodes::{Node, Role};
use crate::design_read::sketches::{Sketch, SketchEntityUse, SketchPlacement};
use crate::design_read::DesignRead;
use crate::records::{
    FeatureInputClass, FeatureInputComponentPathEntry, FeatureInputGeneratedSurfaceIdentity,
    FeatureInputLane, LineSides,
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
    assert_eq!(classes.side_cell(0x814e), Some(true));
    assert_eq!(classes.side_cell(0x814b), Some(false));
    assert_eq!(classes.side_cell(0x8150), None);
}

#[test]
fn the_first_inline_identity_of_the_side_class_is_a_side_face() {
    let lane = surface_lane(0x814e, 0x814b);
    let classes = SurfaceClasses::of(&lane, None).expect("classes");
    let sides = lane
        .generated_surface_identities
        .iter()
        .filter(|identity| classes.is_side(identity) == Some(true))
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
    assert_eq!(
        (classes.side_cell(0x814e), classes.side_cell(0x814b)),
        (Some(true), Some(false))
    );
}

#[test]
fn a_cell_with_no_declared_class_states_no_classes() {
    let mut lane = surface_lane(0x814e, 0x814b);
    lane.generated_surface_identities
        .push(identity(500, Some(0x8150), 3));
    assert_eq!(SurfaceClasses::of(&lane, None), None);
}

#[test]
fn a_class_declared_after_the_first_use_of_every_cell_takes_none() {
    // The end-face class holds no inline identity, so the declared classes
    // pair with the cells; a blend's own surface class declared after them
    // names no cell and leaves the pairing intact.
    let mut lane = surface_lane(0x814e, 0x814b);
    lane.generated_surface_identities.remove(0);
    lane.classes.push(class(500, "moFilletSurfIdRep_c"));
    let classes = SurfaceClasses::of(&lane, None).expect("classes");
    assert_eq!(
        (classes.side_cell(0x814e), classes.side_cell(0x814b)),
        (Some(true), Some(false))
    );
    // Declared before the last first use, the class takes a turn and the
    // classes no longer pair with the cells.
    lane.classes.pop();
    lane.classes.push(class(250, "moFilletSurfIdRep_c"));
    assert_eq!(SurfaceClasses::of(&lane, None), None);
}

/// The classes of hop tags `classes`, by map index.
fn tag_classes(classes: &[(u16, &str)]) -> HashMap<u16, String> {
    classes
        .iter()
        .map(|(tag, class)| (*tag, (*class).to_owned()))
        .collect()
}

#[test]
fn hop_tags_name_the_cells_where_the_declarations_do_not_pair() {
    // A cell of a class that the lane does not declare defeats the
    // declaration-order pairing.
    let mut lane = surface_lane(0x814e, 0x814b);
    lane.generated_surface_identities
        .push(identity(500, Some(0x8150), 3));
    assert_eq!(SurfaceClasses::of(&lane, None), None);
    let tags = tag_classes(&[
        (0x14e, "moFromSktEntSurfIdRep_c"),
        (0x14b, "moEndFaceSurfIdRep_c"),
        (0x150, "moFromSktEnt3IntSurfIdRep_c"),
    ]);
    let classes = SurfaceClasses::of(&lane, Some(&tags)).expect("tagged classes");
    assert!(!classes.assumed);
    assert_eq!(classes.side_cell(0x814e), Some(true));
    assert_eq!(classes.side_cell(0x8150), Some(true));
    assert_eq!(classes.side_cell(0x814b), Some(false));
    let sides = lane
        .generated_surface_identities
        .iter()
        .filter(|identity| classes.is_side(identity) == Some(true))
        .map(|identity| identity.local_identity)
        .collect::<BTreeSet<_>>();
    assert_eq!(sides, ids(&[2, 3, 4, 6]));
    // A tag the hops do not name leaves its cell without a class.
    let tags = tag_classes(&[
        (0x14e, "moFromSktEntSurfIdRep_c"),
        (0x14b, "moEndFaceSurfIdRep_c"),
    ]);
    let classes = SurfaceClasses::of(&lane, Some(&tags)).expect("tagged classes");
    assert_eq!(classes.side_cell(0x8150), None);
    let unnamed = lane.generated_surface_identities.last().expect("identity");
    assert_eq!(classes.is_side(unnamed), None);
}

#[test]
fn a_declared_side_class_needs_its_inline_identity_for_tagged_classes() {
    let mut lane = surface_lane(0x814e, 0x814b);
    lane.generated_surface_identities
        .retain(|identity| identity.offset != 231);
    lane.generated_surface_identities
        .push(identity(500, Some(0x8150), 3));
    let tags = tag_classes(&[
        (0x14e, "moFromSktEntSurfIdRep_c"),
        (0x14b, "moEndFaceSurfIdRep_c"),
        (0x150, "moFromSktEnt3IntSurfIdRep_c"),
    ]);
    assert_eq!(SurfaceClasses::of(&lane, Some(&tags)), None);
    // No side-face cell, no classes.
    let tags = tag_classes(&[(0x14b, "moEndFaceSurfIdRep_c")]);
    let mut lane = surface_lane(0x814e, 0x814b);
    lane.generated_surface_identities
        .push(identity(500, Some(0x8150), 3));
    assert_eq!(SurfaceClasses::of(&lane, Some(&tags)), None);
}

#[test]
fn a_cell_first_used_before_its_declaration_states_no_classes() {
    let mut lane = surface_lane(0x814e, 0x814b);
    lane.generated_surface_identities[2].offset = 150;
    assert_eq!(SurfaceClasses::of(&lane, None), None);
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
fn an_unstated_generator_is_removed() {
    let generators = SideGenerators::default()
        .with_face(45, 4, entity("four"))
        .retain_stated(|_| false);
    assert_eq!(generators.generator(45, 4), None);
    assert!(generators.into_stated(|_| true).is_empty());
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
    assert_eq!(
        (classes.side_cell(0x814e), classes.side_cell(0x814b)),
        (Some(true), Some(false))
    );
    assert!(!classes.assumed);
    lane.generated_surface_identities
        .push(identity(420, Some(0x8150), 3));
    assert!(SurfaceClasses::of(&lane, None).is_none());
}

#[test]
fn an_end_class_without_its_inline_identity_takes_the_one_unbound_cell_as_assumed() {
    // Four classes declared before the last first use of a cell and two
    // cells do not pair, so the end class, whose first identity the lane
    // does not hold inline, takes the one cell no other class binds.
    let mut lane = surface_lane(0x814e, 0x814b);
    lane.classes.push(class(250, "moSimpleSurfIdRep_c"));
    lane.classes.push(class(350, "moFilletSurfIdRep_c"));
    lane.generated_surface_identities = vec![
        identity(231, None, 6),
        identity(277, None, 9),
        identity(300, Some(0x814e), 6),
        identity(320, Some(0x814e), 2),
        identity(377, None, 10),
        identity(400, Some(0x814b), 1),
    ];
    let classes = SurfaceClasses::of(&lane, None).expect("one unbound end cell");
    assert_eq!(
        (classes.side_cell(0x814e), classes.side_cell(0x814b)),
        (Some(true), Some(false))
    );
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
    assert_eq!(
        (classes.side_cell(0x8120), classes.side_cell(0x8110)),
        (Some(true), Some(false))
    );
    assert!(!classes.assumed);
}

/// The generators that the extrusion of a square whose last line is a
/// zero-tail geometry line states, with `extra` identities in its lane and
/// `tags` the classes its hops give their tags.
fn zero_tail_generators(
    extra: Vec<FeatureInputGeneratedSurfaceIdentity>,
    tags: &super::LaneTagClasses,
) -> (SideGenerators, Vec<SketchEntityId>) {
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
    lane.generated_surface_identities.extend(extra);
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
    generators.extrusion(
        45,
        &refs,
        &markers,
        (tags, &[]),
        &std::collections::HashSet::new(),
        &mut std::collections::HashMap::new(),
    );
    let ids = entities.iter().map(|entity| entity.id().clone()).collect();
    (generators, ids)
}

#[test]
fn a_zero_tail_geometry_line_keeps_all_extrusion_generators() {
    let (generators, entities) = zero_tail_generators(Vec::new(), &super::LaneTagClasses::new());
    for (index, entity) in (0u32..).zip(&entities) {
        assert_eq!(generators.generator(45, 6 + index), Some(entity));
    }
}

#[test]
fn an_extrusion_joins_its_sides_only_where_every_cell_of_its_identities_has_a_class() {
    // A third cell, of a class that the lane does not declare, defeats the
    // declaration-order pairing; the hop tags name it an end-face class.
    let extra = vec![identity(500, Some(0x8130), 1)];
    let tags = |classes: &[(u16, &str)]| {
        super::LaneTagClasses::from([(
            "lane".to_owned(),
            classes
                .iter()
                .map(|(tag, class)| (*tag, (*class).to_owned()))
                .collect(),
        )])
    };
    let named = tags(&[
        (0x120, "moFromSktEntSurfIdRep_c"),
        (0x110, "moEndFaceSurfIdRep_c"),
        (0x130, "moEndFace3IntSurfIdRep_c"),
    ]);
    let (generators, entities) = zero_tail_generators(extra.clone(), &named);
    for (index, entity) in (0u32..).zip(&entities) {
        assert_eq!(generators.generator(45, 6 + index), Some(entity));
    }
    // With the third cell unnamed, a side face could be missing from the
    // extrusion's sides, so the join states nothing.
    let unnamed = tags(&[
        (0x120, "moFromSktEntSurfIdRep_c"),
        (0x110, "moEndFaceSurfIdRep_c"),
    ]);
    let (generators, _) = zero_tail_generators(extra, &unnamed);
    assert!(generators.into_stated(|_| true).is_empty());
}

fn push_head(buf: &mut Vec<u8>, current: bool, locus: [u8; 4], state: u16, selector: u16) {
    buf.extend_from_slice(&[0xff, 0xff, 0x1f, 0x00, 0x03, 0, 0, 0, 0, 0, 0, 0, 0]);
    buf.extend_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
    buf.extend_from_slice(&[0; 6]);
    buf.extend_from_slice(&locus);
    buf.extend_from_slice(&1u16.to_le_bytes());
    buf.extend_from_slice(&state.to_le_bytes());
    buf.extend_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf.extend_from_slice(&selector.to_le_bytes());
    buf.extend_from_slice(&[0; 17]);
    if current {
        buf.extend_from_slice(&[0; 8]);
    }
}

fn push_planar_point(buf: &mut Vec<u8>, current: bool, [u, v]: [f64; 2]) -> u64 {
    let offset = u64::try_from(buf.len()).unwrap();
    push_head(buf, current, [0x04, 0x00, 0x02, 0x00], 1, 4);
    buf.extend_from_slice(&0x1eu16.to_le_bytes());
    buf.extend_from_slice(&u.to_le_bytes());
    buf.extend_from_slice(&v.to_le_bytes());
    buf.extend_from_slice(&[0u8; 70]);
    offset
}

fn push_list_header_14(buf: &mut Vec<u8>, count: u32, w4: u16, w6: u32, w10: u32) {
    buf.extend_from_slice(&count.to_le_bytes());
    buf.extend_from_slice(&w4.to_le_bytes());
    buf.extend_from_slice(&w6.to_le_bytes());
    buf.extend_from_slice(&w10.to_le_bytes());
}

fn push_line_record(
    buf: &mut Vec<u8>,
    current: bool,
    locus: [u8; 4],
    sketch_state: u16,
    endpoints: [u16; 2],
    tail: Option<(u32, u32)>,
) -> u64 {
    let offset = u64::try_from(buf.len()).unwrap();
    push_head(buf, current, locus, sketch_state, 4);
    buf.extend_from_slice(&endpoints[0].to_le_bytes());
    buf.extend_from_slice(&endpoints[1].to_le_bytes());
    buf.extend_from_slice(&1u32.to_le_bytes());
    buf.extend_from_slice(&(-1.0f64).to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes());
    match tail {
        Some((next_side, identity)) => {
            buf.extend_from_slice(&next_side.to_le_bytes());
            buf.extend_from_slice(&identity.to_le_bytes());
        }
        None => {
            buf.extend_from_slice(&0u32.to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes());
        }
    }
    offset
}

fn push_arc_record(
    buf: &mut Vec<u8>,
    current: bool,
    endpoints: [u16; 2],
    center: u16,
    sense: i32,
    next_side: u32,
    identity: u32,
) -> u64 {
    let offset = u64::try_from(buf.len()).unwrap();
    push_head(buf, current, [0x04, 0x00, 0x02, 0x00], 1, 4);
    buf.extend_from_slice(&endpoints[0].to_le_bytes());
    buf.extend_from_slice(&endpoints[1].to_le_bytes());
    buf.extend_from_slice(&1u32.to_le_bytes());
    buf.extend_from_slice(&(-1.0f64).to_le_bytes());
    buf.extend_from_slice(&sense.to_le_bytes());
    buf.extend_from_slice(&center.to_le_bytes());
    for _ in 0..4 {
        buf.extend_from_slice(&(-2i32).to_le_bytes());
    }
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf.extend_from_slice(&next_side.to_le_bytes());
    buf.extend_from_slice(&identity.to_le_bytes());
    offset
}

#[test]
fn legacy_84_byte_lines_on_locus_05_00_01_00_and_pre14_join_side_faces() {
    use crate::design_read::sketches::{SketchEntity, SketchGeometry, SketchGeometryDefinition};
    use crate::records::{SketchInputEntity, SketchInputKind};
    use cadmpeg_ir::{math::Point2, units::FinitePoint2};
    use std::collections::HashSet;

    let mut lane = surface_lane(0x8120, 0x8110);
    lane.generated_surface_identities = vec![
        identity(128, None, 0),
        identity(231, None, 1),
        identity(300, Some(0x8120), 1),
        identity(320, Some(0x8120), 2),
        identity(340, Some(0x8120), 3),
        identity(360, Some(0x8120), 4),
        identity(400, Some(0x8110), 0),
    ];
    let corners = [[0.0, 0.0], [0.01, 0.0], [0.01, 0.01], [0.0, 0.01]];
    let mut payload = Vec::new();
    push_list_header_14(&mut payload, 4, 0, 0, 0);
    for point in corners {
        push_planar_point(&mut payload, false, point);
    }
    push_list_header_14(&mut payload, 4, 0, 3, 1);
    let offs = [
        push_line_record(
            &mut payload,
            false,
            [0x05, 0x00, 0x01, 0x00],
            1,
            [0, 1],
            Some((2, 2)),
        ),
        push_line_record(
            &mut payload,
            false,
            [0x05, 0x00, 0x01, 0x00],
            1,
            [1, 2],
            Some((1, 3)),
        ),
        push_line_record(
            &mut payload,
            false,
            [0x05, 0x00, 0x01, 0x00],
            1,
            [2, 3],
            Some((4, 4)),
        ),
        push_line_record(
            &mut payload,
            false,
            [0x05, 0x00, 0x01, 0x00],
            1,
            [3, 0],
            Some((0, 0)),
        ),
    ];
    lane.native_payload = payload.into();
    let sketch = SketchId::mint("synthetic:test:sketch#legacy").unwrap();
    let point = |[u, v]: [f64; 2]| FinitePoint2::new(Point2::new(u, v)).unwrap();
    let mut entities = Vec::new();
    for (index, ((offset, start), end)) in offs
        .into_iter()
        .zip(corners)
        .zip(corners.iter().cycle().skip(1).copied())
        .enumerate()
    {
        let name = format!("legacy-line-{index}");
        let mut marker = SketchInputEntity::new(
            name.clone(),
            "lane",
            0,
            offset,
            SketchInputKind::LineOrCircle,
        );
        marker.feature_ref = Some("profile".into());
        lane.sketch_entities.push(marker);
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
    generators.extrusion(
        45,
        &refs,
        &markers,
        (&super::LaneTagClasses::new(), &[]),
        &HashSet::new(),
        &mut std::collections::HashMap::new(),
    );
    assert_eq!(generators.generator(45, 3), Some(entities[0].id()));
    assert_eq!(generators.generator(45, 2), Some(entities[1].id()));
    assert_eq!(generators.generator(45, 1), Some(entities[2].id()));
    assert_eq!(generators.generator(45, 4), Some(entities[3].id()));
}

#[test]
fn terminal_90_byte_line_then_pre14_arc_list_joins_lines_and_arcs() {
    use crate::design_read::sketches::{SketchEntity, SketchGeometry, SketchGeometryDefinition};
    use crate::records::{SketchInputEntity, SketchInputKind};
    use cadmpeg_ir::{
        math::Point2,
        scalar::{Angle, PositiveLength},
        units::FinitePoint2,
    };
    use std::collections::HashSet;

    let mut lane = surface_lane(0x8120, 0x8110);
    lane.generated_surface_identities = vec![
        identity(128, None, 0),
        identity(231, None, 1),
        identity(300, Some(0x8120), 1),
        identity(320, Some(0x8120), 2),
        identity(340, Some(0x8120), 3),
        identity(360, Some(0x8120), 4),
        identity(380, Some(0x8120), 5),
        identity(400, Some(0x8110), 0),
    ];
    let mut payload = Vec::new();
    push_list_header_14(&mut payload, 5, 0, 0, 0);
    for p in [
        [0.0, 0.0],
        [0.02, 0.0],
        [0.02, 0.01],
        [0.0, 0.01],
        [0.02, 0.005],
    ] {
        push_planar_point(&mut payload, true, p);
    }
    push_list_header_14(&mut payload, 4, 0, 0, 0);
    let outside_off = push_line_record(
        &mut payload,
        true,
        [0x04, 0x00, 0x02, 0x00],
        0,
        [0, 1],
        Some((2, 9)),
    );
    let l0_off = push_line_record(
        &mut payload,
        true,
        [0x05, 0x00, 0x01, 0x00],
        1,
        [0, 1],
        Some((4, 3)),
    );
    let l1_off = push_line_record(
        &mut payload,
        true,
        [0x05, 0x00, 0x01, 0x00],
        1,
        [2, 3],
        Some((1, 4)),
    );
    let l2_off = push_line_record(
        &mut payload,
        true,
        [0x04, 0x00, 0x02, 0x00],
        1,
        [3, 0],
        None,
    );
    push_list_header_14(&mut payload, 2, 0, 3, 1);
    let a0_off = push_arc_record(&mut payload, true, [1, 2], 4, 1, 5, 2);
    let a1_off = push_arc_record(&mut payload, true, [3, 0], 4, -1, 0, 0);
    lane.native_payload = payload.into();

    let sketch = SketchId::mint("synthetic:test:sketch#mixed").unwrap();
    let point = |[u, v]: [f64; 2]| FinitePoint2::new(Point2::new(u, v)).unwrap();
    let line = |name: &str, offset: u64, start, end| {
        let marker = SketchInputEntity::new(
            name.to_owned(),
            "lane",
            0,
            offset,
            SketchInputKind::LineOrCircle,
        );
        let geometry = SketchGeometry::from_parts(SketchGeometryDefinition::Line {
            start: point(start),
            end: point(end),
        })
        .unwrap();
        (
            marker,
            SketchEntity::new(entity(name), sketch.clone(), geometry)
                .with_native_ref(Some(name.to_owned())),
        )
    };
    let arc = |name: &str, offset: u64, start_rad: f64, end_rad: f64| {
        let marker =
            SketchInputEntity::new(name.to_owned(), "lane", 0, offset, SketchInputKind::Arc);
        let geometry = SketchGeometry::from_parts(SketchGeometryDefinition::Arc {
            center: point([20.0, 5.0]),
            radius: PositiveLength::new(5.0).unwrap(),
            start_angle: Angle::new(start_rad).unwrap(),
            end_angle: Angle::new(end_rad).unwrap(),
        })
        .unwrap();
        (
            marker,
            SketchEntity::new(entity(name), sketch.clone(), geometry)
                .with_native_ref(Some(name.to_owned())),
        )
    };
    let mut items = vec![
        line("outside", outside_off, [0.0, 0.0], [20.0, 0.0]),
        line("l0", l0_off, [0.0, 0.0], [20.0, 0.0]),
        line("l1", l1_off, [20.0, 10.0], [0.0, 10.0]),
        line("l2", l2_off, [0.0, 10.0], [0.0, 0.0]),
        arc(
            "a0",
            a0_off,
            -std::f64::consts::FRAC_PI_2,
            std::f64::consts::FRAC_PI_2,
        ),
        arc(
            "a1",
            a1_off,
            std::f64::consts::FRAC_PI_2,
            -std::f64::consts::FRAC_PI_2,
        ),
    ];
    for (marker, _) in &mut items {
        marker.feature_ref = Some("profile".into());
        lane.sketch_entities.push(marker.clone());
    }
    let entities = items.iter().map(|(_, entity)| entity).collect::<Vec<_>>();
    let outside_profile = HashSet::from([entity("outside")]);
    let markers = lane
        .sketch_entities
        .iter()
        .map(|marker| (marker.id(), (&lane, marker)))
        .collect();
    let mut generators = SideGenerators::default();
    generators.extrusion(
        45,
        &entities,
        &markers,
        (&super::LaneTagClasses::new(), &[]),
        &outside_profile,
        &mut std::collections::HashMap::new(),
    );
    assert_eq!(generators.generator(45, 2), Some(&entity("l0")));
    assert_eq!(generators.generator(45, 4), Some(&entity("l1")));
    assert_eq!(generators.generator(45, 1), Some(&entity("l2")));
    assert_eq!(generators.generator(45, 3), Some(&entity("a0")));
    assert_eq!(generators.generator(45, 5), Some(&entity("a1")));
}

#[test]
fn duplicate_side_claim_in_sketch_list_emits_no_ambiguous_generator() {
    use crate::design_read::sketches::{SketchEntity, SketchGeometry, SketchGeometryDefinition};
    use crate::records::{SketchInputEntity, SketchInputKind};
    use cadmpeg_ir::{math::Point2, units::FinitePoint2};
    use std::collections::HashSet;

    let mut lane = surface_lane(0x8120, 0x8110);
    lane.generated_surface_identities = vec![
        identity(128, None, 0),
        identity(231, None, 1),
        identity(300, Some(0x8120), 2),
        identity(320, Some(0x8120), 3),
        identity(400, Some(0x8110), 0),
    ];
    let mut payload = Vec::new();
    push_list_header_14(&mut payload, 2, 0, 0, 0);
    push_planar_point(&mut payload, true, [0.0, 0.0]);
    push_planar_point(&mut payload, true, [0.01, 0.0]);
    push_list_header_14(&mut payload, 2, 0, 2, 1);
    let first = push_line_record(
        &mut payload,
        true,
        [0x04, 0x00, 0x02, 0x00],
        1,
        [0, 1],
        Some((2, 2)),
    );
    let second = push_line_record(
        &mut payload,
        true,
        [0x04, 0x00, 0x02, 0x00],
        1,
        [1, 0],
        Some((0, 0)),
    );
    lane.native_payload = payload.into();
    let sketch = SketchId::mint("synthetic:test:sketch#dup").unwrap();
    let point = |[u, v]: [f64; 2]| FinitePoint2::new(Point2::new(u, v)).unwrap();
    let mut entities = Vec::new();
    for (index, offset) in [first, second].into_iter().enumerate() {
        let name = format!("dup-{index}");
        let mut marker = SketchInputEntity::new(
            name.clone(),
            "lane",
            0,
            offset,
            SketchInputKind::LineOrCircle,
        );
        marker.feature_ref = Some("profile".into());
        lane.sketch_entities.push(marker);
        let geometry = SketchGeometry::from_parts(SketchGeometryDefinition::Line {
            start: point([0.0, 0.0]),
            end: point([10.0, 0.0]),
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
    generators.extrusion(
        45,
        &refs,
        &markers,
        (&super::LaneTagClasses::new(), &[]),
        &HashSet::new(),
        &mut std::collections::HashMap::new(),
    );
    assert_eq!(generators.generator(45, 2), None);
}
