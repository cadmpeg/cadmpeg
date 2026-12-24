// SPDX-License-Identifier: Apache-2.0
//! The picks that no current state of the part holds (§5.3, §5.8).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{
    AnyConstruction, Construction, ConstructionKind, InputReference,
};
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{FeatureId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::body::{
    PatternSeeds, ScaleFactors, SplitMode, SplitTool, TransformStep,
};
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::ops::dressup::{FilletSet, FilletSize, HolePositions, StationAt};
use cadmpeg_ir::design::ops::shared::{Limit, Locus, PatternLayout, Span};
use cadmpeg_ir::design::ops::sheet_metal::{
    BendSet, ConnectBetween, FlangeHeight, SheetMetalKind, StampForm, StampOutline,
};
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, EntityForm, SketchPlane};
use cadmpeg_ir::design::ops::surface::{
    CircleMode, CurveDefinition, FaceReference, ImplicitSection, LineMode, PatchBounds,
};
use cadmpeg_ir::design::ops::swept::{
    ExtrudeDirection, HelixStart, Seam, SectionForm, Spine, SpineLimits, SweepSection,
};
use cadmpeg_ir::design::options::{NativeOption, ProjectionDirection, SectionCondition, Support};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, Members, NativeOwner, PickTarget, Picked, Picks, Selection,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::CadIr;

use super::binding::shapes::native_options;
use super::current;
use super::names::held;
use super::selections::{picked_record, unread};
use crate::loss::CatiaLossCode;

/// Pick by its record each target in the current geometry that belongs to a
/// feature on which no current state depends. A member of an unordered
/// container can also pick such a datum or sketch, which has no result.
/// Returns the loss that counts the states without a transferred body.
pub(super) fn settle(ir: &mut CadIr) -> Result<Option<LossNote>, CodecError> {
    if ir
        .design
        .scopes
        .first()
        .is_none_or(|scope| scope.current.is_empty())
    {
        return Ok(None);
    }
    let untransferred = current::unstated_positions(ir);
    state(ir, &untransferred);
    let (mut ordered, mut unordered) = (BTreeSet::new(), BTreeSet::new());
    for container in &ir.design.containers {
        let (members, listed) = match container {
            Container::Ordered { members, .. } => (members.iter().collect(), &mut ordered),
            Container::Unordered { members, .. } => {
                (members.iter().collect::<Vec<_>>(), &mut unordered)
            }
            Container::Unstated { .. } => continue,
        };
        listed.extend(members.into_iter().filter_map(|member| match member {
            Member::Feature(feature) => Some(feature.clone()),
            Member::Container(_) => None,
        }));
    }
    let mut records = Records::new(ir);
    let dependencies = ir.design_dependencies().map_err(CodecError::malformed)?;
    let states = ir.design.scopes.iter().take(1).flat_map(|it| &it.current);
    let current_held = held(ir, &dependencies, states.map(|state| &state.at));
    let Outside { all, with_result } = outside(ir, &current_held)?;
    records.outside = all;
    records.at = Anchor::Input;
    records.members(ir, &ordered)?;
    records.outside = with_result;
    records.at = Anchor::Current;
    records.members(ir, &unordered)?;
    Ok((!untransferred.is_empty()).then(|| {
        CatiaLossCode::DesignResultUntransferred.note(format!(
            "{} current state(s) of a body, an ordered set, or a member of an unordered set are stated without a body, because no transferred body is their result",
            untransferred.len()
        ))
    }))
}

/// Add a current state without a body at each of `positions`.
fn state(ir: &mut CadIr, positions: &[Position]) {
    if let Some(scope) = ir.design.scopes.first_mut() {
        let states = positions.iter().cloned().map(current::without_bodies);
        scope.current.extend(states);
    }
}

/// The features on which no current state of the part depends.
struct Outside {
    all: BTreeSet<FeatureId>,
    /// Those that have a result.
    with_result: BTreeSet<FeatureId>,
}

fn outside(ir: &CadIr, held: &BTreeSet<FeatureId>) -> Result<Outside, CodecError> {
    let mut outside = Outside {
        all: BTreeSet::new(),
        with_result: BTreeSet::new(),
    };
    for feature in &ir.design.features {
        if held.contains(&feature.id) {
            continue;
        }
        outside.all.insert(feature.id.clone());
        if !ir
            .is_stateless(&feature.id, None)
            .map_err(CodecError::malformed)?
        {
            outside.with_result.insert(feature.id.clone());
        }
    }
    Ok(outside)
}

/// The owners and the records of the design's sketches and of their entities.
struct Records {
    sketches: BTreeMap<SketchId, FeatureId>,
    /// The record of each sketch.
    declarations: BTreeMap<SketchId, String>,
    entities: BTreeMap<SketchEntityId, (SketchId, Option<String>)>,
    /// The features whose picks change to the records of their targets.
    outside: BTreeSet<FeatureId>,
    /// The anchor of a selection that keeps no target.
    at: Anchor,
}

