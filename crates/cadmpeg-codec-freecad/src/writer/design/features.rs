// SPDX-License-Identifier: Apache-2.0
//! Design features as `PartDesign` features of a body.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{kinds, Construction, InputReference, PlaneValue};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{BesideOperation, Feature, FeatureOperation, FuzzyTolerance};
use cadmpeg_ir::design::ids::{FeatureId, SketchEntityId, SketchId};
use cadmpeg_ir::design::names::{NameKind, TopoName};
use cadmpeg_ir::design::ops::body::{Pattern, PatternSeeds};
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::ops::dressup::{
    CenterSource, ChamferSize, DepthTo, FilletSet, FilletSize, Hole, HoleBottom, HoleHead,
    HolePositions, HoleShape,
};
use cadmpeg_ir::design::ops::shared::{Limit, PatternLayout, RunSides, Spacing, Span};
use cadmpeg_ir::design::ops::swept::{
    Extrude, ExtrudeDirection, ExtrudeOption, ExtrudeOrigin, Revolve,
};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, LoopNesting, NativeOption, NativeOptions, SolidOutput,
    SymmetricMeasure, Targets,
};
use cadmpeg_ir::design::parameter::ParameterOwner;
use cadmpeg_ir::design::selection::{OrderedSelection, PickTarget, Picks, PrincipalEntity};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::Vector3;

use super::parameters::Bound;
use super::sketches::{self, WrittenSketch};
use super::{frame_placement, picked_plane, principal_pick, Out};
use crate::loss::FreecadLossCode;

/// `Part::AttachEngineLine` map mode `ObjectZ`.
const OBJECT_Z: i64 = 18;
/// `PartDesign::Revolution` and `PartDesign::Groove` `Type` index `TwoAngles`.
const TWO_ANGLES: i64 = 4;
/// The cosine error of two directions that are parallel.
const PARALLEL: f64 = 1e-9;

const INDEPENDENT_LOOPS: &str =
    "a profile whose loops are regions of their own has no PartDesign form";

/// The settings that `operation` keeps under the names of its source.
fn settings(operation: &FeatureOperation) -> [&NativeOptions; 2] {
    static NONE: NativeOptions = NativeOptions::new();
    match operation {
        FeatureOperation::Extrude(extrude) => [&extrude.native_options, &extrude.source_settings],
        FeatureOperation::Revolve(revolve) => [&revolve.native_options, &revolve.source_settings],
        FeatureOperation::Hole(hole) => [&hole.native_options, &hole.source_settings],
        FeatureOperation::Fillet(fillet) => [&fillet.native_options, &fillet.source_settings],
        FeatureOperation::Chamfer(chamfer) => [&chamfer.native_options, &chamfer.source_settings],
        FeatureOperation::Pattern(pattern) => [&pattern.native_options, &pattern.source_settings],
        _ => [&NONE, &NONE],
    }
}

/// Whether a written object has the setting without stating it.
fn is_default(key: &str, option: &NativeOption) -> bool {
    matches!(
        (key, option),
        (
            "fcstd:InnerWireTaper" | "fcstd:FuseOrder",
            NativeOption::Integer(Dimension::Literal(0))
        )
    )
}

/// The `PartDesign::Hole` `BaseProfileType` bit of a center source.
fn profile_bit(source: CenterSource) -> i64 {
    match source {
        CenterSource::Points => 1,
        CenterSource::Circles => 2,
        CenterSource::Arcs => 4,
    }
}

/// The sketch of the positions of `hole`, the sources that its centers have,
/// and the entities at whose centers it stands.
fn hole_centers(
    ir: &CadIr,
    hole: &Hole,
) -> Result<(SketchId, BTreeSet<CenterSource>, BTreeSet<SketchEntityId>), &'static str> {
    const OTHER: &str = "the hole positions are not centers of one planar sketch";
    let HolePositions::Points { points, centers } = &hole.positions else {
        return Err("the hole positions are not sketch points");
    };
    let mut sketches = BTreeSet::new();
    let mut picks = BTreeMap::new();
    let mut is_whole = false;
    for picked in named(points) {
        match &picked.target {
            PickTarget::Sketch(id) => {
                sketches.insert(id);
                is_whole = true;
            }
            PickTarget::SketchEntity(id) => {
                let entity = (ir.design.sketch_entities.iter())
                    .find(|entity| entity.id == *id)
                    .ok_or(OTHER)?;
                let source = sketches::center_source(entity).ok_or(OTHER)?;
                sketches.insert(&entity.sketch);
                picks.insert(id.clone(), source);
            }
            _ => return Err(OTHER),
        }
    }
    let mut sketches = sketches.into_iter();
    let (Some(sketch), None) = (sketches.next(), sketches.next()) else {
        return Err(OTHER);
    };
    if is_whole {
        let sources = (centers.clone()).unwrap_or_else(|| BTreeSet::from([CenterSource::Points]));
        picks.extend(
            (ir.design.sketch_entities.iter())
                .filter(|entity| entity.sketch == *sketch && entity.roles.is_empty())
                .filter(|entity| !sketches::is_construction(entity))
                .filter_map(|entity| Some((entity.id.clone(), sketches::center_source(entity)?)))
                .filter(|(_, source)| sources.contains(source)),
        );
        if picks.is_empty() {
            return Err("its sketch has no center for the hole");
        }
        let sources = picks.values().copied().chain(sources).collect();
        return Ok((sketch.clone(), sources, picks.into_keys().collect()));
    }
    let sources = picks.values().copied().collect();
    Ok((sketch.clone(), sources, picks.into_keys().collect()))
}

/// Whether the operation adds or removes solid material.
pub(super) fn is_solid(operation: &FeatureOperation) -> bool {
    matches!(
        operation,
        FeatureOperation::Extrude(_) | FeatureOperation::Revolve(_) | FeatureOperation::Hole(_)
    )
}

/// Whether the writer lowers the operation and the parametric plan has no form
/// for it.
pub(super) fn exceeds_parametric(operation: &FeatureOperation) -> bool {
    match operation {
        FeatureOperation::Revolve(_)
        | FeatureOperation::Hole(_)
        | FeatureOperation::Pattern(_)
        | FeatureOperation::Chamfer(_) => true,
        FeatureOperation::Fillet(fillet) => !fillet.sets.is_empty(),
        _ => false,
    }
}

/// The history state while the writer walks the timeline.
#[derive(Default)]
pub(super) struct History {
    current: Option<usize>,
    sketches: BTreeMap<SketchId, (usize, WrittenSketch)>,
    /// Sketch features in timeline order, with the feature name.
    pending: Vec<(SketchId, String)>,
    solids: BTreeMap<FeatureId, String>,
    /// The body that holds each written solid feature.
    owners: BTreeMap<FeatureId, usize>,
    last_solid: Option<FeatureId>,
}

struct ExtrudeRequest<'a> {
    sketch_id: &'a SketchId,
    cut: bool,
    reversed: bool,
    side: i64,
    first: (i64, Option<Bound>),
    second: Option<(i64, Option<Bound>)>,
}

