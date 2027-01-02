// SPDX-License-Identifier: Apache-2.0
//! Sweeps, lofts and ribs.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use cadmpeg_ir::design::construction::{kinds, Construction, FrameValue, Relation};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::BooleanPaths;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::sketch::{Planar, PlanarCurve, SketchEntity};
use cadmpeg_ir::design::ops::surface::{ImplicitSection, ImplicitSweep};
use cadmpeg_ir::design::ops::swept::{
    Guide, Loft, LoftShape, Rib, RibGrowth, Section, SectionShape, SpineLimits, Sweep,
    SweepControls, SweepOrientation, SweepSection, Twist,
};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, NativeOption, NativeOptions, SectionCondition, SolidOutput,
    Support, Targets, Thickness, ThinWall, WallSide,
};
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, NativeOwner, OrderedSelection, PickTarget, Picked, Picks, Selection,
};
use cadmpeg_ir::disjoint_set;
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{
    Angle, FinitePoint2, FiniteReal, FiniteVector3, Length, PositiveLength, UnitVector3,
};

use super::super::profile_check::{Difference, Unchecked};
use super::super::swept::{profile, Contours};
use super::picks::{named, text, whole_through};
use super::sizes::{ANGLE, LENGTH};
use super::sweep_witness::EPS_PAIR_ANGLE_RAD;
use super::{sketch_chain, Out, Reader};
use crate::axis_tail::AxisTail;
use crate::carchive::boundary::{BoundarySection, ContactDirection, CONTACT_FREE};
use crate::carchive::reader::{
    MemberPart, SweepTwist, WalkedEntity, WalkedSweepCurve, WalkedSweepSection,
};
use crate::carchive::surface_words::SurfaceWords;
use crate::classification::FeatureClass;
use crate::design_read::SweepPath;
use crate::history::classify::matches_alnum_ascii;
use crate::loss::SldprtLossCode;
use crate::records;
use crate::records::{classify, makes_curve};
use crate::resolved_features::lofts::LoftOperands;
use crate::resolved_features::lofts::MIN_SECTIONS;
use crate::resolved_features::profiles::ExactProfiles;
use crate::sole::sole;
use crate::stored::NATIVE_TO_IR;

/// The flag of a rib that grows along the normal of its sketch.
const RIB_NORMAL: u32 = 0x1;
/// The flag of a rib whose wall lies on both sides alike.
const RIB_BOTH_SIDES: u32 = 0x2;
/// The flag of a rib that grows to the other side of its curves.
const RIB_FLIPPED: u32 = 0x10;

/// The condition word of a boundary section that the surface meets tangent to a face.
const CONTACT_TANGENT: u32 = 2;

pub(super) enum SourceBoolean {
    NewBody,
    Apply(BooleanOp),
}

pub(super) fn source_boolean(record: &crate::records::Feature) -> Option<SourceBoolean> {
    let value = record.properties.get("Operation")?;
    if value.eq_ignore_ascii_case("newbody") || value.eq_ignore_ascii_case("new_body") {
        Some(SourceBoolean::NewBody)
    } else if value.eq_ignore_ascii_case("join") {
        Some(SourceBoolean::Apply(BooleanOp::Join))
    } else if value.eq_ignore_ascii_case("cut") {
        Some(SourceBoolean::Apply(BooleanOp::Cut))
    } else if value.eq_ignore_ascii_case("intersect") {
        Some(SourceBoolean::Apply(BooleanOp::Intersect))
    } else {
        None
    }
}

