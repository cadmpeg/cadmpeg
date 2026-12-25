// SPDX-License-Identifier: Apache-2.0

use crate::brep::attrib::NativeIdentity;
use crate::test_support::tessellation::open_top_mesh;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write;

use crate::design_read::sketches::{
    SketchEntity, SketchGeometry, SketchGeometryDefinition as Geometry, SketchPlacement,
};
use crate::design_read::DesignRead;
use cadmpeg_core::decode::test_support::service_decode_context;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ids::{ConfigurationId, ParameterId};
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::{Extrude, ExtrudeDirection, ExtrudeOrigin};
use cadmpeg_ir::design::options::{BodyForm, BooleanOp, NativeOption, SymmetricMeasure};
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::document::{CadIr, Topology};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::topology::Unstated;

use super::{no_ids, noted, objects, part_with_history, timeline_feature, typed_timeline_with_ids};
use crate::design_v11::parameters::Entries;
use crate::design_v11::read::objects::Objects;
use crate::design_v11::read::selections::Hops;
use crate::design_v11::read::Read;
use crate::design_v11::tree::timeline;
use crate::design_v11::typed;
use crate::loss::SldprtLossCode;
use crate::resolved_features::datums::Datums;
use crate::resolved_features::extrusion_start::StartCondition;
use crate::resolved_features::terminations::StartOffset;
use crate::resolved_features::terminations::{
    EndSpec, FaceCondition, FaceReference, SecondDirection, SecondEnd, Termination, WalkedFace,
};

const EPS_VALUE: f64 = 1.0e-12;

/// `Boss` of a part, with its state, its notes, its dimensions by name, and
/// the quantity of each dimension bound.
struct Boss {
    extrude: Extrude,
    unstated: Option<Unstated>,
    notes: Vec<LossNote>,
    dimensions: BTreeMap<&'static str, ParameterId>,
    bound: HashMap<ParameterId, ValueKind>,
}

impl Boss {
    fn unread(&self, operand: &str) -> bool {
        self.unstated == Some(Unstated::Members)
            && noted(&self.notes, SldprtLossCode::DesignOperandUnread)
                .is_some_and(|note| note.message.contains(operand))
    }

    /// Whether `amount` is the dimension `name`.
    fn is<T: PartialEq + Clone>(&self, amount: &Dimension<T>, name: &str) -> bool {
        *amount == Dimension::Parameter(self.dimensions[name].clone())
    }

    /// Whether `limit` is the amount that the dimension `name` holds.
    fn holds(&self, limit: &Limit<Length>, name: &str) -> bool {
        matches!(limit, Limit::Amount(amount) if self.is(amount, name))
    }

    fn noted(&self, code: SldprtLossCode) -> bool {
        noted(&self.notes, code).is_some()
    }
}

/// A solid of which `Boss` is a part: a cube of side 10 along the normal of
/// its profile, a square of side 6, which lies `start` above the cube's base.
/// `faces` says how the cube's faces stand.
struct Solid {
    start: f64,
    faces: Faces,
}

/// How the faces of the cube of a [`Solid`] stand.
#[derive(Clone, Copy, Debug)]
enum Faces {
    /// Every face whole and facing out of the cube.
    Whole,
    /// The mesh of the top face leaves the profile's square open.
    Open,
    /// Every face facing into the cube, which bounds a cavity.
    Cavity,
}