struct DressupRequest<'a> {
    type_name: &'a str,
    size_property: &'a str,
    size: &'a Dimension<cadmpeg_ir::scalar::PositiveLength>,
    native: Vec<String>,
    picks: usize,
}

fn label(feature: &Feature) -> String {
    feature
        .name
        .clone()
        .unwrap_or_else(|| feature.id.as_str().to_owned())
}

fn literal_bool(value: Option<&Dimension<bool>>) -> bool {
    matches!(value, Some(Dimension::Literal(true)))
}

fn named<O: cadmpeg_ir::design::selection::MemberOrder>(
    selection: &cadmpeg_ir::design::selection::Selection<O>,
) -> &[cadmpeg_ir::design::selection::Picked] {
    match &selection.picks {
        Picks::Named(members) => members.as_slice(),
        Picks::Rule {
            resolved: Some(members),
            ..
        } => members.as_slice(),
        _ => &[],
    }
}

fn profile_sketch(profile: &OrderedSelection) -> Option<&SketchId> {
    named(profile)
        .iter()
        .find_map(|picked| match &picked.target {
            PickTarget::Sketch(id)
            | PickTarget::SketchRegion { sketch: id, .. }
            | PickTarget::SketchLoopRegion { sketch: id, .. } => Some(id),
            _ => None,
        })
}