impl Reader<'_> {
    fn chain<O: MemberOrder>(&self, record: &str) -> Option<Selection<O>> {
        let context = self.context;
        self.sketch(record).or_else(|| {
            let feature = context.features.get(record)?;
            context
                .precedes(feature, &self.feature.id)
                .then(|| Self::picked(PickTarget::FeatureResult(feature.clone())))
        })
    }

    pub(super) fn thin(&self) -> bool {
        let class = self.record.input_class.as_deref().unwrap_or_default();
        class.contains("Thin_c")
            || matches_alnum_ascii(&self.record.kind, b"cutextrudethin")
            || self.thin_sweep().is_some()
    }

    fn thin_sweep(&self) -> Option<u32> {
        self.context.read.walked_sweep(self.record)?.options?.thin
    }

    /// Whether the profile sketch is closed; `None` where no sketch of it is read.
    pub(super) fn closed_profile(&self) -> Option<bool> {
        let sketch = self.profile_sketch()?;
        let stored = self.context.stored.get(&sketch)?;
        Some(!stored.loops.is_empty())
    }

    fn wall(&mut self) -> Option<ThinWall> {
        let sweep = self.thin_sweep();
        let kind = sweep.or_else(|| self.context.read.thin_wall(self.record))?;
        let class = self.record.input_class.as_deref().unwrap_or_default();
        let number = match sweep {
            Some(_) => "D1",
            None if class.contains("Rev") => "D3",
            None => "D5",
        };
        let name = ["Thickness", number]
            .into_iter()
            .find(|name| self.record.parameters.contains_key(*name))?;
        let circle = self
            .context
            .read
            .walked_sweep(self.record)
            .is_some_and(|sweep| {
                let options = sweep.options;
                options.is_some_and(|options| options.diameter_m.is_some())
            });
        let closed = circle || self.closed_profile() == Some(true);
        let side = match (kind, closed) {
            (0, true) => WallSide::Outside,
            (1, true) => WallSide::Inside,
            (0, false) => WallSide::Native(cadmpeg_core::nonblank_literal!("sldprt:one_direction")),
            (1, false) => WallSide::Native(cadmpeg_core::nonblank_literal!(
                "sldprt:one_direction_reverse"
            )),
            (2, _) => {
                let value = self.named_size(name, &LENGTH, PositiveLength::new)?;
                return Some(ThinWall::new(Thickness::Symmetric(value)));
            }
            (3, false) if name == "D5" => return self.wall_of_two_sides(),
            _ => return None,
        };
        let value = self.named_size(name, &LENGTH, PositiveLength::new)?;
        Some(ThinWall::new(Thickness::OneSide {
            value: Some(value),
            side: Some(side),
        }))
    }

    fn wall_of_two_sides(&mut self) -> Option<ThinWall> {
        let mut names = ["D5", "D6"];
        let [first, second] = names.map(|name| self.value(name, &LENGTH, PositiveLength::new));
        let thicknesses = [first?.0?.get(), second?.0?.get()];
        let sketch = self.profile_sketch()?;
        if !super::wall_witness::first_on_left(self, &sketch, thicknesses)? {
            names.reverse();
        }
        let [outside, inside] = names.map(|name| self.named_size(name, &LENGTH, Length::new));
        self.inferred("definition.operation.value.output.body.thickness");
        Some(ThinWall::new(Thickness::Offsets { outside, inside }))
    }

    pub(super) fn form(&mut self, sheet: bool) -> Option<BodyForm> {
        if self.thin() {
            let wall = self.wall();
            if wall.is_none() {
                self.unread("the wall of a thin feature");
            }
            return wall.map(BodyForm::Thin);
        }
        Some(if sheet {
            BodyForm::Sheet
        } else {
            BodyForm::Solid
        })
    }

    pub(super) fn output(
        &mut self,
        sheet: bool,
        op: Option<&BooleanOp>,
        adds: bool,
    ) -> SolidOutput {
        SolidOutput {
            body: self.form(sheet),
            boolean: if sheet {
                Some(Boolean::NewBody)
            } else {
                self.boolean(op, adds, BOOLEAN_FIELD)
            },
            ..SolidOutput::new()
        }
    }

    fn swept(&mut self, joins: bool) -> SolidOutput {
        let class = self.record.input_class.as_deref().unwrap_or_default();
        let sheet = super::is_sheet_record(self.record);
        let op = if class.contains("Cut") {
            Some(BooleanOp::Cut)
        } else {
            joins.then_some(BooleanOp::Join)
        };
        self.output(sheet, op.as_ref(), true)
    }

    fn lofted(&mut self) -> SolidOutput {
        match self
            .context
            .read
            .named(self.record, ExactProfiles::loft_merge)
        {
            Some(0) => SolidOutput {
                body: self.form(false),
                boolean: Some(Boolean::NewBody),
            },
            word => self.swept(matches!(word, Some(1 | 2))),
        }
    }

    /// The boolean of the operation, whose field for it is `field`.
    pub(super) fn boolean(
        &mut self,
        op: Option<&BooleanOp>,
        adds: bool,
        field: &'static str,
    ) -> Option<Boolean> {
        match op {
            Some(BooleanOp::Join) if !self.body => Some(self.first_body(field)),
            Some(op) => Some(Boolean::Apply {
                op: op.clone(),
                targets: Some(Targets::unread(Anchor::Input)),
            }),
            None if adds && !self.body => Some(self.first_body(field)),
            None => {
                self.unread(UNREAD_BOOLEAN);
                None
            }
        }
    }

    fn first_body(&mut self, field: &'static str) -> Boolean {
        self.inferred(field);
        Boolean::NewBody
    }

    pub(super) fn profile(
        &mut self,
        sketch: &SketchId,
        solid: bool,
        profiles: impl FnOnce(&mut Out) -> &mut Profiles,
    ) -> Option<OrderedSelection> {
        let record = self.profile_record();
        let profile = profile(sketch, record, self.context, solid).ok()?;
        let (feature, name) = (self.feature.id.clone(), self.feature.name.clone());
        let found = profiles(self.out);
        found
            .picked
            .push((feature.clone(), name.clone(), sketch.clone()));
        match profile.contours {
            Contours::Matched => {}
            Contours::PassedOver => found.passed_over.push(feature.clone()),
            Contours::Unmatched => {
                found.unmatched.push(feature);
                return Some(profile.picks);
            }
        }
        match profile.differences {
            Ok(differs) if !differs.is_empty() => found.differs.push((feature, name, differs)),
            Ok(_) => {}
            Err(why) => found.unchecked.push((feature, name, why)),
        }
        Some(profile.picks)
    }
}

pub(in crate::design_v11) const BOOLEAN_FIELD: &str = BooleanPaths::OF_OUTPUT.field;
pub(in crate::design_v11) const OWN_BOOLEAN_FIELD: &str = BooleanPaths::OWN.field;

pub(in crate::design_v11) const UNREAD_BOOLEAN: &str = "how the result combines with the bodies";

#[derive(Default)]
pub(super) struct Profiles {
    pub(super) differs: Vec<(FeatureId, Option<String>, Vec<Difference>)>,
    pub(super) unchecked: Vec<(FeatureId, Option<String>, Unchecked)>,
    /// The features that take contours that the decoder matches to no region of the sketch.
    pub(super) unmatched: Vec<FeatureId>,
    /// The features that take some of their contours, where the others name absent curves.
    pub(super) passed_over: Vec<FeatureId>,
    pub(super) picked: Vec<(FeatureId, Option<String>, SketchId)>,
}

