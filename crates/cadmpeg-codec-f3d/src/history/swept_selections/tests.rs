// SPDX-License-Identifier: Apache-2.0

use crate::design::profiles::ProfileRef;
use crate::design::sketches::{SketchEntityUse, SketchGeometry};
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::math::{Point2, Point3, Vector3};

use super::*;
use crate::history::extrude_target::Target;
use crate::test_support::extrusion::{group, new_body, prologue};
use cadmpeg_f3d_native::records::feature::extrude::{DesignExtrudeExtent, DesignExtrudeStart};
use cadmpeg_f3d_native::records::feature::scope::DesignExtrudeScope;
use cadmpeg_f3d_native::records::topology::body_recipe::{
    DesignBodyRecipeOperandDraft, DesignBodyRecipeReference, DesignOperandOwner,
};
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole;
use cadmpeg_f3d_native::records::topology::extrude_selection::{
    DesignExtrudeFaceEncoding, DesignExtrudeFaceRole,
};

const SCOPE: &str = "f3d:Design/BulkStream.dat:scope#80";
const GROUP: &str = "f3d:Design/BulkStream.dat:group#90";

fn curve(name: usize) -> SketchEntityId {
    SketchEntityId::mint(format!("f3d:model:sketch-entity#{name}")).unwrap()
}

fn sketch(loops: usize) -> Sketch {
    let profiles = (0..loops).map(|name| {
        vec![SketchEntityUse {
            entity: curve(name),
            reversed: false,
        }]
    });
    Sketch {
        id: SketchId::mint("f3d:model:sketch#1").unwrap(),
        name: None,
        visible: None,
        frame: crate::design::sketches::SketchFrame::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles: profiles.collect::<Vec<_>>(),
        native_ref: None,
    }
}

fn circle(name: usize) -> SketchEntity {
    let center = Point2::new(0.0, 0.0);
    let radius = cadmpeg_ir::scalar::Length::new(1.0).unwrap();
    let circle = SketchGeometry::circle(center, radius).unwrap();
    SketchEntity::new(curve(name), sketch(1).id, circle)
}

fn boundary(names: &[usize]) -> Vec<BoundaryUse> {
    names
        .iter()
        .map(|name| BoundaryUse::whole(curve(*name)))
        .collect()
}

struct Bound {
    inferred: bool,
    profile: Option<DesignSelectedProfile>,
    group: Option<DesignGroupSelection>,
}

fn scope() -> DesignParameterScope {
    let mut scope = DesignParameterScope::try_empty(
        SCOPE,
        DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_prologue: Some(prologue(
                DesignExtrudeExtent::OneSidedToFace,
                DesignExtrudeStart::ProfilePlane,
            )),
            ..DesignExtrudeScope::default()
        })),
        80,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.previous_history_state_id = Some(4);
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

fn bound(
    profile: PlanarProfileRef,
    target: Option<(i64, i64)>,
    sketch: Sketch,
    entities: &[SketchEntity],
) -> Bound {
    bound_under(false, profile, target, sketch, entities)
}

fn bound_under(
    inferred: bool,
    profile: PlanarProfileRef,
    target: Option<(i64, i64)>,
    sketch: Sketch,
    entities: &[SketchEntity],
) -> Bound {
    let mut scopes = [scope()];
    let role = DesignConstructionOperandRole::ExtrudeFaces {
        encoding: DesignExtrudeFaceEncoding::Faces,
        usage: DesignExtrudeFaceRole::Termination,
    };
    let mut groups = [group(80, 90, &[91], role)];
    let selected = {
        let mut extrusion = new_body(&scopes[0], ProfileRef::Planar(profile));
        extrusion.inferred = inferred;
        let sources = Sources {
            scopes: &scopes,
            scope_histories: &ScopeHistories::default(),
            groups: &groups,
            faces: &[],
            bodies: &[],
            sketches: &[sketch],
            spatial_sketches: &[],
            entities,
            trimmed: &TrimmedRegions::within(1.0e-6),
            linear_tolerance: 1.0e-6,
            work: &ProfileGeometryWork::new(),
        };
        let targets = target.map(|face| {
            let target = Target {
                group: GROUP.to_owned(),
                face: Some(face),
            };
            (SCOPE.to_owned(), target)
        });
        read(
            (&[extrusion], &targets.into_iter().collect()),
            &[],
            &sources,
        )
    };
    selected.state(&mut scopes, &mut groups);
    let [scope] = scopes;
    let [group] = groups;
    Bound {
        inferred: scope
            .swept_selection
            .as_ref()
            .is_some_and(|swept| swept.inferred),
        profile: scope.swept_selection.and_then(|swept| swept.profile),
        group: group.selected,
    }
}