impl Solid {
    fn place(&self, ir: &mut CadIr, read: &mut DesignRead) {
        ir.geometry = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
        read.sketches[0].placement = SketchPlacement::try_resolved(
            Point3::new(0.0, 0.0, self.start),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap();
        match self.faces {
            Faces::Whole => {}
            Faces::Open => ir.model.tessellations.push(open_top_mesh(
                &ir.geometry,
                "synthetic:cut:mesh#opening",
                [(2.0, 2.0), (8.0, 2.0), (8.0, 8.0), (2.0, 8.0)],
            )),
            Faces::Cavity => {
                for face in &mut ir.geometry.faces {
                    face.sense = cadmpeg_ir::topology::Sense::Reversed;
                }
            }
        }
        let sketch = read.sketches[0].id.clone();
        let corners = [(2.0, 2.0), (8.0, 2.0), (8.0, 8.0), (2.0, 8.0)];
        let ends = corners.iter().zip(corners.iter().cycle().skip(1));
        read.sketch_constraints.clear();
        read.sketch_entities = ends
            .enumerate()
            .map(|(index, (start, end))| {
                SketchEntity::new(
                    SketchEntityId::mint(format!("sldprt:model:sketch-entity#test:side{index}"))
                        .unwrap(),
                    sketch.clone(),
                    SketchGeometry::try_from(Geometry::Line {
                        start: Point2::new(start.0, start.1),
                        end: Point2::new(end.0, end.1),
                    })
                    .unwrap(),
                )
            })
            .collect();
    }
}

fn fixture_of(class: &str, keywords: &[u8]) -> (CadIr, crate::native::SldprtNative, DesignRead) {
    let ir = part_with_history(
        keywords,
        &[
            ("moRefPlane_c", "Front", 2),
            ("moRefPlane_c", "Top", 3),
            ("moRefPlane_c", "Right", 4),
            ("moOriginProfileFeature_c", "Origin", 106),
            ("moProfileFeature_c", "Sketch1", 8),
            (class, "Boss", 7),
        ],
    );
    let (ir, read) = super::state_zero::read_fixture_for(ir);
    let native = crate::test_support::native::sldprt_native(&ir);
    (ir, native, read)
}

fn fixture(keywords: &[u8]) -> (CadIr, crate::native::SldprtNative, DesignRead) {
    fixture_of("moExtrusion_c", keywords)
}

/// `Boss`, whose record holds `dimensions`, which is a part of `solid`, and
/// whose lane objects are as `change` leaves them for its record.
fn boss(
    dimensions: &[(&'static str, &str)],
    solid: Option<Solid>,
    change: impl FnOnce(&mut Objects<'_>, &str),
) -> Boss {
    boss_with_read(dimensions, solid, |objects, record, _| {
        change(objects, record);
    })
}

fn boss_with_read(
    dimensions: &[(&'static str, &str)],
    solid: Option<Solid>,
    change: impl FnOnce(&mut Objects<'_>, &str, &mut DesignRead),
) -> Boss {
    boss_with_faces(dimensions, solid, change, |_| Vec::new())
}

/// [`boss_with_read`], where `name` changes the solid and gives the stored
/// lists of its faces.
fn boss_with_faces(
    dimensions: &[(&'static str, &str)],
    solid: Option<Solid>,
    change: impl FnOnce(&mut Objects<'_>, &str, &mut DesignRead),
    name: impl FnOnce(&mut Topology) -> Vec<NativeIdentity<cadmpeg_ir::ids::FaceId>>,
) -> Boss {
    boss_of("moExtrusion_c", dimensions, solid, change, name)
}

/// The history of `Boss`, whose record holds `dimensions`.
fn boss_keywords(dimensions: &[(&'static str, &str)]) -> String {
    let mut listed = String::new();
    for (name, value) in dimensions {
        write!(listed, r#"<Dimension Name="{name}">{value}</Dimension>"#).unwrap();
    }
    format!(
        r#"<Keywords Name="Block"><Sketch Name="Sketch1" Type="ProfileFeature" id="8"><Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension><Dimension Name="D3">10</Dimension></Sketch><Extrusion Name="Boss" Type="BossExtrude" id="7">{listed}</Extrusion></Keywords>"#
    )
}

/// [`boss_with_faces`] for an extrude of the class `class`.
fn boss_of(
    class: &str,
    dimensions: &[(&'static str, &str)],
    solid: Option<Solid>,
    change: impl FnOnce(&mut Objects<'_>, &str, &mut DesignRead),
    name: impl FnOnce(&mut Topology) -> Vec<NativeIdentity<cadmpeg_ir::ids::FaceId>>,
) -> Boss {
    let (mut ir, native, mut stated) = fixture_of(class, boss_keywords(dimensions).as_bytes());
    let record = native
        .feature_histories
        .iter()
        .flat_map(|history| &history.features)
        .find(|record| record.name == "Boss")
        .unwrap();
    match solid {
        Some(solid) => solid.place(&mut ir, &mut stated),
        None => ir.geometry = Topology::default(),
    }
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    change(&mut objects, &record.id, &mut stated);
    let persistent = crate::design_v11::Persistent {
        faces: Box::leak(name(&mut ir.geometry).into_boxed_slice()),
        ..no_ids()
    };
    let (timeline, entries, typed) =
        typed_timeline_with_ids(&ir, &native, None, objects, &stated, None, persistent);
    let feature = timeline_feature(&timeline, "Boss");
    let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
        panic!("expected typed extrude");
    };
    Boss {
        extrude: extrude.as_ref().clone(),
        unstated: feature.unstated,
        notes: typed.operations,
        dimensions: dimensions
            .iter()
            .map(|(name, _)| (*name, entries.owned(&feature.id, name).unwrap().clone()))
            .collect(),
        bound: typed.bound,
    }
}

/// An end spec of `termination`, the reversal word `reversed` and the stored
/// travel `travel`, with no start condition and `outside` unset.
fn end_spec(
    termination: Option<Termination>,
    reversed: Option<bool>,
    travel: Option<[f64; 3]>,
) -> EndSpec {
    EndSpec {
        outside: false,
        start: None,
        termination,
        reversed,
        travel,
        direction: None,
        start_offset: None,
        start_face: None,
        start_entity: None,
        second: None,
    }
}

/// `Boss` with `dimensions`, whose end spec states `termination`.
fn ended(dimensions: &[(&'static str, &str)], termination: Option<Termination>) -> Boss {
    boss(dimensions, None, |objects, record| {
        objects
            .end_specs
            .insert(record.to_owned(), end_spec(termination, Some(false), None));
    })
}

/// The direction of `Boss`, a blind extrude of a sketch in the plane `z = 0`
/// whose end spec names the direction `named` and has the reversal word
/// `reversed`, and whether its side is charged as an assumption.
fn directed(named: [f64; 3], reversed: bool) -> (Option<[f64; 3]>, bool) {
    let boss = boss_with_read(&[("D1", "10")], None, |objects, record, read| {
        read.sketches[0].placement = SketchPlacement::try_resolved(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap();
        let spec = EndSpec {
            direction: Some(named),
            ..end_spec(Some(Termination::ThroughAll), Some(reversed), None)
        };
        objects.end_specs.insert(record.to_owned(), spec);
    });
    let along = match &boss.extrude.direction {
        Some(ExtrudeDirection::Along { direction, .. }) => {
            let direction = cadmpeg_ir::math::Vector3::from(direction.resolved.unwrap());
            Some([direction.x, direction.y, direction.z])
        }
        Some(ExtrudeDirection::ProfileNormal { .. }) => None,
        None => panic!("a direction"),
    };
    let assumed = boss.noted(SldprtLossCode::DesignExtrudeDirectionSideAssumed);
    (along, assumed)
}

/// A named direction has the side of the profile normal that the reversal
/// word gives, whichever way its own vector points.
#[test]
fn an_extrude_along_a_named_direction_keeps_the_side_of_its_reversal_word() {
    assert_eq!(
        directed([0.0, 0.6, 0.8], false),
        (Some([0.0, 0.6, 0.8]), false)
    );
    assert_eq!(
        directed([0.0, -0.6, -0.8], false),
        (Some([0.0, 0.6, 0.8]), false)
    );
    assert_eq!(
        directed([0.0, 0.6, 0.8], true),
        (Some([0.0, -0.6, -0.8]), false)
    );
    // On the line of the profile normal the direction is that normal.
    assert_eq!(directed([0.0, 0.0, -1.0], false), (None, false));
    // In the profile plane the normal gives no side.
    assert_eq!(
        directed([1.0, 0.0, 0.0], true),
        (Some([-1.0, 0.0, 0.0]), true)
    );
}

fn ends(boss: &Boss) -> (&Limit<Length>, &Limit<Length>) {
    let Some(Span::Between { start, end }) = &boss.extrude.span else {
        panic!("a span between two limits: {:?}", boss.extrude.span);
    };
    (start, end)
}

/// An end at a body picks the body of the feature that its list names. A body
/// of an unknown feature leaves the end unread.
#[test]
fn an_extrude_ends_at_the_body_that_its_end_names() {
    use cadmpeg_ir::design::names::{NameKind, TopoName};

    for (producer, known) in [(8, true), (999, false)] {
        let body = Termination::Body {
            condition: FaceCondition::ToFace,
            list: vec![74, producer, 7, 0, 1],
        };
        let boss = ended(&[], Some(body));
        let (_, Limit::ToGeometry { target, .. }) = ends(&boss) else {
            panic!("the extrude ends at geometry");
        };
        let named = matches!(&target.picks, Picks::Named(picks) if matches!(
            &picks.as_slice()[0].target,
            PickTarget::Entity(TopoName::Generated { kind: NameKind::Body, .. })
        ));
        assert_eq!(named, known);
        assert_eq!(boss.unread("the face an extrude ends at"), !known);
    }
}

/// The end spec of an end at a body can hold a depth dimension, which the end
/// does not use: a native option keeps it.
#[test]
fn an_end_at_a_body_keeps_the_depth_that_it_does_not_use() {
    let body = Termination::Body {
        condition: FaceCondition::ToFace,
        list: vec![74, 8, 7, 0, 1],
    };
    let boss = ended(&[("D1", "10")], Some(body));
    let (_, Limit::ToGeometry { offset: None, .. }) = ends(&boss) else {
        panic!("the extrude ends at geometry");
    };
    let depth = Dimension::Parameter(boss.dimensions["D1"].clone());
    let options = boss.extrude.native_options.values().collect::<Vec<_>>();
    assert_eq!(options, [&NativeOption::Length(depth)]);
    assert!(!boss.unread("a dimension that no operand holds"));
}

#[test]
fn an_extrude_picks_the_sketch_beside_it() {
    let boss = ended(&[("D1", "10")], None);
    let Picks::Named(picks) = &boss.extrude.profile.picks else {
        panic!("the profile names its pick");
    };
    assert!(matches!(picks.as_slice(),
        [pick] if matches!(&pick.target, PickTarget::Sketch(_))));
    assert_eq!(boss.extrude.origin, Some(ExtrudeOrigin::ProfilePlane));
}

#[test]
fn an_extrude_without_a_profile_states_an_unread_profile() {
    let boss = boss_with_read(&[("D1", "10")], None, |objects, record, stated| {
        objects.profiles.remove(record);
        let node = stated
            .nodes
            .iter_mut()
            .find(|node| node.name.as_deref() == Some("Boss"))
            .unwrap();
        node.role =
            crate::design_read::nodes::Role::Extrude(crate::design_read::nodes::Profile::Unread);
    });
    assert_eq!(boss.extrude.profile.picks, Picks::Unread);
    assert!(boss.unread("the profile of an extrude"));
    assert!(boss.holds(ends(&boss).1, "D1"));
}

#[test]
fn an_extrude_whose_record_states_no_operation_leaves_it_unread() {
    let boss = boss(&[("D1", "10")], None, |objects, record| {
        objects.operations.remove(record);
    });
    assert_eq!(boss.extrude.output.boolean, None);
    assert!(boss.unread("how the result combines with the bodies"));
}

#[test]
fn a_cut_whose_form_code_states_no_operation_cuts_and_states_the_assumption() {
    let cut = boss(&[("D1", "10")], None, |objects, record| {
        objects.operations.insert(record.to_owned(), BooleanOp::Cut);
        objects.form_11_cuts.insert(record.to_owned());
    });
    assert!(matches!(
        cut.extrude.output.boolean,
        Some(cadmpeg_ir::design::options::Boolean::Apply {
            op: BooleanOp::Cut,
            ..
        })
    ));
    assert!(!cut.unread("how the result combines with the bodies"));
    assert!(noted(&cut.notes, SldprtLossCode::FeatureExtrudeCutAssumed).is_some());
    let stated = boss(&[("D1", "10")], None, |objects, record| {
        objects.operations.insert(record.to_owned(), BooleanOp::Cut);
    });
    assert!(noted(&stated.notes, SldprtLossCode::FeatureExtrudeCutAssumed).is_none());
}

#[test]
fn an_extrude_that_starts_off_its_profile_plane_states_no_origin() {
    for (start, origin) in [
        (
            StartCondition::ProfilePlane,
            Some(ExtrudeOrigin::ProfilePlane),
        ),
        (StartCondition::Offset, None),
        (StartCondition::Unresolved, None),
    ] {
        let boss = boss(&[("D1", "10")], None, |objects, record| {
            objects.end_specs.insert(
                record.to_owned(),
                EndSpec {
                    start: Some(start),
                    ..end_spec(None, Some(false), None)
                },
            );
        });
        assert_eq!(boss.unread("where an extrude starts"), origin.is_none());
        assert_eq!(boss.extrude.origin, origin);
    }
}

/// An offset start lies on the side of the profile plane that the span of
/// its dimension takes relative to the travel of the first direction.
#[test]
fn an_offset_start_takes_the_side_of_its_dimension_span() {
    for (span, along) in [([0.0, 0.0, 0.005], true), ([0.0, 0.0, -0.005], false)] {
        let boss = boss(&[("D1", "10"), ("D19", "5")], None, |objects, record| {
            objects.end_specs.insert(
                record.to_owned(),
                EndSpec {
                    start: Some(StartCondition::Offset),
                    start_offset: Some(StartOffset {
                        dimension: "D19".to_owned(),
                        span: Some(span),
                    }),
                    ..end_spec(
                        Some(Termination::Blind { depth_m: None }),
                        Some(false),
                        Some([0.0, 0.0, 1.0]),
                    )
                },
            );
        });
        let parameter = boss.dimensions["D19"].clone();
        let distance = if along {
            Dimension::Parameter(parameter)
        } else {
            Dimension::Negated(parameter)
        };
        assert_eq!(boss.extrude.origin, Some(ExtrudeOrigin::Offset(distance)));
        assert!(!boss.unread("where an extrude starts"));
    }
}

/// An offset start of an extrude along a named direction takes its side from
/// the profile normal, along which its dimension is measured, and is charged
/// for it.
#[test]
fn an_offset_start_along_a_named_direction_takes_the_side_of_the_normal() {
    let start = |span: [f64; 3], named: Option<[f64; 3]>| {
        boss_with_read(
            &[("D1", "10"), ("D19", "5")],
            None,
            |objects, record, read| {
                read.sketches[0].placement = SketchPlacement::try_resolved(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap();
                let spec = EndSpec {
                    direction: named,
                    start: Some(StartCondition::Offset),
                    start_offset: Some(StartOffset {
                        dimension: "D19".to_owned(),
                        span: Some(span),
                    }),
                    ..end_spec(Some(Termination::ThroughAll), Some(false), None)
                };
                objects.end_specs.insert(record.to_owned(), spec);
            },
        )
    };
    let charged = |boss: &Boss| boss.noted(SldprtLossCode::DesignExtrudeStartOffsetNormal);
    let named = Some([0.0, 0.6, 0.8]);
    for (span, along) in [([0.0, 0.0, 0.005], true), ([0.0, 0.0, -0.005], false)] {
        let boss = start(span, named);
        let parameter = boss.dimensions["D19"].clone();
        let distance = if along {
            Dimension::Parameter(parameter)
        } else {
            Dimension::Negated(parameter)
        };
        assert_eq!(boss.extrude.origin, Some(ExtrudeOrigin::Offset(distance)));
        assert!(charged(&boss));
    }
    assert!(!charged(&start([0.0, 0.0, 0.005], None)));
}

/// An offset start whose dimension writes no span states no side, and so no
/// origin, unless the offset is zero.
#[test]
fn an_offset_start_without_a_span_states_no_origin() {
    let start = |size: &str| {
        boss(&[("D1", "10"), ("D19", size)], None, |objects, record| {
            objects.end_specs.insert(
                record.to_owned(),
                EndSpec {
                    start: Some(StartCondition::Offset),
                    start_offset: Some(StartOffset {
                        dimension: "D19".to_owned(),
                        span: None,
                    }),
                    ..end_spec(
                        Some(Termination::Blind { depth_m: None }),
                        Some(false),
                        Some([0.0, 0.0, 1.0]),
                    )
                },
            );
        })
    };
    let side = "the side of the profile plane where an extrude starts";
    let offset = start("5");
    assert_eq!(offset.extrude.origin, None);
    assert!(offset.unread(side));
    let zero = start("0");
    let distance = Dimension::Parameter(zero.dimensions["D19"].clone());
    assert_eq!(zero.extrude.origin, Some(ExtrudeOrigin::Offset(distance)));
    assert!(!zero.unread(side));
}

/// A start of type 1 takes the face that its reference names as the origin,
/// and states no origin where the face is unread.
#[test]
fn a_face_start_takes_its_face_as_the_origin() {
    use crate::carchive::reader::{ComponentPath, ForeignEntity};

    let list = vec![81, 5, 7, 0, 1, 0, 0];
    let face = WalkedFace {
        list: list.clone(),
        foreign: Some(ForeignEntity {
            target: Some(std::sync::Arc::new(ComponentPath {
                assembly: "Rig.SLDASM".into(),
                instances: vec!["Frame-1".into()],
                configuration: None,
            })),
            own: None,
        }),
    };
    let start = |face: Option<WalkedFace>| {
        boss(&[("D1", "10")], None, |objects, record| {
            objects.end_specs.insert(
                record.to_owned(),
                EndSpec {
                    outside: false,
                    start: Some(StartCondition::Unresolved),
                    termination: Some(Termination::Blind { depth_m: None }),
                    reversed: Some(false),
                    travel: Some([0.0, 0.0, 1.0]),
                    direction: None,
                    start_offset: None,
                    start_face: face,
                    start_entity: None,
                    second: None,
                },
            );
        })
    };

    let read = start(Some(face));
    let Some(ExtrudeOrigin::Faces {
        faces,
        offset: None,
    }) = &read.extrude.origin
    else {
        panic!("a face origin: {:?}", read.extrude.origin);
    };
    let Picks::Named(picks) = &faces.picks else {
        panic!("one face: {faces:?}");
    };
    let [pick] = picks.as_slice() else {
        panic!("one face: {picks:?}");
    };
    assert_eq!(
        pick.native.as_ref().map(|native| &native.value),
        Some(&NativeNameValue::Integers(
            list.into_iter().map(i64::from).collect()
        ))
    );
    assert!(!read.unread("where an extrude starts"));

    let unread = start(None);
    assert_eq!(unread.extrude.origin, None);
    assert!(unread.unread("where an extrude starts"));
}

/// A blind second direction with no dimension ends on the start plane, also
/// where the first direction takes the one dimension of the feature.
#[test]
fn a_blind_second_direction_without_a_dimension_ends_on_the_start_plane() {
    let two = |first: Termination, dimensions: &[(&'static str, &str)]| {
        boss(dimensions, None, |objects, record| {
            objects.end_specs.insert(
                record.to_owned(),
                EndSpec {
                    outside: false,
                    start: Some(StartCondition::ProfilePlane),
                    termination: Some(first),
                    reversed: Some(false),
                    travel: None,
                    direction: None,
                    start_offset: None,
                    start_face: None,
                    start_entity: None,
                    second: Some(SecondEnd::Read(Termination::Blind { depth_m: None })),
                },
            );
        })
    };
    let next = two(Termination::ThroughNext, &[]);
    assert_eq!(ends(&next), (&Limit::AtOrigin, &Limit::Next));
    assert!(next.noted(SldprtLossCode::DesignExtrudeSecondDepthAssumed));

    let sized = two(Termination::Blind { depth_m: None }, &[("D1", "10")]);
    assert!(matches!(ends(&sized), (Limit::AtOrigin, end) if sized.holds(end, "D1")));
    assert!(sized.noted(SldprtLossCode::DesignExtrudeSecondDepthAssumed));

    let both = two(
        Termination::Blind { depth_m: None },
        &[("D1", "10"), ("D2", "4")],
    );
    assert!(
        matches!(ends(&both), (start, end) if both.holds(start, "D2") && both.holds(end, "D1"))
    );
    assert!(!both.noted(SldprtLossCode::DesignExtrudeSecondDepthAssumed));
}

#[test]
fn each_termination_states_its_limit() {
    let boss = ended(&[("D1", "10")], Some(Termination::Blind { depth_m: None }));
    assert!(matches!(ends(&boss), (Limit::AtOrigin, end) if boss.holds(end, "D1")));

    let boss = ended(&[], Some(Termination::ThroughAll));
    assert_eq!(ends(&boss), (&Limit::AtOrigin, &Limit::ThroughAll));

    let boss = ended(&[], Some(Termination::ThroughAllBoth));
    assert_eq!(ends(&boss), (&Limit::ThroughAll, &Limit::ThroughAll));

    let boss = ended(&[], Some(Termination::ThroughNext));
    assert_eq!(ends(&boss), (&Limit::AtOrigin, &Limit::Next));

    let boss = ended(&[("Depth", "10mm")], Some(Termination::Symmetric));
    let Some(Span::Symmetric {
        amount, measure, ..
    }) = &boss.extrude.span
    else {
        panic!("a symmetric span: {:?}", boss.extrude.span);
    };
    assert!(amount
        .as_ref()
        .is_some_and(|amount| boss.is(amount, "Depth")));
    assert_eq!(*measure, Some(SymmetricMeasure::Total));

    let boss = ended(
        &[],
        Some(Termination::ToVertex {
            reference: "vertex".into(),
            entity: None,
            foreign: None,
            point: None,
        }),
    );
    assert!(matches!(
        ends(&boss),
        (Limit::AtOrigin, Limit::ToPoint(point)) if point.inputs.len() == 1 && point.resolved.is_none()
    ));

    let boss = ended(
        &[],
        Some(Termination::ToVertex {
            reference: "vertex".into(),
            entity: None,
            foreign: None,
            point: Some([0.0625, 0.125, 0.5]),
        }),
    );
    let (_, Limit::ToPoint(point)) = ends(&boss) else {
        panic!("a vertex limit");
    };
    assert_eq!(
        point.resolved.map(cadmpeg_ir::units::FinitePoint3::get),
        Some(cadmpeg_ir::math::Point3::new(62.5, 125.0, 500.0))
    );
    assert!(boss.noted(SldprtLossCode::DesignOperandNative));
    assert_eq!(boss.unstated, None);

    // The vertex the end spec stores, in metres, is where the point resolves.
    let boss = ended(
        &[],
        Some(Termination::ToVertex {
            reference: "vertex".into(),
            entity: None,
            foreign: None,
            point: Some([0.5, -0.25, 0.125]),
        }),
    );
    let (_, Limit::ToPoint(point)) = ends(&boss) else {
        panic!("an extrude up to a point: {:?}", boss.extrude.span);
    };
    let at = point.resolved.map(cadmpeg_ir::units::FinitePoint3::get);
    assert_eq!(
        at.map(|at| (at.x, at.y, at.z)),
        Some((500.0, -250.0, 125.0))
    );
}

#[test]
fn a_depth_that_only_the_lanes_hold_is_a_literal() {
    let boss = ended(
        &[],
        Some(Termination::Blind {
            depth_m: Some(0.012),
        }),
    );
    assert!(matches!(
        ends(&boss).1,
        Limit::Amount(Dimension::Literal(depth)) if (depth.get() - 12.0).abs() < EPS_VALUE
    ));
    assert_eq!(boss.unstated, None);
}

#[test]
fn an_extrude_whose_end_no_record_holds_states_an_unread_limit() {
    for termination in [None, Some(Termination::Blind { depth_m: None })] {
        let boss = ended(&[], termination);
        assert_eq!(*ends(&boss).1, Limit::Unread);
        assert!(boss.unread("where an extrude ends"));
    }
    let boss = ended(&[], Some(Termination::Symmetric));
    assert!(matches!(
        boss.extrude.span,
        Some(Span::Symmetric { amount: None, .. })
    ));
    assert!(boss.unread("the depth of an extrude"));
}

#[test]
fn an_extrude_to_a_face_that_no_vector_names_keeps_the_reference_of_its_lane() {
    let face = |condition| {
        Some(Termination::Face {
            condition,
            reference: FaceReference::Canonical("face".into()),
            selection: None,
            walked: None,
            identity: "face".into(),
        })
    };
    let boss = ended(&[], face(FaceCondition::ToFace));
    let Limit::ToGeometry { target, .. } = ends(&boss).1 else {
        panic!("a face limit: {:?}", boss.extrude.span);
    };
    assert_eq!(target.picks, Picks::Unread);
    let native = target.native.as_ref().unwrap();
    assert_eq!(native.as_slice(), ["face".to_owned()]);
    assert!(boss.unread("the face an extrude ends at"));
    assert!(boss.extrude.native_options.is_empty());

    let boss = ended(&[("Depth", "3mm")], face(FaceCondition::OffsetFromFace));
    assert!(matches!(
        boss.extrude.native_options.get(&cadmpeg_ir::codec_name!("sldprt:face_offset")),
        Some(NativeOption::Length(offset)) if boss.is(offset, "Depth")
    ));
    assert!(boss.noted(SldprtLossCode::DesignExtrudeOffsetSenseUnread));
    assert!(boss.unread("the sense of an extrude's offset from its face"));

    let boss = ended(&[], face(FaceCondition::OffsetFromFace));
    assert!(boss.unread("the offset of an extrude from its face"));
}

/// The lanes of an extrude can agree on its second end alone.
#[test]
fn a_second_end_without_a_first_one_charges_its_unread_offset_sense() {
    let boss = boss(&[("D2", "3mm")], None, |objects, record| {
        let mut spec = end_spec(None, Some(false), None);
        spec.second = Some(SecondEnd::Read(Termination::Face {
            condition: FaceCondition::OffsetFromFace,
            reference: FaceReference::Canonical("face".into()),
            selection: None,
            walked: None,
            identity: "face".into(),
        }));
        objects.end_specs.insert(record.to_owned(), spec);
    });
    let options = &boss.extrude.native_options;
    assert!(options.contains_key(&cadmpeg_ir::codec_name!("sldprt:second_face_offset")));
    assert!(boss.noted(SldprtLossCode::DesignExtrudeOffsetSenseUnread));
    assert!(boss.unread("the sense of an extrude's offset from its face"));
}

/// A face of another document of the assembly is a pick in the context of that assembly, by the
/// identity that the document gives it. It is not looked up in this part.
#[test]
fn an_extrude_to_a_face_of_another_part_picks_it_in_the_context_of_the_assembly() {
    use crate::carchive::reader::{ComponentPath, ForeignEntity};
    use cadmpeg_ir::design::selection::{PickContext, StepRef};

    let place = |instance: &str| {
        Some(std::sync::Arc::new(ComponentPath {
            assembly: "Rig.SLDASM".into(),
            instances: vec!["Frame-1".into(), instance.into()],
            configuration: Some("Default".into()),
        }))
    };
    let to_face = |target| {
        ended(
            &[],
            Some(Termination::Face {
                condition: FaceCondition::ToFace,
                reference: FaceReference::Canonical("face".into()),
                selection: None,
                walked: Some(WalkedFace {
                    list: vec![81, 7, 3, 0, 1, 1, 0],
                    foreign: Some(ForeignEntity {
                        target,
                        own: place("Belt-1"),
                    }),
                }),
                identity: "face".into(),
            }),
        )
    };
    let boss = to_face(place("Plate-2"));
    let Limit::ToGeometry { target, .. } = ends(&boss).1 else {
        panic!("a face limit: {:?}", boss.extrude.span);
    };
    let Picks::Named(picks) = &target.picks else {
        panic!("a named face")
    };
    let [pick] = picks.as_slice() else {
        panic!("one face")
    };
    assert!(matches!(pick.target, PickTarget::Native { within: None }));
    let Some(PickContext::InContext {
        assembly,
        own: Some(own),
        target: Some(target),
    }) = &pick.context
    else {
        panic!("an in-context pick: {:?}", pick.context)
    };
    assert!(assembly
        .definition
        .as_str()
        .starts_with("sldprt:assembly:external#Rig.SLDASM"));
    assert!(assembly.configuration.is_some());
    let names = |path: &cadmpeg_ir::design::selection::OccurrencePath| {
        path.0
            .iter()
            .map(|step| match &step.occurrence {
                StepRef::Native(name) => format!("{:?}", name.value),
                StepRef::Occurrence(id) => panic!("an occurrence of this document: {id}"),
            })
            .collect::<Vec<_>>()
    };
    assert_eq!((names(own).len(), names(target).len()), (2, 2));
    assert!(names(own)[1].contains("Belt-1") && names(target)[1].contains("Plate-2"));
    assert!(boss.noted(SldprtLossCode::DesignInContextCopyUnread));
    assert!(boss.noted(SldprtLossCode::DesignInContextConfigurationAssumed));
    assert!(!boss.noted(SldprtLossCode::DesignOperandNative));

    // With no place of the entity, the face is unread.
    let boss = to_face(None);
    assert!(boss.unread("the face an extrude ends at"));
}

#[test]
fn a_two_direction_extrude_binds_only_the_depth_its_record_lists() {
    let two = |depth_m, second| Some(Termination::BlindTwoDirections { depth_m, second });
    let second = SecondDirection::Blind { depth_m: None };
    let boss = ended(&[("D2", "5")], two(Some(0.010), second));
    let (start, end) = ends(&boss);
    assert!(boss.holds(start, "D2"));
    assert!(matches!(end, Limit::Amount(Dimension::Literal(depth))
        if (depth.get() - 10.0).abs() < EPS_VALUE));
    assert_eq!(
        boss.bound.get(&boss.dimensions["D2"]),
        Some(&ValueKind::Quantity(Quantity::LENGTH))
    );

    let boss = ended(&[("D1", "10"), ("D2", "5")], two(None, second));
    let (start, end) = ends(&boss);
    assert!(boss.holds(start, "D2") && boss.holds(end, "D1"));

    let boss = ended(&[("D1", "10")], two(None, SecondDirection::ThroughAll));
    assert_eq!(*ends(&boss).0, Limit::ThroughAll);

    let boss = ended(&[("D1", "10")], two(None, SecondDirection::Unresolved));
    assert_eq!(*ends(&boss).0, Limit::Unread);
    assert!(boss.unread("where an extrude ends"));
}

#[test]
fn an_extrude_bound_to_its_only_dimension_names_it() {
    let boss = ended(&[("D4", "10")], Some(Termination::Blind { depth_m: None }));
    assert!(boss.holds(ends(&boss).1, "D4"));
    let note = noted(&boss.notes, SldprtLossCode::DesignExtrudeDepthAssumed)
        .expect("the assumed depth is named");
    assert!(
        note.message.contains(boss.dimensions["D4"].as_str()),
        "{}",
        note.message
    );

    let boss = ended(&[("D1", "10")], Some(Termination::Blind { depth_m: None }));
    assert!(!boss.noted(SldprtLossCode::DesignExtrudeDepthAssumed));
}

#[test]
fn a_drafted_extrude_retains_its_angle_and_reports_the_unread_sense() {
    let boss = ended(&[("Depth", "10mm"), ("D3", "10deg")], None);
    let parameter = boss
        .extrude
        .native_options
        .get(&cadmpeg_ir::codec_name!("sldprt:draft_angle"));
    assert!(matches!(
        parameter,
        Some(NativeOption::Angle(angle)) if boss.is(angle, "D3")
    ));
    assert!(boss.extrude.draft.is_none());
    assert!(boss.noted(SldprtLossCode::DesignExtrudeDraftSenseUnread));
    assert!(boss.unread("the draft of an extrude"));
}

#[test]
fn an_extrude_with_two_drafts_retains_both_angles() {
    let boss = ended(&[("Depth", "10mm"), ("D3", "10deg"), ("D4", "5deg")], None);
    let options = &boss.extrude.native_options;
    let second = options.get(&cadmpeg_ir::codec_name!("sldprt:second_draft_angle"));
    assert!(matches!(
        second,
        Some(NativeOption::Angle(angle)) if boss.is(angle, "D4")
    ));
    assert!(!boss.unread("a dimension that no operand holds"));
    assert!(boss.noted(SldprtLossCode::DesignExtrudeDraftSenseUnread));

    // The second angle alone leaves the draft unread as well.
    let boss = ended(&[("Depth", "10mm"), ("D4", "5deg")], None);
    assert!(boss.unread("the draft of an extrude"));
    assert_eq!(boss.unstated, Some(Unstated::Members));
}

#[test]
fn a_draft_whose_text_is_no_angle_is_unread_unless_it_holds_the_depth() {
    let boss = ended(&[("D1", "10"), ("D3", "slope")], None);
    assert!(boss.extrude.native_options.is_empty());
    assert!(boss.unread("the draft of an extrude"));

    let blind = Some(Termination::Blind { depth_m: None });
    let boss = ended(&[("D3", "10")], blind);
    assert!(boss.holds(ends(&boss).1, "D3"));
    assert_eq!(boss.unstated, None);

    let boss = ended(&[("D3", "10")], Some(Termination::ThroughAll));
    assert!(boss.unread("the draft of an extrude"));
}

/// The solid can show the draft of the second direction where the text of the
/// first one is no angle. That one stays unread.
#[test]
fn a_first_draft_that_is_no_angle_is_unread_beside_a_second_one() {
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

    // The cube lies below the profile, on the side of the second direction.
    let solid = Solid {
        start: 10.0,
        faces: Faces::Whole,
    };
    let dimensions = [("D1", "10"), ("D2", "10"), ("D3", "slope"), ("D4", "10deg")];
    let blind = || Termination::Blind { depth_m: None };
    let boss = boss_with_faces(
        &dimensions,
        Some(solid),
        |objects, record, _| {
            let mut spec = end_spec(Some(blind()), Some(false), None);
            spec.second = Some(SecondEnd::Read(blind()));
            objects.end_specs.insert(record.to_owned(), spec);
        },
        |geometry| {
            let (sine, cosine) = 10.0_f64.to_radians().sin_cos();
            let mut named = Vec::new();
            for face in &geometry.faces {
                let mut surfaces = geometry.surfaces.iter_mut();
                let surface = surfaces.find(|row| row.id == face.surface).unwrap();
                let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) =
                    &mut surface.geometry
                else {
                    panic!("a cube has planes")
                };
                let normal = *plane.frame().axis().as_raw();
                if normal.z.abs() > 0.5 {
                    continue;
                }
                let tilted = Vector3::new(cosine * normal.x, cosine * normal.y, -sine);
                let along = Vector3::new(-normal.y, normal.x, 0.0);
                *plane = PlaneSurface::try_new(plane.origin().get(), tilted, along).unwrap();
                let local = u32::try_from(named.len()).unwrap();
                named.push(NativeIdentity {
                    target: face.id.clone(),
                    values: vec![74, 7, 100, 0, local],
                });
            }
            named
        },
    );
    let draft = boss.extrude.draft.as_ref().expect("the second draft");
    assert!(draft.start.is_some() && draft.end.is_none(), "{draft:?}");
    assert!(boss.unread("the draft of an extrude"));
}

/// A cut whose sketch is unread takes its side from its reversal flag.
#[test]
fn a_cut_without_a_sketch_keeps_the_side_of_its_flag() {
    let boss = boss_with_read(&[("D1", "10")], None, |objects, record, stated| {
        objects.profiles.remove(record);
        let mut nodes = stated.nodes.iter_mut();
        let node = nodes.find(|node| node.name.as_deref() == Some("Boss"));
        node.unwrap().role =
            crate::design_read::nodes::Role::Extrude(crate::design_read::nodes::Profile::Unread);
        objects.operations.insert(record.to_owned(), BooleanOp::Cut);
        let blind = Termination::Blind { depth_m: None };
        let spec = end_spec(Some(blind), Some(false), None);
        objects.end_specs.insert(record.to_owned(), spec);
    });
    assert_eq!(boss.extrude.profile.picks, Picks::Unread);
    assert_eq!(
        boss.extrude.direction,
        Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(true)),
        })
    );
}

/// The solid takes a reversal back where it contradicts it, the end caps of
/// a two-direction join add one where they show it, and otherwise the
/// reversal of a join, with one direction or two, is stated. A solid that
/// overrules the record is charged.
#[test]
fn an_extrude_travels_as_its_record_and_its_solid_state() {
    let reversed = Some(Dimension::Literal(true));
    let normal = |reversed| Some(ExtrudeDirection::ProfileNormal { reversed });
    let one = Termination::Blind { depth_m: None };
    let two = Termination::BlindTwoDirections {
        depth_m: None,
        second: SecondDirection::Blind { depth_m: None },
    };
    let blind = [("D1", "10")];
    let both = [("D1", "4"), ("D2", "6")];
    for (op, reversal, termination, dimensions, start, expected) in [
        (BooleanOp::Join, false, &one, &blind[..], None, normal(None)),
        (
            BooleanOp::Join,
            true,
            &one,
            &blind,
            None,
            normal(reversed.clone()),
        ),
        (BooleanOp::Cut, true, &one, &blind, None, normal(None)),
        (
            BooleanOp::Join,
            true,
            &two,
            &both,
            None,
            normal(Some(Dimension::Literal(true))),
        ),
        (
            BooleanOp::Join,
            true,
            &two,
            &both,
            Some(4.0),
            normal(reversed),
        ),
        (BooleanOp::Join, true, &two, &both, Some(6.0), normal(None)),
        (
            BooleanOp::Join,
            false,
            &two,
            &both,
            Some(4.0),
            normal(Some(Dimension::Literal(true))),
        ),
        (BooleanOp::Join, true, &one, &blind, Some(0.0), normal(None)),
        (
            BooleanOp::Join,
            true,
            &one,
            &blind,
            Some(10.0),
            normal(Some(Dimension::Literal(true))),
        ),
        (
            BooleanOp::Join,
            false,
            &one,
            &blind,
            Some(0.0),
            normal(None),
        ),
        (BooleanOp::Join, false, &one, &blind, Some(10.0), None),
    ] {
        let solid = start.map(|start| Solid {
            start,
            faces: Faces::Whole,
        });
        let joins = op == BooleanOp::Join;
        let boss = boss(dimensions, solid, |objects, record| {
            objects.operations.insert(record.to_owned(), op.clone());
            objects.end_specs.insert(
                record.to_owned(),
                end_spec(Some(termination.clone()), Some(reversal), None),
            );
        });
        assert_eq!(
            boss.unread("the direction of an extrude that its solid contradicts"),
            expected.is_none()
        );
        assert_eq!(boss.extrude.direction, expected, "{start:?}");
        let flagged = joins && reversal;
        assert_eq!(
            boss.noted(SldprtLossCode::FeatureExtrudeReversalAssumed),
            flagged && start.is_none()
        );
        assert_eq!(
            boss.noted(SldprtLossCode::FeatureExtrudeReversalContradicted),
            joins
                && start.is_some()
                && expected.is_some()
                && (expected == normal(None)) == reversal
        );
    }
}

/// A two-direction cut without a stored travel or a solid takes the side of
/// its first depth from its reversal flag, as a one-direction cut does: flag
/// `0` travels against the profile normal, as an assumed reversal, and flag
/// `1` along it, with the side of the reversed cut unread.
#[test]
fn the_flag_sets_the_first_side_of_a_two_direction_cut() {
    let two = Termination::BlindTwoDirections {
        depth_m: None,
        second: SecondDirection::Blind { depth_m: None },
    };
    for (reversal, expected) in [(false, Some(Dimension::Literal(true))), (true, None)] {
        let boss = boss(&[("D1", "4"), ("D2", "6")], None, |objects, record| {
            objects.operations.insert(record.to_owned(), BooleanOp::Cut);
            objects.end_specs.insert(
                record.to_owned(),
                end_spec(Some(two.clone()), Some(reversal), None),
            );
        });
        assert_eq!(
            boss.extrude.direction,
            Some(ExtrudeDirection::ProfileNormal { reversed: expected }),
            "{reversal}"
        );
        assert_eq!(boss.unread("the side of a reversed cut"), reversal);
        assert_eq!(
            boss.noted(SldprtLossCode::FeatureExtrudeReversalAssumed),
            !reversal
        );
        let (start, end) = ends(&boss);
        assert!(boss.holds(end, "D1") && boss.holds(start, "D2"));
    }
}

/// A cut through all in both directions, or split evenly about the profile
/// plane, has no side to read: it keeps the profile normal and charges no
/// unread side, whatever its reversal flag.
#[test]
fn a_cut_with_no_side_reads_no_side() {
    for (name, termination) in [
        ("through all both", Termination::ThroughAllBoth),
        ("symmetric", Termination::Symmetric),
    ] {
        for reversed in [None, Some(false), Some(true)] {
            let boss = boss(&[], None, |objects, record| {
                objects.operations.insert(record.to_owned(), BooleanOp::Cut);
                objects.end_specs.insert(
                    record.to_owned(),
                    end_spec(Some(termination.clone()), reversed, None),
                );
            });
            for side in ["the side of a cut", "the side of a reversed cut"] {
                assert!(!boss.unread(side), "{name} {reversed:?} {side}");
            }
        }
    }
}

/// The travel that the depth dimension stores sets the side of a cut over
/// its reversal flag, where the travel lies on the profile normal; a travel
/// off the normal leaves the side to the flag.
#[test]
fn the_stored_travel_sets_the_side_of_a_cut() {
    let normal = |reversed| Some(ExtrudeDirection::ProfileNormal { reversed });
    let cut = |reversed, travel| {
        boss(
            &[("D1", "5")],
            Some(Solid {
                start: 0.0,
                faces: Faces::Whole,
            }),
            |objects, record| {
                objects.operations.insert(record.to_owned(), BooleanOp::Cut);
                objects.end_specs.insert(
                    record.to_owned(),
                    end_spec(
                        Some(Termination::Blind { depth_m: None }),
                        Some(reversed),
                        Some(travel),
                    ),
                );
            },
        )
    };
    for (reversed, travel, expected) in [
        (
            false,
            [0.0, 0.0, -1.0],
            normal(Some(Dimension::Literal(true))),
        ),
        (true, [0.0, 0.0, 1.0], normal(None)),
    ] {
        let boss = cut(reversed, travel);
        assert_eq!(boss.extrude.direction, expected, "{travel:?}");
        assert!(!boss.unread("the side of a reversed cut"));
        assert!(!boss.unread("the direction of an extrude that its solid contradicts"));
    }
    let boss = cut(true, [1.0, 0.0, 0.0]);
    assert_eq!(boss.extrude.direction, normal(None));
    assert!(!boss.unread("the side of a reversed cut"));
}

/// The side of a one-direction cut: the stored face around its opening,
/// then the end caps, then the stored travel, then the flag (`0` against the
/// normal, `1` along it). The solid that overrules a witness is charged
/// with that witness; a cut of the outside takes no face; a flag that no
/// lane states leaves the side unread.
#[test]
fn a_cut_travels_by_its_face_its_caps_its_travel_and_its_flag() {
    let against = Some(ExtrudeDirection::ProfileNormal {
        reversed: Some(Dimension::Literal(true)),
    });
    let along = Some(ExtrudeDirection::ProfileNormal { reversed: None });
    let through = Termination::ThroughAll;
    let blind = Termination::Blind { depth_m: None };
    let up = Some([0.0, 0.0, 1.0]);
    let down = Some([0.0, 0.0, -1.0]);
    for (faces, start, outside, reversed, travel, termination, expected, charged) in [
        (
            Faces::Open,
            10.0,
            false,
            Some(false),
            None,
            &through,
            &against,
            None,
        ),
        (
            Faces::Open,
            10.0,
            false,
            Some(true),
            None,
            &through,
            &against,
            Some("reversal flag"),
        ),
        (
            Faces::Open,
            10.0,
            false,
            Some(false),
            up,
            &through,
            &against,
            Some("stored travel"),
        ),
        (
            Faces::Open,
            10.0,
            false,
            Some(true),
            down,
            &through,
            &against,
            None,
        ),
        (
            Faces::Open,
            10.0,
            true,
            Some(true),
            None,
            &through,
            &along,
            None,
        ),
        (
            Faces::Whole,
            0.0,
            false,
            Some(false),
            None,
            &through,
            &against,
            None,
        ),
        (
            Faces::Whole,
            0.0,
            false,
            Some(true),
            None,
            &through,
            &along,
            None,
        ),
        (
            Faces::Cavity,
            0.0,
            false,
            Some(false),
            None,
            &blind,
            &along,
            Some("reversal flag"),
        ),
        (
            Faces::Cavity,
            0.0,
            false,
            Some(true),
            None,
            &blind,
            &along,
            None,
        ),
        (Faces::Whole, 0.0, false, None, None, &through, &None, None),
    ] {
        let boss = boss(
            &[("D1", "10")],
            Some(Solid { start, faces }),
            |objects, record| {
                objects.operations.insert(record.to_owned(), BooleanOp::Cut);
                objects.end_specs.insert(
                    record.to_owned(),
                    EndSpec {
                        outside,
                        ..end_spec(Some(termination.clone()), reversed, travel)
                    },
                );
            },
        );
        let case = format!("{faces:?} {outside} {reversed:?} {travel:?}");
        assert_eq!(&boss.extrude.direction, expected, "{case}");
        assert_eq!(
            boss.unread("the side of a cut"),
            expected.is_none(),
            "{case}"
        );
        let charges: Vec<_> = boss
            .notes
            .iter()
            .filter(|note| note.code == SldprtLossCode::FeatureExtrudeReversalContradicted.kind())
            .collect();
        assert_eq!(charges.len(), usize::from(charged.is_some()), "{case}");
        assert!(
            charges
                .iter()
                .all(|note| charged.is_some_and(|witness| note.message.contains(witness))),
            "{case}"
        );
    }
}

/// On a sketch whose record marks its normal as pointing into the face it
/// lies on, the reversal flag of a cut states the side the other way.
#[test]
fn the_flag_of_a_cut_on_an_inward_sketch_states_the_other_side() {
    for (reversed, expected) in [(false, None), (true, Some(Dimension::Literal(true)))] {
        let boss = boss_with_read(
            &[("D1", "10")],
            Some(Solid {
                start: 0.0,
                faces: Faces::Whole,
            }),
            |objects, record, stated| {
                objects.operations.insert(record.to_owned(), BooleanOp::Cut);
                objects.end_specs.insert(
                    record.to_owned(),
                    end_spec(Some(Termination::ThroughAll), Some(reversed), None),
                );
                assert!(!stated.sketches.is_empty());
                for sketch in &mut stated.sketches {
                    sketch.placement = sketch.placement.with_inward_normal(true);
                }
            },
        );
        assert_eq!(
            boss.extrude.direction,
            Some(ExtrudeDirection::ProfileNormal { reversed: expected }),
            "{reversed}"
        );
        assert!(!boss.unread("the side of a cut"), "{reversed}");
    }
}

/// A cut whose end spec states the outside removes the material outside its
/// profile; an extrude that adds material does not take the word.
#[test]
fn the_end_spec_states_a_cut_of_the_outside() {
    for (op, outside, expected) in [
        (BooleanOp::Cut, true, Some(Dimension::Literal(true))),
        (BooleanOp::Cut, false, None),
        (BooleanOp::Join, true, None),
    ] {
        let read = boss(
            &[],
            Some(Solid {
                start: 0.0,
                faces: Faces::Whole,
            }),
            |objects, record| {
                objects.operations.insert(record.to_owned(), op.clone());
                objects.end_specs.insert(
                    record.to_owned(),
                    EndSpec {
                        outside,
                        ..end_spec(Some(Termination::ThroughAll), Some(false), None)
                    },
                );
            },
        );
        assert_eq!(read.extrude.outside, expected, "{op:?} {outside}");
    }
}

/// The travel that the depth dimension stores sets which side of a
/// two-direction extrude takes the first depth.
#[test]
fn the_stored_travel_sets_the_first_side_of_a_two_direction_extrude() {
    let two = Termination::BlindTwoDirections {
        depth_m: None,
        second: SecondDirection::Blind { depth_m: None },
    };
    for (travel, expected) in [
        ([0.0, 0.0, 1.0], None),
        ([0.0, 0.0, -1.0], Some(Dimension::Literal(true))),
    ] {
        let boss = boss(
            &[("D1", "5"), ("D2", "12")],
            Some(Solid {
                start: 0.0,
                faces: Faces::Whole,
            }),
            |objects, record| {
                objects
                    .operations
                    .insert(record.to_owned(), BooleanOp::Join);
                objects.end_specs.insert(
                    record.to_owned(),
                    end_spec(Some(two.clone()), Some(true), Some(travel)),
                );
            },
        );
        assert_eq!(
            boss.extrude.direction,
            Some(ExtrudeDirection::ProfileNormal { reversed: expected }),
            "{travel:?}"
        );
        let (start, end) = ends(&boss);
        assert!(boss.holds(end, "D1") && boss.holds(start, "D2"));
    }
}

/// The travel that the depth dimension stores of a one-direction join is a
/// witness beside the solid, not a replacement of it: where the solid
/// contradicts a travel against the normal, the side the solid shows holds and
/// the contradiction is charged. Where the solid neither holds nor contradicts it,
/// the stored travel stands, and a travel that states the side opposite to the
/// reversal flag is charged.
#[test]
fn the_solid_still_contradicts_the_stored_travel_of_a_one_direction_join() {
    let one = Termination::Blind { depth_m: None };
    for (reversal, travel, start, expected, contradicted, assumed, differs) in [
        // The solid lies along the normal, against the stored travel.
        (false, [0.0, 0.0, -1.0], Some(0.0), None, true, false, true),
        (true, [0.0, 0.0, -1.0], Some(0.0), None, true, false, false),
        // The solid shows the side against the normal, over a stored travel along it.
        (
            false,
            [0.0, 0.0, 1.0],
            Some(10.0),
            Some(Dimension::Literal(true)),
            true,
            false,
            false,
        ),
        // The solid agrees with the stored travel.
        (
            false,
            [0.0, 0.0, -1.0],
            Some(10.0),
            Some(Dimension::Literal(true)),
            false,
            false,
            true,
        ),
        // The stored travel along the normal wins over flag 1 where the solid is silent.
        (true, [0.0, 0.0, 1.0], Some(5.0), None, false, false, true),
    ] {
        let boss = boss(
            &[("D1", "10")],
            start.map(|start| Solid {
                start,
                faces: Faces::Whole,
            }),
            |objects, record| {
                objects
                    .operations
                    .insert(record.to_owned(), BooleanOp::Join);
                objects.end_specs.insert(
                    record.to_owned(),
                    end_spec(Some(one.clone()), Some(reversal), Some(travel)),
                );
            },
        );
        assert_eq!(
            boss.extrude.direction,
            Some(ExtrudeDirection::ProfileNormal { reversed: expected }),
            "{reversal} {travel:?} {start:?}"
        );
        assert_eq!(
            boss.noted(SldprtLossCode::FeatureExtrudeReversalContradicted),
            contradicted,
            "{reversal} {travel:?} {start:?}"
        );
        assert_eq!(
            boss.noted(SldprtLossCode::FeatureExtrudeReversalAssumed),
            assumed,
            "{reversal} {travel:?} {start:?}"
        );
        assert_eq!(
            boss.noted(SldprtLossCode::DesignExtrudeReversalTravelDiffers),
            differs,
            "{reversal} {travel:?} {start:?}"
        );
    }
}

/// The end caps of a two-direction join still confirm the first direction
/// against the normal where the stored travel lies along it.
#[test]
fn the_caps_still_confirm_the_first_side_over_a_stored_travel() {
    let two = Termination::BlindTwoDirections {
        depth_m: None,
        second: SecondDirection::Blind { depth_m: None },
    };
    let boss = boss(
        &[("D1", "4"), ("D2", "6")],
        Some(Solid {
            start: 4.0,
            faces: Faces::Whole,
        }),
        |objects, record| {
            objects
                .operations
                .insert(record.to_owned(), BooleanOp::Join);
            objects.end_specs.insert(
                record.to_owned(),
                end_spec(Some(two.clone()), Some(true), Some([0.0, 0.0, 1.0])),
            );
        },
    );
    assert_eq!(
        boss.extrude.direction,
        Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(true)),
        })
    );
    assert!(!boss.noted(SldprtLossCode::FeatureExtrudeReversalAssumed));
}

/// The `Profile` of an extrude names a feature object. The index of a layer
/// is no such name; the same id on a second object leaves it unresolved.
#[test]
fn a_layer_index_does_not_hide_the_profile_that_an_extrude_names() {
    let profile = |beside: &str| {
        let (ir, native, _) = fixture(
            format!(
                r#"<Keywords Name="Block"><Sketch Name="Sketch1" Type="ProfileFeature" id="8"><Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension><Dimension Name="D3">10</Dimension></Sketch><{beside} Name="Beside" id="8"/><Extrusion Name="Boss" Type="BossExtrude" id="7" Profile="8"><Dimension Name="D1">10</Dimension></Extrusion></Keywords>"#
            )
            .as_bytes(),
        );
        let datums = Datums::default();
        let read = Read::new(
            &native.feature_histories,
            &native.feature_input_lanes,
            &datums,
            &datums,
            Hops::default(),
            objects(&native.feature_histories, &native.feature_input_lanes),
            ir.tolerances,
        );
        let named = |name| read.record_of_name(name).unwrap();
        read.profile(named("Boss"))
            .map(|profile| profile == named("Sketch1").id)
    };
    assert_eq!(profile("Layer"), Some(true));
    assert_eq!(profile("Feature"), None);
}

/// The solid is the active configuration's: the direction of an extrude in
/// another is the one that its lane states.
#[test]
fn the_solid_settles_no_direction_of_a_configuration() {
    let (mut ir, native, mut stated) = fixture(
        br#"<Keywords Name="Block"><Sketch Name="Sketch1" Type="ProfileFeature" id="8"><Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension><Dimension Name="D3">10</Dimension></Sketch><Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="D1">10</Dimension></Extrusion></Keywords>"#,
    );
    Solid {
        start: 0.0,
        faces: Faces::Whole,
    }
    .place(&mut ir, &mut stated);
    let history = native.feature_histories.iter();
    let mut records = history.flat_map(|history| &history.features);
    let record = records.find(|record| record.name == "Boss").unwrap();
    let datums = Datums::default();
    let read = |reversed| {
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        objects
            .operations
            .insert(record.id.clone(), BooleanOp::Join);
        objects.end_specs.insert(
            record.id.clone(),
            end_spec(
                Some(Termination::Blind { depth_m: None }),
                Some(reversed),
                None,
            ),
        );
        Read::new(
            &native.feature_histories,
            &native.feature_input_lanes,
            &datums,
            &datums,
            Hops::default(),
            objects,
            ir.tolerances,
        )
    };
    let id =
        |key: &str| ConfigurationId::mint(format!("sldprt:model:configuration#{key}")).unwrap();
    let configured = [(id("active"), read(false)), (id("other"), read(true))];
    let mut timeline = timeline(&native.feature_histories).unwrap();
    let entries = Entries::new(
        &native.feature_histories,
        &native.feature_histories,
        &timeline,
    )
    .unwrap();
    let typed = typed::project(
        &ir.model.tessellations,
        &stated,
        &read(false),
        &mut timeline,
        &entries,
        &typed::Scope {
            ctx: &service_decode_context(),
            definition: &ir.design.scopes[0].definition,
            outside_profile: &HashSet::new(),
            geometry: &ir.geometry,
            linear: ir.tolerances.linear.get(),
            configured: &configured,
            active: None,
            built: None,
            sheet: crate::design_v11::sheet_metal::Inputs::default(),
        },
        no_ids(),
    )
    .unwrap();
    let directions = typed.configured.iter().map(|stated| {
        let mut features = stated.features.iter();
        let boss = features.find(|feature| feature.name.as_deref() == Some("Boss"));
        let FeatureOperation::Extrude(extrude) = &boss.unwrap().definition.operation else {
            panic!("expected typed extrude");
        };
        extrude.direction.clone()
    });
    let normal = |reversed| Some(ExtrudeDirection::ProfileNormal { reversed });
    assert_eq!(
        directions.collect::<Vec<_>>(),
        [normal(None), normal(Some(Dimension::Literal(true)))]
    );
}

/// The wall of a thin extrude whose record has no class, and the offset of a
/// start that its lane does not state.
#[test]
fn a_dimension_that_no_operand_holds_leaves_an_extrude_marked() {
    let free = "a dimension that no operand holds";
    let thin = boss(&[("D1", "10"), ("D5", "2")], None, |_, _| {});
    assert!(thin.unread(free));
    assert!(thin.unread("the body form of an extrude"));
    assert_eq!(thin.extrude.output.body, None);
    let offset = boss(&[("D1", "10"), ("D19", "8")], None, |_, _| {});
    assert!(offset.unread(free));
    assert_eq!(offset.extrude.output.body, Some(BodyForm::Solid));
    let held = boss(&[("D1", "10")], None, |_, _| {});
    assert!(!held.unread(free));
    assert!(!held.unread("the body form of an extrude"));
}

#[test]
fn a_picture_before_a_base_extrude_does_not_supply_a_boolean_target() {
    let ir = part_with_history(
        br#"<Keywords><Feature Name="Picture" Type="Sketch Picture" id="20"/><Extrusion Name="Boss" Type="BossExtrude" id="21" Operation="Join"><Dimension Name="Depth">2mm</Dimension></Extrusion></Keywords>"#,
        &[("moSketchBitmap_c", "Picture", 20), ("moExtrusion_c", "Boss", 21)],
    );
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Boss"))
        .unwrap();
    let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
        panic!("extrude");
    };
    assert_eq!(
        extrude.output.boolean,
        Some(cadmpeg_ir::design::options::Boolean::NewBody)
    );
}

/// A wall with a thickness on each side of an open profile takes the sides
/// that the faces of the solid show. The first line of the profile runs along
/// x at y = 2 of a cube whose faces lie at y = 0 and y = 10.
#[test]
fn a_wall_on_both_sides_of_an_open_profile_takes_its_sides_from_the_solid() {
    use cadmpeg_ir::design::options::{Thickness, ThinWall};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

    let headed = |first: &'static str, second: &'static str, named: [u32; 2], unsolved: bool| {
        let dimensions = [("D1", "10"), ("D5", first), ("D6", second), ("D7", "0.5mm")];
        let solid = Solid {
            start: 0.0,
            faces: Faces::Whole,
        };
        let keywords = boss_keywords(&dimensions);
        let (_, native, _) = fixture_of("moBossThin_c", keywords.as_bytes());
        let lane = &native.feature_input_lanes[0];
        let name = lane.names.iter().find(|name| name.value == "Boss");
        let at = usize::try_from(name.unwrap().offset).unwrap();
        let walls = |objects: &mut Objects<'_>, record: &str, stated: &mut DesignRead| {
            // The profile is the first side of the square alone.
            stated.sketch_entities.truncate(1);
            if unsolved {
                // Its first curve is one that the design does not solve.
                let id = "sldprt:model:sketch-entity#test:native";
                let entity = SketchEntity::new(
                    SketchEntityId::mint(id).unwrap(),
                    stated.sketches[0].id.clone(),
                    SketchGeometry::native(cadmpeg_core::nonblank_literal!("curve")),
                );
                stated.sketch_entities.insert(0, entity);
            }
            stated.sketches[0].profiles = crate::design_read::sketches::SketchProfiles::default();
            let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
            exact.insert_thin_walls(&lane.id, vec![(at, 3)]);
            objects.witnessed.exact_profiles = Box::leak(Box::new(exact));
            let spec = end_spec(
                Some(Termination::Blind { depth_m: None }),
                Some(false),
                None,
            );
            objects.end_specs.insert(record.to_owned(), spec);
        };
        let names = |geometry: &mut Topology| {
            let mut identities = Vec::new();
            for face in &geometry.faces {
                let mut surfaces = geometry.surfaces.iter();
                let surface = surfaces.find(|row| row.id == face.surface).unwrap();
                let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) =
                    &surface.geometry
                else {
                    panic!("a cube has planes")
                };
                if plane.frame().axis().as_raw().y.abs() < 0.5 {
                    continue;
                }
                let far = plane.origin().get().y > 5.0;
                identities.push(NativeIdentity {
                    target: face.id.clone(),
                    values: vec![named[usize::from(far)], 7, 100, 0, 1],
                });
            }
            identities
        };
        boss_of("moBossThin_c", &dimensions, Some(solid), walls, names)
    };
    let sized = |first, second, named| headed(first, second, named, false);
    let sides = |boss: &Boss| match &boss.extrude.output.body {
        Some(BodyForm::Thin(ThinWall {
            thickness:
                Thickness::Offsets {
                    outside: Some(Dimension::Parameter(outside)),
                    inside: Some(Dimension::Parameter(inside)),
                },
            ..
        })) => {
            let named = |id: &ParameterId| {
                let mut dimensions = boss.dimensions.iter();
                let (name, _) = dimensions.find(|(_, own)| *own == id).unwrap();
                (*name).to_owned()
            };
            Some([named(outside), named(inside)])
        }
        _ => None,
    };
    // The far face, on the left of the line, bounds the first thickness.
    let left = sized("8mm", "2mm", [74, 78]);
    assert_eq!(sides(&left), Some(["D5", "D6"].map(str::to_owned)));
    let radius = cadmpeg_ir::codec_name!("sldprt:thin_fillet_radius");
    assert!(left.extrude.native_options.contains_key(&radius));
    assert!(!left.unread("a dimension that no operand holds"));
    assert!(left.noted(SldprtLossCode::FeatureThinCornerRadiusRetained));
    assert_eq!(sides(&headed("8mm", "2mm", [74, 78], true)), None);
    assert_eq!(
        sides(&sized("2mm", "8mm", [78, 74])),
        Some(["D6", "D5"].map(str::to_owned))
    );
    // No face lies at either thickness.
    let unshown = sized("4mm", "3mm", [74, 78]);
    assert_eq!(sides(&unshown), None);
    assert!(unshown.unread("the wall of a thin feature"));
}