impl Reader<'_> {
    fn stated_chain(&mut self, record: &records::Feature) -> Option<OrderedSelection> {
        let context = self.context;
        let record = context.read.repeated(record).unwrap_or(record);
        let feature = context.features.get(&record.id)?;
        if !context.precedes(feature, &self.feature.id) {
            return None;
        }
        let chain = context.read.sweep_chain(self.record, record)?;
        self.curves_of(record, chain)
    }

    /// The curves of the sketch `record`, planar or spatial, that the curve
    /// records `chain` give, in their order.
    fn curves_of(
        &mut self,
        record: &records::Feature,
        chain: Vec<&str>,
    ) -> Option<OrderedSelection> {
        let picks = named(self.chain_picks(record, chain)?.into_iter().map(Some))?;
        Some(self.selection(picks))
    }

    /// The pick of each curve of the sketch `record`, planar or spatial, that
    /// the curve records `chain` give, in their order.
    pub(super) fn chain_picks(
        &self,
        record: &records::Feature,
        chain: Vec<&str>,
    ) -> Option<Vec<Picked>> {
        let context = self.context;
        let feature = context.features.get(&record.id)?;
        let sketch = self.sketch_of(&record.id);
        let planar = |curve: &str| {
            let mut entities = context.entities.iter();
            let is_curve = |entity: &SketchEntity<Planar>| {
                Some(&entity.sketch) == sketch.as_ref()
                    && entity.native_ref.as_ref().map(Identity::as_str) == Some(curve)
            };
            let entity = entities.find(|entity| is_curve(entity));
            // The sketch keeps one entity of two records that state one curve.
            let mut merged = context.merged.iter();
            let kept = merged.find(|(dropped, _)| is_curve(dropped));
            let id = entity
                .map(|entity| &entity.id)
                .or(kept.map(|(_, kept)| kept));
            Some(PickTarget::SketchEntity(id?.clone()))
        };
        let spatial = |curve: &str| {
            let mut sketches = context.spatial.iter();
            let sketch = sketches.find(|sketch| sketch.sketch.owner == *feature)?;
            let mut entities = sketch.entities.iter();
            let entity = entities
                .find(|entity| entity.native_ref.as_ref().map(Identity::as_str) == Some(curve))?;
            Some(PickTarget::SpatialSketchEntity(entity.id.clone()))
        };
        let picks = chain.into_iter().map(|curve| {
            let target = planar(curve).or_else(|| spatial(curve))?;
            Some(Picked::new(target))
        });
        picks.collect()
    }

    /// The whole spatial sketch `record`, where the object of the sweep chooses no
    /// part of it.
    fn spatial_path(&self, record: &records::Feature) -> Option<OrderedSelection> {
        let context = self.context;
        let sweep = context.read.walked_sweep(self.record)?;
        let feature = context.features.get(&record.id)?;
        let mut sketches = context.spatial.iter();
        let spatial = sketches.any(|sketch| sketch.sketch.owner == *feature);
        (spatial && !sweep.partial && context.precedes(feature, &self.feature.id))
            .then(|| Self::picked(PickTarget::FeatureResult(feature.clone())))
    }

    fn sketch_path(&mut self, record: &str, section: &SweepSection) -> Option<OrderedSelection> {
        let sketch = self.sketch_of(record)?;
        let (entities, curves): (Vec<_>, Vec<_>) = self
            .context
            .entities
            .iter()
            .filter(|entity| entity.sketch == sketch && entity.construction != Some(true))
            .filter_map(|entity| {
                let curve = entity.definition.solved_curve();
                let point = curve.is_some_and(|curve| matches!(curve, PlanarCurve::Point(_)));
                let ends = self.context.evaluated_ends.get(&entity.id).copied();
                (!point).then_some((entity, curve.map(|curve| (curve, ends))))
            })
            .unzip();
        let curves = curves.into_iter().collect::<Option<Vec<_>>>()?;
        let read = sketch_chain::order(&curves);
        let (order, along) = read.or_else(|| {
            let copied = entities
                .iter()
                .map(|entity| self.context.pieces.contains(&entity.id));
            let on_section = self.on_section(&sketch, section)?;
            let copied = copied.collect::<Vec<_>>();
            let read = sketch_chain::of_copies(&curves, &copied, on_section)?;
            self.out.piece_paths.push(self.feature.id.clone());
            Some(read)
        })?;
        if !along {
            self.out.sweep_paths.push(self.feature.id.clone());
        }
        let picks = order.into_iter().map(|index| {
            let entity = entities[index].id.clone();
            Some(Picked::new(PickTarget::SketchEntity(entity)))
        });
        Some(self.selection(named(picks)?))
    }
}

impl Reader<'_> {
    /// Whether a point of the sketch `path` lies on the plane of the sketch of `section`.
    fn on_section(
        &self,
        path: &SketchId,
        section: &SweepSection,
    ) -> Option<impl Fn(FinitePoint2) -> bool> {
        let SweepSection::Profile(profile) = section else {
            return None;
        };
        let Picks::Named(picks) = &profile.picks else {
            return None;
        };
        let [pick] = picks.as_slice() else {
            return None;
        };
        let PickTarget::Sketch(section) = &pick.target else {
            return None;
        };
        let frame = |sketch: &SketchId| self.context.stored.get(sketch)?.frame;
        let (origin, normal, u_axis) = frame(path)?;
        let plane = FrameValue::from_normal_and_u_axis(origin, normal, u_axis)?;
        let (on, across, _) = frame(section)?;
        let across = UnitVector3::normalized_nonzero(across)?;
        Some(move |end: FinitePoint2| {
            let apart = plane.model_point(end.get()).vector_from(on.get());
            apart.dot(*across.as_raw()).abs() <= EPS_PATH_END_MM
        })
    }

    fn section_diameter(&mut self, diameter_mm: f64) -> Option<Dimension<PositiveLength>> {
        let holds = self
            .value("D3", &LENGTH, PositiveLength::new)
            .and_then(|value| value.0)
            .is_some_and(|value| (value.get() - diameter_mm).abs() <= EPS_SECTION_DIAMETER_MM);
        let diameter = PositiveLength::new(diameter_mm);
        if holds {
            return self.bind("D3", &LENGTH, diameter);
        }
        diameter.map(Dimension::Literal)
    }

    fn twist(&mut self, twist: Angle) -> Dimension<Angle> {
        let holds = self
            .value("D4", &ANGLE, Angle::new)
            .and_then(|value| value.0)
            .is_some_and(|value| (value.get() - twist.get()).abs() <= EPS_TWIST_DIMENSION_RAD);
        holds
            .then(|| self.bind("D4", &ANGLE, Some(twist)))
            .flatten()
            .unwrap_or(Dimension::Literal(twist))
    }
}

const UNREAD_SECTION: &str = "the section of a sweep";
const EPS_SECTION_DIAMETER_MM: f64 = 1.0e-6;
/// The dimension of a twist can be rounded as it is shown.
const EPS_TWIST_DIMENSION_RAD: f64 = 1.0e-3;
/// How far from the plane of a section the end of its path can lie.
const EPS_PATH_END_MM: f64 = 1.0e-6;

/// The path of a sweep along edges of the model: the second of the two groups of its object. The
/// first one is the section.
fn edge_path(reader: &mut Reader<'_>) -> Option<OrderedSelection> {
    let groups = reader.context.read.walked_groups(reader.record);
    let [_, path] = groups[..] else {
        return None;
    };
    if path.is_empty() || !path.iter().all(WalkedEntity::is_edge) {
        return None;
    }
    let edges = named(path.iter().map(|edge| reader.entity(edge)))?;
    Some(reader.selection(edges))
}

