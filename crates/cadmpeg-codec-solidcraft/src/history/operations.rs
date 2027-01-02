// SPDX-License-Identifier: Apache-2.0
//! The operations past sketches, extrudes, revolves, and primitives.
//!
//! A fillet, chamfer, shell, move, remove, combine, scale, pattern, mirror,
//! sweep, loft, coil, hole, split, draft, thread, face offset, and face
//! deletion carry their operation semantics. A construction plane is a datum
//! plane. A pick is a model point that snaps to the nearest edge or face. A
//! picked face or edge whose name parses is that face, or the edge between the
//! two faces of its name. An operand with a name that does not parse keeps its
//! picks and their names as its native selection, and a body operand keeps the
//! body names.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::math::array::cross;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::json;
use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionInput, FrameValue, InputRole, Relation, ScalarDimension,
    Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::body::{
    Combine, DeleteBodies, DeleteFaces, Heal, Kept, Pattern, PatternInstances, PatternSeeds,
    Retention, ScaleFactors, Split, SplitMethod, SplitMode, SplitTool, TransformBodies,
    TransformMode, TransformStep, Transformation,
};
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::ops::dressup::{
    BlendControls, Bore, Chamfer, ChamferSet, ChamferSize, Cone, Draft, DraftAngle, DraftSet,
    Fillet, FilletSection, FilletSet, FilletSize, Hole, HoleBottom, HoleHead, HolePositions,
    HoleShape, Offset, OffsetResult, OffsetSet, ShellFeature, StandardSize, Thread, ThreadSpec,
};
use cadmpeg_ir::design::ops::shared::{
    CircularLayout, Law, Limit, LinearLayout, LinearRun, Locus, MirrorLayout, PatternLayout,
    PatternRun, RadialDimension, RunSides, Spacing, Span, ToolDisposition,
};
use cadmpeg_ir::design::ops::sheet_metal::{BendSpec, SheetMetal, SheetMetalKind};
use cadmpeg_ir::design::ops::swept::{
    Guide, HelicalSection, HelicalSweep, Helix, HelixLaw, HelixShape, HelixStart, Loft, LoftShape,
    ScalingLaw, Section, SectionPlacement, SectionShape, SpineLimits, Sweep, SweepControls,
    SweepOrientation, SweepSection, Twist,
};
use cadmpeg_ir::design::options::{
    Hand, LoopNesting, NativeOptions, SymmetricMeasure, Targets, Thickness, WallSide,
};
use cadmpeg_ir::design::selection::{
    MemberOrder, NativeOwner, Ordered, PickTarget, Picked, Picks, PrincipalEntity, Selection,
    Unordered,
};
use cadmpeg_ir::scalar::{
    FiniteReal, InteriorAngle, Length, NonZeroReal, PositiveLength, PositiveReal, SlopeAngle,
};
use serde_json::Value;

use super::bind;
use super::expr::{Kind, Scope};
use super::make;
use super::names;
use super::sketch::{self, Frame, V3};
use super::{pattern_keys, RunFields, SketchUse, COUNT_EXTENT, RUN_FIELDS};

const DRAFT_PULL_PARALLEL: f64 = 1.0e-9;

pub(super) struct Inputs<'i> {
    pub(super) scope: &'i Scope,
    pub(super) planes: &'i BTreeMap<u64, Frame>,
    pub(super) sketches: &'i BTreeMap<u64, SketchUse>,
    pub(super) faces: super::names::FaceCatalog<'i>,
    pub(super) integers: &'i BTreeSet<String>,
    pub(super) replays: &'i BTreeMap<u64, crate::seed_replay::SeedReplay>,
    /// The names of the bodies that the features so far make.
    pub(super) bodies: &'i super::bind::BodyNames,
    pub(super) sketch_entities: &'i [cadmpeg_ir::design::ops::sketch::SketchEntity<
        cadmpeg_ir::design::ops::sketch::Planar,
    >],
    /// The count of the selections that are only native text.
    pub(super) unread: Cell<usize>,
    /// The fields of a typed operation that no native option holds.
    pub(super) omitted: RefCell<Vec<String>>,
}

/// Whether each field of `record` that has a value is a field of every feature
/// record or one of `own`.
fn states_only(record: &Value, own: &[&str]) -> bool {
    const SHARED: &[&str] = &[
        "id",
        "name",
        "type",
        "suppressed",
        "component",
        "param_names",
        "body_names",
        "participants",
        "targets",
    ];
    record.as_object().is_some_and(|fields| {
        fields.iter().all(|(key, value)| {
            value.is_null() || SHARED.contains(&key.as_str()) || own.contains(&key.as_str())
        })
    })
}

fn length(scope: &Scope, value: Option<&Value>) -> Option<f64> {
    scope
        .eval_json(value?, Kind::Length)
        .filter(|value| *value > 0.0)
}

fn unit(vector: V3) -> Option<V3> {
    let norm = sketch::dot(vector, vector).sqrt();
    (norm.is_finite() && norm > 0.0).then(|| vector.map(|component| component / norm))
}