#[test]
fn a_group_holds_the_faces_that_its_operand_selects_in_the_input_state() {
    let faces = PlanarProfileRef::historical_faces(4, vec![7, 9], vec![GROUP.into()]).unwrap();
    let expected = DesignGroupSelection {
        entity: DesignGroupEntity::Face,
        state_id: 4,
        member_slots: vec![None],
        slots: vec![7, 9],
        inferred: false,
        member_evidence: Vec::new(),
    };
    let whole = PlanarProfileRef::Sketch(sketch(1).id);
    let profiled = bound(faces, None, sketch(1), &[]);
    assert_eq!(profiled.group.as_ref(), Some(&expected));
    assert_eq!(profiled.profile, None);
    let limited = bound(whole.clone(), Some((4, 7)), sketch(1), &[]);
    let expected = DesignGroupSelection {
        slots: vec![7],
        ..expected
    };
    assert_eq!(limited.group, Some(expected));
    let id = DesignSelectedProfile::Sketch(sketch(1).id);
    assert_eq!(limited.profile, Some(id));
    assert_eq!(bound(whole, None, sketch(1), &[]).group, None);
}

/// An inferred face profile gives one face to each member in member order, so
/// each face is the pick of its member.
#[test]
fn an_inferred_face_is_the_face_of_its_member() {
    let faces = |slots| PlanarProfileRef::historical_faces(4, slots, vec![GROUP.into()]).unwrap();
    let members = |inferred, slots| {
        let profiled = bound_under(inferred, faces(slots), None, sketch(1), &[]);
        profiled.group.unwrap().member_slots
    };
    assert_eq!(members(true, vec![7]), [Some(7)]);
    assert_eq!(members(false, vec![7]), [None]);
    assert_eq!(members(true, vec![7, 9]), [None]);
}

#[test]
fn an_inferred_face_set_does_not_replace_the_face_that_a_member_states() {
    let assigned = |own: &[Option<i64>]| assigned_slots(own.to_vec(), &[7, 9]);
    assert_eq!(assigned(&[None, Some(9)]), [Some(7), Some(9)]);
    assert_eq!(assigned(&[Some(9), None]), [Some(9), None]);
}

#[test]
fn a_dropped_group_states_no_faces() {
    for drops in [true, false] {
        let role = DesignConstructionOperandRole::ExtrudeFaces {
            encoding: DesignExtrudeFaceEncoding::Faces,
            usage: DesignExtrudeFaceRole::Termination,
        };
        let mut groups = [group(80, 90, &[91], role)];
        let faces = DesignGroupSelection {
            entity: DesignGroupEntity::Face,
            state_id: 4,
            member_slots: vec![Some(7)],
            slots: vec![7],
            inferred: false,
            member_evidence: Vec::new(),
        };
        let mut selected = Selected {
            groups: HashMap::from([(GROUP.to_owned(), faces)]),
            ..Selected::default()
        };
        selected.drop_faces(|group| drops && group == GROUP);
        selected.state(&mut [], &mut groups);
        assert_eq!(groups[0].selected.is_none(), drops);
    }
}

#[test]
fn a_profile_that_a_resolver_assumes_is_inferred() {
    let faces = PlanarProfileRef::historical_faces(4, vec![7, 9], vec![GROUP.into()]).unwrap();
    let profiled = bound_under(true, faces, None, sketch(1), &[]);
    assert!(profiled.group.unwrap().inferred);
    let whole = PlanarProfileRef::Sketch(sketch(1).id);
    let limited = bound_under(true, whole, Some((4, 7)), sketch(1), &[]);
    assert!(limited.inferred && !limited.group.unwrap().inferred);
}