/// Whether the section of a sweep follows its path, and the angle by which it turns on the way.
/// `helix` is what the solid shows of a sweep along a helix, and `assumed` whether the section is
/// taken to follow the path where the options state no twist. An angle that the solid does not
/// show stays unread.
fn law(stated: SweepTwist, helix: Option<bool>, assumed: bool) -> (bool, Option<Angle>) {
    match stated {
        SweepTwist::Angle(angle) => {
            let turns = angle.get().abs() > EPS_PAIR_ANGLE_RAD;
            if helix == Some(turns) {
                (turns, None)
            } else {
                (true, Some(angle))
            }
        }
        SweepTwist::Conflicting => (true, None),
        SweepTwist::Unstated => (assumed, assumed.then_some(Angle::ZERO)),
    }
}

/// Whether `path` has picks, each with a name in the design.
fn names_its_curves(path: &OrderedSelection) -> bool {
    let Picks::Named(picks) = &path.picks else {
        return false;
    };
    let picks = picks.as_slice();
    let native = |pick: &Picked| matches!(pick.target, PickTarget::Native { .. });
    !picks.is_empty() && !picks.iter().any(native)
}

pub(super) fn sweep(mut reader: Reader<'_>) -> FeatureOperation {
    let context = reader.context;
    let objects = &context.read.objects;
    let stored = objects.sweeps.get(&reader.record.id);
    let [walked_section, walked_path] = context.read.sweep_sources(reader.record);
    let path = stored
        .and_then(|stored| stored.path.as_deref())
        .or_else(|| {
            context
                .read
                .property_record(reader.record, "Path")
                .map(|record| record.id.as_str())
        });
    let walked = context.read.walked_sweep(reader.record);
    let diameter = stored
        .and_then(|stored| stored.radius)
        .map(|radius| 2.0 * radius.get())
        .or_else(|| Some(walked?.options?.diameter_m? * NATIVE_TO_IR));
    let section = match (diameter, walked.map(|sweep| &sweep.section)) {
        (Some(diameter), _) => SweepSection::Generated {
            shape: SectionShape::Circle {
                diameter: reader.section_diameter(diameter),
                inner_diameter: None,
            },
            turn: None,
        },
        (None, Some(WalkedSweepSection::Face(face))) => {
            let face = face.as_ref().and_then(|face| reader.entity(face));
            SweepSection::Profile(match named(std::iter::once(face)) {
                Some(picks) => reader.selection(picks),
                None => reader.unread_picks(UNREAD_SECTION),
            })
        }
        (None, _) => {
            use crate::design_read::nodes::Profile;
            let from_node = match context.stated_profiles.get(&reader.record.id) {
                Some(Profile::Sketch(sketch)) => {
                    Some(Reader::picked(PickTarget::Sketch(sketch.clone())))
                }
                Some(Profile::Record(record)) => reader
                    .sketch(record)
                    .or_else(|| reader.profile_feature())
                    .or_else(|| reader.sketch(&walked_section?.id))
                    .or_else(|| {
                        if context.features.contains_key(record) {
                            return None;
                        }
                        let picks = named(std::iter::once(text(record, None)))?;
                        Some(reader.selection(picks))
                    }),
                Some(Profile::Unread) | None => reader
                    .context
                    .read
                    .profile(reader.record)
                    .and_then(|record| reader.sketch(record))
                    .or_else(|| reader.profile_feature()),
            };
            let profile = from_node.or_else(|| {
                let owned = context.read.children(reader.record);
                match sole(
                    owned
                        .iter()
                        .filter(|child| Some(child.id.as_str()) != path)
                        .filter(|_| path.is_some()),
                ) {
                    Some(profile) => reader.sketch(&profile.id),
                    _ => None,
                }
            });
            SweepSection::Profile(
                profile
                    .or_else(|| reader.sketch(&walked_section?.id))
                    .unwrap_or_else(|| reader.unread_picks(UNREAD_SECTION)),
            )
        }
    };
    let path_record = path;
    let path = path.and_then(|path| match context.sweep_paths.get(&reader.record.id) {
        Some(SweepPath::Planar(ids)) => {
            let picks = ids.iter().map(|id| {
                let id = context
                    .merged
                    .iter()
                    .find(|(dropped, _)| dropped.id == *id)
                    .map_or(id, |(_, kept)| kept);
                context
                    .entities
                    .iter()
                    .any(|entity| entity.id == *id)
                    .then(|| Picked::new(PickTarget::SketchEntity(id.clone())))
            });
            Some(named(picks).map(|picks| reader.selection(picks)))
        }
        Some(SweepPath::Spatial(ids)) => {
            let picks = ids.iter().map(|id| {
                context
                    .spatial
                    .iter()
                    .flat_map(|sketch| &sketch.entities)
                    .any(|entity| entity.id == *id)
                    .then(|| Picked::new(PickTarget::SpatialSketchEntity(id.clone())))
            });
            Some(named(picks).map(|picks| reader.selection(picks)))
        }
        Some(SweepPath::Unread | SweepPath::Retained(_)) => Some(None),
        Some(SweepPath::Direct) => reader.chain(path).map(Some),
        None if stored.is_some()
            && (reader.sketch_of(path).is_some()
                || context
                    .spatial
                    .iter()
                    .any(|sketch| context.features.get(path) == Some(&sketch.sketch.owner))) =>
        {
            Some(None)
        }
        None => reader.chain(path).map(Some),
    });
    let unsettled = walked_path.filter(|_| !matches!(path, Some(Some(_))));
    let curve = unsettled
        .filter(|record| makes_curve(record))
        .and_then(|record| reader.chain(&record.id))
        .or_else(|| reader.stated_chain(unsettled?))
        .or_else(|| reader.sketch_path(&unsettled?.id, &section))
        .or_else(|| reader.spatial_path(unsettled?));
    let path_mismatch = walked_path
        .zip(path_record)
        .is_some_and(|(walked, stated)| walked.id != stated);
    let path = match (path, curve) {
        (Some(Some(path)), _) | (_, Some(path)) => Some(path),
        (Some(None), None) => None,
        (None, None) => objects
            .sweep_paths
            .get(&reader.record.id)
            .and_then(|stated| {
                let mut named_features = Vec::new();
                for record in &stated.records {
                    if let Some(feature) = context.features.get(record) {
                        if context.precedes(feature, &reader.feature.id) {
                            named_features.push(feature.clone());
                        }
                    }
                }
                let within = match named_features.as_slice() {
                    [feature] => Some(NativeOwner::Feature(feature.clone())),
                    _ => None,
                };
                let picks = named(std::iter::once(text(&stated.native, within)))?;
                Some(reader.selection(picks))
            }),
    }
    .or_else(|| edge_path(&mut reader))
    .unwrap_or_else(|| reader.unread_picks("the path of a sweep"));
    if let Some(SweepPath::Retained(clause)) = context.sweep_paths.get(&reader.record.id) {
        if !names_its_curves(&path) {
            let retained = (reader.feature.id.clone(), clause.clone());
            reader.out.retained_paths.push(retained);
        }
    }
    let helix = if path_mismatch {
        None
    } else {
        walked_path
            .or_else(|| context.read.record_of_id(path_record?))
            .filter(|record| classify(record) == Some(FeatureClass::Helix))
    };
    let generated = matches!(section, SweepSection::Generated { .. });
    let follows = helix
        .filter(|_| !generated)
        .and_then(|record| super::sweep_witness::follows_helix(&reader, record));
    let shown = generated || follows == Some(true);
    let plain = !path_mismatch
        && walked.is_some_and(|sweep| {
            sweep.options.is_some()
                && match &sweep.curve {
                    WalkedSweepCurve::Unread => false,
                    WalkedSweepCurve::None => true,
                    WalkedSweepCurve::Class(class) => {
                        walked_path.is_some_and(|path| path.input_class.as_ref() == Some(class))
                    }
                }
        });
    let stated = objects.sweep_twists.get(&reader.record.id);
    let stated = stated.copied().unwrap_or_default();
    let assumed = shown || plain && follows.is_none();
    let (along, twist) = law(stated, follows, assumed);
    let twist = if stated == SweepTwist::Unstated {
        if along && !shown {
            reader.out.sweep_laws.push(reader.feature.id.clone());
        }
        twist.map(Dimension::Literal)
    } else {
        twist.map(|twist| reader.twist(twist))
    };
    let orientation = along.then_some(SweepOrientation::FollowPath);
    if along {
        reader.inferred("definition.operation.value.controls.orientation");
    }
    if twist.is_some() {
        reader.inferred("definition.operation.value.controls.twist");
    } else if along {
        reader.unread("the twist of a sweep");
    } else {
        reader.unread("the orientation and the twist of a sweep");
    }
    if reader.record.input_class.is_some() {
        reader.out.sweep_options.push(reader.feature.id.clone());
        if walked.is_none_or(|sweep| sweep.options.is_none()) {
            reader.out.sweep_walls.push(reader.feature.id.clone());
        }
    }
    let joined = objects.joined_sweeps.contains(&reader.record.id);
    let class = reader.record.input_class.as_deref().unwrap_or_default();
    if generated
        && !joined
        && reader.body
        && !class.contains("Cut")
        && !super::is_sheet_record(reader.record)
    {
        let feature = reader.feature.id.clone();
        reader.out.sweep_merges.push(feature);
        reader.inferred(BOOLEAN_FIELD);
    }
    FeatureOperation::Sweep(Box::new(Sweep::new(
        section,
        path,
        SweepControls {
            orientation,
            twist: twist.map(Twist::Angle),
            ..SweepControls::new()
        },
        SpineLimits::new(),
        reader.swept(joined || generated),
    )))
}