fn triple(vector: Vector3) -> [f64; 3] {
    [vector.x, vector.y, vector.z]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Two unit vectors that complete `direction` to a right-handed frame.
fn frame_of(direction: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let helper = if direction[2].abs() < 0.9 {
        [0.0, 0.0, 1.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let x = cross(helper, direction);
    let length = dot(x, x).sqrt();
    let x = [x[0] / length, x[1] / length, x[2] / length];
    (x, cross(direction, x))
}

impl History {
    fn body(
        &mut self,
        out: &mut Out<'_>,
        boolean: Option<&Boolean>,
        feature: &Feature,
    ) -> Result<Option<usize>, CodecError> {
        let start_new = match boolean {
            None | Some(Boolean::NewBody) => self
                .current
                .is_none_or(|body| out.bodies[body].tip.is_some()),
            Some(Boolean::Apply {
                op: BooleanOp::Join | BooleanOp::Cut,
                targets,
            }) => {
                if let Some(reason) = self.other_target(out, targets.as_ref(), feature) {
                    Self::omit(out, feature, reason);
                    return Ok(None);
                }
                self.current.is_none()
            }
            Some(Boolean::Apply { .. }) => {
                out.loss(
                    FreecadLossCode::WriterFeatureNotTransferred,
                    format!("FCStd export omits feature {}: the boolean operation has no PartDesign feature", feature.id),
                );
                return Ok(None);
            }
        };
        if start_new {
            self.current = Some(out.new_body(&label(feature))?);
        }
        Ok(self.current)
    }

    /// Why the feature cannot act on the current body, or `None`. A
    /// `PartDesign` feature acts on the body that holds it.
    fn other_target(
        &self,
        out: &mut Out<'_>,
        targets: Option<&Targets>,
        feature: &Feature,
    ) -> Option<&'static str> {
        const OTHER: &str = "it acts on a body other than the one the history builds";
        let current = self.current?;
        let selection = match targets? {
            Targets::All => return (out.bodies.len() > 1).then_some(OTHER),
            Targets::Selected(selection) => selection,
        };
        let owners = named(selection)
            .iter()
            .map(|picked| match &picked.target {
                PickTarget::Feature(id)
                | PickTarget::FeatureResult(id)
                | PickTarget::Entity(TopoName::Generated {
                    kind: NameKind::Body,
                    feature: id,
                    ..
                }) => self.owners.get(id).copied(),
                _ => None,
            })
            .collect::<Vec<_>>();
        if owners.iter().flatten().any(|owner| *owner != current) {
            return Some(OTHER);
        }
        if owners.is_empty() || owners.contains(&None) {
            out.loss(
                FreecadLossCode::WriterDesignReadingAssumed,
                format!(
                    "FCStd export applies {} to {}, because its target bodies are not read",
                    feature.id, out.bodies[current].name
                ),
            );
        }
        None
    }

    /// The written sketch `id` in `body`, writing it on first use.
    fn sketch(
        &mut self,
        out: &mut Out<'_>,
        id: &SketchId,
        body: usize,
        positions: &BTreeSet<SketchEntityId>,
    ) -> Result<Option<&WrittenSketch>, CodecError> {
        if !self.sketches.contains_key(id) {
            let Some(sketch) = out
                .ir
                .design
                .sketches
                .iter()
                .find(|sketch| sketch.id == *id)
            else {
                return Ok(None);
            };
            let name = self
                .pending
                .iter()
                .find(|(pending, _)| pending == id)
                .map(|(_, name)| name.clone())
                .or_else(|| sketch.name.clone())
                .unwrap_or_else(|| "Sketch".to_owned());
            let Some(written) = sketches::write(out, sketch, body, &name, positions)? else {
                return Ok(None);
            };
            self.sketches.insert(id.clone(), (body, written));
        }
        let (owner, written) = &self.sketches[id];
        Ok((*owner == body).then_some(written))
    }

    /// Add a solid feature to `body` on the current tip.
    fn solid(
        &mut self,
        out: &mut Out<'_>,
        body: usize,
        feature: &Feature,
        type_name: &str,
    ) -> Result<String, CodecError> {
        let name = out.object(&label(feature), type_name, &label(feature))?;
        if let Some(tip) = out.bodies[body].tip.clone() {
            out.link(&name, "BaseFeature", &tip)?;
        }
        out.bodies[body].group.push(name.clone());
        out.bodies[body].tip = Some(name.clone());
        out.held.insert(feature.id.as_str().to_owned());
        self.solids.insert(feature.id.clone(), name.clone());
        self.owners.insert(feature.id.clone(), body);
        Self::cleanup(out, feature, &name)?;
        Ok(name)
    }

    /// The treatment of its result that `feature` states, on the object `name`.
    fn cleanup(out: &mut Out<'_>, feature: &Feature, name: &str) -> Result<(), CodecError> {
        if let Some(refine) = feature.definition.refine {
            out.boolean(name, "Refine", refine)?;
        }
        let tolerance = match &feature.definition.fuzzy_tolerance {
            None => return Ok(()),
            Some(FuzzyTolerance::KernelDefault) => Some(0.0),
            Some(FuzzyTolerance::Automatic) => Some(-1.0),
            Some(FuzzyTolerance::Explicit(tolerance)) => {
                let bound = Self::bind(out, tolerance);
                if bound
                    .as_ref()
                    .is_none_or(|bound| bound.expression.is_some())
                {
                    Self::partly(out, feature, "the parameter of its Boolean tolerance");
                }
                bound.map(|bound| bound.value)
            }
        };
        match tolerance {
            Some(tolerance) => out.float(
                name,
                "FuzzyTolerance",
                "App::PropertyFloatConstraint",
                tolerance,
            ),
            None => Ok(()),
        }
    }

    /// The rule by which the loops of a profile make faces, on the object
    /// `name`.
    fn loops(
        out: &mut Out<'_>,
        feature: &Feature,
        name: &str,
        loops: Option<LoopNesting>,
    ) -> Result<(), CodecError> {
        if loops == Some(LoopNesting::EveryLevel) {
            Self::partly(out, feature, "the regions inside the holes of its profile");
        }
        let alternate = matches!(loops, None | Some(LoopNesting::Alternate));
        out.boolean(name, "AllowMultiFace", alternate)
    }

    fn partly(out: &mut Out<'_>, feature: &Feature, part: &str) {
        out.loss(
            FreecadLossCode::WriterFeatureNotTransferred,
            format!(
                "FCStd export writes feature {} ({}) without {part}",
                feature.id,
                label(feature)
            ),
        );
    }

    /// Reports what the written `feature` states beside the operands of its
    /// operation and its object does not hold.
    fn report_beside(out: &mut Out<'_>, feature: &Feature) {
        for beside in feature.beside_operation(&feature.definition) {
            match beside {
                BesideOperation::Unstated => out.loss(
                    FreecadLossCode::WriterDesignReadingAssumed,
                    format!(
                        "FCStd export writes feature {} ({}) from the operands that are read; the \
                         source has others",
                        feature.id,
                        label(feature)
                    ),
                ),
                BesideOperation::Placement => Self::partly(out, feature, "its placement"),
                BesideOperation::DrivenBy => {
                    Self::partly(out, feature, "its link to the feature that drives it");
                }
                BesideOperation::Assembly => Self::partly(out, feature, "its assembly context"),
                // `cleanup` writes them.
                BesideOperation::Refine(_) | BesideOperation::FuzzyTolerance(_) => {}
            }
        }
        let settings = settings(&feature.definition.operation)
            .into_iter()
            .flatten()
            .filter(|(key, option)| !is_default(key.as_str(), option))
            .map(|(key, _)| key.as_str())
            .collect::<BTreeSet<_>>();
        if !settings.is_empty() {
            let settings = settings.into_iter().collect::<Vec<_>>().join(", ");
            Self::partly(out, feature, &format!("its settings {settings}"));
        }
    }

    fn omit(out: &mut Out<'_>, feature: &Feature, reason: &str) {
        out.loss(
            FreecadLossCode::WriterFeatureNotTransferred,
            format!(
                "FCStd export omits feature {} ({}): {reason}",
                feature.id,
                label(feature)
            ),
        );
    }

    fn bind<T: Copy + Into<f64>>(out: &mut Out<'_>, dimension: &Dimension<T>) -> Option<Bound> {
        out.sheet.bind(out.ir, dimension, out.losses)
    }

    pub(super) fn feature(
        &mut self,
        out: &mut Out<'_>,
        feature: &Feature,
    ) -> Result<(), CodecError> {
        match &feature.suppressed {
            None | Some(Dimension::Literal(false)) => {}
            Some(Dimension::Literal(true)) => {
                Self::omit(out, feature, "the feature is suppressed");
                return Ok(());
            }
            Some(Dimension::Parameter(_) | Dimension::Negated(_)) => {
                Self::omit(out, feature, "a parameter states whether it is suppressed");
                return Ok(());
            }
        }
        let shapes = !matches!(
            feature.definition.operation,
            FeatureOperation::Sketch(_) | FeatureOperation::Datum(_)
        );
        if shapes && feature.placement.is_some() {
            Self::omit(
                out,
                feature,
                "a feature of a body has no placement of its result",
            );
            return Ok(());
        }
        self.operation(out, feature)?;
        if out.held.contains(feature.id.as_str()) {
            Self::report_beside(out, feature);
        }
        Ok(())
    }

    fn operation(&mut self, out: &mut Out<'_>, feature: &Feature) -> Result<(), CodecError> {
        match &feature.definition.operation {
            FeatureOperation::Sketch(id) => {
                self.pending.push((id.clone(), label(feature)));
                out.held.insert(feature.id.as_str().to_owned());
            }
            FeatureOperation::Datum(datum) => {
                let principal = match &datum.element {
                    DatumElement::Plane(plane) => principal_pick(plane).is_some(),
                    DatumElement::Points(points) => {
                        points.iter().all(|point| principal_pick(point).is_some())
                    }
                    DatumElement::Axis(axis) => principal_pick(axis).is_some(),
                    DatumElement::Frame(frame) => principal_pick(frame).is_some(),
                };
                if principal {
                    out.held.insert(feature.id.as_str().to_owned());
                } else {
                    Self::omit(out, feature, "a datum feature has no PartDesign object; the sketches it places keep its solved frame");
                }
            }
            FeatureOperation::Extrude(extrude) => self.extrude(out, feature, extrude)?,
            FeatureOperation::Revolve(revolve) => self.revolve(out, feature, revolve)?,
            FeatureOperation::Hole(hole) => self.hole(out, feature, hole)?,
            FeatureOperation::Pattern(pattern) => self.pattern(out, feature, pattern)?,
            FeatureOperation::Fillet(fillet) => {
                let sizes = fillet
                    .sets
                    .iter()
                    .map(|set| match set {
                        FilletSet::Edges { edges, section, .. } => match &section.size {
                            Some(FilletSize::Radius(radius)) => {
                                Some((radius.clone(), edges.native.clone(), named(edges).len()))
                            }
                            _ => None,
                        },
                        _ => None,
                    })
                    .collect::<Option<Vec<_>>>();
                match sizes {
                    Some(sizes) => {
                        for (radius, native, count) in sizes {
                            self.dressup(
                                out,
                                feature,
                                DressupRequest {
                                    type_name: "PartDesign::Fillet",
                                    size_property: "Radius",
                                    size: &radius,
                                    native: native
                                        .map(|n| n.as_slice().to_vec())
                                        .unwrap_or_default(),
                                    picks: count,
                                },
                            )?;
                        }
                    }
                    None => Self::omit(
                        out,
                        feature,
                        "a fillet set is not a constant-radius edge set",
                    ),
                }
            }
            FeatureOperation::Chamfer(chamfer) => {
                let sizes = chamfer
                    .sets
                    .iter()
                    .map(|set| match &set.size {
                        Some(ChamferSize::Distance(size)) => Some((
                            size.clone(),
                            set.edges.native.clone(),
                            named(&set.edges).len(),
                        )),
                        _ => None,
                    })
                    .collect::<Option<Vec<_>>>();
                match sizes {
                    Some(sizes) => {
                        for (size, native, count) in sizes {
                            self.dressup(
                                out,
                                feature,
                                DressupRequest {
                                    type_name: "PartDesign::Chamfer",
                                    size_property: "Size",
                                    size: &size,
                                    native: native
                                        .map(|n| n.as_slice().to_vec())
                                        .unwrap_or_default(),
                                    picks: count,
                                },
                            )?;
                        }
                    }
                    None => Self::omit(
                        out,
                        feature,
                        "a chamfer set is not an equal-distance edge set",
                    ),
                }
            }
            _ => Self::omit(out, feature, "the operation has no PartDesign feature"),
        }
        Ok(())
    }

    fn extrude(
        &mut self,
        out: &mut Out<'_>,
        feature: &Feature,
        extrude: &Extrude,
    ) -> Result<(), CodecError> {
        let cut = matches!(
            extrude.output.boolean,
            Some(Boolean::Apply {
                op: BooleanOp::Cut,
                ..
            })
        );
        if let Some(reason) = solid_only(&extrude.output) {
            Self::omit(out, feature, reason);
            return Ok(());
        }
        let option = extrude.options().find_map(|option| match option {
            ExtrudeOption::Origin => None,
            ExtrudeOption::Draft => Some("the writer has no form for the draft of an extrusion"),
            ExtrudeOption::Fit | ExtrudeOption::Outside | ExtrudeOption::SheetCut => {
                Some("a fitted profile, an outside cut or a sheet cut has no Pad or Pocket form")
            }
        });
        if let Some(reason) = option {
            Self::omit(out, feature, reason);
            return Ok(());
        }
        if extrude.loops == Some(LoopNesting::Independent) {
            Self::omit(out, feature, INDEPENDENT_LOOPS);
            return Ok(());
        }
        let Some(sketch_id) = profile_sketch(&extrude.profile) else {
            Self::omit(out, feature, "the profile is not a sketch");
            return Ok(());
        };
        let Some(span) = &extrude.span else {
            Self::omit(out, feature, "the extent is not read");
            return Ok(());
        };
        let reversed = match &extrude.direction {
            None => false,
            Some(ExtrudeDirection::ProfileNormal { reversed }) => literal_bool(reversed.as_ref()),
            Some(ExtrudeDirection::Along { .. }) => {
                Self::omit(
                    out,
                    feature,
                    "an extrusion direction other than the profile normal has no Pad direction",
                );
                return Ok(());
            }
        };
        let far = 1;
        let limit = |limit: &Limit<_>| -> Result<(i64, Option<Dimension<_>>), &'static str> {
            match limit {
                Limit::Amount(amount) => Ok((0, Some(amount.clone()))),
                Limit::ThroughAll | Limit::Last => Ok((far, None)),
                Limit::Next => Ok((2, None)),
                _ => Err("the extent limit has no Pad or Pocket type"),
            }
        };
        let (side, first, second) = match span {
            Span::Between { start, end } => {
                let first = match limit(end) {
                    Ok(first) => first,
                    Err(reason) => {
                        Self::omit(out, feature, reason);
                        return Ok(());
                    }
                };
                match start.as_ref() {
                    Limit::AtOrigin => (0, first, None),
                    other => match limit(other) {
                        Ok(second) => (1, first, Some(second)),
                        Err(reason) => {
                            Self::omit(out, feature, reason);
                            return Ok(());
                        }
                    },
                }
            }
            Span::Symmetric {
                amount: Some(amount),
                measure,
                ..
            } => {
                let scale = if matches!(measure, Some(SymmetricMeasure::PerSide)) {
                    2.0
                } else {
                    1.0
                };
                let Some(bound) = Self::bind(out, amount) else {
                    Self::omit(out, feature, "the extent value is not read");
                    return Ok(());
                };
                return self.extrude_object(
                    out,
                    feature,
                    extrude,
                    ExtrudeRequest {
                        sketch_id,
                        cut,
                        reversed,
                        side: 2,
                        first: (0, Some(bound.scaled(scale))),
                        second: None,
                    },
                );
            }
            Span::Symmetric { .. } => {
                Self::omit(out, feature, "the symmetric extent has no amount");
                return Ok(());
            }
        };
        let resolve = |out: &mut Out<'_>,
                       (kind, amount): (i64, Option<Dimension<_>>)|
         -> Option<(i64, Option<Bound>)> {
            match amount {
                Some(amount) => Self::bind(out, &amount).map(|bound| (kind, Some(bound))),
                None => Some((kind, None)),
            }
        };
        let Some(first) = resolve(out, first) else {
            Self::omit(out, feature, "the extent value is not read");
            return Ok(());
        };
        let second = match second {
            Some(second) => match resolve(out, second) {
                Some(second) => Some(second),
                None => {
                    Self::omit(out, feature, "the second extent value is not read");
                    return Ok(());
                }
            },
            None => None,
        };
        self.extrude_object(
            out,
            feature,
            extrude,
            ExtrudeRequest {
                sketch_id,
                cut,
                reversed,
                side,
                first,
                second,
            },
        )
    }

    fn extrude_object(
        &mut self,
        out: &mut Out<'_>,
        feature: &Feature,
        extrude: &Extrude,
        request: ExtrudeRequest<'_>,
    ) -> Result<(), CodecError> {
        let ExtrudeRequest {
            sketch_id,
            cut,
            reversed,
            side,
            first,
            second,
        } = request;
        let Some(body) = self.body(out, extrude.output.boolean.as_ref(), feature)? else {
            return Ok(());
        };
        if cut && out.bodies[body].tip.is_none() {
            Self::omit(out, feature, "a cut has no base solid");
            return Ok(());
        }
        let Some(sketch) = self.sketch(out, sketch_id, body, &BTreeSet::new())? else {
            Self::omit(
                out,
                feature,
                "the profile sketch is not written in this body",
            );
            return Ok(());
        };
        if sketch.profile_curves == 0 {
            Self::omit(out, feature, "the profile sketch holds no written curve");
            return Ok(());
        }
        let (sketch, frame) = (sketch.name.clone(), sketch.frame);
        let offset = match &extrude.origin {
            None => unstated_offset(out, feature, extrude).map(|offset| {
                let length = first.1.as_ref().map(|length| length.value);
                offset_side(out, feature, offset, frame, length, reversed)
            }),
            Some(ExtrudeOrigin::ProfilePlane) => None,
            Some(ExtrudeOrigin::Offset(offset)) => Self::bind(out, offset),
            Some(_) => {
                Self::omit(
                    out,
                    feature,
                    "the extrusion starts at a plane, point or face",
                );
                return Ok(());
            }
        };
        let name = self.solid(
            out,
            body,
            feature,
            if cut {
                "PartDesign::Pocket"
            } else {
                "PartDesign::Pad"
            },
        )?;
        out.link_sub(&name, "Profile", &sketch, &[])?;
        Self::loops(out, feature, &name, extrude.loops)?;
        out.enumeration(&name, "SideType", side)?;
        out.enumeration(&name, "Type", first.0)?;
        if let Some(length) = &first.1 {
            out.bound(&name, "Length", "App::PropertyLength", length)?;
        }
        if let Some((kind, length)) = &second {
            out.enumeration(&name, "Type2", *kind)?;
            if let Some(length) = length {
                out.bound(&name, "Length2", "App::PropertyLength", length)?;
            }
        }
        if let Some(offset) = offset {
            out.enumeration(&name, "StartType", 1)?;
            out.bound(&name, "StartOffset", "App::PropertyLength", &offset)?;
        }
        out.boolean(&name, "Reversed", reversed != cut)?;
        self.last_solid = Some(feature.id.clone());
        Ok(())
    }

    fn revolve(
        &mut self,
        out: &mut Out<'_>,
        feature: &Feature,
        revolve: &Revolve,
    ) -> Result<(), CodecError> {
        let cut = matches!(
            revolve.output.boolean,
            Some(Boolean::Apply {
                op: BooleanOp::Cut,
                ..
            })
        );
        if let Some(reason) = solid_only(&revolve.output) {
            Self::omit(out, feature, reason);
            return Ok(());
        }
        if revolve.fit.is_some() {
            Self::omit(
                out,
                feature,
                "a fitted profile has no Revolution or Groove form",
            );
            return Ok(());
        }
        if revolve.loops == Some(LoopNesting::Independent) {
            Self::omit(out, feature, INDEPENDENT_LOOPS);
            return Ok(());
        }
        let Some(sketch_id) = profile_sketch(&revolve.profile) else {
            Self::omit(out, feature, "the profile is not a sketch");
            return Ok(());
        };
        let Some(axis) = &revolve.axis else {
            Self::omit(out, feature, "the axis is not read");
            return Ok(());
        };
        let (angle, angle2, midplane) = match &revolve.span {
            Some(Span::Between { start, end }) => {
                let end = match end.as_ref() {
                    Limit::Amount(amount) => Self::bind(out, amount),
                    _ => None,
                };
                let Some(end) = end else {
                    Self::omit(out, feature, "the revolution end is not an angle");
                    return Ok(());
                };
                match start.as_ref() {
                    Limit::AtOrigin => (end, None, false),
                    Limit::Amount(amount) => match Self::bind(out, amount) {
                        Some(start) => (end, Some(start), false),
                        None => {
                            Self::omit(out, feature, "the second revolution angle is not read");
                            return Ok(());
                        }
                    },
                    _ => {
                        Self::omit(out, feature, "the revolution start is not an angle");
                        return Ok(());
                    }
                }
            }
            Some(Span::Symmetric {
                amount: Some(amount),
                measure,
                ..
            }) => {
                let scale = if matches!(measure, Some(SymmetricMeasure::PerSide)) {
                    2.0
                } else {
                    1.0
                };
                match Self::bind(out, amount) {
                    Some(bound) => (bound.scaled(scale), None, true),
                    None => {
                        Self::omit(out, feature, "the revolution angle is not read");
                        return Ok(());
                    }
                }
            }
            Some(Span::Symmetric { .. }) => {
                Self::omit(
                    out,
                    feature,
                    "the symmetric revolution extent has no amount",
                );
                return Ok(());
            }
            _ => {
                Self::omit(out, feature, "the revolution extent is not read");
                return Ok(());
            }
        };
        let Some(body) = self.body(out, revolve.output.boolean.as_ref(), feature)? else {
            return Ok(());
        };
        if cut && out.bodies[body].tip.is_none() {
            Self::omit(out, feature, "a cut has no base solid");
            return Ok(());
        }
        let Some(sketch) = self.sketch(out, sketch_id, body, &BTreeSet::new())? else {
            Self::omit(
                out,
                feature,
                "the profile sketch is not written in this body",
            );
            return Ok(());
        };
        if sketch.profile_curves == 0 {
            Self::omit(out, feature, "the profile sketch holds no written curve");
            return Ok(());
        }
        let (sketch_name, construction) = (sketch.name.clone(), sketch.construction_lines.clone());
        // A later step of the construction turns the picked line, so the
        // solved axis holds the direction then.
        let picked_line = axis_entity(axis).filter(|_| axis.after.is_empty());
        let mut reversed = axis.inputs.iter().any(|input| input.reversed == Some(true));
        let reference =
            match picked_line.and_then(|line| construction.iter().position(|id| *id == line)) {
                Some(k) => (sketch_name.clone(), vec![format!("Axis{k}")]),
                None => match axis_line(out, body, axis, &label(feature))? {
                    Some(line) => {
                        // The datum line runs along the solved direction,
                        // which holds each reversal.
                        reversed = false;
                        (line, vec![String::new()])
                    }
                    None => {
                        Self::omit(
                            out,
                            feature,
                            "the axis is neither a construction line of the profile nor solved",
                        );
                        return Ok(());
                    }
                },
            };
        let name = self.solid(
            out,
            body,
            feature,
            if cut {
                "PartDesign::Groove"
            } else {
                "PartDesign::Revolution"
            },
        )?;
        out.link_sub(&name, "Profile", &sketch_name, &[])?;
        Self::loops(out, feature, &name, revolve.loops)?;
        out.link_sub(&name, "ReferenceAxis", &reference.0, &reference.1)?;
        out.enumeration(&name, "Type", if angle2.is_some() { TWO_ANGLES } else { 0 })?;
        out.boolean(&name, "Midplane", midplane)?;
        if let Some(resolved) = &axis.resolved {
            let origin = resolved.origin.get();
            let direction = triple(Vector3::from(resolved.direction));
            out.vector(&name, "Base", [origin.x, origin.y, origin.z])?;
            out.vector(
                &name,
                "Axis",
                if reversed {
                    direction.map(|component| 0.0 - component)
                } else {
                    direction
                },
            )?;
        }
        out.bound(&name, "Angle", "App::PropertyAngle", &angle.degrees())?;
        if let Some(angle2) = angle2 {
            out.bound(&name, "Angle2", "App::PropertyAngle", &angle2.degrees())?;
        }
        out.boolean(&name, "Reversed", reversed)?;
        self.last_solid = Some(feature.id.clone());
        Ok(())
    }

    fn hole(
        &mut self,
        out: &mut Out<'_>,
        feature: &Feature,
        hole: &Hole,
    ) -> Result<(), CodecError> {
        let (sketch_id, sources, positions) = match hole_centers(out.ir, hole) {
            Ok(centers) => centers,
            Err(reason) => {
                Self::omit(out, feature, reason);
                return Ok(());
            }
        };
        let HoleShape::Bore(bore) = &hole.shape else {
            Self::omit(out, feature, "the hole shape is not a bore");
            return Ok(());
        };
        let Some(diameter) = bore
            .diameter
            .as_ref()
            .and_then(|diameter| Self::bind(out, diameter))
        else {
            Self::omit(out, feature, "the hole diameter is not read");
            return Ok(());
        };
        let depth = match &hole.extent {
            Some(Limit::ThroughAll | Limit::Last) => None,
            Some(Limit::Amount(depth)) => match Self::bind(out, depth) {
                Some(depth) => Some(depth),
                None => {
                    Self::omit(out, feature, "the hole depth is not read");
                    return Ok(());
                }
            },
            _ => {
                Self::omit(out, feature, "the hole extent has no Hole depth type");
                return Ok(());
            }
        };
        let Some(body) = self.body(
            out,
            Some(&Boolean::Apply {
                op: BooleanOp::Cut,
                targets: hole.targets.clone(),
            }),
            feature,
        )?
        else {
            return Ok(());
        };
        if out.bodies[body].tip.is_none() {
            Self::omit(out, feature, "a hole has no base solid");
            return Ok(());
        }
        let Some(sketch) = self.sketch(out, &sketch_id, body, &positions)? else {
            Self::omit(
                out,
                feature,
                "the position sketch is not written in this body",
            );
            return Ok(());
        };
        let drilled = (sketch.centers.iter())
            .filter(|(_, source)| sources.contains(source))
            .map(|(id, _)| id);
        if !drilled.eq(&positions) {
            Self::omit(
                out,
                feature,
                "the written sketch has other centers than the hole",
            );
            return Ok(());
        }
        let normal = sketch.frame.normal();
        let sketch = sketch.name.clone();
        let resolved = (hole.direction.as_ref()).and_then(|direction| direction.resolved);
        let reversed = if let Some(resolved) = resolved {
            let along = dot(triple(Vector3::from(resolved)), normal);
            if 1.0 - along.abs() > PARALLEL {
                Self::omit(
                    out,
                    feature,
                    "the hole direction is not normal to its sketch",
                );
                return Ok(());
            }
            along > 0.0
        } else {
            out.loss(
                FreecadLossCode::WriterDesignReadingAssumed,
                format!(
                    "FCStd export drills hole {} against the normal of its sketch, because its \
                     direction is not read",
                    feature.id
                ),
            );
            false
        };
        let name = self.solid(out, body, feature, "PartDesign::Hole")?;
        out.link_sub(&name, "Profile", &sketch, &[])?;
        out.integer(
            &name,
            "BaseProfileType",
            "App::PropertyInteger",
            sources.iter().map(|source| profile_bit(*source)).sum(),
        )?;
        out.boolean(&name, "Reversed", reversed)?;
        out.bound(&name, "Diameter", "App::PropertyLength", &diameter)?;
        match &depth {
            Some(depth) => {
                out.enumeration(&name, "DepthType", 0)?;
                out.bound(&name, "Depth", "App::PropertyLength", depth)?;
            }
            None => out.enumeration(&name, "DepthType", 1)?,
        }
        for (stated, part) in [
            (hole.start.is_some(), "start face"),
            (!hole.series.is_empty(), "series stages"),
            (hole.standard.is_some(), "standard size"),
            (hole.thread.is_some(), "thread"),
            (bore.taper.is_some(), "wall taper"),
            (bore.near_chamfer.is_some(), "entry chamfer"),
            (bore.neck_chamfer.is_some(), "neck chamfer"),
            (bore.far_chamfer.is_some(), "exit chamfer"),
        ] {
            if stated {
                out.loss(
                    FreecadLossCode::WriterFeatureNotTransferred,
                    format!("FCStd export writes hole {} without its {part}", feature.id),
                );
            }
        }
        match &bore.head {
            None | Some(HoleHead::Plain) => {}
            Some(HoleHead::Counterbore { diameter, depth }) => {
                out.enumeration(&name, "HoleCutType", 1)?;
                out.boolean(&name, "HoleCutCustomValues", true)?;
                if let Some(bound) = diameter.as_ref().and_then(|value| Self::bind(out, value)) {
                    out.bound(&name, "HoleCutDiameter", "App::PropertyLength", &bound)?;
                }
                if let Some(bound) = depth.as_ref().and_then(|value| Self::bind(out, value)) {
                    out.bound(&name, "HoleCutDepth", "App::PropertyLength", &bound)?;
                }
            }
            Some(HoleHead::Countersink(cone)) => {
                out.enumeration(&name, "HoleCutType", 2)?;
                out.boolean(&name, "HoleCutCustomValues", true)?;
                if let Some(bound) = cone.diameter.as_ref().and_then(|value| Self::bind(out, value)) {
                    out.bound(&name, "HoleCutDiameter", "App::PropertyLength", &bound)?;
                }
                if let Some(bound) = cone.angle.as_ref().and_then(|value| Self::bind(out, value)) {
                    out.bound(&name, "HoleCutCountersinkAngle", "App::PropertyAngle", &bound.degrees())?;
                }
            }
            Some(_) => out.loss(
                FreecadLossCode::WriterFeatureNotTransferred,
                format!("FCStd export writes hole {} without its head: the head form has no Hole cut type", feature.id),
            ),
        }
        match &bore.bottom {
            Some(HoleBottom::DrillPoint { angle, depth_to }) => {
                out.enumeration(&name, "DrillPoint", 1)?;
                out.boolean(&name, "DrillForDepth", *depth_to == Some(DepthTo::Tip))?;
                if let Some(bound) = angle.as_ref().and_then(|value| Self::bind(out, value)) {
                    out.bound(
                        &name,
                        "DrillPointAngle",
                        "App::PropertyAngle",
                        &bound.degrees(),
                    )?;
                }
            }
            _ => out.enumeration(&name, "DrillPoint", 0)?,
        }
        self.last_solid = Some(feature.id.clone());
        Ok(())
    }

    fn originals(
        &self,
        out: &mut Out<'_>,
        feature: &Feature,
        pattern: &Pattern,
    ) -> Option<Vec<String>> {
        let PatternSeeds::Features { features, .. } = &pattern.seeds else {
            return None;
        };
        let picked = named(features)
            .iter()
            .filter_map(|picked| match &picked.target {
                PickTarget::Feature(id) | PickTarget::FeatureResult(id) => {
                    self.solids.get(id).cloned()
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        if !picked.is_empty() {
            return Some(picked);
        }
        let last = self
            .last_solid
            .as_ref()
            .and_then(|id| self.solids.get(id))
            .cloned()?;
        out.loss(
            FreecadLossCode::WriterDesignReadingAssumed,
            format!(
                "FCStd export patterns the previous solid feature {last} in {}, because the seed features are not read",
                feature.id
            ),
        );
        Some(vec![last])
    }

    fn pattern(
        &mut self,
        out: &mut Out<'_>,
        feature: &Feature,
        pattern: &Pattern,
    ) -> Result<(), CodecError> {
        let Some(body) = self.current else {
            Self::omit(out, feature, "a pattern has no body");
            return Ok(());
        };
        let Some(originals) = self.originals(out, feature, pattern) else {
            Self::omit(out, feature, "the pattern seeds are not written features");
            return Ok(());
        };
        let label = label(feature);
        match &pattern.layout {
            PatternLayout::Linear(layout) => {
                let mut runs = Vec::new();
                for run in std::iter::once(&layout.first).chain(layout.second.as_ref()) {
                    let Some(direction) = run.direction.resolved else {
                        Self::omit(out, feature, "the pattern direction is not solved");
                        return Ok(());
                    };
                    let Spacing::Pitch {
                        count: Some(count),
                        pitch: Some(pitch),
                    } = &run.run.spacing
                    else {
                        Self::omit(
                            out,
                            feature,
                            "the pattern spacing is not a count and a pitch",
                        );
                        return Ok(());
                    };
                    let (Some(count), Some(pitch)) =
                        (Self::bind(out, count), Self::bind(out, pitch))
                    else {
                        Self::omit(out, feature, "the pattern count or pitch is not read");
                        return Ok(());
                    };
                    let reversed = match &run.run.sides {
                        None | Some(RunSides::One) => false,
                        Some(RunSides::Against) => true,
                        Some(_) => {
                            Self::omit(
                                out,
                                feature,
                                "a pattern run on both sides has no LinearPattern direction",
                            );
                            return Ok(());
                        }
                    };
                    runs.push((triple(Vector3::from(direction)), count, pitch, reversed));
                }
                let mut lines = Vec::new();
                for (index, (direction, ..)) in runs.iter().enumerate() {
                    let line = datum_line(
                        out,
                        body,
                        [0.0; 3],
                        *direction,
                        &format!("{label} direction {}", index + 1),
                    )?;
                    lines.push(line);
                }
                let name = self.solid(out, body, feature, "PartDesign::LinearPattern")?;
                out.link_list(&name, "Originals", &originals)?;
                for (index, ((_, count, pitch, reversed), line)) in
                    runs.iter().zip(&lines).enumerate()
                {
                    let suffix = if index == 0 { "" } else { "2" };
                    out.link_sub(&name, &format!("Direction{suffix}"), line, &[String::new()])?;
                    out.enumeration(&name, &format!("Mode{suffix}"), 1)?;
                    out.bound(
                        &name,
                        &format!("Offset{suffix}"),
                        "App::PropertyLength",
                        pitch,
                    )?;
                    out.integer(
                        &name,
                        &format!("Occurrences{suffix}"),
                        "App::PropertyIntegerConstraint",
                        cadmpeg_core::convert::truncate_f64_to_i64(count.value.round())
                            .unwrap_or(1),
                    )?;
                    if let Some(expression) = &count.expression {
                        out.expression(&name, &format!("Occurrences{suffix}"), expression.clone());
                    }
                    out.boolean(&name, &format!("Reversed{suffix}"), *reversed)?;
                }
            }
            PatternLayout::Circular(layout) => {
                let Some(axis) = &layout.axis.resolved else {
                    Self::omit(out, feature, "the pattern axis is not solved");
                    return Ok(());
                };
                let origin = axis.origin.get();
                let (count, angle) = match &layout.angular.spacing {
                    Spacing::Pitch {
                        count: Some(count),
                        pitch: Some(pitch),
                    } => match (Self::bind(out, count), Self::bind(out, pitch)) {
                        (Some(count), Some(pitch)) => (count, (pitch.degrees(), true)),
                        _ => {
                            Self::omit(out, feature, "the pattern count or angle is not read");
                            return Ok(());
                        }
                    },
                    Spacing::Span {
                        count: Some(count),
                        span: Some(span),
                    } => match (Self::bind(out, count), Self::bind(out, span)) {
                        (Some(count), Some(span)) => (count, (span.degrees(), false)),
                        _ => {
                            Self::omit(out, feature, "the pattern count or angle is not read");
                            return Ok(());
                        }
                    },
                    _ => {
                        Self::omit(
                            out,
                            feature,
                            "the pattern spacing is not a count with a pitch or a span",
                        );
                        return Ok(());
                    }
                };
                let line = datum_line(
                    out,
                    body,
                    [origin.x, origin.y, origin.z],
                    triple(Vector3::from(axis.direction)),
                    &format!("{label} axis"),
                )?;
                let name = self.solid(out, body, feature, "PartDesign::PolarPattern")?;
                out.link_list(&name, "Originals", &originals)?;
                out.link_sub(&name, "Axis", &line, &[String::new()])?;
                out.integer(
                    &name,
                    "Occurrences",
                    "App::PropertyIntegerConstraint",
                    cadmpeg_core::convert::truncate_f64_to_i64(count.value.round()).unwrap_or(1),
                )?;
                if let Some(expression) = &count.expression {
                    out.expression(&name, "Occurrences", expression.clone());
                }
                let (angle, pitch) = angle;
                if pitch {
                    out.enumeration(&name, "Mode", 1)?;
                    out.bound(&name, "Offset", "App::PropertyAngle", &angle)?;
                } else {
                    out.bound(&name, "Angle", "App::PropertyAngle", &angle)?;
                }
                let reversed = matches!(layout.angular.sides, Some(RunSides::Against));
                out.boolean(&name, "Reversed", reversed)?;
            }
            PatternLayout::Mirror(layout) => {
                let Some(plane) = mirror_plane(out, body, &layout.plane, &label)? else {
                    Self::omit(
                        out,
                        feature,
                        "the mirror plane is neither principal nor solved",
                    );
                    return Ok(());
                };
                let name = self.solid(out, body, feature, "PartDesign::Mirrored")?;
                out.link_list(&name, "Originals", &originals)?;
                out.link_sub(&name, "MirrorPlane", &plane.0, &[plane.1])?;
            }
            _ => Self::omit(out, feature, "the pattern layout has no PartDesign pattern"),
        }
        Ok(())
    }

    fn dressup(
        &mut self,
        out: &mut Out<'_>,
        feature: &Feature,
        request: DressupRequest<'_>,
    ) -> Result<(), CodecError> {
        let DressupRequest {
            type_name,
            size_property,
            size,
            native,
            picks,
        } = request;
        let Some(body) = self.current else {
            Self::omit(out, feature, "a dress-up feature has no body");
            return Ok(());
        };
        let Some(base) = out.bodies[body].tip.clone() else {
            Self::omit(out, feature, "a dress-up feature has no base solid");
            return Ok(());
        };
        let Some(size) = Self::bind(out, size) else {
            Self::omit(out, feature, "the dress-up size is not read");
            return Ok(());
        };
        let name = out.object(&label(feature), type_name, &label(feature))?;
        out.link(&name, "BaseFeature", &base)?;
        out.link_sub(&name, "Base", &base, &[])?;
        out.bound(
            &name,
            size_property,
            "App::PropertyQuantityConstraint",
            &size,
        )?;
        Self::cleanup(out, feature, &name)?;
        out.boolean(&name, "Suppressed", true)?;
        out.string(
            &name,
            "Label2",
            &format!("source edge picks: {}", native.join("; ")),
        )?;
        out.bodies[body].group.push(name.clone());
        out.bodies[body].tip = Some(name.clone());
        out.held.insert(feature.id.as_str().to_owned());
        out.loss(
            FreecadLossCode::WriterEdgeReferencesUnresolved,
            format!(
                "FCStd export writes {name} ({}) suppressed without edges: its {picks} edge picks name \
                 source topology that only the target engine can resolve",
                feature.id
            ),
        );
        Ok(())
    }

    pub(super) fn finish(&mut self, out: &mut Out<'_>) -> Result<(), CodecError> {
        let Some(body) = self.current else {
            return Ok(());
        };
        let pending = self.pending.clone();
        for (id, _) in pending {
            if !self.sketches.contains_key(&id) {
                self.sketch(out, &id, body, &BTreeSet::new())?;
            }
        }
        Ok(())
    }
}

/// Why an output is not the solid that a `PartDesign` feature makes, or `None`.
fn solid_only(output: &SolidOutput) -> Option<&'static str> {
    match &output.body {
        None | Some(BodyForm::Solid) => None,
        Some(BodyForm::Thin(_)) => Some("a thin wall has no PartDesign form"),
        Some(BodyForm::Sheet) => Some("a surface result has no PartDesign form"),
    }
}

/// The parameter of `feature` that is an unstated start offset: the one
/// non-driven owned length that the extrusion does not read.
fn unstated_offset(out: &mut Out<'_>, feature: &Feature, extrude: &Extrude) -> Option<Bound> {
    let mut read = BTreeSet::new();
    let mut reads = |amount: &Dimension<_>| {
        if let Dimension::Parameter(id) | Dimension::Negated(id) = amount {
            read.insert(id.clone());
        }
    };
    match &extrude.span {
        Some(Span::Between { start, end }) => {
            for limit in [start.as_ref(), end.as_ref()] {
                if let Limit::Amount(amount) = limit {
                    reads(amount);
                }
            }
        }
        Some(Span::Symmetric { amount, .. }) => amount.iter().for_each(reads),
        None => {}
    }
    let candidates = out
        .ir
        .design
        .parameters
        .iter()
        .filter(|parameter| {
            matches!(&parameter.owner, Some(ParameterOwner::Feature(owner)) if *owner == feature.id)
                && parameter.kind == Some(ValueKind::Quantity(Quantity::LENGTH))
                && !read.contains(&parameter.id)
                && !matches!(
                    parameter.definition,
                    cadmpeg_ir::design::parameter::ParameterDefinition::Driven
                )
        })
        .collect::<Vec<_>>();
    let [parameter] = candidates.as_slice() else {
        return None;
    };
    let id = parameter.id.clone();
    out.loss(
        FreecadLossCode::WriterDesignReadingAssumed,
        format!(
            "FCStd export reads parameter {id} as the start offset of {}, \
             because the extrusion states no start and the parameter has no other use",
            feature.id
        ),
    );
    out.sheet
        .bind(out.ir, &Dimension::<f64>::Parameter(id), out.losses)
}

/// The extent of the stored model points along `direction` from `origin`.
fn extent(out: &Out<'_>, origin: [f64; 3], direction: [f64; 3]) -> Option<(f64, f64)> {
    out.ir.geometry.points.iter().fold(None, |range, point| {
        let p = point.position().get();
        let t = dot(
            [p.x - origin[0], p.y - origin[1], p.z - origin[2]],
            direction,
        );
        Some(range.map_or((t, t), |(lo, hi): (f64, f64)| (lo.min(t), hi.max(t))))
    })
}

/// The side of the profile plane on which an unstated start offset lies.
/// The stored model is the witness: the offset takes the side where the
/// extruded slab lies inside the model's extent along the profile normal.
fn offset_side(
    out: &mut Out<'_>,
    feature: &Feature,
    offset: Bound,
    frame: super::sketches::Frame,
    length: Option<f64>,
    reversed: bool,
) -> Bound {
    let fits = |start: f64| {
        let Some(length) = length else {
            return true;
        };
        let end = if reversed {
            start - length
        } else {
            start + length
        };
        extent(out, frame.origin, frame.normal()).is_some_and(|(lo, hi)| {
            let slack = out.ir.tolerances.linear.get();
            start.min(end) >= lo - slack && start.max(end) <= hi + slack
        })
    };
    if fits(offset.value) || !fits(-offset.value) {
        return offset;
    }
    out.loss(
        FreecadLossCode::WriterDesignReadingAssumed,
        format!(
            "FCStd export places the start offset of {} against the profile normal, because the \
             stored model lies on that side",
            feature.id
        ),
    );
    offset.negated()
}

fn axis_entity(axis: &Construction<kinds::Axis>) -> Option<SketchEntityId> {
    axis.inputs.iter().find_map(|input| match &input.reference {
        Some(InputReference::Picks(selection)) => {
            named(selection)
                .iter()
                .find_map(|picked| match &picked.target {
                    PickTarget::SketchEntity(id) => Some(id.clone()),
                    _ => None,
                })
        }
        _ => None,
    })
}

/// A `PartDesign::Line` through `origin` along `direction`, attached to the
/// body origin so that `FreeCAD` places it on recompute.
fn datum_line(
    out: &mut Out<'_>,
    body: usize,
    origin: [f64; 3],
    direction: [f64; 3],
    label: &str,
) -> Result<String, CodecError> {
    let name = out.object("DatumLine", "PartDesign::Line", label)?;
    let (x, y) = frame_of(direction);
    out.attach(&name, body, OBJECT_Z, frame_placement(origin, x, y)?)?;
    out.boolean(&name, "Visibility", false)?;
    out.bodies[body].group.push(name.clone());
    Ok(name)
}

fn axis_line(
    out: &mut Out<'_>,
    body: usize,
    axis: &Construction<kinds::Axis>,
    label: &str,
) -> Result<Option<String>, CodecError> {
    let Some(resolved) = &axis.resolved else {
        return Ok(None);
    };
    let origin = resolved.origin.get();
    datum_line(
        out,
        body,
        [origin.x, origin.y, origin.z],
        triple(Vector3::from(resolved.direction)),
        &format!("{label} axis"),
    )
    .map(Some)
}

/// The mirror plane: a body origin plane, else a `PartDesign::Plane` at the
/// solved plane.
/// Whether the solved `plane` lies in the principal plane `entity`.
fn is_principal(plane: &PlaneValue, entity: PrincipalEntity, linear: f64) -> bool {
    /// The largest cosine between a normal and an axis of its plane.
    const ANGULAR: f64 = 1e-9;
    let Some(frame) = sketches::principal(entity) else {
        return false;
    };
    let normal = triple(Vector3::from(plane.normal));
    let origin = plane.origin.get();
    dot(frame.x, normal).abs() <= ANGULAR
        && dot(frame.y, normal).abs() <= ANGULAR
        && dot([origin.x, origin.y, origin.z], normal).abs() <= linear
}

/// The plane of a mirror: a plane of the body origin where the construction
/// is that plane, else a datum plane at the solved plane.
fn mirror_plane(
    out: &mut Out<'_>,
    body: usize,
    plane: &Construction<kinds::Plane>,
    label: &str,
) -> Result<Option<(String, String)>, CodecError> {
    let mut plane = plane;
    if plane.resolved.is_none() && principal_pick(plane).is_none() {
        let Some(picked) = picked_plane(out.ir, plane) else {
            return Ok(None);
        };
        plane = picked;
    }
    let principal = principal_pick(plane).filter(|entity| match &plane.resolved {
        Some(resolved) => is_principal(resolved, *entity, out.ir.tolerances.linear.get()),
        None => true,
    });
    let role = match principal {
        Some(PrincipalEntity::XyPlane) => Some("XY_Plane"),
        Some(PrincipalEntity::XzPlane) => Some("XZ_Plane"),
        Some(PrincipalEntity::YzPlane) => Some("YZ_Plane"),
        _ => None,
    };
    if let Some(role) = role {
        return Ok(Some((out.bodies[body].origin[role].clone(), String::new())));
    }
    let Some(resolved) = &plane.resolved else {
        return Ok(None);
    };
    let origin = resolved.origin.get();
    let normal = triple(Vector3::from(resolved.normal));
    let x = triple(Vector3::from(resolved.x_axis));
    let y = [
        normal[1] * x[2] - normal[2] * x[1],
        normal[2] * x[0] - normal[0] * x[2],
        normal[0] * x[1] - normal[1] * x[0],
    ];
    let name = out.object("DatumPlane", "PartDesign::Plane", &format!("{label} plane"))?;
    out.attach(
        &name,
        body,
        super::sketches::OBJECT_XY,
        frame_placement([origin.x, origin.y, origin.z], x, y)?,
    )?;
    out.boolean(&name, "Visibility", false)?;
    out.bodies[body].group.push(name.clone());
    Ok(Some((name, String::new())))
}