#[test]
fn the_selected_loops_are_the_rings_of_a_region() {
    let region = SketchProfileRegion::loops(1, vec![0]).unwrap();
    let profile = PlanarProfileRef::SketchRegions {
        sketch: sketch(1).id,
        regions: vec![region].try_into().unwrap(),
    };
    let bound = bound(profile, None, sketch(2), &[]);
    let expected = DesignSelectedProfile::Regions(DesignSelectedRegions {
        sketch: sketch(1).id,
        regions: vec![SketchRegion {
            outer: boundary(&[1]),
            holes: vec![boundary(&[0])],
            ..SketchRegion::new()
        }],
    });
    assert_eq!(bound.profile, Some(expected));
}

#[test]
fn a_selected_loop_is_a_region_where_the_sketch_has_no_further_curve() {
    let selected = |sketch: Sketch, entities: &[SketchEntity]| {
        let profile = PlanarProfileRef::SketchProfiles {
            sketch: sketch.id.clone(),
            profiles: vec![0].try_into().unwrap(),
        };
        bound(profile, None, sketch, entities).profile
    };
    let mut construction = circle(1);
    construction.construction = true;
    let expected = DesignSelectedProfile::Regions(DesignSelectedRegions {
        sketch: sketch(1).id,
        regions: vec![SketchRegion {
            outer: boundary(&[0]),
            ..SketchRegion::new()
        }],
    });
    let sole = selected(sketch(1), &[circle(0), construction]);
    assert_eq!(sole, Some(expected));
    assert_eq!(selected(sketch(1), &[circle(0), circle(1)]), None);
    assert_eq!(selected(sketch(2), &[circle(0), circle(1)]), None);
}

#[test]
fn a_complete_split_circle_is_a_hole_but_an_incomplete_one_is_not() {
    use crate::design::profiles::SketchProfileBoundaryUse;
    use cadmpeg_ir::scalar::DirectedParameterRange;
    use std::f64::consts::{PI, TAU};

    let usage = |name, range, reversed| SketchProfileBoundaryUse {
        entity: curve(name),
        parameter_range: DirectedParameterRange::new(range).unwrap(),
        reversed,
    };
    let mut outer = circle(0);
    outer.geometry = SketchGeometry::circle(
        Point2::new(0.0, 0.0),
        cadmpeg_ir::scalar::Length::new(2.0).unwrap(),
    )
    .unwrap();
    let entities = [outer, circle(1)];
    let selected = |end, reversed| {
        let region = SketchProfileRegion::trimmed(
            vec![usage(0, [0.0, TAU], false)],
            vec![vec![
                usage(1, [0.0, PI], true),
                usage(1, [PI, end], reversed),
            ]],
        )
        .unwrap();
        let profile = PlanarProfileRef::sketch_regions(sketch(1).id, vec![region]).unwrap();
        bound(profile, None, sketch(1), &entities).profile
    };
    let Some(DesignSelectedProfile::Regions(region)) = selected(TAU, true) else {
        panic!("complete circular hole");
    };
    assert_eq!(region.regions[0].holes, vec![boundary(&[1])]);
    assert_eq!(selected(TAU * 0.75, true), None);
    assert_eq!(selected(TAU, false), None);
}

#[test]
fn disjoint_concentric_and_touching_loops() {
    for (offset, radius, expected) in [
        (3.0, 1.0, Some(vec![0, 0])),
        (0.0, 0.5, Some(vec![1, 0])),
        (2.0, 1.0, None),
        (1.0, 1.0, None),
    ] {
        let mut second = circle(1);
        second.geometry = SketchGeometry::circle(
            Point2::new(offset, 0.0),
            cadmpeg_ir::scalar::Length::new(radius).unwrap(),
        )
        .unwrap();
        let regions = nested_regions(
            &sketch(2),
            &[circle(0), second],
            &[0, 1],
            1.0e-6,
            &ProfileGeometryWork::new(),
        );
        assert_eq!(
            regions.map(|regions| regions.iter().map(|r| r.holes.len()).collect::<Vec<_>>()),
            expected
        );
    }
}

