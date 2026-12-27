// SPDX-License-Identifier: Apache-2.0
//! Directions that the copies of a rectangular pattern fix.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{ContainerId, FeatureId, ParameterId};
use cadmpeg_ir::design::names::{
    CodecName, GenerationRole, InstanceIndex, NameEntry, NameKind, NameTable, TopoName,
};
use cadmpeg_ir::design::ops::shared::{LinearRun, PatternLayout, PatternRun, Spacing};
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::analytic::{
    ConeSurface, CylinderSurface, PlaneSurface, SphereSurface, TorusSurface,
};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::{FaceId, LoopId, ProductDefinitionId, ShellId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::{Face, FaceLoops, Sense};

use super::super::binding;
use super::super::dimensions::FeatureFacts;
use super::super::selections::{Home, Homes, Place, Reach};
use super::state;
use crate::operation::{DirectedRun, Layout, Operands, PatternOperands, Target};

const PITCHES: [f64; 2] = [25.0, 40.0];

fn feature(name: &str) -> FeatureId {
    FeatureId::mint(format!("catia:outer:feature#{name}")).unwrap()
}

fn hole(role: &str) -> TopoName {
    TopoName::Generated {
        kind: NameKind::Face,
        feature: feature("hole"),
        role: Some(GenerationRole::Other(
            CodecName::new(&cadmpeg_ir::codec_id!("catia"), role).unwrap(),
        )),
        generator: None,
        index: None,
    }
}

fn copy(steps: &[i32], of: TopoName) -> TopoName {
    TopoName::Instance {
        feature: feature("pattern"),
        instance: InstanceIndex(steps.to_vec()),
        of: Box::new(of),
    }
}

fn trimmed(name: TopoName) -> TopoName {
    TopoName::Modified {
        feature: feature("trim"),
        from: Box::new(name),
    }
}

fn bore(x: f64, y: f64) -> SolvedSurfaceGeometry {
    let [axis, across] = [Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0)];
    // The origin of an axis is free along it.
    let origin = Point3::new(x, y, x * 0.5);
    SolvedSurfaceGeometry::Cylinder(CylinderSurface::try_new(origin, axis, across, 3.0).unwrap())
}

fn wall(origin: [f64; 3], normal: [f64; 3], across: [f64; 3]) -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(origin.into(), normal.into(), across.into()).unwrap(),
    )
}

fn part(faces: Vec<(TopoName, SolvedSurfaceGeometry)>) -> (NameTable, Topology) {
    let mut names = BTreeMap::new();
    let mut geometry = Topology::default();
    for (index, (name, surface)) in faces.into_iter().enumerate() {
        let face = FaceId::mint(format!("catia:standard:face#{index}")).unwrap();
        let carrier = SurfaceId::mint(format!("catia:standard:surface#{index}")).unwrap();
        geometry.surfaces.push(Surface::new(
            carrier.clone(),
            SurfaceGeometry::Solved(surface),
        ));
        geometry.faces.push(Face::new(
            face.clone(),
            ShellId::mint("catia:standard:shell#0").unwrap(),
            carrier,
            Sense::Forward,
            FaceLoops::unspecified(vec![
                LoopId::mint(format!("catia:standard:loop#{index}")).unwrap()
            ]),
        ));
        names.insert(
            EntityRef::Face(face),
            NameEntry {
                name: Some(name),
                ..NameEntry::new()
            },
        );
    }
    (names.into(), geometry)
}

fn parameter(axis: usize) -> ParameterId {
    ParameterId::mint(format!("catia:outer:parameter#{axis}")).unwrap()
}

fn facts(runs: usize) -> BTreeMap<FeatureId, FeatureFacts> {
    let run = |axis: usize| DirectedRun {
        direction: Target {
            entity_id: 4,
            feature: feature("line"),
            native_ref: "catia:outer:object-record#4".to_owned(),
            datum: None,
            stateless: true,
            selected: None,
            principal: None,
            external: false,
            withheld: false,
        },
        measured: None,
        run: PatternRun {
            spacing: Spacing::Pitch {
                count: None,
                pitch: Some(Dimension::Parameter(parameter(axis))),
            },
            sides: None,
            seed: None,
            increments: Vec::new(),
        },
    };
    let parameters = PITCHES
        .iter()
        .enumerate()
        .map(|(axis, pitch)| {
            DesignParameter::driven(
                parameter(axis),
                ProductDefinitionId::mint("catia:outer:definition#0").unwrap(),
                feature("pattern"),
                Quantity::LENGTH,
                FiniteReal::new(*pitch),
            )
        })
        .collect();
    let operands = Operands {
        pattern: Some(Box::new(PatternOperands {
            seeds: Vec::new(),
            layout: Layout::Rectangular {
                first: run(0),
                second: (runs == 2).then(|| run(1)),
            },
        })),
        ..Operands::default()
    };
    BTreeMap::from([(
        feature("pattern"),
        FeatureFacts {
            name: None,
            parameters,
            operands,
        },
    )])
}