impl Inputs<'_> {
    fn unread<O: MemberOrder>(&self, source: &Value) -> Option<Selection<O>> {
        if let Some(next) = self.unread.get().checked_add(1) {
            self.unread.set(next);
        }
        make::unread(source.to_string())
    }

    fn note_native_picks<O: MemberOrder>(&self, selection: &Selection<O>) {
        if let Picks::Named(picks) = &selection.picks {
            let count = picks
                .as_slice()
                .iter()
                .filter(|pick| matches!(pick.target, PickTarget::Native { .. }))
                .count();
            if let Some(next) = self.unread.get().checked_add(count) {
                self.unread.set(next);
            }
        }
    }

    /// The picks of `record`, each by its stored name.
    fn picked<O: MemberOrder>(
        &self,
        record: &Value,
        [picks, names]: [&str; 2],
        parse: names::Parse,
    ) -> Option<Selection<O>> {
        let points = record.get(picks)?;
        if points.as_array().is_none_or(Vec::is_empty) {
            return None;
        }
        let names = record.get(names).unwrap_or(&Value::Null);
        match names::picks(names, points, self.faces, parse) {
            Some(selection) => {
                self.note_native_picks(&selection);
                Some(selection)
            }
            None => self.unread(&json!({"picks": points, "names": names})),
        }
    }

    fn faces<O: MemberOrder>(&self, record: &Value) -> Option<Selection<O>> {
        self.picked(record, ["faces", "face_names"], names::parse_face)
    }

    fn edges<O: MemberOrder>(&self, record: &Value) -> Option<Selection<O>> {
        self.picked(record, ["edges", "edge_names"], names::parse_edge)
    }

    /// The selection of named bodies, by the features that make them where the
    /// names say which.
    pub(super) fn bodies<O: MemberOrder>(&self, names: &Value) -> Option<Selection<O>> {
        match names {
            Value::String(_) => self.bodies.selection(std::slice::from_ref(names)),
            Value::Array(names) if !names.is_empty() => self.bodies.selection(names),
            _ => None,
        }
    }

    fn positive(&self, value: Option<&Value>) -> Option<Dimension<PositiveLength>> {
        bind::positive_length(self.scope, value?)
    }

    fn interior_angle(&self, value: &Value) -> Option<Dimension<InteriorAngle>> {
        let literal = InteriorAngle::new(self.scope.eval_json(value, Kind::Angle)?)?;
        Some(
            bind::signed_link(self.scope, value, Kind::Angle)
                .unwrap_or(Dimension::Literal(literal)),
        )
    }

    pub(super) fn operation(&self, kind: &str, record: &Value) -> Option<FeatureOperation> {
        match kind {
            "fillet" => self.fillet(record),
            "chamfer" => self.chamfer(record),
            "shell" => self.shell(record),
            "move" => self.motion(record),
            "remove" => Some(FeatureOperation::DeleteBodies(Box::new(DeleteBodies {
                retain: Some(Retention::DeleteSelected),
                ..DeleteBodies::new(self.bodies(record.get("bodies")?)?)
            }))),
            "combine" => Some(FeatureOperation::Combine(Box::new(Combine {
                target: Some(self.bodies(record.get("target")?)?),
                op: Some(make::boolean_op(record)?),
                tools_after: Some(
                    if record.get("keep_tools").and_then(Value::as_bool) == Some(true) {
                        ToolDisposition::Kept
                    } else {
                        ToolDisposition::Consumed
                    },
                ),
                ..Combine::new(self.bodies(record.get("tools")?)?)
            }))),
            "scale" => self.scale(record),
            "pattern" => self.pattern(record),
            "mirror" => self.mirror(record),
            "sweep" => self.sweep(record),
            "coil" => self.coil(record),
            "hole" => self.hole(record),
            "split_body" => self.split(self.bodies(record.get("body")?)?, record),
            "split_face" => self.split(self.faces(record)?, record),
            "delete_face" => Some(FeatureOperation::DeleteFaces(Box::new(DeleteFaces {
                heal: Some(
                    if record.get("heal").and_then(Value::as_bool) == Some(false) {
                        Heal::Open
                    } else {
                        Heal::Extend
                    },
                ),
                ..DeleteFaces::new(self.faces(record)?)
            }))),
            "offset_face" => self.offset_face(record),
            "loft" => self.loft(record),
            "draft" => self.draft(record),
            "thread" => self.thread(record),
            "construction_plane" => Some(FeatureOperation::Datum(Box::new(Datum::new(
                DatumElement::Plane(self.built_plane(record.get("plane")?)?),
            )))),
            "construction_axis" => self.construction_axis(record),
            "sheet_contour" => self.sheet_contour(record),
            "cell_grid" => self.cell_grid(record),
            "living_hinge" => self.living_hinge(record),
            "finger_joint" => self.finger_joint(record),
            "tab_slot" => self.tab_slot(record),
            _ => None,
        }
    }

    fn offset_face(&self, record: &Value) -> Option<FeatureOperation> {
        let distance = bind::signed_length(self.scope, record.get("distance")?)?;
        Some(FeatureOperation::Offset(Box::new(Offset {
            sets: vec![OffsetSet {
                distance: Some(distance),
                ..OffsetSet::new(self.faces(record)?)
            }],
            ..Offset::new(OffsetResult::Move {})
        })))
    }

    fn hole(&self, record: &Value) -> Option<FeatureOperation> {
        const OWN: &[&str] = &[
            "position",
            "direction",
            "diameter",
            "depth",
            "hole",
            "face_names",
            "body",
        ];
        if !states_only(record, OWN) {
            return None;
        }
        let position = sketch::point(record.get("position"), self.scope)?;
        let direction = sketch::numbers3(record.get("direction"))?;
        let diameter = self.positive(record.get("diameter"))?;
        let treatment = record.get("hole")?;
        let tip = treatment.get("tip_angle").filter(|angle| !angle.is_null());
        let head = match treatment.get("type")?.as_str()? {
            "simple" => None,
            "drilled" => {
                tip?;
                None
            }
            "counterbore" => Some(HoleHead::Counterbore {
                diameter: Some(self.positive(treatment.get("cb_diameter"))?),
                depth: Some(self.positive(treatment.get("cb_depth"))?),
            }),
            "countersink" => Some(HoleHead::Countersink(Cone {
                diameter: Some(self.positive(treatment.get("cs_diameter"))?),
                angle: Some(self.interior_angle(treatment.get("cs_angle")?)?),
                ..Cone::new()
            })),
            _ => return None,
        };
        let bottom = match tip {
            None => None,
            Some(angle) => Some(HoleBottom::DrillPoint {
                angle: Some(self.interior_angle(angle)?),
                depth_to: None,
            }),
        };
        let start = record
            .get("face_names")
            .filter(|names| !names.is_null() && *names != &json!([]))
            .and_then(|names| self.faces(&json!({"faces": [position], "face_names": names})))
            .filter(|start| start.picks != Picks::Unread);
        let targets = match record.get("body").filter(|body| !body.is_null()) {
            None => make::body_targets(record, self.bodies),
            Some(body) => Targets::Selected(self.bodies(body)?),
        };
        let extent = match record.get("depth") {
            None | Some(Value::Null) => Limit::ThroughAll,
            Some(depth) => {
                length(self.scope, Some(depth))?;
                Limit::Amount(bind::signed_length(self.scope, depth)?)
            }
        };
        Some(FeatureOperation::Hole(Box::new(Hole {
            start,
            direction: Some(make::direction(direction)?),
            extent: Some(extent),
            targets: Some(targets),
            ..Hole::new(
                HolePositions::Placed(vec![make::point(position)?]),
                HoleShape::Bore(Bore {
                    diameter: Some(diameter),
                    head,
                    bottom,
                    ..Bore::new()
                }),
            )
        })))
    }

    fn built_plane(&self, reference: &Value) -> Option<Construction<kinds::Plane>> {
        let frame = sketch::plane(reference, self.scope, self.planes, 0)?;
        let mut plane = make::plane(&frame)?;
        if let Some(input) = self.plane_input(reference) {
            plane.inputs = vec![input];
        }
        Some(plane)
    }

    fn construction_axis(&self, record: &Value) -> Option<FeatureOperation> {
        let def = record.get("def")?;
        let line = sketch::construction_axis(def, self.scope, self.planes)?;
        let mut axis = make::axis(line.origin, line.direction)?;
        if def.get("type").and_then(Value::as_str) == Some("two_planes") {
            let a = def
                .get("a")
                .and_then(sketch::plane_operand)
                .and_then(|plane| self.plane_input(plane));
            let b = def
                .get("b")
                .and_then(sketch::plane_operand)
                .and_then(|plane| self.plane_input(plane));
            if let (Some(a), Some(b)) = (a, b) {
                axis.inputs = vec![a, b];
            }
        }
        Some(FeatureOperation::Datum(Box::new(Datum::new(
            DatumElement::Axis(axis),
        ))))
    }

    fn sheet_contour(&self, record: &Value) -> Option<FeatureOperation> {
        const OWN: &[&str] = &["sketch", "curves", "distance", "thickness", "bend_radius"];
        if !states_only(record, OWN) {
            return None;
        }
        let sketch = record.get("sketch")?.as_u64()?;
        let profile = self.chain(sketch, record.get("curves")?)?;
        let distance_expr = record.get("distance")?;
        length(self.scope, Some(distance_expr))?;
        let amount = bind::signed_length(self.scope, distance_expr)?;
        let thickness = match record.get("thickness").filter(|value| !value.is_null()) {
            None => None,
            Some(value) => Some(Thickness::OneSide {
                value: Some(self.positive(Some(value))?),
                side: None,
            }),
        };
        let radius = match record.get("bend_radius").filter(|value| !value.is_null()) {
            None => None,
            Some(value) => {
                let evaluated = self.scope.eval_json(value, Kind::Length)?;
                let literal = make::non_negative(evaluated)?;
                Some(bind::signed_link(self.scope, value, Kind::Length).unwrap_or(literal))
            }
        };
        Some(FeatureOperation::SheetMetal(Box::new(SheetMetal::new(
            SheetMetalKind::ContourFlange {
                profile,
                edges: None,
                width: None,
                extent: Some(Span::one_side(Limit::Amount(amount))),
                thickness,
                bend: BendSpec {
                    radius,
                    ..BendSpec::new()
                },
                vertex_bends: Vec::new(),
                rule: None,
            },
        ))))
    }

    fn datum_plane(&self, reference: &Value) -> Option<Construction<kinds::Plane>> {
        let plane = self.built_plane(reference)?;
        (!plane.inputs.is_empty()).then_some(plane)
    }

    fn plane_input(&self, reference: &Value) -> Option<ConstructionInput> {
        match reference.get("type")?.as_str()? {
            "origin" => origin_input(reference.get("name")?.as_str()?),
            "construction" => {
                let feature = reference.get("feature")?.as_u64()?;
                self.planes.contains_key(&feature).then_some(())?;
                Some(ConstructionInput::coincident(make::named(vec![
                    PickTarget::Datum {
                        feature: make::feature_id(&feature.to_string()),
                        part: None,
                    },
                ])?))
            }
            "flipped" => {
                if reference.get("about_y").and_then(Value::as_bool) == Some(true) {
                    return None;
                }
                let mut input = self.plane_input(reference.get("base")?)?;
                if !open_coincident(&input) {
                    return None;
                }
                input.reversed = Some(true);
                Some(input)
            }
            "offset" => {
                let mut input = self.plane_input(reference.get("base")?)?;
                if !open_coincident(&input) {
                    return None;
                }
                let distance = reference.get("distance")?;
                let length = bind::signed_length(self.scope, distance)?;
                input.role = Some(InputRole {
                    subject: Subject::Whole,
                    relation: Relation::Offset,
                });
                input.value = Some(ScalarDimension::Length(length));
                Some(input)
            }
            _ => None,
        }
    }

    fn split(&self, targets: Selection<Unordered>, record: &Value) -> Option<FeatureOperation> {
        let tool = self.datum_plane(record.get("plane")?)?;
        Some(FeatureOperation::Split(Box::new(Split::new(
            SplitMode::ByTools {
                targets: Some(targets),
                tools: SplitTool::Plane(Box::new(tool)),
                method: Some(SplitMethod::Intersect),
                kept: Some(Kept::All { form: None }),
            },
        ))))
    }

    fn draft(&self, record: &Value) -> Option<FeatureOperation> {
        let faces = self.faces(record)?;
        let neutral = record.get("neutral")?;
        let frame = match neutral.as_str() {
            Some(name) if matches!(name.to_ascii_uppercase().as_str(), "XY" | "XZ" | "YZ") => {
                sketch::origin_plane(name)?
            }
            Some(_) => return None,
            None => sketch::plane(neutral, self.scope, self.planes, 0)?,
        };
        let normal = unit(frame.normal())?;
        let pull = match record.get("pull") {
            None | Some(Value::Null) => None,
            pull => {
                let direction = unit(sketch::numbers3(pull)?)?;
                let offset = cross(normal, direction);
                if sketch::dot(offset, offset).sqrt() > DRAFT_PULL_PARALLEL {
                    return None;
                }
                Some(make::direction(direction)?)
            }
        };
        let angle = match record.get("angle") {
            None | Some(Value::Null) => None,
            Some(angle) => {
                let literal = SlopeAngle::new(self.scope.eval_json(angle, Kind::Angle)?)?;
                Some(DraftAngle::One(
                    bind::signed_link(self.scope, angle, Kind::Angle)
                        .unwrap_or(Dimension::Literal(literal)),
                ))
            }
        };
        Some(FeatureOperation::Draft(Box::new(Draft {
            sets: vec![DraftSet {
                faces: Some(faces),
                angle,
                ..DraftSet::new()
            }],
            pull,
            neutral: Some(make::plane(&frame)?),
            ..Draft::new()
        })))
    }

    fn thread(&self, record: &Value) -> Option<FeatureOperation> {
        let face = self.faces(&json!({
            "faces": [record.get("face")?],
            "face_names": record.get("face_names"),
        }))?;
        let mut native_options = NativeOptions::new();
        let standard = match record.get("designation").and_then(Value::as_str) {
            Some(designation)
                if designation
                    .strip_prefix('M')
                    .is_some_and(|size| size.starts_with(|digit: char| digit.is_ascii_digit())) =>
            {
                Some(StandardSize::sized(
                    make::text("metric")?,
                    make::text(designation),
                ))
            }
            Some(designation) => {
                if let (Some(name), Some(value)) = (
                    make::codec_name("designation"),
                    make::option(&Value::String(designation.to_owned())),
                ) {
                    native_options.insert(name, value);
                }
                None
            }
            None => None,
        };
        Some(FeatureOperation::Thread(Box::new(Thread {
            native_options,
            ..Thread::new(
                face,
                ThreadSpec {
                    standard,
                    ..ThreadSpec::new()
                },
            )
        })))
    }

    fn check_tangent_chain(record: &Value) -> bool {
        record
            .get("tangent_chain")
            .filter(|value| !value.is_null())
            .is_none_or(|value| value.as_bool() == Some(false))
    }

    fn fillet(&self, record: &Value) -> Option<FeatureOperation> {
        if !Self::check_tangent_chain(record) {
            return None;
        }
        let chord = match record
            .get("style")
            .and_then(|s| s.as_str().or_else(|| s.get("type").and_then(Value::as_str)))
        {
            None | Some("constant") => false,
            Some("chord") => true,
            Some(_) => return None,
        };
        let make_set = |edges, radius| FilletSet::Edges {
            edges,
            section: FilletSection {
                size: Some(if chord {
                    FilletSize::Chord(radius)
                } else {
                    FilletSize::Radius(radius)
                }),
                ..FilletSection::new()
            },
            spine: None,
            hold: [None, None],
        };
        let edges = self.edges(record)?;
        let sets = match record.get("edge_radii").filter(|v| !v.is_null()) {
            None => vec![make_set(edges, self.positive(record.get("radius"))?)],
            Some(radii) => {
                let radii = radii.as_array()?;
                let Picks::Named(members) = edges.picks else {
                    return None;
                };
                let picks = members.as_slice();
                if radii.is_empty() || radii.len() != picks.len() {
                    return None;
                }
                picks
                    .iter()
                    .zip(radii)
                    .map(|(p, r)| {
                        Some(make_set(
                            make::selection(vec![p.clone()])?,
                            self.positive(Some(r))?,
                        ))
                    })
                    .collect::<Option<Vec<_>>>()?
            }
        };
        Some(FeatureOperation::Fillet(Box::new(Fillet {
            sets,
            ..Fillet::new(BlendControls::default())
        })))
    }

    fn chamfer(&self, record: &Value) -> Option<FeatureOperation> {
        if !Self::check_tangent_chain(record) {
            return None;
        }
        let distance = self.positive(record.get("distance"))?;
        let second = record.get("distance2").filter(|value| !value.is_null());
        let angle = record.get("angle").filter(|value| !value.is_null());
        let size = match (second, angle) {
            (Some(second), _) => ChamferSize::Distances {
                first: Some(distance),
                second: Some(self.positive(Some(second))?),
            },
            (None, Some(angle)) => ChamferSize::DistanceAngle {
                distance: Some(distance),
                angle: Some(self.interior_angle(angle)?),
            },
            (None, None) => ChamferSize::Distance(distance),
        };
        Some(FeatureOperation::Chamfer(Box::new(Chamfer {
            sets: vec![ChamferSet {
                size: Some(size),
                flip: Some(Dimension::Literal(
                    record.get("flip").and_then(Value::as_bool) == Some(true),
                )),
                ..ChamferSet::new(self.edges(record)?)
            }],
            ..Chamfer::new(BlendControls::default())
        })))
    }

    fn shell(&self, record: &Value) -> Option<FeatureOperation> {
        let side = match record.get("direction").and_then(Value::as_str) {
            None | Some("" | "inside") => Some(WallSide::Inside),
            Some("outside") => Some(WallSide::Outside),
            Some(_) => None,
        };
        let removed = match self.faces(record) {
            Some(removed) => removed,
            None => make::selection(Vec::new())?,
        };
        Some(FeatureOperation::Shell(Box::new(ShellFeature {
            bodies: record.get("body").and_then(|name| self.bodies(name)),
            thickness: Some(Thickness::OneSide {
                value: Some(self.positive(record.get("thickness"))?),
                side,
            }),
            ..ShellFeature::new(removed)
        })))
    }

    fn motion(&self, record: &Value) -> Option<FeatureOperation> {
        let translation = record.get("translate")?.as_array()?;
        let [x, y, z] = translation.as_slice() else {
            return None;
        };
        let along = |value: &Value| bind::signed_length(self.scope, value);
        let mut steps = Vec::new();
        if let Some(angle) = record.get("angle").filter(|value| !value.is_null()) {
            let angle = bind::signed_angle(self.scope, angle)?;
            if record
                .get("rotate_about")
                .is_some_and(|about| !about.is_null())
            {
                return None;
            }
            let direction = sketch::numbers3(record.get("rotate_axis"))?;
            let origin = match record.get("origin") {
                None | Some(Value::Null) => [0.0; 3],
                origin => sketch::point(origin, self.scope)?,
            };
            steps.push(TransformStep::Rotate {
                axis: make::axis(origin, direction)?,
                angle: Some(angle),
            });
        }
        steps.push(TransformStep::Components {
            frame: None,
            delta: [Some(along(x)?), Some(along(y)?), Some(along(z)?)],
        });
        let mode = if record.get("copy").and_then(Value::as_bool) == Some(true) {
            TransformMode::Copy {
                count: Some(Dimension::Literal(1)),
                divisions: None,
            }
        } else {
            TransformMode::Move
        };
        Some(FeatureOperation::TransformBodies(Box::new(
            TransformBodies {
                mode: Some(mode),
                ..TransformBodies::new(
                    self.bodies(record.get("bodies")?)?,
                    Transformation {
                        steps,
                        ..Transformation::new()
                    },
                )
            },
        )))
    }

    fn scale(&self, record: &Value) -> Option<FeatureOperation> {
        let factor = |value: &Value| {
            let literal = NonZeroReal::new(self.scope.eval_json(value, Kind::Unitless)?)?;
            Some(
                bind::signed_link(self.scope, value, Kind::Unitless)
                    .unwrap_or(Dimension::Literal(literal)),
            )
        };
        let factors = match record.get("factors").and_then(Value::as_array) {
            Some(factors) => {
                let [x, y, z] = factors.as_slice() else {
                    return None;
                };
                ScaleFactors::PerAxis {
                    factors: [Some(factor(x)?), Some(factor(y)?), Some(factor(z)?)],
                    frame: None,
                }
            }
            None => ScaleFactors::Uniform(factor(record.get("factor")?)?),
        };
        let origin = sketch::numbers3(record.get("origin")).unwrap_or([0.0; 3]);
        Some(FeatureOperation::TransformBodies(Box::new(
            TransformBodies {
                mode: Some(TransformMode::Move),
                ..TransformBodies::new(
                    self.bodies(record.get("bodies")?)?,
                    Transformation {
                        steps: vec![TransformStep::Scale {
                            center: Some(Locus::Point(Box::new(make::point(origin)?))),
                            factors: Some(factors),
                        }],
                        ..Transformation::new()
                    },
                )
            },
        )))
    }

    fn seeds(&self, record: &Value) -> Option<PatternSeeds> {
        if let Some(names) = record
            .get("bodies")
            .filter(|names| names.as_array().is_some_and(|names| !names.is_empty()))
        {
            return Some(PatternSeeds::Bodies {
                bodies: self.bodies(names)?,
                join: None,
            });
        }
        let mut features = Vec::new();
        let mut replays = Vec::new();
        for feature in record.get("features")?.as_array()? {
            let id = feature.as_u64()?;
            replays.push(
                self.replays
                    .get(&id)
                    .copied()
                    .unwrap_or(crate::seed_replay::SeedReplay::Other),
            );
            features.push(PickTarget::FeatureResult(make::feature_id(&id.to_string())));
        }
        if features.is_empty() {
            return None;
        }
        Some(PatternSeeds::Features {
            features: make::named(features)?,
            method: crate::seed_replay::decoded_method(&replays),
        })
    }

    fn patterned(&self, record: &Value, layout: PatternLayout) -> Option<FeatureOperation> {
        Some(FeatureOperation::Pattern(Box::new(Pattern::new(
            self.seeds(record)?,
            layout,
            PatternInstances::Implicit(Vec::new()),
        ))))
    }

    fn pattern(&self, record: &Value) -> Option<FeatureOperation> {
        let kind = record.get("pattern")?;
        let layout = match kind.get("type")?.as_str()? {
            pattern_keys::RECTANGULAR => self.rectangular(kind)?,
            pattern_keys::CIRCULAR => self.circular(kind)?,
            pattern_keys::PATH => self.path(kind)?,
            _ => return None,
        };
        self.patterned(record, layout)
    }

    fn run(&self, pattern: &Value, fields: &RunFields) -> Option<LinearRun> {
        let mut direction = unit(sketch::numbers3(pattern.get(fields.direction))?)?;
        let count_expr = pattern.get(fields.count)?;
        let spans = pattern.get(fields.distance).and_then(Value::as_str) == Some(COUNT_EXTENT);
        let measure = if spans { fields.extent } else { fields.spacing };
        let spacing_expr = pattern.get(measure)?;
        let spacing = self.scope.eval_json(spacing_expr, Kind::Length)?;
        let alignment = pattern
            .get(fields.alignment)
            .and_then(Value::as_str)
            .unwrap_or("right");
        let flip = (alignment == "left")
            != (pattern.get(fields.reversed).and_then(Value::as_bool) == Some(true));
        let signed = if flip { -spacing } else { spacing };
        if signed < 0.0 {
            direction = direction.map(|component| -component);
        }
        let distance = Some(super::linked_length(
            self.scope,
            spacing_expr,
            spacing.abs(),
        )?);
        let count = Some(bind::count_dimension(
            self.scope,
            count_expr,
            self.integers,
        )?);
        Some(LinearRun {
            direction: make::direction(direction)?,
            run: PatternRun::new(
                spaced(spans, count, distance),
                Some(if alignment == "center" {
                    RunSides::Symmetric {
                        count: Some(SymmetricMeasure::PerSide),
                        extent: None,
                    }
                } else {
                    RunSides::One
                }),
            ),
        })
    }

    fn rectangular(&self, pattern: &Value) -> Option<PatternLayout> {
        let [first, second] = &RUN_FIELDS;
        let first = self.run(pattern, first)?;
        let second = if pattern
            .get(second.direction)
            .is_some_and(|dir| !dir.is_null())
        {
            Some(self.run(pattern, second)?)
        } else {
            None
        };
        Some(PatternLayout::Linear(LinearLayout::repeating(
            first, second,
        )))
    }

    fn circular(&self, pattern: &Value) -> Option<PatternLayout> {
        let origin = sketch::point(pattern.get(pattern_keys::ORIGIN), self.scope)?;
        let mut axis = unit(sketch::numbers3(pattern.get(pattern_keys::AXIS))?)?;
        let count =
            bind::count_dimension(self.scope, pattern.get(pattern_keys::COUNT)?, self.integers)?;
        let angle = pattern.get(pattern_keys::ANGLE)?;
        let total = self.scope.eval_json(angle, Kind::Angle)?;
        let (left, sides) = match pattern.get(pattern_keys::ALIGNMENT).and_then(Value::as_str) {
            None | Some("right") => (false, RunSides::One),
            Some("left") => (true, RunSides::One),
            Some("center") => (
                false,
                RunSides::Symmetric {
                    count: Some(SymmetricMeasure::Total),
                    extent: Some(SymmetricMeasure::Total),
                },
            ),
            Some(_) => return None,
        };
        let reversed = pattern.get(pattern_keys::REVERSED).and_then(Value::as_bool) == Some(true);
        if (total < 0.0) != (left != reversed) {
            axis = axis.map(|component| -component);
        }
        let span = super::linked_angle(self.scope, angle, total.abs())?;
        let mut axis_construction = make::axis(origin, axis)?;
        let mut axis_extras = serde_json::Map::new();
        let known = [
            "type",
            pattern_keys::ORIGIN,
            pattern_keys::AXIS,
            pattern_keys::COUNT,
            pattern_keys::ANGLE,
            pattern_keys::ALIGNMENT,
            pattern_keys::REVERSED,
        ];
        for (key, value) in pattern.as_object().into_iter().flatten() {
            if value.is_null() || known.contains(&key.as_str()) {
                continue;
            }
            if key.starts_with("axis_") || key == "reference" {
                axis_extras.insert(key.clone(), value.clone());
            } else {
                self.omitted.borrow_mut().push(key.clone());
            }
        }
        if !axis_extras.is_empty() {
            if let Some(selection) = self.unread(&Value::Object(axis_extras)) {
                axis_construction
                    .inputs
                    .push(ConstructionInput::coincident(selection));
            }
        }
        Some(PatternLayout::Circular(CircularLayout::new(
            axis_construction,
            PatternRun::new(
                Spacing::Span {
                    count: Some(count),
                    span: Some(span),
                },
                Some(sides),
            ),
        )))
    }

    fn chain(&self, sketch: u64, curves: &Value) -> Option<Selection<Ordered>> {
        let entities = &self.sketches.get(&sketch)?.entities;
        let mut chain = Vec::new();
        for curve in curves.as_array()? {
            let curve = curve.as_str()?;
            if !entities.contains(curve) {
                return None;
            }
            chain.push(PickTarget::SketchEntity(make::entity_id(&format!(
                "{sketch}:{curve}"
            ))));
        }
        (!chain.is_empty()).then_some(())?;
        make::named(chain)
    }

    fn path_curves(&self, record: &Value) -> Option<Selection<Ordered>> {
        self.chain(record.get("path_sketch")?.as_u64()?, record.get("path")?)
    }

    fn path(&self, pattern: &Value) -> Option<PatternLayout> {
        if ["flip", "orient"]
            .iter()
            .any(|field| pattern.get(*field).and_then(Value::as_bool) == Some(true))
        {
            return None;
        }
        let count_expr = pattern.get(pattern_keys::COUNT)?;
        let spacing_expr = pattern.get("spacing")?;
        length(self.scope, Some(spacing_expr))?;
        let distance = bind::signed_length(self.scope, spacing_expr)?;
        let count = Some(bind::count_dimension(
            self.scope,
            count_expr,
            self.integers,
        )?);
        let spans = pattern.get("extent").and_then(Value::as_bool) == Some(true);
        let spacing = spaced(spans, count, Some(distance));
        Some(PatternLayout::Path {
            path: self.path_curves(pattern)?,
            run: PatternRun::new(spacing, Some(RunSides::One)),
            orientation: None,
        })
    }

    fn mirror(&self, record: &Value) -> Option<FeatureOperation> {
        if record.get("combine").and_then(Value::as_bool) == Some(true) {
            return None;
        }
        let reference = record.get("plane")?;
        let plane = match self.datum_plane(reference) {
            Some(plane) => plane,
            None => make::plane(&sketch::plane(reference, self.scope, self.planes, 0)?)?,
        };
        self.patterned(record, PatternLayout::Mirror(MirrorLayout::new(plane)))
    }

    pub(super) fn decode_profile(&self, record: &Value, sketch: u64) -> Option<Selection<Ordered>> {
        let selection = super::decode_profile(record, sketch, self.sketch_entities)?;
        self.note_native_picks(&selection);
        Some(selection)
    }

    fn section(&self, record: &Value) -> Option<Selection<Ordered>> {
        let sketch = record.get("sketch")?.as_u64()?;
        self.sketches.contains_key(&sketch).then_some(())?;
        self.decode_profile(record, sketch)
    }

    fn sweep(&self, record: &Value) -> Option<FeatureOperation> {
        let unsupported = ["guide", "taper", "thin"]
            .iter()
            .any(|field| record.get(*field).is_some_and(|value| !value.is_null()))
            || record
                .get("rails")
                .is_some_and(|rails| rails.as_array().is_none_or(|rails| !rails.is_empty()));
        if unsupported {
            return None;
        }
        let orientation = match record.get("orientation") {
            None | Some(Value::Null) => None,
            Some(Value::String(name)) => match name.as_str() {
                "perpendicular" => Some(SweepOrientation::FollowPath),
                "parallel" => Some(SweepOrientation::Fixed),
                _ => return None,
            },
            Some(_) => return None,
        };
        let present = |field: &str| record.get(field).filter(|value| !value.is_null());
        let twist = match present("twist") {
            Some(angle) => Some(Twist::Angle(bind::signed_angle(self.scope, angle)?)),
            None => None,
        };
        let scaling = match present("scale") {
            Some(factor) => {
                let end = self
                    .scope
                    .eval_json(factor, Kind::Unitless)
                    .filter(|factor| *factor > 0.0)?;
                let end = Dimension::Literal(FiniteReal::new(end)?);
                Some(ScalingLaw::Law(Law::Linear {
                    start: Some(Dimension::Literal(FiniteReal::new(1.0)?)),
                    end: Some(bind::signed_link(self.scope, factor, Kind::Unitless).unwrap_or(end)),
                }))
            }
            None => None,
        };
        Some(FeatureOperation::Sweep(Box::new(Sweep::new(
            SweepSection::Profile(self.section(record)?),
            self.path_curves(record)?,
            SweepControls {
                orientation,
                twist,
                scaling,
                ..SweepControls::new()
            },
            SpineLimits::new(),
            make::output(record, self.bodies),
        ))))
    }

    /// A coil of a generated section. Its turn is right-handed about its
    /// axis, clockwise when seen along the axis, unless `clockwise` turns
    /// it the other way; its start lies toward +x, turned by `start_angle`.
    fn coil(&self, record: &Value) -> Option<FeatureOperation> {
        if record.get("sketch").is_some_and(|sketch| !sketch.is_null()) {
            return None;
        }
        let axis = make::unit3(sketch::numbers3(record.get("axis")).unwrap_or([0.0, 0.0, 1.0]))?;
        let base = sketch::point(record.get("base"), self.scope)?;
        let size = self.positive(record.get("section_size"))?;
        let diameter = self.positive(record.get("diameter"))?;
        let pitch = self.positive(record.get("pitch"))?;
        let turns_expr = record.get("turns")?;
        let turns = PositiveReal::new(self.scope.eval_json(turns_expr, Kind::Unitless)?)?;
        let start = match record.get("start_angle") {
            None | Some(Value::Null) => None,
            Some(angle) => Some(bind::signed_angle(self.scope, angle)?),
        };
        let shape = match record.get("section").and_then(Value::as_str) {
            None | Some("circular") => SectionShape::Circle {
                diameter: Some(size),
                inner_diameter: None,
            },
            Some("square") => SectionShape::Square { size: Some(size) },
            Some(_) => return None,
        };
        let placement = match record.get("position").and_then(Value::as_i64).unwrap_or(0) {
            0 => SectionPlacement::Center,
            position if position < 0 => SectionPlacement::Inside,
            _ => SectionPlacement::Outside,
        };
        let hand = if record.get("clockwise").and_then(Value::as_bool) == Some(true) {
            Hand::Left
        } else {
            Hand::Right
        };
        let output = make::output(record, self.bodies);
        let placed = make::frame(FrameValue::from_axes(
            make::point3(base)?,
            axis,
            cadmpeg_ir::scalar::reference::ReferenceRule::SOLIDCRAFT_COIL.direction(axis),
        )?);
        Some(FeatureOperation::HelicalSweep(Box::new(HelicalSweep::new(
            HelicalSection::Generated {
                shape,
                placement: Some(placement),
            },
            Helix {
                start: Some(HelixStart::Radius {
                    radius: Some(RadialDimension::Diameter(diameter)),
                    angle: start,
                }),
                hand: Some(Dimension::Literal(hand)),
                ..Helix::new(
                    placed,
                    HelixShape::Helix {
                        law: Some(HelixLaw::PitchTurns {
                            pitch: Some(pitch),
                            turns: Some(
                                bind::signed_link(self.scope, turns_expr, Kind::Unitless)
                                    .unwrap_or(Dimension::Literal(turns)),
                            ),
                        }),
                        taper: None,
                    },
                )
            },
            output,
        ))))
    }

    fn loft(&self, record: &Value) -> Option<FeatureOperation> {
        let unsupported = ["guides", "centerline", "start", "end"]
            .iter()
            .any(|field| {
                record
                    .get(*field)
                    .is_some_and(|value| !value.is_null() && value != &json!([]))
            });
        let scale_fit = record
            .get("rail_fit")
            .is_none_or(|fit| fit.is_null() || fit.as_str() == Some("scale"));
        if unsupported || !scale_fit {
            return None;
        }
        let items = record.get("sections")?.as_array()?;
        (items.len() >= 2).then_some(())?;
        let mut has_readable = false;
        let sections: Vec<Section> = items
            .iter()
            .map(|section| {
                let selection = match self.section(section) {
                    Some(selection) => {
                        has_readable = true;
                        selection
                    }
                    None => self.unread(section).unwrap_or_else(|| {
                        Selection::new(cadmpeg_ir::design::selection::Anchor::Input, Picks::Unread)
                    }),
                };
                Section::of(selection)
            })
            .collect();
        has_readable.then_some(())?;
        let guides = match record.get("rails") {
            None | Some(Value::Null) => Vec::new(),
            Some(rails) => rails
                .as_array()?
                .iter()
                .map(|rail| {
                    Some(Guide::new(
                        self.chain(rail.get("sketch")?.as_u64()?, rail.get("curves")?)?,
                    ))
                })
                .collect::<Option<Vec<_>>>()?,
        };
        let flag = |field: &str| {
            Some(Dimension::Literal(
                record.get(field).and_then(Value::as_bool) == Some(true),
            ))
        };
        Some(FeatureOperation::Loft(Box::new(Loft {
            sections,
            guides,
            ..Loft::new(
                LoftShape {
                    ruled: flag("ruled"),
                    closed: flag("closed"),
                    ..LoftShape::new()
                },
                make::output(record, self.bodies),
            )
        })))
    }
}

