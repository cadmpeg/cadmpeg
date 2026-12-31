// SPDX-License-Identifier: Apache-2.0

use super::{axis_of_new_bodies, selected, turned_regions, CurveTrace, Form, Piece, Trace, Turn};
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profile_select::ScopedExtrudeProfileResolution;
use crate::design::profiles::{PlanarProfileRef, SketchProfileRegion};
use crate::design::sketches::{Sketch, SketchEntity, SketchFrame, SketchGeometry};
use crate::design::test_support::empty_sketch;
use crate::test_support::history::{delta_state, edge_sample, history};
use cadmpeg_f3d_native::history_records::{
    AsmEntityVersion, AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalCone,
    AsmHistoricalCurveAxis, AsmHistoricalCylinder, AsmHistoricalEdge, AsmHistoricalFaceSample,
    AsmHistoricalOptionalCarrierBinding, AsmHistoricalPlane, AsmHistoricalPoint,
    AsmHistoricalRelation, AsmHistoricalTopology, AsmHistory, HistoricalFaceSurface, SharedVec,
};
use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::analytic::{ConeSurface, PlaneSurface, SphereSurface, TorusSurface};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{
    Angle, FinitePoint2, FinitePoint3, Length, PositiveLength, UnitVector2, UnitVector3,
};

const TOLERANCE: f64 = 1.0e-6;
const ALONG: Vector3 = Vector3 {
    x: 1.0,
    y: 0.0,
    z: 0.0,
};

type Place = (f64, f64);

/// A face that turns about the x axis, by the carrier of its surface.
#[derive(Clone, Copy)]
pub(in crate::design::profile_select) enum Face {
    Plane,
    /// A plane with a second circle about the axis, by its radius.
    Touched(f64),
    Cylinder,
    /// With the place of the apex.
    Cone(f64),
    /// With the place of the center of the tube, the radius of the tube, and
    /// whether the face is reversed.
    Torus(Place, f64, bool),
    /// With the place of the center, the signed radius, and whether the face is
    /// reversed.
    Sphere(f64, f64, bool),
    /// A face with a seam, by the middle of the seam.
    Seamed(Place),
    /// A face without a seam whose surface is not read.
    Unread,
}

/// Each face with the places of its two ends along the axis and off it.
pub(in crate::design::profile_select) type Turned = (Face, [Place; 2]);

const fn relation(owner_ref: i64, member_refs: Vec<i64>) -> AsmHistoricalRelation {
    AsmHistoricalRelation {
        owner_ref,
        member_refs,
    }
}

fn add_vertex(topology: &mut AsmHistoricalTopology, vertex: i64, (along, off): Place) {
    topology.vertex_points.push(AsmHistoricalCarrierBinding {
        entity: vertex,
        carrier: vertex + 100,
    });
    topology.point_positions.push(AsmHistoricalPoint {
        point: vertex + 100,
        position: Point3::new(along, off, 0.0),
    });
}

fn add_edge(
    topology: &mut AsmHistoricalTopology,
    edge: i64,
    [start_vertex, end_vertex]: [i64; 2],
    middle: Point3,
) {
    topology.edge_vertices.push(AsmHistoricalEdge {
        edge,
        start_vertex,
        end_vertex,
    });
    topology
        .edge_curves
        .push(AsmHistoricalOptionalCarrierBinding {
            entity: edge,
            carrier: Some(edge + 100),
        });
    topology.edge_samples.push(edge_sample(edge, middle, None));
}

fn add_surface(topology: &mut AsmHistoricalTopology, surface: i64, face: Face, start: Place) {
    match face {
        Face::Plane | Face::Touched(_) => topology.surface_planes.push(AsmHistoricalPlane {
            surface,
            origin: Point3::new(start.0, 0.0, 0.0),
            normal: ALONG,
        }),
        Face::Cylinder => topology.surface_cylinders.push(AsmHistoricalCylinder {
            surface,
            origin: Point3::new(start.0, 0.0, 0.0),
            axis: ALONG,
            radius: start.1,
        }),
        Face::Cone(apex) => topology.surface_cones.push(AsmHistoricalCone {
            surface,
            apex: Point3::new(apex, 0.0, 0.0),
            axis: ALONG,
            half_angle: (start.1 / (start.0 - apex)).atan(),
        }),
        Face::Torus(..) | Face::Sphere(..) | Face::Seamed(_) | Face::Unread => {}
    }
}

const ACROSS: Vector3 = Vector3 {
    x: 0.0,
    y: 1.0,
    z: 0.0,
};