/// The directions that the feature states, and whether every run has one.
fn directions(
    runs: usize,
    faces: Vec<(TopoName, SolvedSurfaceGeometry)>,
) -> ([Option<[f64; 3]>; 2], bool) {
    let (names, geometry) = part(faces);
    let mut facts = facts(runs);
    let settled = state(&mut facts, &names, &geometry);
    let body = ContainerId::mint("catia:outer:container#body").unwrap();
    let homes = Homes {
        features: BTreeMap::from([(feature("line"), Home::Unordered(None))]),
        stateless: BTreeSet::from([feature("line")]),
        sketches: BTreeMap::new(),
    };
    let reach = Reach {
        place: Place::Body {
            container: &body,
            before: &[],
            first: false,
        },
        homes: &homes,
    };
    let stated = facts[&feature("pattern")]
        .operands
        .pattern
        .as_deref()
        .unwrap();
    let PatternLayout::Linear(layout) = binding::pattern(stated, reach).unwrap().layout else {
        panic!("a linear layout");
    };
    let resolved = |run: Option<&LinearRun>| {
        run?.direction
            .resolved
            .map(|direction| Vector3::from(direction).into())
    };
    (
        [
            resolved(Some(&layout.first)),
            resolved(layout.second.as_ref()),
        ],
        settled == BTreeSet::from([feature("pattern")]),
    )
}

#[test]
fn the_copies_of_a_bore_state_the_direction_of_each_run() {
    let faces = vec![
        (hole("wall"), bore(10.0, 5.0)),
        (copy(&[1, 0], hole("wall")), bore(-15.0, 5.0)),
        (copy(&[0, 1], hole("wall")), bore(10.0, 45.0)),
        (
            trimmed(copy(&[2, 1], trimmed(hole("wall")))),
            bore(-40.0, 45.0),
        ),
    ];
    assert_eq!(
        directions(2, faces),
        ([Some([-1.0, 0.0, 0.0]), Some([0.0, 1.0, 0.0])], true)
    );
}

#[test]
fn two_copies_state_a_run_without_the_seed() {
    let faces = vec![
        (copy(&[1], hole("wall")), bore(10.0, 5.0)),
        (copy(&[3], hole("wall")), bore(10.0, -45.0)),
    ];
    assert_eq!(directions(1, faces), ([Some([0.0, -1.0, 0.0]), None], true));
}

#[test]
fn a_copy_is_measured_from_the_face_of_its_shape() {
    let [x, y] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    let faces = vec![
        (trimmed(hole("wall")), wall([90.0, 0.0, 0.0], x, y)),
        (hole("wall"), bore(10.0, 5.0)),
        (copy(&[1], hole("wall")), bore(35.0, 5.0)),
    ];
    assert_eq!(directions(1, faces), ([Some(x), None], true));
}

#[test]
fn planes_state_a_run_where_two_normals_fix_it() {
    let [x, y] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    let across = || {
        vec![
            (hole("front"), wall([0.0; 3], x, y)),
            (copy(&[1], hole("front")), wall([25.0, 9.0, 0.0], x, y)),
        ]
    };
    assert_eq!(directions(1, across()), ([None, None], false));
    let mut faces = across();
    faces.push((hole("side"), wall([0.0; 3], y, x)));
    faces.push((copy(&[1], hole("side")), wall([7.0, 0.0, 0.0], y, x)));
    assert_eq!(directions(1, faces), ([Some(x), None], true));
}

#[test]
fn a_run_without_agreeing_copies_has_no_direction() {
    let copied = |steps: &[i32], x, y| (copy(steps, hole("wall")), bore(x, y));
    let seed = || (hole("wall"), bore(0.0, 0.0));
    for faces in [
        vec![seed()],
        vec![seed(), copied(&[1], 24.9, 0.0)],
        vec![seed(), copied(&[1], 25.0, 0.0), copied(&[2], 0.0, 50.0)],
        vec![seed(), (copy(&[1], hole("floor")), bore(25.0, 0.0))],
    ] {
        assert_eq!(directions(1, faces), ([None, None], false));
    }
    assert_eq!(
        directions(2, vec![seed(), copied(&[1, 0], 25.0, 0.0)]),
        ([Some([1.0, 0.0, 0.0]), None], false)
    );
}

