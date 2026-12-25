use crate::test_support::history::bare_lane;
use crate::test_support::records::input_class;
use std::collections::{BTreeSet, HashMap, HashSet};

use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};

use super::{join, polygon_faces, Record, SideGenerators, SurfaceClasses};
use crate::design_read::sketches::{SketchEntity, SketchGeometry, SketchGeometryDefinition};
use crate::records::{
    FeatureInputClass, FeatureInputComponentPathEntry, FeatureInputGeneratedSurfaceIdentity,
    FeatureInputLane, LineSides, SketchInputEntity, SketchInputKind,
};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::units::FinitePoint2;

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

/// The line from `start` to `end` as the entity `name` and its lane marker at
/// `offset`.
fn profile_line(
    sketch: &SketchId,
    name: &str,
    offset: u64,
    start: [f64; 2],
    end: [f64; 2],
) -> (SketchInputEntity, SketchEntity) {
    let point = |[u, v]: [f64; 2]| FinitePoint2::new(Point2::new(u, v)).unwrap();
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
}

/// Puts the markers of `items` in the profile of `lane` and derives the side
/// generators of extrusion 45 over their entities.
fn extrusion_over(
    lane: &mut FeatureInputLane,
    items: &[(SketchInputEntity, SketchEntity)],
    tags: &super::LaneTagClasses,
    outside_profile: &HashSet<SketchEntityId>,
) -> SideGenerators {
    for (marker, _) in items {
        let mut marker = marker.clone();
        marker.feature_ref = Some("profile".into());
        lane.sketch_entities.push(marker);
    }
    let entities = items.iter().map(|(_, entity)| entity).collect::<Vec<_>>();
    let markers = lane
        .sketch_entities
        .iter()
        .map(|marker| (marker.id(), (&*lane, marker)))
        .collect();
    let mut generators = SideGenerators::default();
    generators.extrusion(
        45,
        &entities,
        &markers,
        (tags, &[]),
        outside_profile,
        &mut std::collections::HashMap::new(),
    );
    generators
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
    input_class(&format!("class-{offset}"), "lane", offset, name)
}

/// An end-face class declared at 100 and a side-face class at 200, each with
/// its first identity inline, then identities that carry the classes' cells.
fn surface_lane(side: u16, end: u16) -> FeatureInputLane {
    let mut lane = bare_lane("lane");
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
fn a_face_with_two_generators_has_none() {
    let generators = SideGenerators::default()
        .with_face(45, 4, entity("a"))
        .with_face(45, 4, entity("b"));
    assert_eq!(generators.generator(45, 4), None);
    assert!(generators.into_stated(|_| true).is_empty());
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

#[test]
fn duplicate_side_claim_in_sketch_list_emits_no_ambiguous_generator() {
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
    let items = [first, second]
        .into_iter()
        .enumerate()
        .map(|(index, offset)| {
            let name = format!("dup-{index}");
            profile_line(&sketch, &name, offset, [0.0, 0.0], [10.0, 0.0])
        })
        .collect::<Vec<_>>();
    let generators = extrusion_over(
        &mut lane,
        &items,
        &super::LaneTagClasses::new(),
        &HashSet::new(),
    );
    assert_eq!(generators.generator(45, 2), None);
}