fn add_sample(topology: &mut AsmHistoricalTopology, slot: i64, face: Face) {
    let center = |along| Point3::new(along, 0.0, 0.0);
    let (surface, reversed) = match face {
        Face::Torus((along, major), minor, reversed) => {
            let torus = TorusSurface::try_new(center(along), ALONG, ACROSS, major, minor);
            (HistoricalFaceSurface::Torus(torus.unwrap()), reversed)
        }
        Face::Sphere(along, radius, reversed) => {
            let sphere = SphereSurface::try_new(center(along), ALONG, ACROSS, radius);
            (HistoricalFaceSurface::Sphere(sphere.unwrap()), reversed)
        }
        _ => return,
    };
    topology.face_samples.push(AsmHistoricalFaceSample {
        face: slot,
        surface,
        reversed,
    });
}

fn add_loops(topology: &mut AsmHistoricalTopology, face: i64, loops: Vec<Vec<i64>>) {
    let first = face * 100;
    let mut coedge = first;
    let mut rings = Vec::new();
    for (edges, ring) in loops.into_iter().zip(first..) {
        let mut members = Vec::new();
        for edge in edges {
            topology.coedge_topology.push(AsmHistoricalCoedge {
                coedge,
                owner_loop: ring,
                edge,
                next: 0,
                previous: 0,
                radial_next: 0,
            });
            members.push(coedge);
            coedge += 1;
        }
        topology.loop_coedges.push(relation(ring, members));
        rings.push(ring);
    }
    topology.face_loops.push(relation(face, rings));
}

fn in_order<T: Clone>(rows: &mut SharedVec<T>, key: impl Fn(&T) -> i64) {
    let mut held = rows.iter().cloned().collect::<Vec<_>>();
    held.sort_by_key(key);
    *rows = held.into();
}

/// One solid body that `faces` close, with slots from `base` on.
pub(in crate::design::profile_select) fn add_body(
    topology: &mut AsmHistoricalTopology,
    base: i64,
    faces: &[Turned],
) {
    let mut nodes: Vec<Place> = Vec::new();
    let mut slots = Vec::new();
    for ((face, ends), slot) in faces.iter().zip(base + 1..) {
        let [vertices, circles] = [base + 200, base + 400];
        let mut uses = Vec::new();
        let mut at = Vec::new();
        let touch = match face {
            Face::Touched(radius) => Some((ends[0].0, *radius)),
            _ => None,
        };
        for end in ends.iter().chain(&touch) {
            let node = nodes
                .iter()
                .position(|held| held == end)
                .unwrap_or(nodes.len());
            let ordinal = i64::try_from(node).unwrap();
            let vertex = vertices + ordinal;
            at.push(vertex);
            let circle = circles + ordinal;
            if node == nodes.len() {
                nodes.push(*end);
                add_vertex(topology, vertex, *end);
                if end.1 > 0.0 {
                    let middle = Point3::new(end.0, -end.1, 0.0);
                    add_edge(topology, circle, [vertex; 2], middle);
                    topology.curve_axes.push(AsmHistoricalCurveAxis {
                        curve: circle + 100,
                        origin: Point3::new(end.0, 0.0, 0.0),
                        direction: ALONG,
                    });
                }
            }
            if end.1 > 0.0 {
                uses.push(circle);
            }
        }
        let mut loops = uses.iter().map(|circle| vec![*circle]).collect::<Vec<_>>();
        if let Face::Seamed((along, off)) = face {
            let seam = slot + 600;
            add_edge(
                topology,
                seam,
                [at[0], at[1]],
                Point3::new(*along, 0.0, off.abs()),
            );
            let mut ring = vec![seam, seam];
            ring.extend(uses);
            loops = vec![ring];
        }
        let surface = slot + 700;
        add_surface(topology, surface, *face, ends[0]);
        add_sample(topology, slot, *face);
        topology.faces.push(slot);
        slots.push(slot);
        topology.face_surfaces.push(AsmHistoricalCarrierBinding {
            entity: slot,
            carrier: surface,
        });
        add_loops(topology, slot, loops);
    }
    in_order(&mut topology.edge_vertices, |row| row.edge);
    in_order(&mut topology.edge_curves, |row| row.entity);
    in_order(&mut topology.edge_samples, |row| row.edge);
    let [body, region, shell] = [base + 900, base + 901, base + 902];
    topology.bodies.push(body);
    topology.regions.push(region);
    topology.shells.push(shell);
    topology.body_regions.push(relation(body, vec![region]));
    topology.region_shells.push(relation(region, vec![shell]));
    topology.shell_faces.push(relation(shell, slots));
}

fn bodies(faces: &[&[Turned]]) -> AsmHistoricalTopology {
    let mut topology = AsmHistoricalTopology::default();
    for (faces, base) in faces.iter().zip((1..).map(|body| body * 1000)) {
        add_body(&mut topology, base, faces);
    }
    topology
}

fn states(states: [AsmHistoricalTopology; 2]) -> AsmHistory {
    states_with(states, &[])
}