#[test]
fn a_second_run_with_one_instance_does_not_unsettle_the_pattern() {
    let faces = vec![
        (hole("wall"), bore(10.0, 5.0)),
        (copy(&[1, 0], hole("wall")), bore(-15.0, 5.0)),
    ];
    let (names, geometry) = part(faces);
    let mut facts = facts(2);
    let PatternOperands {
        layout: Layout::Rectangular { second, .. },
        ..
    } = facts
        .get_mut(&feature("pattern"))
        .unwrap()
        .operands
        .pattern
        .as_deref_mut()
        .unwrap()
    else {
        panic!("a rectangular layout");
    };
    second.as_mut().unwrap().run.spacing = Spacing::Pitch {
        count: Some(Dimension::Literal(1)),
        pitch: Some(Dimension::Parameter(parameter(1))),
    };
    let settled = state(&mut facts, &names, &geometry);
    assert_eq!(settled, BTreeSet::from([feature("pattern")]));
    let PatternOperands {
        layout: Layout::Rectangular { first, second },
        ..
    } = facts[&feature("pattern")]
        .operands
        .pattern
        .as_deref()
        .unwrap()
    else {
        panic!("a rectangular layout");
    };
    assert_eq!(
        first.measured.map(|v| Vector3::from(v).into()),
        Some([-1.0, 0.0, 0.0])
    );
    assert!(second.as_ref().unwrap().measured.is_none());
}

#[test]
fn spheres_tori_and_circular_cones_fix_a_run_direction() {
    let [axis, across] = [Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0)];
    let sphere = |x: f64, r: f64| {
        SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(Point3::new(x, 0.0, 0.0), axis, across, r).unwrap(),
        )
    };
    let torus = |x: f64| {
        SolvedSurfaceGeometry::Torus(
            TorusSurface::try_new(Point3::new(x, 0.0, 0.0), axis, across, 10.0, 2.0).unwrap(),
        )
    };
    let cone = |x: f64, z: f64, r: f64, angle: f64, a: Vector3| {
        SolvedSurfaceGeometry::Cone(
            ConeSurface::try_new(Point3::new(x, 0.0, z), a, across, r, 1.0, angle).unwrap(),
        )
    };
    // Positive shift along +X by PITCHES[0] = 25.0 mm.
    for faces in [
        vec![
            (hole("dome"), sphere(0.0, 5.0)),
            (copy(&[1], hole("dome")), sphere(25.0, 5.0)),
        ],
        vec![
            (hole("ring"), torus(0.0)),
            (copy(&[1], hole("ring")), torus(25.0)),
        ],
        // Same cone apex shifted by +25 in X, even with flipped (-angle, -axis) and axial slide.
        vec![
            (hole("taper"), cone(0.0, 0.0, 5.0, 0.25, axis)),
            (
                copy(&[1], hole("taper")),
                cone(
                    25.0,
                    10.0,
                    5.0 + 10.0 * 0.25_f64.tan(),
                    -0.25,
                    axis.scale(-1.0),
                ),
            ),
        ],
    ] {
        assert_eq!(directions(1, faces), ([Some([1.0, 0.0, 0.0]), None], true));
    }
    // Opposite cone orientation or mismatched sphere radius must not settle.
    for faces in [
        vec![
            (hole("dome"), sphere(0.0, 5.0)),
            (copy(&[1], hole("dome")), sphere(25.0, 6.0)),
        ],
        vec![
            (hole("taper"), cone(0.0, 0.0, 5.0, 0.25, axis)),
            (
                copy(&[1], hole("taper")),
                cone(25.0, 0.0, 5.0, 0.25, axis.scale(-1.0)),
            ),
        ],
    ] {
        assert_eq!(directions(1, faces), ([None, None], false));
    }
}

