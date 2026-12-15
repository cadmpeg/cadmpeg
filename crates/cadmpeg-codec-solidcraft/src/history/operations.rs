// SPDX-License-Identifier: Apache-2.0
//! The operations past sketches, extrudes, revolves, and primitives.
//!
//! A fillet, chamfer, shell, move, remove, combine, scale, pattern, mirror,
//! sweep, loft, coil, hole, split, draft, thread, face offset, and face
//! deletion carry their operation semantics. A construction plane is a datum
//! plane. A pick is a model point that snaps to the nearest edge or face. A
//! split face whose name parses is that face; every other edge or face operand
//! keeps its picks and their persistent names as its native selection, and a
//! body operand keeps the body names.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

use cadmpeg_core::json;
use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionInput, InputRole, Relation, ScalarDimension, Subject,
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
    BlendControls, Bore, Chamfer, ChamferSet, ChamferSize, Draft, DraftAngle, DraftSet, Fillet,
    FilletSection, FilletSet, FilletSize, Hole, HoleBottom, HoleHead, HolePositions, HoleShape,
    Offset, OffsetResult, OffsetSet, ShellFeature, StandardSize, Thread, ThreadSpec,
};
use cadmpeg_ir::design::ops::shared::{
    CircularLayout, Law, Limit, LinearLayout, LinearRun, Locus, MirrorLayout, PatternLayout,
    PatternRun, RadialDimension, RunSides, Spacing, ToolDisposition,
};
use cadmpeg_ir::design::ops::swept::{
    Guide, HelicalSection, HelicalSweep, Helix, HelixLaw, HelixShape, HelixStart, Loft, LoftShape,
    ScalingLaw, Section, SectionForm, SectionPlacement, SectionShape, SpineLimits, Sweep,
    SweepControls, SweepOrientation, SweepSection, Twist,
};
use cadmpeg_ir::design::options::{
    Hand, LoopNesting, NativeOptions, SymmetricMeasure, Targets, Thickness, WallSide,
};
use cadmpeg_ir::design::selection::{
    Anchor, NativeOwner, Ordered, PickTarget, PrincipalEntity, Selection, Unordered,
};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::scalar::{FiniteReal, InteriorAngle, NonZeroReal, PositiveReal, SlopeAngle};
use serde_json::Value;

use super::expr::{Kind, Scope};
use super::make;
use super::names;
use super::sketch::{self, Frame, V3};
use super::SketchUse;

/// How far from a full turn a circular pattern's total angle may round
/// and still spread its copies evenly around.
const FULL_TURN_ROUNDING: f64 = 1.0e-9;
/// How far a draft pull direction may stray from the neutral plane normal
/// and still count as its pull frame.
const DRAFT_PULL_PARALLEL: f64 = 1.0e-9;
/// How small the squared sine between a coil axis and +x may be before the
/// axis counts as along x, whose start direction is then perpendicular.
const COIL_AXIS_ALONG_X: f64 = 1.0e-12;

/// The model state an operation reads.
pub(super) struct Inputs<'i> {
    /// The parameter scope.
    pub(super) scope: &'i Scope,
    /// The frames of the construction planes, by feature id.
    pub(super) planes: &'i BTreeMap<u64, Frame>,
    /// The resolved sketches, by feature id.
    pub(super) sketches: &'i BTreeMap<u64, SketchUse>,
    /// Face-name flags of the extrudes decoded so far, with timeline order.
    pub(super) faces: super::names::FaceCatalog<'i>,
    /// Count parameters stored as integers.
    pub(super) integers: &'i BTreeSet<String>,
    /// Replay class of each feature decoded so far.
    pub(super) replays: &'i BTreeMap<u64, crate::seed_replay::SeedReplay>,
    /// The feature that creates each body name.
    pub(super) bodies: &'i BTreeMap<String, u64>,
}

/// The selection of picked edges or faces: the picks and their persistent
/// names, kept as the source's own text.
fn picked<O: cadmpeg_ir::design::selection::MemberOrder>(
    record: &Value,
    picks: &str,
    names: &str,
) -> Option<Selection<O>> {
    let points = record.get(picks)?;
    if points.as_array().is_none_or(Vec::is_empty) {
        return None;
    }
    let source = json!({"picks": points, "names": record.get(names).unwrap_or(&Value::Null)});
    make::unread(source.to_string())
}

