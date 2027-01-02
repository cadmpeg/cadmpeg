// SPDX-License-Identifier: Apache-2.0

use crate::brep::attrib::NativeIdentity;
use crate::test_support::carchive::walk_of;
use crate::test_support::tessellation::open_top_mesh;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write;

use crate::design_read::sketches::{
    SketchEntity, SketchGeometry, SketchGeometryDefinition as Geometry, SketchPlacement,
};
use crate::design_read::DesignRead;
use cadmpeg_core::decode::test_support::service_decode_context;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ids::{ConfigurationId, ParameterId};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::{Extrude, ExtrudeDirection, ExtrudeOrigin};
use cadmpeg_ir::design::options::{BodyForm, BooleanOp, NativeOption};
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::document::CadIr;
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

    fn is<T: PartialEq + Clone>(&self, amount: &Dimension<T>, name: &str) -> bool {
        *amount == Dimension::Parameter(self.dimensions[name].clone())
    }

    fn holds(&self, limit: &Limit<Length>, name: &str) -> bool {
        matches!(limit, Limit::Amount(amount) if self.is(amount, name))
    }

    fn noted(&self, code: SldprtLossCode) -> bool {
        noted(&self.notes, code).is_some()
    }
}

struct Solid {
    start: f64,
    faces: Faces,
}

#[derive(Clone, Copy, Debug)]
enum Faces {
    Whole,
    Open,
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
        square(read);
    }
}