#[test]
fn spline_inside_circle_and_touching_spline() {
    for (extent, accepted) in [(0.4, true), (1.0, false), (1.2, true)] {
        let points = [
            (extent, 0.0),
            (extent, extent),
            (0.0, extent),
            (-extent, extent),
            (-extent, 0.0),
            (-extent, -extent),
            (0.0, -extent),
            (extent, -extent),
            (extent, 0.0),
        ];
        let curve = cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0],
            points.into_iter().map(|(u, v)| Point2::new(u, v)).collect(),
            None,
            false,
        )
        .unwrap();
        let mut spline = circle(1);
        spline.geometry = SketchGeometry::Curve(PlanarCurve::Nurbs(curve));
        let result = nested_regions(
            &sketch(2),
            &[circle(0), spline],
            &[0],
            1.0e-6,
            &ProfileGeometryWork::new(),
        );
        assert_eq!(result.is_some(), accepted, "extent {extent}");
        if let Some(regions) = result {
            assert_eq!(regions[0].holes.len(), usize::from(extent < 1.0));
        }
    }
}

mod circular_boundaries;
mod separate_operands;

#[test]
fn review_sole_square_accepts_document_join_gap() {
    let points = [
        ((0.0, 0.0), (1.0, 0.0)),
        ((1.0, 0.0), (1.0, 1.0)),
        ((1.0, 1.0), (0.0, 1.0)),
        ((0.0, 1.0), (0.0, 5.0e-7)),
    ];
    let entities: Vec<_> = points
        .into_iter()
        .enumerate()
        .map(|(i, (a, b))| {
            SketchEntity::new(
                curve(i),
                sketch(1).id,
                SketchGeometry::line(Point2::new(a.0, a.1), Point2::new(b.0, b.1)).unwrap(),
            )
        })
        .collect();
    let mut square = sketch(1);
    square.profiles = vec![(0..4)
        .map(|i| SketchEntityUse {
            entity: curve(i),
            reversed: false,
        })
        .collect()];
    let selected = PlanarProfileRef::SketchProfiles {
        sketch: square.id.clone(),
        profiles: vec![0].try_into().unwrap(),
    };
    let Some(DesignSelectedProfile::Regions(result)) =
        bound(selected, None, square, &entities).profile
    else {
        panic!("sole square region");
    };
    assert_eq!(result.regions[0].outer, boundary(&[0, 1, 2, 3]));
    assert!(result.regions[0].holes.is_empty());
}

#[test]
fn trimmed_nurbs_region_resolves_via_fallback() {
    use crate::design::profiles::SketchProfileBoundaryUse;
    use cadmpeg_ir::design::selection::BoundaryUse;
    use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
    use cadmpeg_ir::scalar::DirectedParameterRange;

    let mut sk = sketch(1);
    sk.profiles.clear();
    let arch = SketchEntity::new(
        curve(0),
        sk.id.clone(),
        SketchGeometry::Curve(PlanarCurve::Nurbs(
            PcurveNurbs::from_lanes(
                3,
                vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                vec![
                    Point2::new(0.0, 0.0),
                    Point2::new(0.0, 4.0),
                    Point2::new(4.0, 4.0),
                    Point2::new(4.0, 0.0),
                ],
                None,
                false,
            )
            .unwrap(),
        )),
    );
    let base = SketchEntity::new(
        curve(1),
        sk.id.clone(),
        SketchGeometry::line(Point2::new(-1.0, 0.0), Point2::new(5.0, 0.0)).unwrap(),
    );
    let mut hole = circle(2);
    hole.geometry = SketchGeometry::circle(
        Point2::new(2.0, 1.5),
        cadmpeg_ir::scalar::Length::new(0.4).unwrap(),
    )
    .unwrap();
    let region = SketchProfileRegion::trimmed(
        vec![
            SketchProfileBoundaryUse {
                entity: curve(0),
                parameter_range: DirectedParameterRange::new([0.0, 1.0]).unwrap(),
                reversed: false,
            },
            SketchProfileBoundaryUse {
                entity: curve(1),
                parameter_range: DirectedParameterRange::new([1.0 / 6.0, 5.0 / 6.0]).unwrap(),
                reversed: true,
            },
        ],
        vec![vec![SketchProfileBoundaryUse {
            entity: curve(2),
            parameter_range: DirectedParameterRange::new([0.0, std::f64::consts::TAU]).unwrap(),
            reversed: false,
        }]],
    )
    .unwrap();
    let profile = PlanarProfileRef::SketchRegions {
        sketch: sk.id.clone(),
        regions: vec![region].try_into().unwrap(),
    };
    let Some(DesignSelectedProfile::Regions(result)) =
        bound(profile, None, sk, &[arch, base, hole]).profile
    else {
        panic!("expected NURBS trimmed region via fallback");
    };
    assert_eq!(result.regions.len(), 1);
    assert_eq!(result.regions[0].outer.len(), 2);
    let base_use = result.regions[0]
        .outer
        .iter()
        .find(|u| u.entity == curve(1))
        .expect("base chord use");
    let frag = base_use.fragment.expect("base chord split into 3 pieces");
    assert_eq!((frag.index, frag.count), (1, 3));
    assert_eq!(
        result.regions[0].holes,
        vec![vec![BoundaryUse::whole(curve(2))]]
    );
}