/// How far apart, in metres, the ends of two segments that meet can lie.
const EPS_SEGMENT_END: f64 = 1.0e-6;

/// Whether `lines` form one connected chain, in any order: at most two of them meet at a point.
fn one_chain(lines: &[AxisTail]) -> bool {
    let ends = lines.iter().map(|line| {
        let [start, along] = [line.point, line.direction];
        let end = [0, 1, 2].map(|axis| start[axis] + line.length * along[axis]);
        [start, end]
    });
    let ends = ends.collect::<Vec<_>>();
    let meet = |one: &[f64; 3], other: &[f64; 3]| {
        let apart = one
            .iter()
            .zip(other)
            .map(|(one, other)| (one - other).powi(2));
        apart.sum::<f64>().sqrt() <= EPS_SEGMENT_END
    };
    let branched = ends.iter().flatten().any(|end| {
        let here = ends.iter().flatten().filter(|other| meet(end, other));
        here.count() > 2
    });
    let near = |one: usize, other: usize| {
        ends[one]
            .iter()
            .any(|end| ends[other].iter().any(|own| meet(own, end)))
    };
    let uses = (0..ends.len()).flat_map(|one| {
        (0..one)
            .filter(move |&other| near(one, other))
            .flat_map(move |other| [(one, (one, other)), (other, (one, other))])
    });
    let groups = disjoint_set::labels(ends.len(), uses);
    !branched && groups.iter().all(|&group| group == 0)
}