/// The two states of a step that gives each slot in `updated` another record.
fn states_with([before, after]: [AsmHistoricalTopology; 2], updated: &[i64]) -> AsmHistory {
    let parent = "synthetic:test:history#turned";
    let states = [(2, after), (1, before)]
        .into_iter()
        .map(|(state, topology)| {
            let id = format!("synthetic:test:state#{state}");
            let versions = versions(updated, state);
            (delta_state(id, parent, state), Some(topology), versions)
        })
        .collect();
    history(parent.into(), 0, None, false, states)
}

/// The records of `slots` in one state.
pub(in crate::design::profile_select) fn versions(
    slots: &[i64],
    state: i64,
) -> Vec<AsmEntityVersion> {
    let version = |slot: &i64| AsmEntityVersion {
        entity_ref: *slot,
        record_ref: slot * 10 + state,
    };
    slots.iter().map(version).collect()
}

fn sketch() -> Sketch {
    empty_sketch(SketchId::mint("synthetic:test:sketch#turned").unwrap())
}

fn line(name: &str, start: Place, end: Place) -> (&str, SketchGeometry) {
    let [start, end] = [start, end].map(|(u, v)| Point2::new(u, v));
    (name, SketchGeometry::line(start, end).unwrap())
}

fn with<T>(
    histories: &[AsmHistory],
    curves: Vec<(&str, SketchGeometry)>,
    read: impl FnOnce(ScopedExtrudeProfileResolution<'_>) -> T,
) -> T {
    let entities = curves
        .into_iter()
        .map(|(name, geometry)| {
            let id = SketchEntityId::mint(format!("synthetic:test:curve#{name}")).unwrap();
            SketchEntity::new(id, sketch().id, geometry)
        })
        .collect::<Vec<_>>();
    crate::test_support::with_decode_context(|ctx| {
        read(ScopedExtrudeProfileResolution {
            entities: &entities,
            spatial_entities: &[],
            histories,
            linear_tolerance: TOLERANCE,
            angular_tolerance: TOLERANCE,
            profile_work: &ProfileGeometryWork::new(),
            ctx,
        })
    })
}

/// The curve names of each region, in order.
type Regions = Vec<Vec<String>>;

type Shown = Option<Regions>;

fn shown_between(
    states: [AsmHistoricalTopology; 2],
    curves: Vec<(&str, SketchGeometry)>,
    axis: Place,
) -> Shown {
    shown_in(&sketch(), states, curves, axis)
}

/// The names of the curves around each region that the step shows.
fn shown_in(
    sketch: &Sketch,
    states_: [AsmHistoricalTopology; 2],
    curves: Vec<(&str, SketchGeometry)>,
    axis: Place,
) -> Shown {
    shown_by(sketch, states(states_), curves, axis, Turn::NewBody)
}

fn shown_by(
    sketch: &Sketch,
    history: AsmHistory,
    curves: Vec<(&str, SketchGeometry)>,
    axis: Place,
    turn: Turn,
) -> Shown {
    let axis = AxisValue {
        origin: FinitePoint3::new(Point3::new(0.0, axis.0, axis.1)).unwrap(),
        direction: UnitVector3::new(ALONG).unwrap(),
    };
    let histories = [history];
    let shown = with(&histories, curves, |resolution| {
        turned_regions(sketch, resolution, (2, 1), &axis, turn)
    });
    let PlanarProfileRef::SketchRegions { regions, .. } = shown.unwrap()? else {
        panic!("sketch regions");
    };
    let names = |region: &SketchProfileRegion| {
        let mut names = region
            .trimmed_uses()
            .map(|use_| {
                let id = use_.entity.as_str();
                id[id.rfind('#').unwrap() + 1..].to_owned()
            })
            .collect::<Vec<_>>();
        names.sort_unstable();
        names.dedup();
        names
    };
    let mut shown = regions.as_slice().iter().map(names).collect::<Regions>();
    shown.sort_unstable();
    Some(shown)
}

fn shown(faces: &[Turned], curves: Vec<(&str, SketchGeometry)>) -> Shown {
    shown_between([bodies(&[]), bodies(&[faces])], curves, (0.0, 0.0))
}

fn regions(regions: &[&[&str]]) -> Regions {
    let names = |region: &&[&str]| region.iter().map(|name| (*name).to_owned()).collect();
    let mut regions = regions.iter().map(names).collect::<Regions>();
    regions.sort_unstable();
    regions
}

/// A cup with a slanted rim, with a line that divides its wall from its floor,
/// and a triangle beside it.
fn cup() -> Vec<(&'static str, SketchGeometry)> {
    vec![
        line("axis", (0.0, 0.0), (2.0, 0.0)),
        line("floor", (2.0, 0.0), (2.0, 3.0)),
        line("inner", (2.0, 3.0), (5.0, 3.0)),
        line("rim", (5.0, 3.0), (6.0, 4.0)),
        line("outer", (6.0, 4.0), (0.0, 4.0)),
        line("back", (0.0, 4.0), (0.0, 0.0)),
        line("divider", (2.0, 3.0), (2.0, 4.0)),
        line("low", (7.0, 1.0), (8.0, 1.0)),
        line("high", (8.0, 1.0), (7.0, 2.0)),
        line("side", (7.0, 2.0), (7.0, 1.0)),
    ]
}

const CUP: [Turned; 5] = [
    (Face::Plane, [(0.0, 4.0), (0.0, 0.0)]),
    (Face::Cylinder, [(0.0, 4.0), (6.0, 4.0)]),
    (Face::Cone(2.0), [(6.0, 4.0), (5.0, 3.0)]),
    (Face::Cylinder, [(5.0, 3.0), (2.0, 3.0)]),
    (Face::Plane, [(2.0, 3.0), (2.0, 0.0)]),
];

const DISC: [Turned; 3] = [
    (Face::Plane, [(0.0, 4.0), (0.0, 0.0)]),
    (Face::Cylinder, [(0.0, 4.0), (2.0, 4.0)]),
    (Face::Plane, [(2.0, 4.0), (2.0, 0.0)]),
];

const FLOOR: &[&str] = &["axis", "back", "divider", "floor", "outer"];
const WALL: &[&str] = &["divider", "inner", "outer", "rim"];

#[test]
fn the_faces_of_a_full_turn_show_the_regions_that_sweep_them() {
    assert_eq!(shown(&CUP, cup()), Some(regions(&[FLOOR, WALL])));
    assert_eq!(shown(&DISC, cup()), Some(regions(&[FLOOR])));
}

/// An elliptical arc on the axis divides the profile, and no face shows it.
#[test]
fn an_elliptical_arc_inside_the_profile_leaves_its_outline() {
    let dome = SketchGeometry::Curve(PlanarCurve::Ellipse {
        center: FinitePoint2::new(Point2::new(1.0, 0.0)).unwrap(),
        major: UnitVector2::new([1.0, 0.0]).unwrap(),
        radii: [0.5, 1.0].map(|radius| PositiveLength::new(radius).unwrap()),
        range: Some([Angle::ZERO, Angle::new(std::f64::consts::PI).unwrap()]),
    });
    let curves = vec![
        line("axis", (0.0, 0.0), (2.0, 0.0)),
        line("floor", (2.0, 0.0), (2.0, 4.0)),
        line("outer", (2.0, 4.0), (0.0, 4.0)),
        line("back", (0.0, 4.0), (0.0, 0.0)),
        ("dome", dome),
    ];
    let shown = shown(&DISC, curves).expect("the regions of the disc");
    let outline = shown
        .iter()
        .flatten()
        .map(String::as_str)
        .filter(|name| *name != "dome")
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        outline,
        std::collections::BTreeSet::from(["axis", "back", "floor", "outer"])
    );
}