#[test]
fn leaf_loop_sketch_profiles_resolve_without_exterior_flags_while_enclosing_loops_stay_unresolved()
{
    let mut left = circle(0);
    left.geometry = SketchGeometry::circle(
        Point2::new(0.0, 0.0),
        cadmpeg_ir::scalar::Length::new(2.0).unwrap(),
    )
    .unwrap();
    let mut inner = circle(1);
    inner.geometry = SketchGeometry::circle(
        Point2::new(0.0, 0.0),
        cadmpeg_ir::scalar::Length::new(0.5).unwrap(),
    )
    .unwrap();
    let mut disjoint = circle(2);
    disjoint.geometry = SketchGeometry::circle(
        Point2::new(10.0, 0.0),
        cadmpeg_ir::scalar::Length::new(1.0).unwrap(),
    )
    .unwrap();
    let sk = sketch(3);
    let entities = [left, inner, disjoint];

    let leaf_pair = PlanarProfileRef::SketchProfiles {
        sketch: sk.id.clone(),
        profiles: vec![1, 2].try_into().unwrap(),
    };
    let Some(DesignSelectedProfile::Regions(resolved)) =
        bound(leaf_pair, None, sk.clone(), &entities).profile
    else {
        panic!("expected leaf SketchProfiles [1, 2] to resolve");
    };
    assert_eq!(resolved.regions.len(), 2);
    assert!(resolved
        .regions
        .iter()
        .all(|region| region.holes.is_empty()));

    let enclosing = PlanarProfileRef::SketchProfiles {
        sketch: sk.id.clone(),
        profiles: vec![0].try_into().unwrap(),
    };
    assert_eq!(bound(enclosing, None, sk, &entities).profile, None);
}

/// The faces of a body that limits an extrusion are no set beside its member
/// where they are several.
#[test]
fn a_limit_of_a_body_states_no_member_slots_where_it_has_several_faces() {
    for (faces, elsewhere, slots, member_slots) in [
        (vec![7], false, vec![7], vec![None]),
        (vec![7, 8], false, vec![7, 8], Vec::new()),
        (vec![7, 8], true, Vec::new(), Vec::new()),
    ] {
        let mut scopes = [scope()];
        let scope_histories = crate::test_support::history::settled_histories([(
            SCOPE.to_owned(),
            "f3d:asset/Breps.BlobParts/BREP.a.smbh:asm-history#1".to_owned(),
        )]);
        let role = DesignConstructionOperandRole::Other(DesignOperandRole::ROLE_0X5);
        let mut groups = [group(80, 90, &[91], role)];
        let mut body = DesignBodyRecipeOperand::try_new(DesignBodyRecipeOperandDraft {
            id: "f3d:Design/BulkStream.dat:design-body-recipe-operand#91".to_owned(),
            scope_record_index: 80,
            owner: DesignOperandOwner::Group {
                group_record_index: 90,
                group_member_ordinal: 0,
            },
            record_index: 91,
            byte_offset: 0,
            class_tag: "312".to_owned().try_into().unwrap(),
            asset_id: "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d"
                .to_owned()
                .try_into()
                .unwrap(),
            asset_id_offset: 56,
            context_id: "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e"
                .to_owned()
                .try_into()
                .unwrap(),
            context_id_offset: 132,
            selector_tail: None,
            references: vec![DesignBodyRecipeReference {
                design_reference: 301,
                design_reference_offset: 25,
                form: 33,
                form_offset: 33,
                candidate_faces: Vec::new(),
                preceding_candidate_faces: Vec::new(),
                preceding_body_slots: vec![1],
            }],
            nested_record_index: 94,
            nested_record_index_offset: 38,
            recipe_id: "f3d:Design/BulkStream.dat:recipe#91".to_owned(),
            resolved_face_slot: None,
            resolved_body_state_id: Some(4),
            resolved_body_slot: Some(1),
            resolved_body_face_slots: faces,
            next_record_index: 95,
            next_byte_offset: 300,
        })
        .unwrap();
        body.resolved_brep_source = elsewhere.then(|| "b.smbh".to_owned());
        let profile = PlanarProfileRef::Sketch(sketch(1).id);
        let extrusion = new_body(&scopes[0], ProfileRef::Planar(profile));
        let sources = Sources {
            scopes: &scopes,
            scope_histories: &scope_histories,
            groups: &groups,
            faces: &[],
            bodies: &[body],
            sketches: &[sketch(1)],
            spatial_sketches: &[],
            entities: &[],
            trimmed: &TrimmedRegions::within(1.0e-6),
            linear_tolerance: 1.0e-6,
            work: &ProfileGeometryWork::new(),
        };
        let selected = read((&[extrusion], &Targets::default()), &[], &sources);
        selected.state(&mut scopes, &mut groups);
        let [group] = groups;
        let selected = group.selected.expect("the body limits the extrusion");
        assert_eq!(selected.slots, slots);
        assert_eq!(selected.member_slots, member_slots);
    }
}