/// A structural member: the section of the profile sketch along each segment, a line of a path
/// sketch. CADIR has no form for the placement of the profile, the treatment of a corner and a
/// trim, so these are native options.
pub(super) fn member(mut reader: Reader<'_>) -> FeatureOperation {
    let parts = reader.context.read.member_parts(reader.record);
    let mut native_options = reader
        .kept_dimensions()
        .into_iter()
        .collect::<NativeOptions>();
    let mut keep = |name: &str, values: Option<Vec<NativeOption>>| {
        let key = CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), name);
        let values = values.filter(|values| !values.is_empty());
        native_options.extend(key.zip(values.map(NativeOption::List)));
    };
    let mut path = Vec::new();
    let mut lines = Vec::new();
    let (mut segments, mut placements, mut trims) = (Vec::new(), Vec::new(), Vec::new());
    for (_, part) in parts {
        match part {
            MemberPart::Segment(segment) => {
                lines.extend(segment.as_ref().map(|(line, _)| line.held));
                path.push(
                    segment
                        .as_ref()
                        .and_then(|(line, _)| reader.sketch_line(line)),
                );
                segments.push(segment.as_ref().map(|(_, words)| {
                    let words = words.map(|word| Dimension::Literal(i64::from(word)));
                    NativeOption::List(words.map(NativeOption::Integer).to_vec())
                }));
            }
            MemberPart::Alignment(stated) => {
                let lines = stated.iter().map(|line| reader.sketch_line(line));
                let picks = named(lines).filter(|_| !stated.is_empty());
                let picks = picks.map(|picks| reader.selection(picks));
                placements.push(picks.map(NativeOption::OrderedSelection));
            }
            MemberPart::Trim(trim) => {
                let trim = trim.as_ref().and_then(|([x, y, z], after, by)| {
                    let point = FiniteVector3::new(Vector3::new(*x, *y, *z))?;
                    let after = Dimension::Literal(FiniteReal::new(*after)?);
                    let by = named(std::iter::once(reader.sketch_line(by.as_ref()?)))?;
                    Some((point, after, by))
                });
                trims.push(trim.map(|(point, after, by)| {
                    NativeOption::List(vec![
                        NativeOption::Vector(point),
                        NativeOption::Real(after),
                        NativeOption::OrderedSelection(reader.selection(by)),
                    ])
                }));
            }
        }
    }
    for (name, unread, values) in [
        (
            "segment_words",
            "the words of the segments of a structural member",
            segments,
        ),
        (
            "profile_placement",
            "the profile placement of a structural member",
            placements,
        ),
        ("trims", "the trims of a structural member", trims),
    ] {
        let values = values.into_iter().collect::<Option<Vec<_>>>();
        if values.is_none() {
            reader.unread(unread);
        }
        keep(name, values);
    }
    let segments = !path.is_empty();
    let path = named(path.into_iter()).filter(|_| segments);
    let path = match path {
        Some(picks) => reader.selection(picks),
        None => reader.unread_picks("the path segments of a structural member"),
    };
    let children = reader.context.read.children(reader.record);
    let section = match children.as_slice() {
        [profile] => reader.sketch(&profile.id),
        _ => None,
    };
    let section = match section {
        Some(section) => section,
        None => reader.unread_picks("the profile of a structural member"),
    };
    reader.out.members.push(reader.feature.id.clone());
    let output = SolidOutput {
        body: Some(BodyForm::Solid),
        boolean: Some(Boolean::NewBody),
        ..SolidOutput::new()
    };
    if !one_chain(&lines) {
        let profile = cadmpeg_ir::codec_name!("sldprt:profile");
        native_options.insert(profile, NativeOption::OrderedSelection(section));
        let name = cadmpeg_core::nonblank_literal!("sldprt:structural_member");
        return FeatureOperation::ImplicitSweep(Box::new(ImplicitSweep {
            spine: Some(path),
            native_options,
            ..ImplicitSweep::new(ImplicitSection::Native(name), SpineLimits::new(), output)
        }));
    }
    FeatureOperation::Sweep(Box::new(Sweep {
        native_options,
        ..Sweep::new(
            SweepSection::Profile(section),
            path,
            SweepControls::new(),
            SpineLimits::new(),
            output,
        )
    }))
}

#[derive(Default)]
pub(super) struct LoftLosses {
    sections: Vec<(FeatureId, String)>,
    order: Vec<(FeatureId, usize)>,
    guides: Vec<(FeatureId, String)>,
    short_forms: Vec<FeatureId>,
    guide_profiles: Vec<FeatureId>,
}

impl LoftLosses {
    pub(super) fn notes(&self) -> Vec<LossNote> {
        let sections = self.sections.iter().map(|(feature, clause)| {
            SldprtLossCode::FeatureLoftSectionsUnresolved.note_about(feature, clause)
        });
        let order = self.order.iter().map(|(feature, count)| {
            SldprtLossCode::FeatureLoftSectionOrderAssumed.note_about(
                feature,
                format_args!("the loft takes its {count} sections in stored order"),
            )
        });
        let guides = self.guides.iter().map(|(feature, reason)| {
            SldprtLossCode::FeatureLoftGuidesUnresolved.note_about(
                feature,
                format_args!("the loft keeps no guide curves: {reason}"),
            )
        });
        let short_forms = SldprtLossCode::FeatureComponentSourceFormAssumed.notes_about(
            &self.short_forms,
            "the loft reads a section or a guide through a component source record at child prefix \
             +41, a section tail or a guide tail of eight zero bytes, the component-reference \
             tail, or the header-word source placement",
        );
        let guide_profiles = SldprtLossCode::FeatureLoftGuideProfileAssumed.notes_about(
            &self.guide_profiles,
            "the loft names a guide from a component profile source",
        );
        sections
            .chain(order)
            .chain(guides)
            .chain(short_forms)
            .chain(guide_profiles)
            .collect()
    }
}

fn names_a_sketch<O: MemberOrder>(path: &Selection<O>) -> bool {
    let Picks::Named(picks) = &path.picks else {
        return false;
    };
    picks
        .as_slice()
        .iter()
        .any(|pick| matches!(pick.target, PickTarget::Sketch(_)))
}

fn stored_loft(reader: &mut Reader<'_>) -> Option<(Vec<Section>, Vec<Guide>)> {
    let context = reader.context;
    let stored = context.read.objects.lofts.get(&reader.record.id)?;
    let feature = reader.feature.id.clone();
    let records = match &stored.sections {
        Ok(records) => records,
        Err(reason) => {
            let clause = format!("keeps no sections: {reason}");
            reader.out.lofts.sections.push((feature.clone(), clause));
            reader.out.lofts.guides.push((feature, reason.clone()));
            return None;
        }
    };
    if stored.short_form {
        reader.out.lofts.short_forms.push(feature.clone());
    }
    let mut sections = Vec::new();
    let mut unread = Vec::new();
    for (section_number, record) in (1_usize..).zip(records) {
        let profile = match record {
            Ok(record) => reader
                .sketch(record)
                .ok_or_else(|| format!("section record {record} names no sketch of the design")),
            Err(reason) => Err(reason.clone()),
        };
        sections.push(Section::of(profile.unwrap_or_else(|reason| {
            unread.push(format!("section {section_number}: {reason}"));
            reader.unread_picks("the sections of a loft")
        })));
    }
    if !unread.is_empty() {
        let clause = format!(
            "the loft keeps {} of its {} sections unread: {}",
            unread.len(),
            records.len(),
            unread.join("; ")
        );
        reader.out.lofts.sections.push((feature.clone(), clause));
    }
    note_order(reader, &sections);
    let guides = stored_guides(reader, stored);
    Some((sections, guides))
}

