// SPDX-License-Identifier: Apache-2.0
use std::f64::consts::{FRAC_PI_2, PI};

use super::super::tests::{
    block, corners_of, pierced, rectangle, rings, step_history, Case, Face, STREAM,
};
use super::*;
use crate::design::extrude_travel::TravelEnd;
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::design::scope_histories::ScopeHistories;
use crate::design::sketches::{SketchEntity, SketchEntityUse, SketchGeometry};
use crate::design::test_support::empty_sketch;
use crate::test_support::extrusion::{extrusion, group};
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignOccurrencePlace;
use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::sketch_placement::{
    DesignSketchFrame, DesignSketchFrameForm, SketchPlacementMatrix,
};
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;

const GROUP: u32 = 120;
/// The Sketch of the picked regions, and the one of the lost members.
const SKETCHES: [u32; 2] = [42, 43];

type Square = ([i32; 2], [i32; 2]);

const FIRST: Square = ([2, 5], [2, 5]);
const SECOND: Square = ([6, 8], [1, 3]);
const THIRD: Square = ([6, 8], [5, 7]);

/// An Extrude with one member that selects `picked`, and a lost member for each
/// of `lost`, which has that number of curves in each ring of its one region.
struct Group {
    case: Case,
    before: Vec<Face>,
    after: Vec<Face>,
    picked: Vec<Square>,
    lost: Vec<Vec<u64>>,
    /// The heights of the planes of the two Sketches.
    heights: [f64; 2],
    is_placed: bool,
}

impl Group {
    /// A Cut down through a block, with `holes` in its result.
    fn cut(holes: &[Square], picked: &[Square], lost: &[&[u64]]) -> Self {
        Self {
            case: Case::through(TravelEnd::ThroughAll, true, &[]),
            before: block(10, [0, 9], [0, 9], [0, 9]),
            after: pierced(holes),
            picked: picked.to_vec(),
            lost: lost.iter().map(|sizes| sizes.to_vec()).collect(),
            heights: [9.0; 2],
            is_placed: false,
        }
    }

    fn read(&self) -> Option<(DesignExtrudeLostMembers, Vec<LossNote>)> {
        let history = step_history(&self.before, &self.after);
        let placements = SKETCHES.map(placement);
        let (sketch, entities) = sketched(&placements[0], self.heights[0], &self.picked);
        let (other, _) = sketched(&placements[1], self.heights[1], &[]);
        let picks = (0..).zip(&self.picked).map(|(index, _)| index).collect();
        let profile = PlanarProfileRef::sketch_profiles(sketch.id.clone(), picks).unwrap();
        let held = self.picked.iter().flat_map(|_| rings(&[4])).collect();
        let selections = std::iter::once((SKETCHES[0], held, Vec::new()))
            .chain(
                self.lost
                    .iter()
                    .map(|sizes| (SKETCHES[1], rings(sizes), vec![900])),
            )
            .zip(0..)
            .map(|((owner, groups, lost), ordinal)| selection(ordinal, owner, groups, lost))
            .collect::<Vec<_>>();
        let members = selections
            .iter()
            .map(|selection| selection.record_index)
            .collect::<Vec<_>>();
        let role = DesignConstructionOperandRole::ExtrudeProfile;
        let groups = [group(10, GROUP, &members, role)];
        let histories = [history];
        let mut scopes = [self.case.scope()];
        let found = {
            let mut made = extrusion(&scopes[0], ProfileRef::Planar(profile), self.case.travel());
            made.profile_places = self.is_placed.then(|| {
                let place = || DesignOccurrencePlace {
                    keys: Vec::new(),
                    placement: SketchPlacementMatrix::IDENTITY,
                };
                DesignProfilePlaces {
                    group_record_index: GROUP,
                    own: place(),
                    source: place(),
                }
            });
            crate::test_support::with_decode_context(|ctx| {
                read(
                    std::slice::from_ref(&made),
                    &Inputs {
                        histories: &histories,
                        scope_histories: &ScopeHistories::default(),
                        linear_tolerance: 1.0e-6,
                        angular_tolerance: 1.0e-9,
                    },
                    &Sources {
                        groups: &groups,
                        selections: &selections,
                        placements: &placements,
                        sketches: &[sketch, other],
                        resolution: ExtrudeProfileResolution {
                            entities: &entities,
                            spatial_sketches: &[],
                            spatial_entities: &[],
                            histories: &histories,
                            scope_histories: &ScopeHistories::default(),
                            linear_tolerance: 1.0e-6,
                            angular_tolerance: 1.0e-9,
                            profile_work: &ProfileGeometryWork::new(),
                            ctx,
                        },
                    },
                )
            })
        };
        let losses = found.iter().flat_map(LostMembers::losses).collect();
        state(&mut scopes, found);
        Some((scopes[0].extrude_lost_members()?.clone(), losses))
    }
}