#[test]
fn a_new_body_beside_another_shows_its_regions() {
    let other: &[Turned] = &[
        (Face::Plane, [(20.0, 4.0), (20.0, 0.0)]),
        (Face::Cylinder, [(20.0, 4.0), (22.0, 4.0)]),
        (Face::Plane, [(22.0, 4.0), (22.0, 0.0)]),
    ];
    assert_eq!(
        shown_between(
            [bodies(&[other]), bodies(&[other, &DISC])],
            cup(),
            (0.0, 0.0)
        ),
        Some(regions(&[FLOOR]))
    );
}

#[test]
fn a_step_that_changes_another_body_shows_no_regions() {
    let after = bodies(&[&[], &DISC]);
    assert_eq!(
        shown_between([bodies(&[&CUP]), after], cup(), (0.0, 0.0)),
        None
    );
}

#[test]
fn an_axis_beside_the_axis_of_the_body_shows_no_regions() {
    for axis in [(1.0, 0.0), (0.0, 1.0)] {
        assert_eq!(
            shown_between([bodies(&[]), bodies(&[&DISC])], cup(), axis),
            None,
            "{axis:?}"
        );
    }
}

#[test]
fn a_sketch_beside_the_axis_shows_no_regions() {
    let mut raised = sketch();
    raised.frame = SketchFrame::new(
        Point3::new(0.0, 0.0, 1.0),
        Vector3::new(0.0, 0.0, 1.0),
        ALONG,
    )
    .unwrap();
    let states = [bodies(&[]), bodies(&[&DISC])];
    assert_eq!(shown_in(&raised, states, cup(), (0.0, 0.0)), None);
}

#[test]
fn a_new_body_that_no_region_sweeps_leaves_the_profile_open() {
    let other: &[Turned] = &[
        (Face::Plane, [(20.0, 4.0), (20.0, 0.0)]),
        (Face::Cylinder, [(20.0, 4.0), (22.0, 4.0)]),
        (Face::Plane, [(22.0, 4.0), (22.0, 0.0)]),
    ];
    let states = [bodies(&[]), bodies(&[&DISC, other])];
    assert_eq!(shown_between(states, cup(), (0.0, 0.0)), None);
}