impl Records {
    fn new(ir: &CadIr) -> Self {
        let sketches = ir
            .design
            .sketches
            .iter()
            .map(|sketch| (sketch.id.clone(), sketch.owner.clone()))
            .collect::<BTreeMap<_, _>>();
        let declarations = ir
            .design
            .features
            .iter()
            .filter_map(
                |feature| match (&feature.definition.operation, &feature.native_ref) {
                    (FeatureOperation::Sketch(sketch), Some(record)) => {
                        Some((sketch.clone(), record.as_str().to_owned()))
                    }
                    _ => None,
                },
            )
            .collect();
        let entities = ir
            .design
            .sketch_entities
            .iter()
            .map(|entity| {
                let record = entity.native_ref.as_ref().map(|it| it.as_str().to_owned());
                (entity.id.clone(), (entity.sketch.clone(), record))
            })
            .collect();
        Self {
            sketches,
            declarations,
            entities,
            outside: BTreeSet::new(),
            at: Anchor::Current,
        }
    }

    /// The selections of `features` and of the sketches that they own.
    fn members(
        &mut self,
        ir: &mut CadIr,
        features: &BTreeSet<FeatureId>,
    ) -> Result<(), CodecError> {
        for feature in &mut ir.design.features {
            if features.contains(&feature.id) {
                self.operation(&mut feature.definition.operation)?;
            }
        }
        let mut sketches = BTreeSet::new();
        for sketch in &mut ir.design.sketches {
            if !features.contains(&sketch.owner) {
                continue;
            }
            sketches.insert(&sketch.id);
            if let SketchPlane::Placed(plane) = &mut sketch.plane {
                self.construction(plane)?;
            }
        }
        for entity in &mut ir.design.sketch_entities {
            if let EntityDefinition::Defined { form, .. } = &mut entity.definition {
                if let EntityForm::Derived(derivation) = &mut **form {
                    if sketches.contains(&entity.sketch) {
                        self.selection(&mut derivation.source)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// The fields of `operation` that can select a datum or a sketch.
    fn operation(&mut self, operation: &mut FeatureOperation) -> Result<(), CodecError> {
        match operation {
            FeatureOperation::Extrude(extrude) => {
                self.selection(&mut extrude.profile)?;
                if let Some(ExtrudeDirection::Along { direction, .. }) = &mut extrude.direction {
                    self.construction(direction)?;
                }
                if let Some(Span::Between { start, end }) = &mut extrude.span {
                    self.limit(start)?;
                    self.limit(end)?;
                }
            }
            FeatureOperation::Revolve(revolve) => {
                self.selection(&mut revolve.profile)?;
                self.constructions(&mut revolve.axis)?;
            }
            FeatureOperation::Sweep(sweep) => {
                if let SweepSection::Profile(profile) = &mut sweep.section {
                    self.selection(profile)?;
                }
                self.selection(&mut sweep.path)?;
                for guide in &mut sweep.guides {
                    self.selection(&mut guide.path)?;
                }
                self.limits(&mut sweep.limits)?;
            }
            FeatureOperation::Rib(rib) => self.selection(&mut rib.profile)?,
            FeatureOperation::Hole(hole) => {
                if let HolePositions::Points { points, .. } = &mut hole.positions {
                    self.selection(points)?;
                }
                if let Some(extent) = &mut hole.extent {
                    self.limit(extent)?;
                }
            }
            FeatureOperation::Draft(draft) => self.constructions(&mut draft.neutral)?,
            FeatureOperation::Split(split) => match &mut split.mode {
                SplitMode::ByTools { targets, tools, .. } => {
                    self.selections(targets)?;
                    match tools {
                        SplitTool::Plane(plane) => self.construction(plane)?,
                        SplitTool::Geometry { tools, .. } => self.selection(tools)?,
                        SplitTool::Silhouette(_) => {}
                    }
                }
                SplitMode::Mutual { elements, .. } => self.selection(elements)?,
            },
            FeatureOperation::Datum(datum) => match &mut datum.element {
                DatumElement::Points(points) => {
                    for point in points {
                        self.construction(point)?;
                    }
                }
                DatumElement::Axis(axis) => self.construction(axis)?,
                DatumElement::Plane(plane) => self.construction(plane)?,
                DatumElement::Frame(frame) => self.construction(frame)?,
            },
            FeatureOperation::Pattern(pattern) => {
                if let PatternSeeds::Bodies { bodies, .. } = &mut pattern.seeds {
                    self.selection(bodies)?;
                }
                match &mut pattern.layout {
                    PatternLayout::Linear(linear) => {
                        self.construction(&mut linear.first.direction)?;
                        if let Some(second) = &mut linear.second {
                            self.construction(&mut second.direction)?;
                        }
                    }
                    PatternLayout::Circular(circular) => self.construction(&mut circular.axis)?,
                    PatternLayout::Mirror(mirror) => self.construction(&mut mirror.plane)?,
                    PatternLayout::Points { points, reference } => {
                        self.selection(points)?;
                        if let Some(Locus::Point(point)) = reference {
                            self.construction(point)?;
                        }
                    }
                    _ => {}
                }
            }
            FeatureOperation::ImplicitSweep(sweep) => {
                self.section(&mut sweep.section)?;
                self.selections(&mut sweep.spine)?;
                self.limits(&mut sweep.limits)?;
            }
            FeatureOperation::Loft(loft) => {
                for section in &mut loft.sections {
                    if let SectionForm::Profile(profile) = &mut section.form {
                        self.selection(profile)?;
                    }
                    if let Some(Seam::Vertex(point)) = &mut section.seam {
                        self.selection(point)?;
                    }
                    self.condition(&mut section.condition)?;
                }
                for guide in &mut loft.guides {
                    self.selection(&mut guide.path)?;
                }
                if let Some(Spine::Path { path, .. }) = &mut loft.spine {
                    self.selection(path)?;
                }
            }
            FeatureOperation::TransformBodies(transform) => {
                self.selection(&mut transform.bodies)?;
                for step in &mut transform.transformation.steps {
                    self.step(step)?;
                }
            }
            FeatureOperation::Patch(patch) => {
                if let PatchBounds::Loops { outer, inner } = &mut patch.bounds {
                    for edge in outer.iter_mut().chain(inner.iter_mut().flatten()) {
                        self.selection(&mut edge.curve)?;
                        self.condition(&mut edge.condition)?;
                    }
                }
            }
            FeatureOperation::Knit(knit) => self.selection(&mut knit.elements)?,
            FeatureOperation::Extract(extract) => self.selection(&mut extract.source)?,
            FeatureOperation::TemplateInstance(instance) => {
                for input in &mut instance.inputs {
                    self.selection(&mut input.reference)?;
                }
            }
            FeatureOperation::Extend(extend) => self.selection(&mut extend.edges)?,
            FeatureOperation::Offset(offset) => {
                for set in &mut offset.sets {
                    self.selection(&mut set.faces)?;
                }
            }
            FeatureOperation::Fillet(fillet) => {
                for set in &mut fillet.sets {
                    match set {
                        FilletSet::Faces { first, second, .. } => {
                            self.selection(&mut first.faces)?;
                            self.selection(&mut second.faces)?;
                        }
                        FilletSet::Edges { section, .. } => {
                            if let Some(FilletSize::Variable(stations)) = &mut section.size {
                                for station in &mut stations.points {
                                    if let StationAt::Point(point) = &mut station.at {
                                        self.construction(point)?;
                                    }
                                }
                            }
                        }
                        FilletSet::FullRound { .. } => {}
                    }
                }
            }
            FeatureOperation::Curve(curve) => self.curve(&mut curve.definition)?,
            FeatureOperation::SheetMetal(sheet) => self.sheet(&mut sheet.kind)?,
            _ => {}
        }
        for option in native_options(operation)
            .into_iter()
            .flat_map(|options| options.values_mut())
        {
            if let NativeOption::OrderedSelection(records) = option {
                self.selection(records)?;
            }
        }
        Ok(())
    }

    fn sheet(&mut self, kind: &mut SheetMetalKind) -> Result<(), CodecError> {
        match kind {
            SheetMetalKind::Wall { profile, .. } => self.selection(profile),
            SheetMetalKind::ContourFlange {
                profile, extent, ..
            } => {
                self.selection(profile)?;
                if let Some(Span::Between { start, end }) = extent {
                    self.limit(start)?;
                    self.limit(end)?;
                }
                Ok(())
            }
            SheetMetalKind::Flange(flange) => {
                self.selection(&mut flange.edges)?;
                self.selections(&mut flange.outline)?;
                match &mut flange.height {
                    Some(FlangeHeight::UpTo { target, .. }) => self.selection(target),
                    _ => Ok(()),
                }
            }
            SheetMetalKind::Bend { line, .. } => self.selection(line),
            SheetMetalKind::Connect {
                between: ConnectBetween::Apart(sides),
                ..
            } => {
                for side in sides {
                    self.selection(side)?;
                }
                Ok(())
            }
            SheetMetalKind::Unfold { fixed, bends } => {
                self.selections(fixed)?;
                self.bend_set(bends)
            }
            SheetMetalKind::Refold { bends } => self.bend_set(bends),
            SheetMetalKind::ExtrudedHole { bore, .. } => self.outline(bore),
            SheetMetalKind::Stamp { form, .. } => match form {
                StampForm::Raised { outline, .. } => self.outline(outline),
                StampForm::Bead { path, .. } => self.selection(path),
                StampForm::Louver {
                    profile, open_edge, ..
                } => {
                    self.selection(profile)?;
                    self.selection(open_edge)
                }
                StampForm::StiffeningRib { bend, at, .. } => {
                    self.selection(bend)?;
                    self.construction(at)
                }
                StampForm::Bridge { .. } => Ok(()),
            },
            _ => Ok(()),
        }
    }

    fn bend_set(&mut self, bends: &mut Option<BendSet>) -> Result<(), CodecError> {
        if let Some(BendSet::Selected(selected)) = bends {
            self.selection(selected)?;
        }
        Ok(())
    }

    fn outline(&mut self, outline: &mut StampOutline) -> Result<(), CodecError> {
        match outline {
            StampOutline::Profile(profile) => self.selection(profile),
            StampOutline::Circle { center, .. } => self.construction(center),
        }
    }

    fn limit(&mut self, limit: &mut Limit<Length>) -> Result<(), CodecError> {
        match limit {
            Limit::ToPlane(plane) => self.construction(plane),
            Limit::ToGeometry { target, .. } => self.selection(target),
            _ => Ok(()),
        }
    }

    fn limits(&mut self, limits: &mut SpineLimits) -> Result<(), CodecError> {
        self.selections(&mut limits.start)?;
        self.selections(&mut limits.end)
    }

    fn section(&mut self, section: &mut ImplicitSection) -> Result<(), CodecError> {
        match section {
            ImplicitSection::Line { mode, .. } => match mode {
                LineMode::TwoGuides { first, second } => {
                    self.selection(first)?;
                    self.selection(second)
                }
                LineMode::Surface {
                    guide, reference, ..
                } => {
                    self.selection(guide)?;
                    match reference {
                        FaceReference::Faces(faces) => self.selection(faces),
                        FaceReference::Adjacent { .. } => Ok(()),
                    }
                }
                LineMode::Direction {
                    guide, direction, ..
                } => {
                    self.selection(guide)?;
                    self.construction(direction)
                }
                _ => Ok(()),
            },
            ImplicitSection::Circle(CircleMode::CenterRadius { center, .. }) => {
                self.selection(center)
            }
            _ => Ok(()),
        }
    }

    fn condition(&mut self, condition: &mut Option<SectionCondition>) -> Result<(), CodecError> {
        match condition {
            Some(
                SectionCondition::Free {
                    support: Some(Support::Faces(faces)),
                }
                | SectionCondition::Tangent {
                    support: Some(Support::Faces(faces)),
                    ..
                }
                | SectionCondition::Curvature {
                    support: Some(Support::Faces(faces)),
                    ..
                },
            ) => self.selection(faces),
            _ => Ok(()),
        }
    }

    fn step(&mut self, step: &mut TransformStep) -> Result<(), CodecError> {
        match step {
            TransformStep::Translate { direction, .. } => self.construction(direction),
            TransformStep::PointToPoint { from, to } => {
                self.construction(from)?;
                self.construction(to)
            }
            TransformStep::Rotate { axis, .. } => self.construction(axis),
            TransformStep::FrameToFrame { from, to } => {
                self.construction(from)?;
                self.construction(to)
            }
            TransformStep::Scale { center, factors } => {
                if let Some(Locus::Point(point)) = center {
                    self.construction(point)?;
                }
                match factors {
                    Some(ScaleFactors::PerAxis {
                        frame: Some(frame), ..
                    }) => self.construction(frame),
                    _ => Ok(()),
                }
            }
            _ => Ok(()),
        }
    }

    fn curve(&mut self, curve: &mut CurveDefinition) -> Result<(), CodecError> {
        match curve {
            CurveDefinition::Spline(spline) => {
                for point in &mut spline.points {
                    self.construction(&mut point.point)?;
                    self.constructions(&mut point.tangent)?;
                }
                self.selections(&mut spline.support)
            }
            CurveDefinition::Helix(helix) => {
                self.construction(&mut helix.placement)?;
                match &mut helix.start {
                    Some(HelixStart::Point(point)) => self.construction(point),
                    _ => Ok(()),
                }
            }
            CurveDefinition::Projection {
                source,
                onto,
                direction,
            } => {
                self.selection(source)?;
                self.selection(onto)?;
                match direction {
                    Some(ProjectionDirection::Along(direction)) => self.construction(direction),
                    _ => Ok(()),
                }
            }
            CurveDefinition::Intersection { first, second } => {
                self.selection(first)?;
                self.selection(second)
            }
            CurveDefinition::Bridge { ends } => {
                for end in ends {
                    self.selection(&mut end.curve)?;
                    self.constructions(&mut end.at)?;
                }
                Ok(())
            }
            CurveDefinition::Constructed(arc) | CurveDefinition::Corner { arc, .. } => {
                self.construction(arc)
            }
            CurveDefinition::Combined { first, second, .. } => {
                self.selection(&mut first.curve)?;
                self.selection(&mut second.curve)
            }
            CurveDefinition::Offset { curve, support, .. } => {
                self.selection(curve)?;
                self.selection(support)
            }
            CurveDefinition::Smoothed { curve, .. } => self.selection(curve),
            _ => Ok(()),
        }
    }

    fn selections<O: MemberOrder>(
        &mut self,
        selection: &mut Option<Selection<O>>,
    ) -> Result<(), CodecError> {
        selection
            .as_mut()
            .map_or(Ok(()), |selection| self.selection(selection))
    }

    fn constructions<K: ConstructionKind>(
        &mut self,
        construction: &mut Option<Construction<K>>,
    ) -> Result<(), CodecError> {
        construction
            .as_mut()
            .map_or(Ok(()), |construction| self.construction(construction))
    }

    fn construction<K: ConstructionKind>(
        &mut self,
        construction: &mut Construction<K>,
    ) -> Result<(), CodecError> {
        for input in &mut construction.inputs {
            match &mut input.reference {
                Some(InputReference::Picks(picks)) => self.selection(picks)?,
                Some(InputReference::Built(built)) => match built.as_mut() {
                    AnyConstruction::Point(built) => self.construction(built)?,
                    AnyConstruction::Direction(built) => self.construction(built)?,
                    AnyConstruction::Axis(built) => self.construction(built)?,
                    AnyConstruction::Plane(built) => self.construction(built)?,
                    AnyConstruction::Frame(built) => self.construction(built)?,
                    AnyConstruction::Curve(built) => self.construction(built)?,
                },
                None => {}
            }
        }
        Ok(())
    }

    fn selection<O: MemberOrder>(
        &mut self,
        selection: &mut Selection<O>,
    ) -> Result<(), CodecError> {
        if selection.at != Anchor::Current {
            return Ok(());
        }
        let settled = match &mut selection.picks {
            Picks::Named(picks) => self.members_of(picks)?,
            Picks::Rule {
                terms, excluded, ..
            } => {
                let mut all_native = !terms.is_empty() || !excluded.is_empty();
                let mut is_unread = false;
                for term in terms.iter_mut().chain(excluded.iter_mut()) {
                    match self.members_of(&mut term.seeds)? {
                        Settled::Kept => all_native = false,
                        Settled::Native => {}
                        Settled::Unread => {
                            is_unread = true;
                            break;
                        }
                    }
                }
                if is_unread {
                    Settled::Unread
                } else if all_native {
                    Settled::Native
                } else {
                    Settled::Kept
                }
            }
            Picks::Unread => return Ok(()),
        };
        match settled {
            Settled::Kept => {}
            Settled::Native => selection.at = self.at.clone(),
            Settled::Unread => *selection = unread(self.at.clone()),
        }
        Ok(())
    }

    fn members_of<O: MemberOrder>(
        &self,
        members: &mut Members<Picked, O>,
    ) -> Result<Settled, CodecError> {
        if !members.as_slice().iter().any(|pick| self.is_outside(pick)) {
            return Ok(Settled::Kept);
        }
        let mut picks = Vec::with_capacity(members.as_slice().len());
        for pick in members.as_slice() {
            if !self.is_outside(pick) {
                picks.push(pick.clone());
            } else if let Some(record) = self.record(pick)? {
                picks.push(record);
            } else {
                return Ok(Settled::Unread);
            }
        }
        let native = picks
            .iter()
            .all(|pick| matches!(pick.target, PickTarget::Native { .. }));
        *members = Members::new(picks).map_err(CodecError::malformed)?;
        Ok(if native {
            Settled::Native
        } else {
            Settled::Kept
        })
    }

    fn is_outside(&self, pick: &Picked) -> bool {
        let sketch = match &pick.target {
            PickTarget::Datum { feature, .. }
            | PickTarget::Feature(feature)
            | PickTarget::FeatureResult(feature) => return self.outside.contains(feature),
            PickTarget::Sketch(sketch)
            | PickTarget::SketchFrame { sketch, .. }
            | PickTarget::Native {
                within: Some(NativeOwner::Sketch(sketch)),
            } => sketch,
            PickTarget::SketchEntity(entity) => match self.entities.get(entity) {
                Some((sketch, _)) => sketch,
                None => return false,
            },
            _ => return false,
        };
        self.sketches
            .get(sketch)
            .is_some_and(|owner| self.outside.contains(owner))
    }

    /// `pick` by its record. `None` where no record states its target.
    fn record(&self, pick: &Picked) -> Result<Option<Picked>, CodecError> {
        let target = PickTarget::Native { within: None };
        if pick.native.is_some() {
            return Ok(Some(Picked {
                target,
                ..pick.clone()
            }));
        }
        let record = match &pick.target {
            PickTarget::Sketch(sketch) => self.declarations.get(sketch),
            PickTarget::SketchEntity(entity) => self
                .entities
                .get(entity)
                .and_then(|(_, record)| record.as_ref()),
            _ => None,
        };
        record
            .map(|record| picked_record(target, record))
            .transpose()
    }
}

/// What a list of picks is after each target outside the states is a record.
enum Settled {
    /// The list keeps a target.
    Kept,
    /// Each pick is a record.
    Native,
    /// A target has no record.
    Unread,
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::codec::DecodeOptions;
    use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};

    use super::*;
    use crate::design_v11::tests::{decode, entity};
    use crate::test_support::test_container::outer_container_catpart;
    use crate::test_support::test_feature_tree::{named_part, NamedEntity};

    /// A plane outside the body stays a datum pick where a current state
    /// depends on the plane, and is picked by its record where none does.
    #[test]
    fn an_unbuilt_member_picks_a_plane_by_its_record() {
        let stream = named_part(
            &[20, 5],
            vec![
                NamedEntity::new(20, "Pad"),
                NamedEntity::new(5, "Mirror").one("SymPlane", 4),
            ],
        );
        for (after, at, typed) in [(5, Anchor::Current, true), (20, Anchor::Input, false)] {
            let mut ir = decode(
                outer_container_catpart(&stream).0,
                &DecodeOptions::default(),
            )
            .ir()
            .clone();
            let feature = |of: u32| {
                ir.design
                    .features
                    .iter()
                    .position(|feature| entity(feature.id.as_str()) == of)
                    .expect("a stated feature")
            };
            let (state, mirror) = (feature(after), feature(5));
            ir.design.scopes[0].current = vec![CurrentState {
                at: Position::After(Member::Feature(ir.design.features[state].id.clone())),
                bodies: Vec::new(),
                poses: BTreeMap::new(),
                status: EvaluationStatus::Current,
                native_ref: None,
            }];
            settle(&mut ir).expect("settled picks");
            let FeatureOperation::Pattern(pattern) =
                &ir.design.features[mirror].definition.operation
            else {
                panic!("a mirror is a pattern");
            };
            let PatternLayout::Mirror(mirror) = &pattern.layout else {
                panic!("a mirror layout");
            };
            let Some(InputReference::Picks(selection)) = &mirror.plane.inputs[0].reference else {
                panic!("a picked plane");
            };
            assert_eq!(selection.at, at);
            let Picks::Named(picks) = &selection.picks else {
                panic!("a named plane");
            };
            let [pick] = picks.as_slice() else {
                panic!("one plane");
            };
            assert_eq!(matches!(pick.target, PickTarget::Datum { .. }), typed);
            assert!(pick.native.is_some());
        }
    }

    #[test]
    fn unbuilt_sheet_metal_members_rewrite_current_picks_to_native_inputs() {
        use cadmpeg_ir::design::construction::Construction;
        use cadmpeg_ir::design::feature::{Feature, FeatureDefinition};
        use cadmpeg_ir::design::ids::FeatureId;
        use cadmpeg_ir::design::ops::sheet_metal::{BendSpec, Flange, SheetMetal};
        use cadmpeg_ir::design::options::NativeOptions;

        fn pick<O: MemberOrder>() -> Selection<O> {
            let picked = picked_record(
                PickTarget::Datum {
                    feature: FeatureId::try_from("catia:test:datum#1").expect("feature id"),
                    part: None,
                },
                "catia:test:record#1",
            )
            .expect("picked");
            crate::design_v11::selections::named(Anchor::Current, vec![picked]).expect("selection")
        }
        fn assert_rewritten<O: MemberOrder>(sel: &Selection<O>) {
            assert_eq!(sel.at, Anchor::Input);
            let Picks::Named(picks) = &sel.picks else {
                panic!("expected named picks");
            };
            assert!(matches!(
                picks.as_slice(),
                [Picked {
                    target: PickTarget::Native { within: None },
                    native: Some(_),
                    ..
                }]
            ));
        }
        let empty_bend = || BendSpec {
            radius: None,
            radius_side: None,
            relief: None,
        };
        let kinds = vec![
            SheetMetalKind::Flange(Flange {
                edges: pick(),
                height: None,
                angle: None,
                width: None,
                bend: empty_bend(),
                rule: None,
                height_datum: None,
                position: None,
                corner: None,
                outline: None,
            }),
            SheetMetalKind::Connect {
                between: ConnectBetween::Apart([pick(), pick()]),
                radius: None,
                extension: None,
                double: None,
            },
            SheetMetalKind::Unfold {
                fixed: Some(pick()),
                bends: Some(BendSet::Selected(pick())),
            },
            SheetMetalKind::Refold {
                bends: Some(BendSet::Selected(pick())),
            },
            SheetMetalKind::Stamp {
                entry: None,
                form: StampForm::StiffeningRib {
                    bend: pick(),
                    at: Construction {
                        inputs: Vec::new(),
                        after: Vec::new(),
                        solution: None,
                        mode: None,
                        resolved: None,
                        resolved_in: BTreeMap::new(),
                    },
                    length: None,
                    bottom_radius: None,
                    wall_angle: None,
                    rim_radius: None,
                },
                rule: None,
            },
        ];
        let mut ir = CadIr::empty();
        let mut features = BTreeSet::new();
        for (i, kind) in kinds.into_iter().enumerate() {
            let id = FeatureId::try_from(format!("catia:test:feature#{i}")).expect("feature id");
            features.insert(id.clone());
            ir.design.features.push(Feature {
                id,
                name: None,
                suppressed: None,
                definition: FeatureDefinition {
                    operation: FeatureOperation::SheetMetal(Box::new(SheetMetal {
                        kind,
                        allowance: None,
                        native_options: NativeOptions::new(),
                        source_settings: NativeOptions::new(),
                    })),
                    assembly: None,
                    refine: None,
                    fuzzy_tolerance: None,
                },
                placement: None,
                component: None,
                driven_by: None,
                unstated: None,
                native_ref: None,
            });
        }
        let mut records = Records::new(&ir);
        let datum = FeatureId::try_from("catia:test:datum#1").expect("feature id");
        records.outside = BTreeSet::from([datum]);
        records.at = Anchor::Input;
        records
            .members(&mut ir, &features)
            .expect("settle sheet-metal picks");
        for feature in &ir.design.features {
            let FeatureOperation::SheetMetal(sheet) = &feature.definition.operation else {
                panic!("sheet metal feature");
            };
            match &sheet.kind {
                SheetMetalKind::Flange(flange) => assert_rewritten(&flange.edges),
                SheetMetalKind::Connect {
                    between: ConnectBetween::Apart(sides),
                    ..
                } => {
                    assert_rewritten(&sides[0]);
                    assert_rewritten(&sides[1]);
                }
                SheetMetalKind::Unfold { fixed, bends } => {
                    assert_rewritten(fixed.as_ref().expect("fixed"));
                    let Some(BendSet::Selected(selected)) = bends else {
                        panic!("selected bends");
                    };
                    assert_rewritten(selected);
                }
                SheetMetalKind::Refold { bends } => {
                    let Some(BendSet::Selected(selected)) = bends else {
                        panic!("selected bends");
                    };
                    assert_rewritten(selected);
                }
                SheetMetalKind::Stamp {
                    form: StampForm::StiffeningRib { bend, .. },
                    ..
                } => assert_rewritten(bend),
                other => panic!("unexpected sheet metal kind: {other:?}"),
            }
        }
    }

    #[test]
    fn an_unbuilt_rule_selection_handles_settled_results() {
        use cadmpeg_ir::design::feature::{Feature, FeatureDefinition};
        use cadmpeg_ir::design::ids::FeatureId;
        use cadmpeg_ir::design::ops::body::Extract;
        use cadmpeg_ir::design::selection::{RuleTerm, SelectionRule};

        let make_rule = |terms: Vec<Vec<Picked>>, excluded: Vec<Vec<Picked>>| {
            let wrap = |list: Vec<Vec<Picked>>| {
                list.into_iter()
                    .map(|seeds| RuleTerm {
                        rule: SelectionRule::Explicit,
                        seeds: Members::new(seeds).expect("seeds"),
                        propagation: None,
                    })
                    .collect()
            };
            Selection {
                at: Anchor::Current,
                picks: Picks::Rule {
                    terms: wrap(terms),
                    excluded: wrap(excluded),
                    resolved: None,
                },
                native: None,
            }
        };
        let outside_id = FeatureId::try_from("catia:test:outside#1").expect("id");
        let inside_id = FeatureId::try_from("catia:test:inside#1").expect("id");
        let outside_no_native =
            crate::design_v11::selections::picked(PickTarget::FeatureResult(outside_id.clone()));
        let outside_with_native = picked_record(
            PickTarget::FeatureResult(outside_id.clone()),
            "catia:test:rec#1",
        )
        .expect("picked");
        let inside = crate::design_v11::selections::picked(PickTarget::FeatureResult(inside_id));

        let cases = [
            make_rule(vec![vec![outside_no_native.clone()]], vec![]),
            make_rule(vec![vec![outside_with_native.clone()]], vec![]),
            make_rule(
                vec![vec![inside.clone(), outside_with_native.clone()]],
                vec![],
            ),
            make_rule(
                vec![vec![outside_with_native.clone()]],
                vec![vec![outside_no_native]],
            ),
            make_rule(vec![vec![outside_with_native.clone()]], vec![vec![inside]]),
            make_rule(vec![], vec![vec![outside_with_native]]),
        ];
        let mut ir = CadIr::empty();
        let mut features = BTreeSet::new();
        for (i, source) in cases.into_iter().enumerate() {
            let id = FeatureId::try_from(format!("catia:test:extract#{i}")).expect("id");
            features.insert(id.clone());
            ir.design.features.push(Feature {
                id,
                name: None,
                suppressed: None,
                definition: FeatureDefinition {
                    operation: FeatureOperation::Extract(Box::new(Extract {
                        source,
                        reversed: None,
                        native_options: cadmpeg_ir::design::options::NativeOptions::new(),
                        source_settings: cadmpeg_ir::design::options::NativeOptions::new(),
                    })),
                    assembly: None,
                    refine: None,
                    fuzzy_tolerance: None,
                },
                placement: None,
                component: None,
                driven_by: None,
                unstated: None,
                native_ref: None,
            });
        }
        let mut records = Records::new(&ir);
        records.outside = BTreeSet::from([outside_id]);
        records.at = Anchor::Input;
        records.members(&mut ir, &features).expect("settle rules");

        let source = |i: usize| match &ir.design.features[i].definition.operation {
            FeatureOperation::Extract(ext) => &ext.source,
            _ => panic!("expected extract"),
        };
        assert_eq!(source(0).at, Anchor::Input);
        assert!(matches!(source(0).picks, Picks::Unread));

        assert_eq!(source(1).at, Anchor::Input);
        let Picks::Rule { terms, .. } = &source(1).picks else {
            panic!("expected rule");
        };
        assert!(matches!(
            terms[0].seeds.as_slice(),
            [Picked {
                target: PickTarget::Native { within: None },
                ..
            }]
        ));

        assert_eq!(source(2).at, Anchor::Current);
        let Picks::Rule { terms, .. } = &source(2).picks else {
            panic!("expected rule");
        };
        let seeds = terms[0].seeds.as_slice();
        assert_eq!(seeds.len(), 2);
        assert!(seeds
            .iter()
            .any(|p| matches!(p.target, PickTarget::FeatureResult(_))));
        assert!(seeds
            .iter()
            .any(|p| matches!(p.target, PickTarget::Native { within: None })));

        assert_eq!(source(3).at, Anchor::Input);
        assert!(matches!(source(3).picks, Picks::Unread));

        assert_eq!(source(4).at, Anchor::Current);
        let Picks::Rule {
            terms, excluded, ..
        } = &source(4).picks
        else {
            panic!("expected rule");
        };
        assert!(matches!(
            terms[0].seeds.as_slice(),
            [Picked {
                target: PickTarget::Native { within: None },
                ..
            }]
        ));
        assert!(matches!(
            excluded[0].seeds.as_slice(),
            [Picked {
                target: PickTarget::FeatureResult(_),
                ..
            }]
        ));

        assert_eq!(source(5).at, Anchor::Input);
        let Picks::Rule { excluded, .. } = &source(5).picks else {
            panic!("expected rule");
        };
        assert!(matches!(
            excluded[0].seeds.as_slice(),
            [Picked {
                target: PickTarget::Native { within: None },
                ..
            }]
        ));
    }

    #[test]
    fn rolled_back_features_do_not_pull_unordered_results() {
        let stream = named_part(
            &[20, 21],
            vec![NamedEntity::new(20, "Pad"), NamedEntity::new(21, "Pad")],
        );
        let mut ir = decode(
            outer_container_catpart(&stream).0,
            &DecodeOptions::default(),
        )
        .ir()
        .clone();
        let find = |of: u32| {
            ir.design
                .features
                .iter()
                .find(|feature| entity(feature.id.as_str()) == of)
                .expect("feature")
                .id
                .clone()
        };
        let (pad1, pad2) = (find(20), find(21));
        let u1_id = FeatureId::try_from("catia:test:unordered#1").expect("id");
        let u2_id = FeatureId::try_from("catia:test:unordered#2").expect("id");
        let set_id = cadmpeg_ir::design::ids::ContainerId::try_from("catia:test:set#1")
            .expect("container id");
        ir.design.containers.push(Container::Unordered {
            id: set_id,
            name: None,
            kind: cadmpeg_ir::design::container::UnorderedKind::GeometricalSet,
            members: BTreeSet::from([
                Member::Feature(u1_id.clone()),
                Member::Feature(u2_id.clone()),
            ]),
        });
        let extract_op = |source| {
            FeatureOperation::Extract(Box::new(cadmpeg_ir::design::ops::body::Extract {
                source,
                reversed: None,
                native_options: cadmpeg_ir::design::options::NativeOptions::new(),
                source_settings: cadmpeg_ir::design::options::NativeOptions::new(),
            }))
        };
        let current_pick = |feature: &FeatureId| {
            crate::design_v11::selections::named(
                Anchor::Current,
                vec![crate::design_v11::selections::picked(
                    PickTarget::FeatureResult(feature.clone()),
                )],
            )
            .expect("selection")
        };
        for (id, source) in [
            (u1_id.clone(), current_pick(&u2_id)),
            (u2_id.clone(), unread(Anchor::Current)),
        ] {
            ir.design
                .features
                .push(cadmpeg_ir::design::feature::Feature {
                    id,
                    name: None,
                    suppressed: None,
                    definition: cadmpeg_ir::design::feature::FeatureDefinition {
                        operation: extract_op(source),
                        assembly: None,
                        refine: None,
                        fuzzy_tolerance: None,
                    },
                    placement: None,
                    component: None,
                    driven_by: None,
                    unstated: None,
                    native_ref: None,
                });
        }
        for container in &mut ir.design.containers {
            if let Container::Ordered { rollback, .. } = container {
                *rollback = Some(cadmpeg_ir::design::container::Rollback::Before(
                    Member::Feature(pad2.clone()),
                ));
            }
        }
        // Only the rolled-back Pad2 references u1 -> neither u1 nor u2 should be pulled in.
        ir.design
            .features
            .iter_mut()
            .find(|f| f.id == pad2)
            .expect("pad2")
            .definition
            .operation = extract_op(current_pick(&u1_id));
        ir.design.scopes[0].current = vec![CurrentState {
            at: Position::After(Member::Feature(pad1.clone())),
            bodies: Vec::new(),
            poses: BTreeMap::new(),
            status: EvaluationStatus::Current,
            native_ref: None,
        }];
        let mut rolled = ir.clone();
        let loss = settle(&mut rolled).expect("settle");
        assert!(loss.is_none(), "{loss:?}");
        assert!(!rolled.design.scopes[0]
            .current
            .iter()
            .any(|s| s.at == Position::After(Member::Feature(u1_id.clone()))
                || s.at == Position::After(Member::Feature(u2_id.clone()))));
        let pad2_source = match &rolled
            .design
            .features
            .iter()
            .find(|f| f.id == pad2)
            .expect("pad2")
            .definition
            .operation
        {
            FeatureOperation::Extract(ext) => &ext.source,
            _ => panic!("expected extract"),
        };
        assert_eq!(pad2_source.at, Anchor::Input);
        assert!(matches!(pad2_source.picks, Picks::Unread));

        // When held Pad1 references u1 (which references u2), design dependencies hold both,
        // so u1 stays a FeatureResult pick without adding an untransferred current state.
        ir.design
            .features
            .iter_mut()
            .find(|f| f.id == pad1)
            .expect("pad1")
            .definition
            .operation = extract_op(current_pick(&u1_id));
        let loss = settle(&mut ir).expect("settle");
        assert!(loss.is_none(), "{loss:?}");
        let pad1_source = match &ir
            .design
            .features
            .iter()
            .find(|f| f.id == pad1)
            .expect("pad1")
            .definition
            .operation
        {
            FeatureOperation::Extract(ext) => &ext.source,
            _ => panic!("expected extract"),
        };
        assert_eq!(pad1_source.at, Anchor::Current);
        assert!(matches!(
            &pad1_source.picks,
            Picks::Named(members)
                if matches!(members.as_slice(), [Picked { target: PickTarget::FeatureResult(id), .. }] if id == &u1_id)
        ));
    }
}