fn placement(entity: u32) -> DesignSketchPlacement {
    DesignSketchPlacement {
        id: format!("{STREAM}:design-sketch-placement#{entity}"),
        scope_record_index: None,
        entity_id: format!("Sketch_{entity}").try_into().unwrap(),
        display_name: None,
        visibility: None,
        class_tag: "400".to_owned().try_into().unwrap(),
        record_index: entity,
        paired_class_tag: "400".to_owned().try_into().unwrap(),
        frame: DesignSketchFrame::new(0, DesignSketchFrameForm::ScopeCompact).unwrap(),
    }
}

/// A Sketch at the height `height` with one profile for each of `squares`. Its
/// axes run against those of the model.
fn sketched(
    placement: &DesignSketchPlacement,
    height: f64,
    squares: &[Square],
) -> (Sketch, Vec<SketchEntity>) {
    let mut sketch = empty_sketch(crate::record_ids::neutral_sketch_id(placement));
    sketch.frame = SketchFrame::new(
        Point3::new(0.0, 0.0, height),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(-1.0, 0.0, 0.0),
    )
    .unwrap();
    let mut entities = Vec::new();
    for (index, ([x0, x1], [y0, y1])) in squares.iter().enumerate() {
        let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
            .map(|(x, y)| Point2::new(-f64::from(*x), -f64::from(*y)));
        let mut uses = Vec::new();
        for side in 0..4 {
            let id = SketchEntityId::mint(format!("synthetic:test:side#{index}-{side}")).unwrap();
            uses.push(SketchEntityUse {
                entity: id.clone(),
                reversed: false,
            });
            let line = SketchGeometry::line(corners[side], corners[(side + 1) % 4]).unwrap();
            entities.push(SketchEntity::new(id, sketch.id.clone(), line));
        }
        sketch.profiles.push(uses);
    }
    (sketch, entities)
}

fn selection(
    ordinal: u32,
    owner: u32,
    groups: Vec<DesignProfileRegionGroup>,
    lost_reference_records: Vec<u32>,
) -> DesignProfileCurveSelection {
    let record = 130 + 10 * ordinal;
    DesignProfileCurveSelection {
        id: format!("{STREAM}:design-profile-curve-selection#{record}"),
        scope_record_index: 10,
        group_record_index: GROUP,
        group_member_ordinal: ordinal,
        record_index: record,
        byte_offset: 0,
        owner_text: owner.to_string(),
        owner_text_offset: 0,
        sketch_scope_record_index: owner + 1,
        sketch_scope_offset: 0,
        scope_sketch_containers: Vec::new(),
        identity_record_offset: 0,
        identity_end_offset: 0,
        lost_reference_records,
        groups,
    }
}

fn corners(([x0, x1], [y0, y1]): Square) -> Vec<Vec<(f64, f64)>> {
    let [x0, x1, y0, y1] = [x0, x1, y0, y1].map(f64::from);
    vec![rectangle([x0, x1], [y0, y1])]
}

#[test]
fn the_hole_that_no_other_member_selects_is_the_region_of_the_lost_member() {
    for height in [9.0, 12.0] {
        let mut group = Group::cut(&[FIRST, SECOND, THIRD], &[THIRD, FIRST], &[&[4]]);
        group.heights = [height; 2];
        let (lost, losses) = group.read().unwrap();
        assert_eq!(lost.record_indices, [140]);
        assert_eq!(corners_of(&lost.shown), (height, vec![corners(SECOND)]));
        let [member, assumed] = losses.as_slice() else {
            panic!("two losses: {losses:?}")
        };
        assert_eq!(
            member.code,
            F3dLossCode::FeatureProfileMemberReferenceLost.kind()
        );
        assert_eq!(&*member.fields().unwrap()[0], "140");
        assert_eq!(
            assumed.code,
            F3dLossCode::FeatureExtrudeProfileCapAssumed.kind()
        );
        assert!(!assumed.message.contains("is assumed"));
    }
}