/// A curve that was moved after the last stored state bounds other regions.
#[test]
fn a_face_that_no_curve_sweeps_leaves_the_profile_open() {
    let mut moved = cup();
    moved[8] = line("high", (8.0, 1.0), (7.0, 2.5));
    moved[4] = line("outer", (6.0, 4.0), (0.0, 4.5));
    moved[5] = line("back", (0.0, 4.5), (0.0, 0.0));
    assert_eq!(shown(&CUP, moved), None);
}

/// The outline of the floor covers one part of the back face alone.
#[test]
fn a_face_that_reaches_past_the_regions_leaves_the_profile_open() {
    let mut taller = DISC;
    taller[0].1[0] = (0.0, 5.0);
    taller[1] = (Face::Cone(10.0), [(0.0, 5.0), (2.0, 4.0)]);
    assert_eq!(shown(&taller, cup()), None);
}

#[test]
fn regions_on_both_sides_of_the_axis_that_sweep_the_same_body_stay_open() {
    let mut curves = cup();
    curves.extend([
        line("floor-below", (2.0, 0.0), (2.0, -4.0)),
        line("outer-below", (2.0, -4.0), (0.0, -4.0)),
        line("back-below", (0.0, -4.0), (0.0, 0.0)),
    ]);
    assert_eq!(shown(&DISC, curves.clone()), None);
    assert_eq!(shown(&CUP, curves), Some(regions(&[FLOOR, WALL])));
}

/// A bar with a circle whose center lies on its upper side.
fn bar(whole: bool) -> Vec<(&'static str, SketchGeometry)> {
    let (center, radius) = (Point2::new(3.0, 2.0), Length::new(1.0).unwrap());
    let round = if whole {
        SketchGeometry::circle(center, radius)
    } else {
        SketchGeometry::arc(center, radius, Angle::ZERO, Angle::HALF_TURN)
    };
    vec![
        line("axis", (0.0, 0.0), (6.0, 0.0)),
        line("right", (6.0, 0.0), (6.0, 2.0)),
        line("upper", (6.0, 2.0), (0.0, 2.0)),
        line("left", (0.0, 2.0), (0.0, 0.0)),
        ("round", round.unwrap()),
    ]
}

fn bar_faces(round: Face) -> [Turned; 5] {
    [
        (Face::Plane, [(0.0, 2.0), (0.0, 0.0)]),
        (Face::Cylinder, [(0.0, 2.0), (2.0, 2.0)]),
        (round, [(2.0, 2.0), (4.0, 2.0)]),
        (Face::Cylinder, [(4.0, 2.0), (6.0, 2.0)]),
        (Face::Plane, [(6.0, 2.0), (6.0, 0.0)]),
    ]
}

/// A bead on the bar and a groove in it have tori with the same ends.
#[test]
fn the_sense_of_a_torus_tells_a_bead_from_a_groove() {
    let faces = |reversed| bar_faces(Face::Torus((3.0, 2.0), 1.0, reversed));
    assert_eq!(shown(&faces(false), bar(true)).expect("a bead").len(), 3);
    assert_eq!(shown(&faces(true), bar(true)).expect("a groove").len(), 1);
    assert_eq!(
        shown(&faces(false), bar(false)),
        Some(regions(&[
            &["axis", "left", "right", "upper"],
            &["round", "upper"]
        ]))
    );
    assert_eq!(
        shown(&faces(true), bar(false)),
        None,
        "the Sketch lost the arc of the groove"
    );
}

#[test]
fn a_torus_about_another_circle_leaves_the_profile_open() {
    for (center, radius) in [
        ((3.5, 2.0), 1.0),
        ((3.0, 1.0), 2.0_f64.sqrt()),
        ((3.0, 2.0), 1.5),
    ] {
        assert_eq!(
            shown(&bar_faces(Face::Torus(center, radius, false)), bar(false)),
            None,
            "{center:?} {radius}"
        );
    }
}

/// The normal of a torus points toward the center of a tube on the other side of
/// the axis.
#[test]
fn an_arc_about_a_center_across_the_axis_sweeps_an_inner_sheet() {
    let radius = 10.0_f64.sqrt();
    let [start, end] = [3.0_f64.atan2(1.0), 3.0_f64.atan2(-1.0)];
    let mut curves = bar(false);
    curves[4].1 = SketchGeometry::arc(
        Point2::new(3.0, -1.0),
        Length::new(radius).unwrap(),
        Angle::new(start).unwrap(),
        Angle::new(end).unwrap(),
    )
    .unwrap();
    let faces = |reversed| bar_faces(Face::Torus((3.0, 1.0), radius, reversed));
    assert_eq!(
        shown(&faces(true), curves.clone()),
        Some(regions(&[
            &["axis", "left", "right", "upper"],
            &["round", "upper"]
        ]))
    );
    assert_eq!(shown(&faces(false), curves), None);
}