#[test]
fn the_curves_of_the_selected_spatial_profiles_are_the_profile_of_an_extrusion() {
    use crate::design::sketches::{SpatialSketchEntityUse, SpatialSketchProfile};
    use cadmpeg_ir::design::ids::{SpatialSketchEntityId, SpatialSketchId};

    let curve = |name: usize| {
        SpatialSketchEntityId::mint(format!("f3d:model:spatial-sketch-entity#{name}")).unwrap()
    };
    let profile = |names: &[usize]| {
        SpatialSketchProfile::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            names
                .iter()
                .map(|name| SpatialSketchEntityUse {
                    entity: curve(*name),
                    reversed: false,
                })
                .collect(),
        )
        .unwrap()
    };
    let id = SpatialSketchId::mint("f3d:model:spatial-sketch#1").unwrap();
    let spatial_sketches = [SpatialSketch {
        id: id.clone(),
        name: None,
        visible: None,
        native_ref: None,
        profiles: vec![profile(&[1, 2, 3]), profile(&[4])],
    }];
    let selected = |selected: ProfileRef| {
        let mut scopes = [scope()];
        let read = {
            let extrusion = new_body(&scopes[0], selected);
            read(
                (&[extrusion], &HashMap::new()),
                &[],
                &Sources {
                    scopes: &scopes,
                    scope_histories: &ScopeHistories::default(),
                    groups: &[],
                    faces: &[],
                    bodies: &[],
                    sketches: &[],
                    spatial_sketches: &spatial_sketches,
                    entities: &[],
                    trimmed: &TrimmedRegions::within(1.0e-6),
                    linear_tolerance: 1.0e-6,
                    work: &ProfileGeometryWork::new(),
                },
            )
        };
        read.state(&mut scopes, &mut []);
        let [scope] = scopes;
        scope.swept_selection.and_then(|swept| swept.profile)
    };
    let profiles =
        |indices: Vec<u32>| ProfileRef::spatial_sketch_profiles(id.clone(), indices).unwrap();
    assert_eq!(
        selected(profiles(vec![0])),
        Some(DesignSelectedProfile::SpatialEntities(vec![
            curve(1),
            curve(2),
            curve(3)
        ]))
    );
    assert_eq!(
        selected(profiles(vec![1, 0])),
        Some(DesignSelectedProfile::SpatialEntities(vec![
            curve(4),
            curve(1),
            curve(2),
            curve(3)
        ]))
    );
    let unresolved = ProfileRef::spatial_sketch_selection(id.clone(), vec![SCOPE.to_owned()]);
    assert_eq!(selected(unresolved.unwrap()), None);
}