/// Note the assumed order of the sections of a loft, where it has more than two.
fn note_order(reader: &mut Reader<'_>, sections: &[Section]) {
    if sections.len() > usize::from(MIN_SECTIONS) {
        let feature = reader.feature.id.clone();
        reader.out.lofts.order.push((feature, sections.len()));
    }
}

/// The guides that the lanes of the loft store.
fn stored_guides(reader: &mut Reader<'_>, stored: &LoftOperands) -> Vec<Guide> {
    let feature = reader.feature.id.clone();
    match &stored.guides {
        Ok(records) => {
            let mut named_profile = false;
            let mut contours = reader
                .context
                .read
                .guide_contours(reader.record)
                .into_iter();
            let guides = records
                .iter()
                .map(|record| {
                    let contour = contours.next().flatten().filter(|_| record.is_none());
                    let path = match record {
                        Some(Ok(sketch)) => match reader.chain(sketch) {
                            Some(path) if names_a_sketch(&path) => {
                                named_profile = true;
                                path
                            }
                            _ => reader.unread_picks("the guide curves of a loft"),
                        },
                        // A group can be one contour of a sketch.
                        Some(Err(_)) | None => contour
                            .and_then(|(sketch, curves)| reader.curves_of(sketch, curves))
                            .unwrap_or_else(|| reader.unread_picks("the guide curves of a loft")),
                    };
                    Guide::new(path)
                })
                .collect();
            if named_profile {
                reader.out.lofts.guide_profiles.push(feature);
            }
            guides
        }
        Err(reason) => {
            reader
                .out
                .lofts
                .guides
                .push((feature, (*reason).to_owned()));
            Vec::new()
        }
    }
}

/// The sections that the object of the loft lists, where the lanes of the loft
/// do not name each one.
fn walked_loft(reader: &mut Reader<'_>) -> Option<(Vec<Section>, Vec<Guide>)> {
    let read = reader.context.read;
    let stored = read.objects.lofts.get(&reader.record.id);
    if let Some(Ok(records)) = stored.map(|stored| &stored.sections) {
        let named = |record: &Result<String, String>| matches!(record, Ok(record) if reader.sketch_of(record).is_some());
        if records.iter().all(named) {
            return None;
        }
    }
    let items = read
        .listed(reader.record, ExactProfiles::reference_lists)
        .first()?
        .items
        .as_deref()?;
    let sections = items.iter().map(|item| reader.members(item.as_ref()?));
    let sections = sections.collect::<Option<Vec<_>>>()?;
    if sections.len() < usize::from(MIN_SECTIONS) {
        return None;
    }
    let sections = sections.into_iter().map(|picks| {
        let picks = named(picks.into_iter().map(Some))?;
        Some(Section::of(reader.selection(picks)))
    });
    let sections = sections.collect::<Option<Vec<_>>>()?;
    note_order(reader, &sections);
    let walked = read.loft_guides(reader.record);
    let unstored = stored.is_none_or(|stored| stored.guides.is_err());
    let guides = if let Some(walked) = walked.filter(|_| unstored) {
        let paths = walked.into_iter().map(|guide| {
            let picks = reader.members(guide?)?;
            named(picks.into_iter().map(Some))
        });
        let paths = paths.collect::<Vec<_>>();
        let paths = paths.into_iter().map(|picks| match picks {
            Some(picks) => reader.selection(picks),
            None => reader.unread_picks("the guide curves of a loft"),
        });
        paths.map(Guide::new).collect()
    } else if let Some(stored) = stored {
        if stored.guide_short_form {
            let feature = reader.feature.id.clone();
            reader.out.lofts.short_forms.push(feature);
        }
        stored_guides(reader, stored)
    } else {
        let reason = "the lanes of the loft state no guides".to_owned();
        let feature = reader.feature.id.clone();
        reader.out.lofts.guides.push((feature, reason));
        Vec::new()
    };
    Some((sections, guides))
}

/// The sections of a boundary feature in its first direction, and those in its
/// second one. One curve in the second direction is a guide.
fn boundary(reader: &mut Reader<'_>) -> Option<(Vec<Section>, Vec<Section>, Vec<Guide>)> {
    let [first, second] = reader.context.read.boundary_directions(reader.record)?;
    let first = boundary_sections(reader, first)?;
    if first.len() < usize::from(MIN_SECTIONS) {
        return None;
    }
    let [only] = second else {
        let cross = boundary_sections(reader, second)?;
        note_order(reader, &first);
        note_order(reader, &cross);
        return Some((first, cross, Vec::new()));
    };
    note_order(reader, &first);
    let picks = reader.members(only.curve.as_ref()?)?;
    let picks = named(picks.into_iter().map(Some))?;
    let guide = Guide {
        tangency: boundary_condition(reader, only),
        ..Guide::new(reader.selection(picks))
    };
    Some((first, Vec::new(), vec![guide]))
}

fn boundary_sections(reader: &mut Reader<'_>, walked: &[BoundarySection]) -> Option<Vec<Section>> {
    let sections = walked.iter().map(|walked| {
        let picks = reader.members(walked.curve.as_ref()?)?;
        let picks = named(picks.into_iter().map(Some))?;
        let mut section = Section::of(reader.selection(picks));
        section.condition = boundary_condition(reader, walked);
        Some(section)
    });
    sections.collect()
}

/// How a boundary surface meets the section `walked`. The words of a contact
/// that no condition is known for stay native.
fn boundary_condition(
    reader: &mut Reader<'_>,
    walked: &BoundarySection,
) -> Option<SectionCondition> {
    let Some(condition) = walked.condition else {
        reader.unread("how a boundary feature meets a section");
        return None;
    };
    let faces = reader
        .listed(&walked.faces)
        .filter(|faces| !faces.is_empty());
    let faces = faces.and_then(|picks| named(picks.into_iter().map(Some)));
    let faces = faces.map(|picks| Support::Faces(reader.selection(picks)));
    if !walked.faces.is_empty() && faces.is_none() {
        reader.unread("the faces that a boundary feature meets");
    }
    if let (CONTACT_TANGENT, Some(direction)) = (condition, &walked.direction) {
        return Some(SectionCondition::Direction {
            direction: contact_direction(reader, direction),
            angle: None,
            weight: None,
        });
    }
    match condition {
        CONTACT_FREE => Some(SectionCondition::Free { support: faces }),
        CONTACT_TANGENT => Some(SectionCondition::Tangent {
            support: Some(faces.unwrap_or(Support::Computed)),
            weight: None,
            flip: None,
        }),
        _ => {
            reader.unread("how a boundary feature meets a section");
            None
        }
    }
}