fn quarter(start: Angle, end: Angle) -> (&'static str, SketchGeometry) {
    let (center, radius) = (Point2::new(4.0, 0.0), Length::new(2.0).unwrap());
    let arc = SketchGeometry::arc(center, radius, start, end);
    ("round", arc.unwrap())
}

#[test]
fn a_sphere_shows_the_arc_about_its_center() {
    let curves = vec![
        line("axis", (0.0, 0.0), (6.0, 0.0)),
        line("left", (0.0, 2.0), (0.0, 0.0)),
        line("upper", (4.0, 2.0), (0.0, 2.0)),
        quarter(Angle::ZERO, Angle::QUARTER_TURN),
    ];
    let whole: &[&[&str]] = &[&["axis", "left", "round", "upper"]];
    for (radius, reversed, expected) in [
        (2.0, false, Some(regions(whole))),
        (-2.0, true, Some(regions(whole))),
        (2.0, true, None),
        (-2.0, false, None),
        (2.5, false, None),
    ] {
        let faces = [
            (Face::Plane, [(0.0, 2.0), (0.0, 0.0)]),
            (Face::Cylinder, [(0.0, 2.0), (4.0, 2.0)]),
            (
                Face::Sphere(4.0, radius, reversed),
                [(4.0, 2.0), (6.0, 0.0)],
            ),
        ];
        assert_eq!(
            shown(&faces, curves.clone()),
            expected,
            "{radius} {reversed}"
        );
    }
}

/// Both halves of a ball have the same circle and the same sphere.
#[test]
fn the_sense_of_a_plane_tells_the_halves_of_a_ball() {
    let curves = vec![
        line("axis", (2.0, 0.0), (4.0, 0.0)),
        line("flat", (4.0, 0.0), (4.0, 2.0)),
        quarter(Angle::QUARTER_TURN, Angle::HALF_TURN),
    ];
    let half: [Turned; 2] = [
        (Face::Plane, [(4.0, 2.0), (4.0, 0.0)]),
        (Face::Sphere(4.0, 2.0, false), [(4.0, 2.0), (2.0, 0.0)]),
    ];
    for (reversed, expected) in [
        (false, Some(regions(&[&["axis", "flat", "round"]]))),
        (true, None),
    ] {
        let mut after = bodies(&[&half]);
        let plane = PlaneSurface::try_new(Point3::new(4.0, 0.0, 0.0), ALONG, ACROSS);
        after.face_samples.push(AsmHistoricalFaceSample {
            face: after.faces[0],
            surface: HistoricalFaceSurface::Plane(plane.unwrap()),
            reversed,
        });
        in_order(&mut after.face_samples, |row| row.face);
        assert_eq!(
            shown_between([bodies(&[]), after], curves.clone(), (0.0, 0.0)),
            expected,
            "{reversed}"
        );
    }
}

/// The stored apex of the seam lies past the tip of the cone, within the
/// tolerance.
#[test]
fn a_cone_whose_seam_starts_at_the_apex_has_material_toward_the_axis() {
    let curves = vec![
        line("axis", (0.0, 0.0), (3.0, 0.0)),
        line("slope", (3.0, 0.0), (0.0, 2.0)),
        line("left", (0.0, 2.0), (0.0, 0.0)),
    ];
    let faces = [
        (Face::Seamed((1.5, 1.0)), [(3.000_000_5, 0.0), (0.0, 2.0)]),
        (Face::Plane, [(0.0, 2.0), (0.0, 0.0)]),
    ];
    for (reversed, expected) in [
        (false, Some(regions(&[&["axis", "left", "slope"]]))),
        (true, None),
    ] {
        let mut after = bodies(&[&faces]);
        let half_angle = (2.0_f64 / 3.0).atan();
        after.surface_cones.push(AsmHistoricalCone {
            surface: after.face_surfaces[0].carrier,
            apex: Point3::new(3.0, 0.0, 0.0),
            axis: ALONG,
            half_angle,
        });
        let origin = Point3::new(0.0, 0.0, 0.0);
        let cone = ConeSurface::try_new(origin, ALONG.scale(-1.0), ACROSS, 2.0, 1.0, half_angle);
        after.face_samples.push(AsmHistoricalFaceSample {
            face: after.faces[0],
            surface: HistoricalFaceSurface::Cone(cone.unwrap()),
            reversed,
        });
        assert_eq!(
            shown_between([bodies(&[]), after], curves.clone(), (0.0, 0.0)),
            expected,
            "{reversed}"
        );
    }
}