/// The spacing of a run whose `distance` is its whole extent where it `spans`,
/// and the step between two instances where it does not.
fn spaced(
    spans: bool,
    count: Option<Dimension<u32>>,
    distance: Option<Dimension<Length>>,
) -> Spacing<Length> {
    if spans {
        Spacing::Span {
            count,
            span: distance,
        }
    } else {
        Spacing::Pitch {
            count,
            pitch: distance,
        }
    }
}

fn origin_input(name: &str) -> Option<ConstructionInput> {
    let entity = match name.to_ascii_uppercase().as_str() {
        "XY" => PrincipalEntity::XyPlane,
        "XZ" => PrincipalEntity::XzPlane,
        "YZ" => PrincipalEntity::YzPlane,
        _ => return None,
    };
    Some(ConstructionInput::coincident(make::named(vec![
        PickTarget::Principal {
            entity,
            container: None,
        },
    ])?))
}

/// The input of a plane that is an origin plane, or that lies at a distance
/// from one.
pub(super) fn origin_plane_input(reference: &Value, scope: &Scope) -> Option<ConstructionInput> {
    match reference.get("type")?.as_str()? {
        "origin" => origin_input(reference.get("name")?.as_str()?),
        "offset" => {
            let base = reference.get("base")?;
            (base.get("type")?.as_str()? == "origin").then_some(())?;
            let mut input = origin_input(base.get("name")?.as_str()?)?;
            let length = bind::signed_length(scope, reference.get("distance")?)?;
            input.role = Some(InputRole {
                subject: Subject::Whole,
                relation: Relation::Offset,
            });
            input.value = Some(ScalarDimension::Length(length));
            Some(input)
        }
        _ => None,
    }
}

fn open_coincident(input: &ConstructionInput) -> bool {
    input.reversed != Some(true)
        && input.role.as_ref().is_some_and(|role| {
            role.subject == Subject::Whole && role.relation == Relation::Coincident
        })
}

pub(super) fn loop_nesting(record: &Value) -> Option<LoopNesting> {
    (record.get("profiles")?.get("type")?.as_str()? == "all").then_some(LoopNesting::EveryLevel)
}

pub(super) fn profile(record: &Value, sketch: u64) -> Option<Selection<Ordered>> {
    let id = make::sketch_id(&sketch.to_string());
    let chosen = record.get("profiles").filter(|profiles| {
        !matches!(
            profiles.get("type").and_then(Value::as_str),
            None | Some("all")
        )
    });
    let Some(chosen) = chosen else {
        return make::named(vec![PickTarget::Sketch(id)]);
    };
    let mut pick = Picked::new(PickTarget::Native {
        within: Some(NativeOwner::Sketch(id)),
    });
    pick.native = make::native_name(&chosen.to_string());
    make::selection(vec![pick])
}