#[test]
fn blend_wrapped_copies_measure_a_run_when_stationary_sides_allow_it() {
    let [x, y, z] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let torus = |cx: f64, major: f64| {
        SolvedSurfaceGeometry::Torus(
            TorusSurface::try_new(Point3::new(cx, 0.0, 10.0), z.into(), x.into(), major, 2.0)
                .unwrap(),
        )
    };
    let sphere = |cx: f64| {
        SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(Point3::new(cx, 0.0, 10.0), z.into(), x.into(), 5.0).unwrap(),
        )
    };
    let blend = |between: Vec<TopoName>| TopoName::Blend {
        feature: feature("fillet"),
        between,
        index: None,
    };
    let modified = |from: TopoName| TopoName::Modified {
        feature: feature("cut"),
        from: Box::new(from),
    };
    let stationary_plane = hole("top");
    // Two blends at steps [1] and [2] sharing a horizontal stationary plane (normal Z,
    // perpendicular to the -X run) with two distinct torus radii under one normalized key.
    let faces = vec![
        (stationary_plane.clone(), wall([0.0, 0.0, 12.0], z, x)),
        (
            blend(vec![
                modified(stationary_plane.clone()),
                modified(copy(&[1], hole("wall"))),
            ]),
            torus(30.0, 27.955),
        ),
        (
            blend(vec![
                modified(stationary_plane.clone()),
                modified(copy(&[1], hole("wall"))),
            ]),
            torus(-30.0, 27.94),
        ),
        (
            blend(vec![
                modified(stationary_plane.clone()),
                modified(copy(&[2], hole("wall"))),
            ]),
            torus(5.0, 27.955),
        ),
        (
            blend(vec![
                modified(stationary_plane.clone()),
                modified(copy(&[2], hole("wall"))),
            ]),
            torus(-55.0, 27.94),
        ),
    ];
    assert_eq!(directions(1, faces), ([Some([-1.0, 0.0, 0.0]), None], true));

    // A blend between two faces of the same (pattern, step) translates rigidly with no stationary side.
    let internal = vec![
        (
            blend(vec![copy(&[1], hole("wall")), copy(&[1], hole("floor"))]),
            torus(0.0, 10.0),
        ),
        (
            blend(vec![copy(&[2], hole("wall")), copy(&[2], hole("floor"))]),
            torus(25.0, 10.0),
        ),
    ];
    assert_eq!(
        directions(1, internal),
        ([Some([1.0, 0.0, 0.0]), None], true)
    );

    // Negative: stationary plane not parallel to run, stationary sphere, and mixed instance steps.
    let perpendicular_plane = vec![
        (stationary_plane.clone(), wall([0.0; 3], x, y)),
        (
            blend(vec![stationary_plane.clone(), copy(&[1], hole("wall"))]),
            torus(0.0, 10.0),
        ),
        (
            blend(vec![stationary_plane.clone(), copy(&[2], hole("wall"))]),
            torus(25.0, 10.0),
        ),
    ];
    assert_eq!(directions(1, perpendicular_plane), ([None, None], false));

    let curved_stationary = vec![
        (stationary_plane.clone(), sphere(0.0)),
        (
            blend(vec![stationary_plane.clone(), copy(&[1], hole("wall"))]),
            torus(0.0, 10.0),
        ),
        (
            blend(vec![stationary_plane.clone(), copy(&[2], hole("wall"))]),
            torus(25.0, 10.0),
        ),
    ];
    assert_eq!(directions(1, curved_stationary), ([None, None], false));

    let mixed_steps = vec![
        (
            blend(vec![copy(&[1], hole("wall")), copy(&[2], hole("floor"))]),
            torus(0.0, 10.0),
        ),
        (
            blend(vec![copy(&[2], hole("wall")), copy(&[3], hole("floor"))]),
            torus(25.0, 10.0),
        ),
    ];
    assert_eq!(directions(1, mixed_steps), ([None, None], false));

    // A blend against a non-translating stationary plane must not invalidate a
    // direction already fixed by plain copied faces.
    let plain_plus_blocked_blend = vec![
        (hole("seed"), torus(0.0, 5.0)),
        (copy(&[1], hole("seed")), torus(25.0, 5.0)),
        (stationary_plane.clone(), wall([0.0; 3], x, y)),
        (
            blend(vec![stationary_plane.clone(), copy(&[1], hole("wall"))]),
            torus(0.0, 10.0),
        ),
        (
            blend(vec![stationary_plane.clone(), copy(&[2], hole("wall"))]),
            torus(25.0, 10.0),
        ),
    ];
    assert_eq!(
        directions(1, plain_plus_blocked_blend),
        ([Some([1.0, 0.0, 0.0]), None], true)
    );
}