#[test]
fn the_end_faces_of_a_new_body_show_the_region_of_the_lost_member() {
    let body = |slot, (x, y): Square| block(slot, x, y, [3, 9]);
    let mut group = Group::cut(&[], &[FIRST], &[&[4]]);
    group.case = Case::new(DesignExtrudeOperation::NewBody, 6.0, &[]);
    group.before = Vec::new();
    group.after = [body(10, SECOND), body(30, FIRST)].concat();
    group.heights = [3.0; 2];
    let (lost, _) = group.read().unwrap();
    assert_eq!(corners_of(&lost.shown), (3.0, vec![corners(SECOND)]));
}

#[test]
fn each_lost_member_has_one_region_in_an_assumed_order() {
    let group = Group::cut(&[FIRST, SECOND, THIRD], &[FIRST], &[&[4], &[4]]);
    let (lost, losses) = group.read().unwrap();
    assert_eq!(lost.record_indices, [140, 150]);
    let mut shown = corners_of(&lost.shown).1;
    shown.sort_by(|a, b| a[0][0].1.total_cmp(&b[0][0].1));
    assert_eq!(shown, [corners(SECOND), corners(THIRD)]);
    assert_eq!(losses.len(), 3);
    assert!(losses[2].message.contains("is assumed"));
}

#[test]
fn a_step_that_does_not_show_each_region_once_gives_no_lost_member() {
    let whole = || Group::cut(&[FIRST, SECOND], &[FIRST], &[&[4]]);
    assert!(whole().read().is_some());
    let refused: [(&str, Group); 8] = [
        ("no lost member", Group::cut(&[FIRST], &[FIRST], &[])),
        (
            "a hole that no member selects",
            Group::cut(&[FIRST, SECOND, THIRD], &[FIRST], &[&[4]]),
        ),
        (
            "a lost member without a hole",
            Group::cut(&[FIRST, SECOND], &[FIRST], &[&[4], &[4]]),
        ),
        (
            "a picked region without a hole",
            Group::cut(&[FIRST, SECOND], &[THIRD], &[&[4]]),
        ),
        (
            "another number of curves",
            Group::cut(&[FIRST, SECOND], &[FIRST], &[&[5]]),
        ),
        (
            "another number of loops",
            Group::cut(&[FIRST, SECOND], &[FIRST], &[&[4, 4]]),
        ),
        (
            "a Sketch in another plane",
            Group {
                heights: [9.0, 4.0],
                ..whole()
            },
        ),
        (
            "a profile with the places of two components",
            Group {
                is_placed: true,
                ..whole()
            },
        ),
    ];
    for (name, group) in refused {
        assert!(group.read().is_none(), "{name}");
    }
}

#[test]
fn a_piece_keeps_its_place_in_the_coordinates_of_a_turned_frame() {
    let normal = Vector3::new(0.0, 0.0, 1.0);
    let frame = |x, y, u_axis| SketchFrame::new(Point3::new(x, y, 0.0), normal, u_axis).unwrap();
    let from = frame(3.0, -2.0, Vector3::new(0.6, 0.8, 0.0));
    let to = frame(0.0, 0.0, Vector3::new(0.0, -1.0, 0.0));
    let pieces = [
        PlanarSegment::Line {
            start: Point2::new(1.0, 2.0),
            end: Point2::new(-4.0, 3.0),
        },
        PlanarSegment::Arc {
            center: Point2::new(5.0, 1.0),
            radius: PositiveLength::try_from(2.0).unwrap(),
            start_angle: PI,
            end_angle: FRAC_PI_2,
        },
    ];
    for piece in pieces {
        let moved = onto(&piece, &from, &to);
        let places = |piece: &PlanarSegment, frame: &SketchFrame| {
            let (start, end) = piece.ends();
            [start, piece.middle(), end].map(|point| frame.place(point))
        };
        for (held, found) in places(&piece, &from).iter().zip(places(&moved, &to)) {
            assert!(held.distance(found) < 1.0e-9, "{piece:?}");
        }
    }
}