#[test]
fn a_face_with_neither_surface_nor_seam_leaves_the_profile_open() {
    assert_eq!(shown(&bar_faces(Face::Unread), bar(false)), None);
}

#[test]
fn a_curve_close_to_the_middle_of_a_seam_does_not_sweep_it() {
    let faces = bar_faces(Face::Seamed((3.0, 3.004)));
    assert_eq!(shown(&faces, bar(false)), None);
}

#[test]
fn a_spent_work_limit_leaves_the_sets_undecided() {
    let curve = SketchEntityId::mint("synthetic:test:curve#axis").unwrap();
    let piece = Piece {
        curve: &curve,
        regions: vec![(0, true)],
        points: vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
        form: Form::Line,
    };
    let work = ProfileGeometryWork::with_arrangement_work(0);
    assert!(selected(&[piece], 1, &[], TOLERANCE, &work).is_err());
    assert!(work.skipped());
}

#[test]
fn two_regions_that_can_each_sweep_a_face_leave_the_profile_open() {
    let curves = ["first", "second"]
        .map(|name| SketchEntityId::mint(format!("synthetic:test:curve#{name}")).unwrap());
    let [start, middle, end] = [(0.0, 1.0), (1.0, 2.0), (2.0, 1.0)].map(|(u, v)| Point2::new(u, v));
    let pieces = curves
        .iter()
        .enumerate()
        .map(|(region, curve)| Piece {
            curve,
            regions: vec![(region, true)],
            points: vec![start, middle, end],
            form: Form::Other,
        })
        .collect::<Vec<_>>();
    let face = [Trace::Curve(CurveTrace {
        start,
        end: Some(end),
        tube: None,
        middle: Some(middle),
    })];
    let read = |pieces: &[Piece<'_>]| {
        let work = ProfileGeometryWork::new();
        selected(pieces, pieces.len(), &face, TOLERANCE, &work).ok()
    };
    assert_eq!(read(&pieces[..1]), Some(Some(vec![0])));
    assert_eq!(read(&pieces), None);
}

#[test]
fn the_middle_of_a_seam_tells_a_bead_from_a_groove() {
    let bead = shown(&bar_faces(Face::Seamed((3.0, 3.0))), bar(true)).expect("a bead");
    assert_eq!(bead.len(), 3);
    let groove = shown(&bar_faces(Face::Seamed((3.0, 1.0))), bar(true)).expect("a groove");
    assert_eq!(groove.len(), 1);
    assert_eq!(
        shown(&bar_faces(Face::Seamed((3.0, 2.5))), bar(true)),
        None,
        "no arc runs through the middle"
    );
}

/// The side faces of a partial turn have edges that are no circles.
#[test]
fn a_face_with_an_edge_that_does_not_turn_leaves_the_profile_open() {
    let mut after = bodies(&[&DISC]);
    let edge = 1400;
    let mut rows = after.edge_vertices.iter().cloned().collect::<Vec<_>>();
    let row = rows.iter_mut().find(|row| row.edge == edge).unwrap();
    row.end_vertex += 2;
    after.edge_vertices = rows.into();
    assert_eq!(shown_between([bodies(&[]), after], cup(), (0.0, 0.0)), None);
}

fn axis_of(after: AsmHistoricalTopology) -> Option<AxisValue> {
    let histories = [states([bodies(&[]), after])];
    with(&histories, Vec::new(), |resolution| {
        axis_of_new_bodies(resolution, (2, 1))
    })
}

#[test]
fn the_circles_of_a_new_body_state_its_axis() {
    let axis = axis_of(bodies(&[&CUP])).expect("an axis");
    assert_eq!(*axis.direction.as_raw(), ALONG);
    let origin = axis.origin.get();
    assert_eq!((origin.y, origin.z), (0.0, 0.0));
}

#[test]
fn circles_about_different_lines_state_no_axis() {
    let mut after = bodies(&[&CUP]);
    let mut rows = after.curve_axes.iter().cloned().collect::<Vec<_>>();
    rows[1].origin.y = 0.5;
    after.curve_axes = rows.into();
    assert!(axis_of(after).is_none());
}

/// A circle that is not read, or a face about another line, is no proof.
#[test]
fn a_face_that_does_not_turn_about_the_circles_states_no_axis() {
    let mut unread = bodies(&[&CUP]);
    unread.curve_axes.pop();
    assert!(axis_of(unread).is_none());
    let mut beside = bodies(&[&CUP]);
    beside.surface_cylinders[0].origin.y = 0.5;
    assert!(axis_of(beside).is_none());
}

/// A round plate with its right end at the start of [`peg`].
const PLATE: [Turned; 3] = [
    (Face::Plane, [(-3.0, 7.0), (-3.0, 0.0)]),
    (Face::Cylinder, [(-3.0, 7.0), (0.0, 7.0)]),
    (Face::Plane, [(0.0, 7.0), (0.0, 0.0)]),
];