/// The selection of named bodies.
fn bodies<O: cadmpeg_ir::design::selection::MemberOrder>(names: &Value) -> Option<Selection<O>> {
    let names = match names {
        Value::String(name) => vec![Value::String(name.clone())],
        Value::Array(names) if !names.is_empty() => names.clone(),
        _ => return None,
    };
    make::unread(Value::Array(names).to_string())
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

fn count(scope: &Scope, value: Option<&Value>) -> Option<u32> {
    let count = scope.eval_json(value?, Kind::Unitless)?.round();
    if !(1.0..=f64::from(u32::MAX)).contains(&count) {
        return None;
    }
    format!("{count:.0}").parse().ok()
}

fn no_controls() -> BlendControls {
    BlendControls {
        corner_style: None,
        corners: Vec::new(),
        limits: Vec::new(),
        keep: None,
        transitions: Vec::new(),
        overflow: None,
        keep_features: None,
        round_corners: None,
    }
}

impl Inputs<'_> {
    /// The operation of a feature record of `kind`; `None` for a kind
    /// without neutral semantics or inputs that do not resolve.
    pub(super) fn operation(&self, kind: &str, record: &Value) -> Option<FeatureOperation> {
        match kind {
            "fillet" => self.fillet(record),
            "chamfer" => self.chamfer(record),
            "shell" => self.shell(record),
            "move" => self.motion(record),
            "remove" => Some(FeatureOperation::DeleteBodies(Box::new(DeleteBodies {
                bodies: bodies(record.get("bodies")?)?,
                retain: Some(Retention::DeleteSelected),
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            }))),
            "combine" => Some(FeatureOperation::Combine(Box::new(Combine {
                target: Some(bodies(record.get("target")?)?),
                tools: bodies(record.get("tools")?)?,
                op: Some(make::boolean_op(record)?),
                tools_after: Some(
                    if record.get("keep_tools").and_then(Value::as_bool) == Some(true) {
                        ToolDisposition::Kept
                    } else {
                        ToolDisposition::Consumed
                    },
                ),
                new_component: None,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            }))),
            "scale" => self.scale(record),
            "pattern" => self.pattern(record),
            "mirror" => self.mirror(record),
            "sweep" => self.sweep(record),
            "coil" => self.coil(record),
            "hole" => self.hole(record),
            "split_body" => self.split(bodies(record.get("body")?)?, record),
            "split_face" => self.split(
                record
                    .get("face_names")
                    .and_then(|names| names::face_picks(names, record.get("faces")?, self.faces))
                    .or_else(|| picked(record, "faces", "face_names"))?,
                record,
            ),
            "delete_face" => Some(FeatureOperation::DeleteFaces(Box::new(DeleteFaces {
                faces: picked(record, "faces", "face_names")?,
                heal: Some(
                    if record.get("heal").and_then(Value::as_bool) == Some(false) {
                        Heal::Open
                    } else {
                        Heal::Extend
                    },
                ),
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            }))),
            "offset_face" => self.offset_face(record),
            "loft" => self.loft(record),
            "draft" => self.draft(record),
            "thread" => Self::thread(record),
            "construction_plane" => Some(FeatureOperation::Datum(Box::new(Datum {
                element: DatumElement::Plane(self.built_plane(record.get("plane")?)?),
                link: None,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            }))),
            _ => None,
        }
    }

    fn offset_face(&self, record: &Value) -> Option<FeatureOperation> {
        let distance = self
            .scope
            .eval_json(record.get("distance")?, Kind::Length)?;
        Some(FeatureOperation::Offset(Box::new(Offset {
            sets: vec![OffsetSet {
                faces: picked(record, "faces", "face_names")?,
                distance: Some(make::length(distance)?),
            }],
            result: OffsetResult::Move {},
            join: None,
            face_meeting: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })))
    }

    /// A simple, drilled or counterbored hole at a fixed position and
    /// direction. Points, thread, countersink, and reference fields stay native.
    fn hole(&self, record: &Value) -> Option<FeatureOperation> {
        let position = sketch::point(record.get("position"), self.scope)?;
        let direction = sketch::direction(record.get("direction"))?;
        let diameter = make::positive(length(self.scope, record.get("diameter"))?)?;
        let treatment = record.get("hole")?;
        let (head, bottom) = match treatment.get("type")?.as_str()? {
            "simple" => (None, None),
            "drilled" => {
                let tip = self
                    .scope
                    .eval_json(treatment.get("tip_angle")?, Kind::Angle)?;
                (
                    None,
                    Some(HoleBottom::DrillPoint {
                        angle: Some(Dimension::Literal(InteriorAngle::new(tip)?)),
                        depth_to: None,
                    }),
                )
            }
            "counterbore" => (
                Some(HoleHead::Counterbore {
                    diameter: Some(make::positive(length(
                        self.scope,
                        treatment.get("cb_diameter"),
                    )?)?),
                    depth: Some(make::positive(length(
                        self.scope,
                        treatment.get("cb_depth"),
                    )?)?),
                }),
                None,
            ),
            _ => return None,
        };
        let extent = match record.get("depth") {
            None | Some(Value::Null) => Limit::ThroughAll,
            depth => Limit::Amount(make::length(length(self.scope, depth)?)?),
        };
        Some(FeatureOperation::Hole(Box::new(Hole {
            positions: HolePositions::Placed(vec![make::point(position)?]),
            start: None,
            direction: Some(make::direction(direction)?),
            shape: HoleShape::Bore(Bore {
                diameter: Some(diameter),
                head,
                taper: None,
                bottom,
                near_chamfer: None,
                neck_chamfer: None,
                far_chamfer: None,
            }),
            extent: Some(extent),
            standard: None,
            thread: None,
            targets: Some(Targets::unread(Anchor::Input)),
            series: Vec::new(),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })))
    }

    /// The resolved plane of `reference`, with one live input when the writer
    /// would emit that reference unchanged.
    fn built_plane(&self, reference: &Value) -> Option<Construction<kinds::Plane>> {
        let frame = sketch::plane(reference, self.scope, self.planes, 0)?;
        let mut plane = make::plane(&frame)?;
        if let Some(input) = self.plane_input(reference) {
            plane.inputs = vec![input];
        }
        Some(plane)
    }

    /// The plane a split or mirror can name. A resolved-only frame has no
    /// input, so the split stays native and the mirror keeps the frame.
    fn datum_plane(&self, reference: &Value) -> Option<Construction<kinds::Plane>> {
        let plane = self.built_plane(reference)?;
        (!plane.inputs.is_empty()).then_some(plane)
    }

    /// One input the plane writer reproduces: an XY, XZ, or YZ origin or a
    /// datum, that plane flipped, or an offset of either. A flip about Y
    /// reverses X, and the written flip reverses Y, so it stays resolved.
    /// A named view and a deeper plane stay resolved for the same reason.
    fn plane_input(&self, reference: &Value) -> Option<ConstructionInput> {
        match reference.get("type")?.as_str()? {
            "origin" => origin_input(reference.get("name")?.as_str()?),
            "construction" => {
                let feature = reference.get("feature")?.as_u64()?;
                self.planes.contains_key(&feature).then_some(())?;
                Some(make::coincident(make::named(vec![PickTarget::Datum {
                    feature: make::feature_id(&feature.to_string()),
                    part: None,
                }])?))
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
                let length = super::bind::signed_length(self.scope, distance)
                    .or_else(|| make::length(self.scope.eval_json(distance, Kind::Length)?))?;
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

    /// A split by a construction plane. A tool given by faces or a point has
    /// no neutral form here and stays native.
    fn split(&self, targets: Selection<Unordered>, record: &Value) -> Option<FeatureOperation> {
        let tool = self.datum_plane(record.get("plane")?)?;
        Some(FeatureOperation::Split(Box::new(Split {
            mode: SplitMode::ByTools {
                targets: Some(targets),
                tools: SplitTool::Plane(Box::new(tool)),
                method: Some(SplitMethod::Intersect),
                kept: Some(Kept::All { form: None }),
            },
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })))
    }

    /// A taper of faces about an XY, XZ or YZ origin plane. A neutral plane
    /// object has no neutral form here and stays native, as does a draft
    /// whose angle does not evaluate.
    fn draft(&self, record: &Value) -> Option<FeatureOperation> {
        let faces = picked(record, "faces", "face_names")?;
        let name = record.get("neutral")?.as_str()?.to_ascii_uppercase();
        if !matches!(name.as_str(), "XY" | "XZ" | "YZ") {
            return None;
        }
        let frame = sketch::origin_plane(&name)?;
        let normal = unit(frame.normal())?;
        let pull = match record.get("pull") {
            None | Some(Value::Null) => None,
            pull => {
                let direction = unit(sketch::direction(pull)?)?;
                let offset = sketch::cross(normal, direction);
                // A pull off the plane normal has no neutral pull frame.
                if sketch::dot(offset, offset).sqrt() > DRAFT_PULL_PARALLEL {
                    return None;
                }
                Some(make::direction(direction)?)
            }
        };
        let angle = match record.get("angle") {
            None | Some(Value::Null) => None,
            Some(angle) => {
                let angle = self.scope.eval_json(angle, Kind::Angle)?;
                Some(DraftAngle::One(Dimension::Literal(SlopeAngle::new(angle)?)))
            }
        };
        Some(FeatureOperation::Draft(Box::new(Draft {
            sets: vec![DraftSet {
                faces: Some(faces),
                fixed: None,
                angle,
            }],
            pull,
            neutral: Some(make::plane(&frame)?),
            parting: None,
            steps: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })))
    }

    /// A cosmetic thread on a cylindrical face. The standard is metric only
    /// when the designation is an M size; the diameter, pitch, modeled
    /// state and extent are not in the record and stay unset.
    fn thread(record: &Value) -> Option<FeatureOperation> {
        let selection = json!({
            "face": [record.get("face")?],
            "face_names": record.get("face_names"),
        });
        let face = picked(&selection, "face", "face_names")?;
        let mut native_options = NativeOptions::new();
        let standard = match record.get("designation").and_then(Value::as_str) {
            Some(designation) if designation.starts_with('M') => Some(StandardSize {
                standard: make::text("metric")?,
                kind: None,
                size: make::text(designation).map(Dimension::Literal),
                class: None,
            }),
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
            face,
            start: None,
            spec: ThreadSpec {
                standard,
                major_diameter: None,
                minor_diameter: None,
                pitch_diameter: None,
                pitch: None,
                hand: None,
                length: None,
                modeled: None,
            },
            native_options,
            source_settings: NativeOptions::new(),
        })))
    }

    fn fillet(&self, record: &Value) -> Option<FeatureOperation> {
        let radius = make::positive(length(self.scope, record.get("radius"))?)?;
        let size = match record.get("style").and_then(|style| {
            style
                .as_str()
                .or_else(|| style.get("type").and_then(Value::as_str))
        }) {
            None | Some("constant") => FilletSize::Radius(radius),
            Some("chord") => FilletSize::Chord(radius),
            Some(_) => return None,
        };
        Some(FeatureOperation::Fillet(Box::new(Fillet {
            sets: vec![FilletSet::Edges {
                edges: picked::<Ordered>(record, "edges", "edge_names")?,
                section: FilletSection {
                    size: Some(size),
                    profile: None,
                    weight: None,
                },
                spine: None,
                hold: [None, None],
            }],
            controls: no_controls(),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })))
    }

    fn chamfer(&self, record: &Value) -> Option<FeatureOperation> {
        let distance = make::positive(length(self.scope, record.get("distance"))?)?;
        let second = record.get("distance2").filter(|value| !value.is_null());
        let angle = record.get("angle").filter(|value| !value.is_null());
        let size = match (second, angle) {
            (Some(second), _) => ChamferSize::Distances {
                first: Some(distance),
                second: Some(make::positive(length(self.scope, Some(second))?)?),
            },
            (None, Some(angle)) => ChamferSize::DistanceAngle {
                distance: Some(distance),
                angle: Some(Dimension::Literal(InteriorAngle::new(
                    self.scope.eval_json(angle, Kind::Angle)?,
                )?)),
            },
            (None, None) => ChamferSize::Distance(distance),
        };
        Some(FeatureOperation::Chamfer(Box::new(Chamfer {
            sets: vec![ChamferSet {
                edges: picked(record, "edges", "edge_names")?,
                size: Some(size),
                reference: None,
                flip: Some(Dimension::Literal(
                    record.get("flip").and_then(Value::as_bool) == Some(true),
                )),
                measure: None,
            }],
            controls: no_controls(),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })))
    }

    fn shell(&self, record: &Value) -> Option<FeatureOperation> {
        let side = match record.get("direction").and_then(Value::as_str) {
            None | Some("" | "inside") => Some(WallSide::Inside),
            Some("outside") => Some(WallSide::Outside),
            Some(_) => None,
        };
        let removed = match picked(record, "faces", "face_names") {
            Some(removed) => removed,
            None => make::selection(Vec::new())?,
        };
        Some(FeatureOperation::Shell(Box::new(ShellFeature {
            bodies: record.get("body").and_then(bodies),
            removed,
            thickness: Some(Thickness::OneSide {
                value: Some(make::positive(length(
                    self.scope,
                    record.get("thickness"),
                )?)?),
                side,
            }),
            faces: Vec::new(),
            join: None,
            face_meeting: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })))
    }

    fn motion(&self, record: &Value) -> Option<FeatureOperation> {
        let translation = record.get("translate")?.as_array()?;
        let [x, y, z] = translation.as_slice() else {
            return None;
        };
        let along = |value: &Value| {
            self.scope
                .eval_json(value, Kind::Length)
                .and_then(make::length)
        };
        let mut steps = Vec::new();
        if let Some(angle) = record.get("angle").filter(|value| !value.is_null()) {
            let angle = self.scope.eval_json(angle, Kind::Angle)?;
            if record
                .get("rotate_about")
                .is_some_and(|about| !about.is_null())
            {
                return None;
            }
            let direction = sketch::direction(record.get("rotate_axis"))?;
            let origin = match record.get("origin") {
                None | Some(Value::Null) => [0.0; 3],
                origin => sketch::point(origin, self.scope)?,
            };
            steps.push(TransformStep::Rotate {
                axis: make::axis(origin, direction)?,
                angle: Some(make::angle(angle)?),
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
                bodies: bodies(record.get("bodies")?)?,
                transformation: Transformation {
                    steps,
                    resolved: None,
                },
                mode: Some(mode),
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            },
        )))
    }

    fn scale(&self, record: &Value) -> Option<FeatureOperation> {
        let factor = |value: &Value| {
            self.scope
                .eval_json(value, Kind::Unitless)
                .and_then(NonZeroReal::new)
                .map(Dimension::Literal)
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
        let origin = sketch::direction(record.get("origin")).unwrap_or([0.0; 3]);
        Some(FeatureOperation::TransformBodies(Box::new(
            TransformBodies {
                bodies: bodies(record.get("bodies")?)?,
                transformation: Transformation {
                    steps: vec![TransformStep::Scale {
                        center: Some(Locus::Point(Box::new(make::point(origin)?))),
                        factors: Some(factors),
                    }],
                    resolved: None,
                },
                mode: Some(TransformMode::Move),
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            },
        )))
    }

    /// The seeds of a pattern or mirror: its features, or its bodies.
    fn seeds(&self, record: &Value) -> Option<PatternSeeds> {
        if let Some(names) = record
            .get("bodies")
            .filter(|names| names.as_array().is_some_and(|names| !names.is_empty()))
        {
            return Some(PatternSeeds::Bodies {
                bodies: bodies(names)?,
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
        Some(FeatureOperation::Pattern(Box::new(Pattern {
            seeds: self.seeds(record)?,
            layout,
            instances: PatternInstances::Implicit(Vec::new()),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })))
    }

    fn pattern(&self, record: &Value) -> Option<FeatureOperation> {
        let kind = record.get("pattern")?;
        let layout = match kind.get("type")?.as_str()? {
            "rectangular" => self.rectangular(kind)?,
            "circular" => self.circular(kind)?,
            "path" => self.path(kind)?,
            _ => return None,
        };
        self.patterned(record, layout)
    }

    /// One direction of a rectangular pattern: its direction, count,
    /// spacing, and whether it spreads to both sides.
    fn run(
        &self,
        pattern: &Value,
        suffix: &str,
        alignment: &str,
        reversed: &str,
    ) -> Option<LinearRun> {
        let mut direction = unit(sketch::direction(pattern.get(format!("dir{suffix}")))?)?;
        let count_expr = pattern.get(format!("count{suffix}"))?;
        let spacing_expr = pattern.get(format!("spacing{suffix}"))?;
        let spacing = self.scope.eval_json(spacing_expr, Kind::Length)?;
        let alignment = pattern
            .get(alignment)
            .and_then(Value::as_str)
            .unwrap_or("right");
        let flip =
            (alignment == "left") != (pattern.get(reversed).and_then(Value::as_bool) == Some(true));
        let signed = if flip { -spacing } else { spacing };
        if signed < 0.0 {
            direction = direction.map(|component| -component);
        }
        // A negative spacing is carried by the direction. Binding the name
        // would keep that flip and also emit the negative expression.
        let pitch = if spacing >= 0.0 {
            super::bind::length_link(self.scope, spacing_expr, spacing)
                .or_else(|| make::length(spacing))?
        } else {
            make::length(signed.abs())?
        };
        Some(LinearRun {
            direction: make::direction(direction)?,
            run: PatternRun {
                spacing: Spacing::Pitch {
                    count: Some(super::bind::count_dimension(
                        self.scope,
                        count_expr,
                        self.integers,
                    )?),
                    pitch: Some(pitch),
                },
                sides: Some(if alignment == "center" {
                    RunSides::Symmetric {
                        count: Some(SymmetricMeasure::PerSide),
                        extent: None,
                    }
                } else {
                    RunSides::One
                }),
                seed: None,
                increments: Vec::new(),
            },
        })
    }

    fn rectangular(&self, pattern: &Value) -> Option<PatternLayout> {
        let first = self.run(pattern, "1", "alignment", "reversed")?;
        let second = if pattern.get("dir2").is_some_and(|dir| !dir.is_null()) {
            Some(self.run(pattern, "2", "alignment2", "reversed2")?)
        } else {
            None
        };
        Some(PatternLayout::Linear(LinearLayout {
            first,
            second,
            seed_only: None,
        }))
    }

    /// A circular pattern about the stored axis. A pattern about a model
    /// face or edge (`axis_ref`) or a construction axis (`axis_feature`)
    /// keeps `origin` and `axis` as they were when it was made, and that frame
    /// is the axis here, as a face plane takes the frame it had when picked.
    /// The reference stays in the retained document.
    fn circular(&self, pattern: &Value) -> Option<PatternLayout> {
        let origin = sketch::point(pattern.get("origin"), self.scope)?;
        let mut axis = unit(sketch::direction(pattern.get("axis"))?)?;
        let count = count(self.scope, pattern.get("count"))?;
        let total = self.scope.eval_json(pattern.get("angle")?, Kind::Angle)?;
        let steps = f64::from(count) - 1.0;
        let full = (total.abs() - TAU).abs() < FULL_TURN_ROUNDING;
        let step = if full {
            total / f64::from(count)
        } else if steps > 0.0 {
            total / steps
        } else {
            0.0
        };
        let reversed = pattern.get("reversed").and_then(Value::as_bool) == Some(true);
        let (mut spacing, sides) = match pattern.get("alignment").and_then(Value::as_str) {
            None | Some("right" | "left") => {
                let left = pattern.get("alignment").and_then(Value::as_str) == Some("left");
                if (step < 0.0) != (left != reversed) {
                    axis = axis.map(|component| -component);
                }
                (
                    Spacing::Pitch {
                        count: Some(Dimension::Literal(count)),
                        pitch: Some(make::angle(step.abs())?),
                    },
                    RunSides::One,
                )
            }
            // The copies alternate about the seed, the first on the positive
            // side.
            Some("center") => {
                if (step < 0.0) != reversed {
                    axis = axis.map(|component| -component);
                }
                (
                    Spacing::Pitch {
                        count: Some(Dimension::Literal(count)),
                        pitch: Some(make::angle(step.abs())?),
                    },
                    RunSides::Symmetric {
                        count: Some(SymmetricMeasure::Total),
                        extent: None,
                    },
                )
            }
            Some(_) => return None,
        };
        // The writer emits a parameter from a span or a full-turn fit. A
        // pitch is only written when both the count and the angle are literals,
        // which is the form a literal pattern already has. A centered run is
        // not one-sided, so it keeps that pitch.
        if matches!(sides, RunSides::One) && total >= 0.0 {
            if let Some(count_dim) =
                super::bind::count_dimension(self.scope, pattern.get("count")?, self.integers)
            {
                let angle = super::bind::angle_link(self.scope, pattern.get("angle")?);
                if matches!(count_dim, Dimension::Parameter(_)) || angle.is_some() {
                    spacing = if angle.is_none() && full {
                        Spacing::Fit {
                            count: Some(count_dim),
                        }
                    } else {
                        Spacing::Span {
                            count: Some(count_dim),
                            span: Some(angle.or_else(|| make::angle(total))?),
                        }
                    };
                }
            }
        }
        Some(PatternLayout::Circular(CircularLayout {
            axis: make::axis(origin, axis)?,
            angular: PatternRun {
                spacing,
                sides: Some(sides),
                seed: None,
                increments: Vec::new(),
            },
            radial: None,
            orientation: None,
        }))
    }

    /// The chain of `curves` of the sketch `sketch`, as a path.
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

    /// The sketch curves of a path in the sketch `path_sketch`.
    fn path_curves(&self, record: &Value) -> Option<Selection<Ordered>> {
        self.chain(record.get("path_sketch")?.as_u64()?, record.get("path")?)
    }

    /// A pattern along a path that translates its copies. A copy that turns
    /// with the path, or a reversed path, has no neutral form.
    fn path(&self, pattern: &Value) -> Option<PatternLayout> {
        if ["flip", "orient"]
            .iter()
            .any(|field| pattern.get(*field).and_then(Value::as_bool) == Some(true))
        {
            return None;
        }
        let count_expr = pattern.get("count")?;
        let spacing_expr = pattern.get("spacing")?;
        let distance = length(self.scope, Some(spacing_expr))?;
        let distance = super::bind::length_link(self.scope, spacing_expr, distance)
            .or_else(|| make::length(distance))?;
        let count = Some(super::bind::count_dimension(
            self.scope,
            count_expr,
            self.integers,
        )?);
        let spacing = if pattern.get("extent").and_then(Value::as_bool) == Some(true) {
            Spacing::Span {
                count,
                span: Some(distance),
            }
        } else {
            Spacing::Pitch {
                count,
                pitch: Some(distance),
            }
        };
        Some(PatternLayout::Path {
            path: self.path_curves(pattern)?,
            run: PatternRun {
                spacing,
                sides: Some(RunSides::One),
                seed: None,
                increments: Vec::new(),
            },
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
        self.patterned(
            record,
            PatternLayout::Mirror(MirrorLayout {
                plane,
                stitch_tolerance: None,
            }),
        )
    }

    /// The profile section of the sketch that `record` names.
    fn section(&self, record: &Value) -> Option<Selection<Ordered>> {
        let sketch = record.get("sketch")?.as_u64()?;
        self.sketches.contains_key(&sketch).then_some(())?;
        profile(record, sketch)
    }

    /// A sweep with the orientation, twist, and end scale of the source.
    /// Guide rails, an orientation held by a direction, and a thin wall have
    /// no neutral form here and stay native.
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
            None | Some(Value::Null) => SweepOrientation::FollowPath,
            Some(Value::String(name)) => match name.as_str() {
                "perpendicular" => SweepOrientation::FollowPath,
                "parallel" => SweepOrientation::Fixed,
                _ => return None,
            },
            Some(_) => return None,
        };
        let present = |field: &str| record.get(field).filter(|value| !value.is_null());
        let twist = match present("twist") {
            Some(angle) => Some(Twist::Angle(make::angle(
                self.scope.eval_json(angle, Kind::Angle)?,
            )?)),
            None => None,
        };
        let scaling = match present("scale") {
            Some(factor) => {
                let factor = self
                    .scope
                    .eval_json(factor, Kind::Unitless)
                    .filter(|factor| *factor > 0.0)?;
                Some(ScalingLaw::Law(Law::Linear {
                    start: Some(Dimension::Literal(FiniteReal::new(1.0)?)),
                    end: Some(Dimension::Literal(FiniteReal::new(factor)?)),
                }))
            }
            None => None,
        };
        Some(FeatureOperation::Sweep(Box::new(Sweep {
            section: SweepSection::Profile(self.section(record)?),
            path: self.path_curves(record)?,
            controls: SweepControls {
                orientation: Some(orientation),
                twist,
                scaling,
            },
            guides: Vec::new(),
            extent: None,
            placement: None,
            limits: SpineLimits {
                start: None,
                end: None,
            },
            transition: None,
            output: make::output(record, self.bodies),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })))
    }

    /// A coil of a generated section. Its turn is right-handed about its
    /// axis, clockwise when seen along the axis, unless `clockwise` turns
    /// it the other way; its start lies toward +x, turned by `start_angle`.
    fn coil(&self, record: &Value) -> Option<FeatureOperation> {
        if record.get("sketch").is_some_and(|sketch| !sketch.is_null()) {
            return None;
        }
        let axis = unit(sketch::direction(record.get("axis")).unwrap_or([0.0, 0.0, 1.0]))?;
        let base = sketch::point(record.get("base"), self.scope)?;
        let size = make::positive(length(self.scope, record.get("section_size"))?)?;
        let diameter = make::positive(length(self.scope, record.get("diameter"))?)?;
        let pitch = length(self.scope, record.get("pitch"))?;
        let turns = self
            .scope
            .eval_json(record.get("turns")?, Kind::Unitless)
            .filter(|turns| *turns > 0.0)?;
        let start = match record.get("start_angle") {
            None | Some(Value::Null) => 0.0,
            Some(angle) => self.scope.eval_json(angle, Kind::Angle)?,
        };
        let along = sketch::dot([1.0, 0.0, 0.0], axis);
        let x0 = unit([1.0 - axis[0] * along, -axis[1] * along, -axis[2] * along])
            .filter(|_| {
                sketch::dot(
                    sketch::cross(axis, [1.0, 0.0, 0.0]),
                    sketch::cross(axis, [1.0, 0.0, 0.0]),
                ) > COIL_AXIS_ALONG_X
            })
            .or_else(|| unit(sketch::cross(axis, [0.0, 1.0, 0.0])))?;
        let turned = sketch::cross(axis, x0);
        let (sin, cos) = (start.portable_sin(), start.portable_cos());
        let radial = [
            x0[0] * cos + turned[0] * sin,
            x0[1] * cos + turned[1] * sin,
            x0[2] * cos + turned[2] * sin,
        ];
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
        // The helix starts on the frame's x axis.
        let placed = make::frame(make::frame_of(base, radial, axis)?);
        Some(FeatureOperation::HelicalSweep(Box::new(HelicalSweep {
            section: HelicalSection::Generated {
                shape,
                placement: Some(placement),
            },
            helix: Helix {
                placement: placed,
                start: Some(HelixStart::Radius {
                    radius: Some(RadialDimension::Diameter(diameter)),
                    angle: None,
                }),
                shape: HelixShape::Helix {
                    law: Some(HelixLaw::PitchTurns {
                        pitch: Some(make::positive(pitch)?),
                        turns: Some(Dimension::Literal(PositiveReal::new(turns)?)),
                    }),
                    taper: None,
                },
                hand: Some(Dimension::Literal(hand)),
            },
            output,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })))
    }

    fn loft(&self, record: &Value) -> Option<FeatureOperation> {
        let unsupported = ["guides", "centerline", "start", "end"]
            .iter()
            .any(|field| {
                record
                    .get(*field)
                    .is_some_and(|value| !value.is_null() && value != &json!([]))
            });
        // Rails reshape the sections evenly unless the source asks for the
        // fit across the rails, which has no neutral form.
        let scale_fit = record
            .get("rail_fit")
            .is_none_or(|fit| fit.is_null() || fit.as_str() == Some("scale"));
        if unsupported || !scale_fit {
            return None;
        }
        let sections = record
            .get("sections")?
            .as_array()?
            .iter()
            .map(|section| {
                Some(Section {
                    form: SectionForm::Profile(self.section(section)?),
                    flip: None,
                    seam: None,
                    condition: None,
                    trim_support: None,
                    spine_point: None,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        (sections.len() >= 2).then_some(())?;
        let guides = match record.get("rails") {
            None | Some(Value::Null) => Vec::new(),
            Some(rails) => rails
                .as_array()?
                .iter()
                .map(|rail| {
                    Some(Guide {
                        path: self.chain(rail.get("sketch")?.as_u64()?, rail.get("curves")?)?,
                        tangency: None,
                        influence: None,
                    })
                })
                .collect::<Option<Vec<_>>>()?,
        };
        let flag = |field: &str| {
            Some(Dimension::Literal(
                record.get(field).and_then(Value::as_bool) == Some(true),
            ))
        };
        Some(FeatureOperation::Loft(Box::new(Loft {
            start: None,
            sections,
            end: None,
            cross: Vec::new(),
            spine: None,
            guides,
            correspondence: None,
            shape: LoftShape {
                style: None,
                max_degree: None,
                rebuild: None,
                ruled: flag("ruled"),
                closed: flag("closed"),
                relimit: None,
                merge_tangent_faces: None,
                smoothing: None,
                section_law: None,
            },
            output: make::output(record, self.bodies),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })))
    }
}

fn origin_input(name: &str) -> Option<ConstructionInput> {
    let entity = match name.to_ascii_uppercase().as_str() {
        "XY" => PrincipalEntity::XyPlane,
        "XZ" => PrincipalEntity::XzPlane,
        "YZ" => PrincipalEntity::YzPlane,
        _ => return None,
    };
    Some(make::coincident(make::named(vec![
        PickTarget::Principal {
            entity,
            container: None,
        },
    ])?))
}

fn open_coincident(input: &ConstructionInput) -> bool {
    input.reversed != Some(true)
        && input.role.as_ref().is_some_and(|role| {
            role.subject == Subject::Whole && role.relation == Relation::Coincident
        })
}

/// `all` takes every face, including the inside of a nested loop.
pub(super) fn loop_nesting(record: &Value) -> Option<LoopNesting> {
    (record.get("profiles")?.get("type")?.as_str()? == "all").then_some(LoopNesting::EveryLevel)
}

/// The profile of an operation on the sketch of `sketch`: the whole sketch,
/// or the source's own choice of its regions.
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
    let mut pick = make::picked(PickTarget::Native {
        within: Some(NativeOwner::Sketch(id)),
    });
    pick.native = make::native_name(&chosen.to_string());
    make::selection(vec![pick])
}