/// The direction in which a boundary surface leaves a section: a stored vector, or the normal of
/// the plane that the contact names.
fn contact_direction(
    reader: &mut Reader<'_>,
    walked: &ContactDirection,
) -> Construction<kinds::Direction> {
    const DIRECTION: &str = "the direction in which a boundary feature leaves a section";
    let entity = match walked {
        ContactDirection::Vector([x, y, z]) => {
            return match UnitVector3::new(Vector3::new(*x, *y, *z)) {
                Some(vector) => Construction::new(Vec::new(), Some(vector)),
                None => reader.unread_construction(DIRECTION),
            };
        }
        ContactDirection::Reference(entity) => entity,
    };
    let plane = entity
        .as_ref()
        .filter(|entity| matches!(entity, WalkedEntity::Datum(_) | WalkedEntity::Face(_)));
    let picks = plane.and_then(|plane| named(std::iter::once(reader.entity(plane))));
    match picks {
        Some(picks) => whole_through(Relation::Perpendicular, reader.selection(picks)),
        None => reader.unread_construction(DIRECTION),
    }
}

pub(super) fn loft(mut reader: Reader<'_>) -> FeatureOperation {
    let net = reader.record.input_class.as_deref() == Some("moNetBlend_c");
    let directions = net.then(|| boundary(&mut reader)).flatten();
    let crossed = directions.is_some();
    let (read, cross) = match directions {
        Some((first, second, guides)) => (Some((first, guides)), second),
        None => (None, Vec::new()),
    };
    let read = read
        .or_else(|| walked_loft(&mut reader))
        .or_else(|| stored_loft(&mut reader));
    let (sections, guides) = read.unwrap_or_else(|| {
        let unread = Section::of(reader.unread_picks("the sections of a loft"));
        (vec![unread.clone(), unread], Vec::new())
    });
    if net && !crossed {
        reader.unread("the second-direction curves of a boundary feature");
    }
    // An object whose every reference is part of a section, a guide or a connector names no spine.
    let read = reader.context.read;
    let covered = if net {
        crossed && read.covers_boundary(reader.record)
    } else {
        read.loft_guides(reader.record).is_some()
    };
    if !covered {
        reader.unread("the spine of a loft");
    }
    FeatureOperation::Loft(Box::new(Loft {
        sections,
        cross,
        guides,
        ..Loft::new(LoftShape::new(), reader.lofted())
    }))
}

pub(super) fn rib(mut reader: Reader<'_>) -> FeatureOperation {
    let profile = reader
        .profile_sketch()
        .map(|sketch| Reader::picked(PickTarget::Sketch(sketch)));
    let words = match reader.context.read.surface_words(reader.record) {
        Some(SurfaceWords::Rib { flags }) => {
            reader.out.rib_words.push(reader.feature.id.clone());
            Some(flags)
        }
        _ => {
            reader.unread("the side and the direction of a rib");
            None
        }
    };
    let stated = |bit: u32| words.map(|words| words & bit != 0);
    let value = reader.size(&LENGTH, PositiveLength::new, "the thickness of a rib");
    let thickness = match stated(RIB_BOTH_SIDES) {
        Some(true) => value.map(Thickness::Symmetric),
        side => {
            if side.is_some() {
                reader.unread("the side of a rib");
            }
            Some(Thickness::OneSide { value, side: None })
        }
    };
    let growth = stated(RIB_NORMAL).map(|normal| {
        if normal {
            RibGrowth::Normal
        } else {
            RibGrowth::InPlane
        }
    });
    let boolean = match source_boolean(reader.record) {
        Some(SourceBoolean::NewBody) => Some(Boolean::NewBody),
        Some(SourceBoolean::Apply(op)) => reader.boolean(Some(&op), true, OWN_BOOLEAN_FIELD),
        None if reader.record.properties.contains_key("Operation") => {
            reader.unread("the operation of a rib");
            None
        }
        None => {
            if reader.body {
                reader.inferred(OWN_BOOLEAN_FIELD);
            }
            reader.boolean(Some(&BooleanOp::Join), true, OWN_BOOLEAN_FIELD)
        }
    };
    FeatureOperation::Rib(Box::new(Rib {
        thickness,
        growth,
        flipped: stated(RIB_FLIPPED).map(Dimension::Literal),
        draft: reader.named_size("D3", &ANGLE, Angle::new),
        boolean,
        ..Rib::new(profile.unwrap_or_else(|| reader.unread_picks("the sketch of a rib")))
    }))
}

#[cfg(test)]
mod tests {
    use super::{law, SweepTwist};
    use cadmpeg_ir::scalar::Angle;

    #[test]
    fn an_angle_that_the_solid_does_not_show_stays_unread() {
        let quarter = Angle::QUARTER_TURN;
        for (angle, helix, read) in [
            (quarter, None, (true, Some(quarter))),
            (quarter, Some(false), (true, Some(quarter))),
            (quarter, Some(true), (true, None)),
            (Angle::ZERO, None, (true, Some(Angle::ZERO))),
            (Angle::ZERO, Some(true), (true, Some(Angle::ZERO))),
            (Angle::ZERO, Some(false), (false, None)),
        ] {
            for assumed in [true, false] {
                assert_eq!(law(SweepTwist::Angle(angle), helix, assumed), read);
            }
        }
    }

    #[test]
    fn options_that_state_no_twist_take_the_assumed_law() {
        let zero = (true, Some(Angle::ZERO));
        assert_eq!(law(SweepTwist::Unstated, None, true), zero);
        assert_eq!(law(SweepTwist::Unstated, Some(true), true), zero);
        assert_eq!(law(SweepTwist::Unstated, Some(false), false), (false, None));
        for assumed in [true, false] {
            assert_eq!(law(SweepTwist::Conflicting, None, assumed), (true, None));
        }
    }
}