/// The slot of the right end of [`PLATE`] in its first body.
const PLATE_END: i64 = 1003;

/// The plate with the peg joined to its right end.
const PEGGED: [Turned; 6] = [
    PLATE[0],
    PLATE[1],
    (Face::Touched(4.0), PLATE[2].1),
    (Face::Cylinder, [(0.0, 4.0), (5.0, 4.0)]),
    (Face::Cone(9.0), [(5.0, 4.0), (6.0, 3.0)]),
    (Face::Plane, [(6.0, 3.0), (6.0, 0.0)]),
];

/// The outline of the peg, a line that divides it, and a corner that closes a
/// region above its cone.
fn peg() -> Vec<(&'static str, SketchGeometry)> {
    vec![
        line("axis", (0.0, 0.0), (6.0, 0.0)),
        line("end", (6.0, 0.0), (6.0, 3.0)),
        line("cone", (6.0, 3.0), (5.0, 4.0)),
        line("side", (5.0, 4.0), (0.0, 4.0)),
        line("foot", (0.0, 4.0), (0.0, 0.0)),
        line("divider", (2.0, 0.0), (2.0, 4.0)),
        line("corner-up", (6.0, 3.0), (6.0, 4.0)),
        line("corner-back", (6.0, 4.0), (5.0, 4.0)),
    ]
}

const PEG_FOOT: &[&str] = &["axis", "divider", "foot", "side"];
const PEG_END: &[&str] = &["axis", "cone", "divider", "end", "side"];

fn joined_between(
    before: &[Turned],
    after: &[Turned],
    updated: &[i64],
    curves: Vec<(&str, SketchGeometry)>,
) -> Shown {
    let history = states_with([bodies(&[before]), bodies(&[after])], updated);
    shown_by(&sketch(), history, curves, (0.0, 0.0), Turn::Join)
}

fn joined(curves: Vec<(&str, SketchGeometry)>) -> Shown {
    joined_between(&PLATE, &PEGGED, &[PLATE_END], curves)
}

/// The foot has no new face, and the divider lies inside the new material.
#[test]
fn the_circle_that_a_join_leaves_in_an_older_plane_closes_the_outline() {
    assert_eq!(joined(peg()), Some(regions(&[PEG_FOOT, PEG_END])));
}

#[test]
fn a_foot_beside_the_older_plane_leaves_the_profile_open() {
    let mut moved = peg();
    moved[4] = line("foot", (0.5, 4.0), (0.5, 0.0));
    assert_eq!(joined(moved), None);
}

/// A sweep of the region behind the foot changes nothing, so the faces do not
/// tell whether it is picked.
#[test]
fn a_region_inside_the_older_body_leaves_the_profile_open() {
    let mut deeper = peg();
    deeper.extend([
        line("axis-behind", (0.0, 0.0), (-2.0, 0.0)),
        line("back", (-2.0, 0.0), (-2.0, 4.0)),
        line("side-behind", (-2.0, 4.0), (0.0, 4.0)),
    ]);
    assert_eq!(joined(deeper), None);
}

#[test]
fn a_region_apart_from_the_new_faces_leaves_a_join_open() {
    let apart = |sign: f64| {
        let mut curves = peg();
        curves.extend([
            line("low", (-2.0, sign), (-1.0, sign)),
            line("slope", (-1.0, sign), (-2.0, 2.0 * sign)),
            line("back", (-2.0, 2.0 * sign), (-2.0, sign)),
        ]);
        curves
    };
    assert_eq!(joined(apart(1.0)), None);
    assert_eq!(
        joined(apart(-1.0)),
        Some(regions(&[PEG_FOOT, PEG_END])),
        "the region lies across the axis"
    );
}

/// The step keeps no loop of the older plane, or it changes no older face.
#[test]
fn a_join_that_changes_an_older_face_otherwise_leaves_the_profile_open() {
    let mut wider = PLATE;
    wider[1].1[1] = (0.0, 8.0);
    wider[2].1[0] = (0.0, 8.0);
    assert_eq!(joined_between(&wider, &PEGGED, &[PLATE_END], peg()), None);
    assert_eq!(joined_between(&PLATE, &PEGGED, &[], peg()), None);
}

/// The circle of the peg replaces the edge of a hole in the older plane.
#[test]
fn a_join_that_replaces_a_loop_of_the_older_plane_leaves_the_profile_open() {
    let mut pierced = PLATE;
    pierced[2].0 = Face::Touched(2.0);
    assert_eq!(joined_between(&pierced, &PEGGED, &[PLATE_END], peg()), None);
}

#[test]
fn a_new_body_is_no_join() {
    let history = states([bodies(&[]), bodies(&[&PEGGED])]);
    let shown = shown_by(&sketch(), history, peg(), (0.0, 0.0), Turn::Join);
    assert_eq!(shown, None);
}