fn square(read: &mut DesignRead) {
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

fn boss_with_faces(
    dimensions: &[(&'static str, &str)],
    solid: Option<Solid>,
    change: impl FnOnce(&mut Objects<'_>, &str, &mut DesignRead),
    name: impl FnOnce(&mut Topology) -> Vec<NativeIdentity<cadmpeg_ir::ids::FaceId>>,
) -> Boss {
    boss_of("moExtrusion_c", dimensions, solid, change, name)
}

fn boss_keywords(dimensions: &[(&'static str, &str)]) -> String {
    let mut listed = String::new();
    for (name, value) in dimensions {
        write!(listed, r#"<Dimension Name="{name}">{value}</Dimension>"#).unwrap();
    }
    format!(
        r#"<Keywords Name="Block"><Sketch Name="Sketch1" Type="ProfileFeature" id="8"><Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension><Dimension Name="D3">10</Dimension></Sketch><Extrusion Name="Boss" Type="BossExtrude" id="7">{listed}</Extrusion></Keywords>"#
    )
}

fn boss_of(
    class: &str,
    dimensions: &[(&'static str, &str)],
    solid: Option<Solid>,
    change: impl FnOnce(&mut Objects<'_>, &str, &mut DesignRead),
    name: impl FnOnce(&mut Topology) -> Vec<NativeIdentity<cadmpeg_ir::ids::FaceId>>,
) -> Boss {
    let fixture = fixture_of(class, boss_keywords(dimensions).as_bytes());
    boss_in(fixture, dimensions, solid, change, name)
}

fn boss_in(
    fixture: (CadIr, crate::native::SldprtNative, DesignRead),
    dimensions: &[(&'static str, &str)],
    solid: Option<Solid>,
    change: impl FnOnce(&mut Objects<'_>, &str, &mut DesignRead),
    name: impl FnOnce(&mut Topology) -> Vec<NativeIdentity<cadmpeg_ir::ids::FaceId>>,
) -> Boss {
    let (mut ir, native, mut stated) = fixture;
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
        notes: typed.operation_notes(),
        dimensions: dimensions
            .iter()
            .map(|(name, _)| (*name, entries.owned(&feature.id, name).unwrap().clone()))
            .collect(),
        bound: typed.bound,
    }
}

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

fn ended(dimensions: &[(&'static str, &str)], termination: Option<Termination>) -> Boss {
    boss(dimensions, None, |objects, record| {
        objects
            .end_specs
            .insert(record.to_owned(), end_spec(termination, Some(false), None));
    })
}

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
    assert_eq!(directed([0.0, 0.0, -1.0], false), (None, false));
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

#[test]
fn an_extrude_ends_at_the_body_that_its_end_names() {
    use cadmpeg_ir::design::names::{NameKind, TopoName};

    for (producer, known) in [(8, true), (999, false)] {
        let body = Termination::Body {
            condition: FaceCondition::ToFace,
            body: Box::new(crate::carchive::reader::WalkedEntity::Body(Some(vec![
                74, producer, 7, 0, 1,
            ]))),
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

#[test]
fn an_end_at_a_body_keeps_the_depth_that_it_does_not_use() {
    let body = Termination::Body {
        condition: FaceCondition::ToFace,
        body: Box::new(crate::carchive::reader::WalkedEntity::Body(Some(vec![
            74, 8, 7, 0, 1,
        ]))),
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

/// A symmetric extrude goes to both sides of its start. Where its profile plane has no place, the
/// span of the offset gives the direction. Another extrude has a side of its own.
#[test]
fn a_symmetric_extrude_without_a_placed_profile_goes_along_its_start_offset() {
    let start = |end: Termination, span: Option<[f64; 3]>| {
        boss_with_read(
            &[("D1", "10"), ("D19", "5")],
            None,
            |objects, record, read| {
                read.sketches[0].placement = SketchPlacement::Unresolved {};
                let spec = EndSpec {
                    start: Some(StartCondition::Offset),
                    start_offset: Some(StartOffset {
                        dimension: "D19".to_owned(),
                        span,
                    }),
                    ..end_spec(Some(end), None, None)
                };
                objects.end_specs.insert(record.to_owned(), spec);
            },
        )
    };
    let side = "the side of the profile plane where an extrude starts";
    let span = Some([-0.005, 0.0, 0.0]);
    let symmetric = start(Termination::Symmetric, span);
    let Some(ExtrudeDirection::Along { direction, .. }) = &symmetric.extrude.direction else {
        panic!("a direction")
    };
    let resolved = direction.resolved.unwrap();
    assert_eq!(*resolved.as_raw(), Vector3::new(-1.0, 0.0, 0.0));
    let distance = Dimension::Parameter(symmetric.dimensions["D19"].clone());
    assert_eq!(
        symmetric.extrude.origin,
        Some(ExtrudeOrigin::Offset(distance))
    );
    assert!(!symmetric.unread(side));
    for other in [
        start(Termination::Blind { depth_m: None }, span),
        start(Termination::Symmetric, None),
    ] {
        assert!(!matches!(
            other.extrude.direction,
            Some(ExtrudeDirection::Along { .. })
        ));
        assert!(other.unread(side));
    }
}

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

#[test]
fn an_extrude_to_a_face_of_another_part_picks_it_in_the_context_of_the_assembly() {
    use crate::carchive::reader::{ComponentPath, ForeignEntity};
    use cadmpeg_ir::design::selection::{PickContext, StepRef, Witness};
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::geometry::InlineSurface;

    let place = |instance: &str| {
        Some(std::sync::Arc::new(ComponentPath {
            assembly: "Rig.SLDASM".into(),
            instances: vec!["Frame-1".into(), instance.into()],
            configuration: Some("Default".into()),
        }))
    };
    let to_face = |target, plane: Option<PlaneSurface>| {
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
                    plane: plane.map(Box::new),
                }),
                identity: "face".into(),
            }),
        )
    };
    let plane = PlaneSurface::try_new(
        Point3::new(4.0, 5.0, 6.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    let boss = to_face(place("Plate-2"), Some(plane));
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
    // The stored plane is a witness beside the native name.
    assert!(pick.native.is_some());
    let witness = Witness {
        surface: Some(InlineSurface::Plane(plane)),
        ..Witness::default()
    };
    assert_eq!(pick.witness, Some(witness));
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

    let boss = to_face(place("Plate-2"), None);
    let Limit::ToGeometry { target, .. } = ends(&boss).1 else {
        panic!("a face limit: {:?}", boss.extrude.span);
    };
    let Picks::Named(picks) = &target.picks else {
        panic!("a named face")
    };
    assert_eq!(picks.as_slice()[0].witness, None);

    let boss = to_face(None, Some(plane));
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

#[test]
fn a_first_draft_that_is_no_angle_is_unread_beside_a_second_one() {
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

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
        (
            BooleanOp::Join,
            false,
            &one,
            &blind,
            Some(10.0),
            normal(Some(Dimension::Literal(true))),
        ),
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

#[test]
fn the_solid_still_contradicts_the_stored_travel_of_a_one_direction_join() {
    let one = Termination::Blind { depth_m: None };
    for (reversal, travel, start, expected, contradicted, assumed, differs) in [
        (false, [0.0, 0.0, -1.0], Some(0.0), None, true, false, true),
        (true, [0.0, 0.0, -1.0], Some(0.0), None, true, false, false),
        (
            false,
            [0.0, 0.0, 1.0],
            Some(10.0),
            Some(Dimension::Literal(true)),
            true,
            false,
            false,
        ),
        (
            false,
            [0.0, 0.0, -1.0],
            Some(10.0),
            Some(Dimension::Literal(true)),
            false,
            false,
            true,
        ),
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
            stated.sketch_entities.truncate(1);
            if unsolved {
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
            walk_of(&mut exact, &lane.id).thin_walls = vec![(at, 3)];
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
    let unshown = sized("4mm", "3mm", [74, 78]);
    assert_eq!(sides(&unshown), None);
    assert!(unshown.unread("the wall of a thin feature"));
}

#[test]
fn a_hollow_wall_takes_its_dimension_and_leaves_its_cap_ends_unread() {
    use super::state_zero::set_read_profiles;
    use crate::design_read::nodes::Role;
    use cadmpeg_ir::design::options::{Thickness, WallSide};

    const CAPS: &str = "the cap ends of a hollow wall";
    let dimensions = [("D1", "10"), ("D5", "6mm")];
    let keywords = boss_keywords(&dimensions);
    let (_, native, _) = fixture_of("moBossThin_c", keywords.as_bytes());
    let lane = &native.feature_input_lanes[0];
    let name = lane.names.iter().find(|name| name.value == "Boss");
    let at = usize::try_from(name.unwrap().offset).unwrap();
    let walled = |wall: u32, caps: bool, closed: Option<bool>| {
        let change = |objects: &mut Objects<'_>, record: &str, stated: &mut DesignRead| {
            match closed {
                Some(true) => {
                    let outline = ["l0", "l1", "l2", "l3"].map(|key| (key, false));
                    set_read_profiles(stated, &[&outline]);
                }
                Some(false) => {}
                None => {
                    let mut nodes = stated.nodes.iter_mut();
                    let node = nodes.find(|node| node.name.as_deref() == Some("Sketch1"));
                    node.unwrap().role = Role::Sketch(None);
                    stated.sketches.clear();
                    stated.sketch_entities.clear();
                    stated.sketch_constraints.clear();
                }
            }
            let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
            let walk = walk_of(&mut exact, &lane.id);
            walk.thin_walls = vec![(at, wall)];
            walk.wall_caps = if caps { vec![at] } else { Vec::new() };
            objects.witnessed.exact_profiles = Box::leak(Box::new(exact));
            let blind = Termination::Blind { depth_m: None };
            let spec = end_spec(Some(blind), Some(false), None);
            objects.end_specs.insert(record.to_owned(), spec);
        };
        boss_of("moBossThin_c", &dimensions, None, change, |_| Vec::new())
    };
    for wall in 0..3 {
        for (caps, closed) in [
            (true, Some(true)),
            (false, Some(true)),
            (true, Some(false)),
            (true, None),
            (false, None),
        ] {
            let boss = walled(wall, caps, closed);
            let Some(BodyForm::Thin(thin)) = &boss.extrude.output.body else {
                panic!("a wall of type {wall}")
            };
            match (&thin.thickness, wall) {
                (Thickness::Symmetric(value), 2) => assert!(boss.is(value, "D5")),
                (
                    Thickness::OneSide {
                        value: Some(value),
                        side: Some(side),
                    },
                    0 | 1,
                ) => {
                    assert!(boss.is(value, "D5"));
                    let expected = if wall == 0 {
                        WallSide::Outside
                    } else {
                        WallSide::Inside
                    };
                    assert_eq!(*side == expected, closed == Some(true));
                }
                (thickness, _) => panic!("{wall}: {thickness:?}"),
            }
            assert!(thin.ends.is_none());
            let unread = caps && closed != Some(false);
            assert_eq!(boss.unread(CAPS), unread, "{wall} {caps} {closed:?}");
        }
    }
}

/// The point of the origin feature is the origin of the part, not a point of a sketch.
#[test]
fn an_extrude_up_to_the_point_of_the_origin_feature_ends_at_the_origin() {
    use crate::carchive::reader::WalkedEntity;
    use cadmpeg_ir::design::construction::InputReference;

    let origin = r#"<Sketch Name="Origin" Type="OriginProfileFeature" id="106"/>"#;
    let keywords = boss_keywords(&[("D1", "10")]);
    let before = keywords.replacen("<Sketch ", &format!("{origin}<Sketch "), 1);
    let after = keywords.replacen("</Keywords>", &format!("{origin}</Keywords>"), 1);
    let ends_at = |keywords: &str, sketch| {
        let (ir, native, stated) = fixture(keywords.as_bytes());
        let mut records = native.feature_histories[0].features.iter();
        let record = records.find(|record| record.name == "Boss").unwrap();
        let termination = Termination::ToVertex {
            reference: "vertex".to_owned(),
            point: None,
            entity: Some(WalkedEntity::SketchPoint {
                sketch,
                slot: None,
                held: None,
            }),
            foreign: None,
        };
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        let spec = end_spec(Some(termination), Some(false), None);
        objects.end_specs.insert(record.id.clone(), spec);
        let (timeline, _, _) =
            typed_timeline_with_ids(&ir, &native, None, objects, &stated, None, no_ids());
        let feature = timeline_feature(&timeline, "Boss");
        let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
            panic!("expected typed extrude");
        };
        let Some(Span::Between { end, .. }) = &extrude.span else {
            panic!("expected one side")
        };
        let Limit::ToPoint(point) = end.as_ref() else {
            panic!("expected a point")
        };
        let Some(InputReference::Picks(selection)) = &point.inputs[0].reference else {
            panic!("expected picks")
        };
        let Picks::Named(picks) = &selection.picks else {
            panic!("expected a named point")
        };
        picks.as_slice()[0].target.clone()
    };
    // The design holds the origin feature as a datum.
    let PickTarget::Datum {
        feature,
        part: None,
    } = ends_at(&before, 106)
    else {
        panic!("expected the origin feature")
    };
    let (_, native, _) = fixture(before.as_bytes());
    let mut records = native.feature_histories[0].features.iter();
    let origin = records.find(|record| record.name == "Origin").unwrap();
    let origin = crate::history::project::neutral_feature_id(&origin.id).unwrap();
    assert_eq!(feature, origin);
    assert!(matches!(ends_at(&before, 8), PickTarget::Native { .. }));
    // The extrude follows the feature that it names.
    assert!(matches!(ends_at(&after, 106), PickTarget::Datum { .. }));
}

/// What an extrude up to the vertex `entity` picks.
fn up_to(entity: crate::carchive::reader::WalkedEntity) -> PickTarget {
    use cadmpeg_ir::design::construction::InputReference;
    let boss = boss(&[("D1", "10")], None, |objects, record| {
        let termination = Termination::ToVertex {
            reference: "vertex".to_owned(),
            point: None,
            entity: Some(entity),
            foreign: None,
        };
        let spec = end_spec(Some(termination), Some(false), None);
        objects.end_specs.insert(record.to_owned(), spec);
    });
    let Some(Span::Between { end, .. }) = &boss.extrude.span else {
        panic!("expected one side")
    };
    let Limit::ToPoint(point) = end.as_ref() else {
        panic!("expected a point")
    };
    let Some(InputReference::Picks(selection)) = &point.inputs[0].reference else {
        panic!("expected picks")
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("expected a named vertex")
    };
    picks.as_slice()[0].target.clone()
}

/// A silhouette is made by the feature of its face. Its role is the class of its component.
#[test]
fn a_silhouette_names_its_class_and_its_face() {
    use crate::carchive::reader::WalkedEntity;
    use cadmpeg_ir::design::names::{CodecName, GenerationRole, Generator, NameKind, TopoName};
    for (class, expected) in [
        ("moCompSilhEdge_c", NameKind::Curve),
        ("moCompSilhVertex_c", NameKind::Vertex),
    ] {
        let silhouette = |source| WalkedEntity::Silhouette {
            class: class.to_owned(),
            face: Box::new(WalkedEntity::Face(vec![74, source, 7, 0, 3])),
        };
        let PickTarget::Entity(TopoName::Generated {
            kind,
            role: Some(GenerationRole::Other(role)),
            generator: Some(Generator::Entity(face)),
            ..
        }) = up_to(silhouette(8))
        else {
            panic!("a silhouette of a face")
        };
        assert_eq!(kind, expected);
        let class = CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), class);
        assert_eq!(Some(role), class);
        assert_eq!(face.kind(), Some(NameKind::Face));
        // No feature of the part has the number 999.
        let PickTarget::Native { .. } = up_to(silhouette(999)) else {
            panic!("no name")
        };
    }
}

/// A vertex by the identities of the edges that meet there, or as an end of an
/// edge, is a vertex that the feature of the edge makes.
#[test]
fn an_extrude_up_to_a_vertex_of_an_edge_names_the_edge() {
    use crate::carchive::reader::{WalkedEntity, WalkedFaceHop};
    use cadmpeg_ir::design::names::{Generator, NameKind, TopoName};

    let hop = |class: &str, fid| WalkedFaceHop {
        class: class.to_owned(),
        fid,
        ts: 7,
        own: vec![1, 0, 0, 0],
        wraps: None,
    };
    let edge = |fid| hop("moTopEdgeIdRep_c", fid);
    let corner = |fid| WalkedEntity::Corner(vec![hop("moFromSktEntSurfIdRep_c", 8), edge(fid)]);
    let end = WalkedEntity::End(Box::new(WalkedEntity::Identity(Box::new(edge(8)))));
    for (entity, named) in [(corner(8), true), (end, true), (corner(999), false)] {
        let target = up_to(entity);
        let of_edge = |name: &TopoName| {
            matches!(name, TopoName::Generated { kind: NameKind::Vertex, generator: Some(Generator::Entity(edge)), .. }
                if edge.kind() == Some(NameKind::Edge))
        };
        assert_eq!(
            matches!(&target, PickTarget::Entity(name) if of_edge(name)),
            named
        );
    }
}

/// The faces at a vertex can share a name, and the part can lack the feature of one.
#[test]
fn an_extrude_up_to_a_vertex_of_few_faces_names_their_edge_or_their_face() {
    use crate::carchive::reader::WalkedEntity;
    use cadmpeg_ir::design::names::{Generator, NameKind, TopoName};

    let [one, other, third, lost] =
        [(8, 3), (8, 4), (8, 5), (999, 1)].map(|(source, index)| vec![74, source, 7, 0, index]);
    for (faces, expected) in [
        (vec![&one, &other, &third, &lost], Some(None)),
        (vec![&one, &other, &one], Some(Some(NameKind::Edge))),
        (vec![&one, &other, &lost], Some(Some(NameKind::Edge))),
        (vec![&one], Some(Some(NameKind::Face))),
        (vec![&lost], None),
    ] {
        let vertex = WalkedEntity::Vertex(faces.into_iter().cloned().collect());
        let named = match up_to(vertex) {
            PickTarget::Entity(TopoName::Meeting { faces, .. }) => {
                assert_eq!(faces.len(), 3);
                Some(None)
            }
            PickTarget::Entity(TopoName::Generated {
                kind: NameKind::Vertex,
                generator: Some(Generator::Entity(on)),
                ..
            }) => Some(on.kind()),
            _ => None,
        };
        assert_eq!(named, expected);
    }
}

/// The regions of a contour chooser, here one known by its box, are what the extrude takes.
#[test]
fn an_extrude_picks_the_contour_that_its_profile_names() {
    use crate::carchive::reader::{ContourBox, WalkedRegion, WalkedSelection};

    let (_, native, stated) =
        fixture_of("moExtrusion_c", boss_keywords(&[("D1", "10")]).as_bytes());
    let lane = native.feature_input_lanes[0].id.clone();
    // The hole of the fixture, about its center (25, 15).
    let radius = 5.0;
    let mut entities = stated.sketch_entities.iter();
    let hole = entities.find(|entity| entity.id().as_str().contains("hole"));
    let hole = hole.unwrap().id().clone();
    let (origin, normal, across) = stated.sketches[0].resolved_placement().unwrap();
    let up = normal.as_raw().cross(*across.as_raw());
    let center = origin.get() + across.as_raw().scale(25.0) + up.scale(15.0);
    let taken = |offset: Option<f64>, chains: Vec<Vec<u32>>| {
        let chosen = offset.is_some();
        let around = offset.map(|offset| ContourBox {
            center: [center.x + offset, center.y, center.z].map(|value| value / 1000.0),
            diagonal: 2.0 * 2.0_f64.sqrt() * radius / 1000.0,
        });
        let selection = WalkedSelection {
            name: "Sketch1".to_owned(),
            regions: around
                .map(|around| WalkedRegion {
                    curves: Vec::new(),
                    around: Some(around),
                })
                .into_iter()
                .collect(),
            chosen,
            chains,
        };
        let selected = |objects: &mut Objects<'_>, _: &str, _: &mut DesignRead| {
            let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
            walk_of(&mut exact, &lane).selections = vec![selection];
            objects.witnessed.exact_profiles = Box::leak(Box::new(exact));
        };
        let boss = boss_of("moExtrusion_c", &[("D1", "10")], None, selected, |_| {
            Vec::new()
        });
        let Picks::Named(picks) = &boss.extrude.profile.picks else {
            panic!("a named profile")
        };
        let picks = picks.as_slice().iter().map(|pick| match &pick.target {
            PickTarget::SketchRegion { region, .. } => Some(region.outer[0].entity.clone()),
            _ => None,
        });
        let unmatched = boss.noted(SldprtLossCode::DesignProfileContourUnmatched);
        let passed_over = boss.noted(SldprtLossCode::DesignProfileContourPassedOver);
        (picks.collect::<Vec<_>>(), [unmatched, passed_over])
    };
    let chosen = || vec![Some(hole.clone())];
    let whole = || vec![None];
    assert_eq!(taken(Some(0.0), Vec::new()), (chosen(), [false, false]));
    assert_eq!(taken(Some(1.0), Vec::new()), (whole(), [true, false]));
    // A chain that names no curve of the sketch selects nothing.
    let lost = || vec![vec![9999]];
    assert_eq!(taken(None, lost()), (whole(), [true, false]));
    assert_eq!(taken(Some(0.0), lost()), (chosen(), [false, true]));
}

/// A boss with a draft `D3` whose dimension stores the point `foot` of the profile, in metres, and
/// a wall that leans along +X there. The profile is the first `sides` lines of the square from
/// (2, 2) to (8, 8), which run from its corner (2, 2) through (8, 2).
fn drafted_at(foot: [f64; 3], sides: usize) -> Boss {
    use crate::records::{FeatureInputName, FeatureInputScalar, FeatureInputScalarRole};
    use crate::resolved_features::profiles::ExactProfiles;
    use crate::resolved_features::setbacks::DraftPoints;

    let dimensions = [("Depth", "10mm"), ("D3", "0.1rad")];
    let (ir, mut native, mut read) = fixture(boss_keywords(&dimensions).as_bytes());
    let boss = native
        .feature_histories
        .iter()
        .flat_map(|history| &history.features)
        .find(|record| record.name == "Boss")
        .unwrap()
        .id
        .clone();
    let lane = &mut native.feature_input_lanes[0];
    lane.names.push(FeatureInputName {
        id: "draft-name".into(),
        parent: lane.id.clone(),
        ordinal: 900,
        offset: 0,
        object_id: None,
        value: "D3".into(),
    });
    lane.scalars.push(FeatureInputScalar {
        id: "draft-scalar".into(),
        parent: lane.id.clone(),
        feature_ref: Some(boss),
        ordinal: 900,
        offset: 0,
        object_id: Some(1783),
        name: "draft-name".into(),
        value: None,
        role: FeatureInputScalarRole::Native,
        operands: Vec::new(),
        archive_class: None,
        archive_object_id: None,
    });
    let mut exact = ExactProfiles::default();
    let [x, y, z] = foot;
    let points = DraftPoints {
        name: "D3".into(),
        object: 1783,
        travel: [x, y, z + 0.001],
        wall: [x + 0.001 * 0.1_f64.sin(), y, z + 0.001 * 0.1_f64.cos()],
        profile: foot,
    };
    exact.draft_points.insert(lane.id.clone(), vec![points]);
    let exact: &'static ExactProfiles = Box::leak(Box::new(exact));
    square(&mut read);
    read.sketch_entities.truncate(sides);
    let boss = |objects: &mut Objects<'_>, record: &str, read: &mut DesignRead| {
        objects.witnessed.exact_profiles = exact;
        read.sketches[0].placement = SketchPlacement::try_resolved(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap();
        let blind = Some(Termination::Blind { depth_m: None });
        let spec = end_spec(blind, Some(false), None);
        objects.end_specs.insert(record.to_owned(), spec);
    };
    boss_in((ir, native, read), &dimensions, None, boss, |_| Vec::new())
}

#[test]
fn the_points_of_a_draft_dimension_give_its_sense() {
    let narrows = drafted_at([0.002, 0.005, 0.0], 4);
    let draft = narrows.extrude.draft.as_ref().expect("a draft");
    let angle = Dimension::Parameter(narrows.dimensions["D3"].clone());
    assert_eq!(draft.end, Some(angle));
    assert!(!narrows.noted(SldprtLossCode::DesignExtrudeDraftSenseUnread));

    let widens = drafted_at([0.008, 0.005, 0.0], 4);
    let draft = widens.extrude.draft.as_ref().expect("a draft");
    let angle = Dimension::Negated(widens.dimensions["D3"].clone());
    assert_eq!(draft.end, Some(angle));

    for off in [[0.005, 0.002, 0.0], [0.0; 3]] {
        let unread = drafted_at(off, 4);
        assert_eq!(unread.extrude.draft, None);
        assert!(unread.noted(SldprtLossCode::DesignExtrudeDraftSenseUnread));
    }
}

/// `docs/cadir-v11.md` §6.3 states the sign of a draft by the outer loop of the profile, which an
/// open profile does not have.
#[test]
fn the_points_of_a_draft_dimension_on_an_open_profile_give_no_sense() {
    let open = drafted_at([0.008, 0.005, 0.0], 3);
    assert_eq!(open.extrude.draft, None);
    assert!(open.noted(SldprtLossCode::DesignExtrudeDraftSenseUnread));
}
