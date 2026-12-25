// SPDX-License-Identifier: Apache-2.0
//! The construction geometry, sweeps, shells, body operations and patterns of
//! a Fusion timeline in the v11 design layer (§6.2 to §6.5), read from the
//! scope records and their operand records.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::records::feature::combine::BooleanKind;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionInput, InputReference, InputRole, Relation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::body::{
    Combine, DeleteFaces, Heal, Kept, PieceForm, Split, SplitMethod, SplitMode, SplitTool,
    ToolExtension,
};
use cadmpeg_ir::design::ops::dressup::ShellFeature;
use cadmpeg_ir::design::ops::shared::{OffsetJoin, ToolDisposition};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, NativeOption, NativeOptions, ProjectionDirection, SolidOutput,
    Targets, Thickness, WallSide,
};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterOwner, ParameterValue};
use cadmpeg_ir::design::selection::{
    Anchor, Continuity, MemberOrder, OrderedSelection, Picked, Picks, Propagation, RuleTerm,
    Selection, SelectionRule, SetSelection, Unordered,
};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, Length, PositiveLength};
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_ir::Exactness;

use super::exactness::{self, Mark, MarkOwner};
use super::extrude::absent_limit::AbsentLimit;
use super::parameters::OwnerPlace;
use super::read::{self, Read};
use super::{bodies, pattern, selections, sheet_metal, stored, surfaces};
use crate::design::feature_project::delete_face::known_delete_face_frame;
use crate::loss::F3dLossCode;
use crate::records::feature::derived_base::is_derived_base;
use crate::records::feature::direction_frame::DesignDirectionFrame;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope, DesignScopePayload};
use crate::records::sketch_placement::SketchPlacementMatrix;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::records::topology::face::DesignFaceOperand;

#[cfg(test)]
pub(super) mod tests;

pub(super) const MM_PER_CM: f64 = 10.0;

pub(super) const TARGET_BODIES: &str = "the target bodies";

pub(super) fn names_bodies(role: DesignOperandRole) -> bool {
    matches!(
        role,
        DesignOperandRole::BODIES_A | DesignOperandRole::BODIES_B
    )
}

pub(super) struct Source<'a> {
    pub(super) feature: &'a FeatureId,
    pub(super) scope: &'a DesignParameterScope,
    pub(super) read: &'a Read<'a>,
    parameters: &'a [&'a DesignParameter],
    places: &'a HashMap<String, OwnerPlace>,
    pub(super) component: Option<&'a ProductDefinitionId>,
    pub(super) cut_occurrence: Option<&'a cadmpeg_ir::ids::OccurrenceId>,
    pub(super) unread: Vec<&'static str>,
    unstated: Vec<std::borrow::Cow<'static, str>>,
    marks: Vec<(&'static str, Exactness)>,
    pub(super) assumed: Vec<LossNote>,
    pub(super) bound_move_faces: bool,
    /// Whether the reading takes each limit face that lacks a name of its
    /// recipe as absent from the input state.
    absent_limits: bool,
}

/// `vector` of the component with the pose `source`, in the frame of the
/// component with the pose `owner`.
fn turned(
    owner: SketchPlacementMatrix,
    source: SketchPlacementMatrix,
    vector: UnitVector3,
) -> Option<UnitVector3> {
    let [owner, source] = [owner, source].map(|pose| Transform::from_matrix(pose.rows()));
    let in_root = source?.apply_vector(Vector3::from(vector))?.get();
    let inverse = owner?.try_inverse_affine().ok()?;
    UnitVector3::normalized(inverse.apply_vector(in_root)?.get())
}

impl<'a> Source<'a> {
    pub(super) fn without_absent_limits(&self) -> Self {
        Source {
            feature: self.feature,
            scope: self.scope,
            read: self.read,
            parameters: self.parameters,
            places: self.places,
            component: self.component,
            cut_occurrence: self.cut_occurrence,
            unread: Vec::new(),
            unstated: Vec::new(),
            marks: Vec::new(),
            assumed: Vec::new(),
            bound_move_faces: false,
            absent_limits: true,
        }
    }

    pub(super) fn lacks_limit(&self, group: &DesignConstructionOperandGroup) -> bool {
        self.absent_limits && self.names_partly(group)
    }

    pub(super) fn names_partly(&self, group: &DesignConstructionOperandGroup) -> bool {
        group.members().iter().any(|member| {
            self.read
                .face(self.scope, member.value)
                .is_some_and(crate::history::face_operand_history::is_partly_named)
        })
    }

    pub(super) fn unread<O: MemberOrder>(&mut self, operand: &'static str) -> Selection<O> {
        self.unread.push(operand);
        selections::unread()
    }

    pub(super) fn unstated(&mut self, operand: impl Into<std::borrow::Cow<'static, str>>) {
        self.unstated.push(operand.into());
    }

    pub(super) fn assume(&mut self, code: F3dLossCode, text: impl std::fmt::Display) {
        self.assumed
            .push(code.note(format!("feature {}: {text}.", self.feature)));
    }

    /// The unit vector of the solved direction `vector`, stored in `frame`, in
    /// the frame of the component that owns the feature.
    pub(super) fn owner_vector(
        &mut self,
        vector: [FiniteReal; 3],
        frame: &DesignDirectionFrame,
    ) -> Option<UnitVector3> {
        const UNREAD: &str = "the vector of the direction is stated as stored, in the frame of the component that owns the feature, although the locators of its record are not read (DR-4642)";
        const UNSTATED: &str = "the vector of the direction is stated as stored, in the frame of the component that owns the feature, although its record names no locators (DR-4642)";
        const UNPLACED: &str = "the vector of the direction is stated as stored, in the frame of the component that owns the feature, although the locator of that component names no operation table (DR-4642)";
        const TURNED: &str = "the vector of the direction is turned from the frame of the component that its record names into that of the component that owns the feature (DR-4642)";
        let [x, y, z] = vector.map(FiniteReal::get);
        let stored = UnitVector3::normalized(Vector3::new(x, y, z))?;
        let split_face = self.scope.kind() == DesignFeatureKind::SplitFace;
        let (resolved, assumed) = match frame {
            DesignDirectionFrame::Owner => (stored, None),
            DesignDirectionFrame::Unplaced { .. } => (stored, (!split_face).then_some(UNPLACED)),
            DesignDirectionFrame::Located {
                owner,
                source,
                assumed,
            } => match turned(owner.pose, source.pose, stored) {
                Some(resolved) => {
                    let turn = (Vector3::from(resolved) - Vector3::from(stored)).norm();
                    if turn > self.read.tolerances.angular.get() {
                        (resolved, (split_face || *assumed).then_some(TURNED))
                    } else {
                        (stored, None)
                    }
                }
                None => (stored, Some(UNREAD)),
            },
            DesignDirectionFrame::Unstated => {
                let one_frame = self.read.has_sole_origin(self.scope);
                (stored, (!one_frame).then_some(UNSTATED))
            }
            DesignDirectionFrame::Unread => (stored, Some(UNREAD)),
        };
        if let Some(text) = assumed {
            self.assume(F3dLossCode::FeatureDirectionFrameAssumed, text);
        }
        Some(resolved)
    }

    /// Other stored facts than the record of `field`, a path in the operation,
    /// determine its value with `exactness`.
    pub(super) fn mark(&mut self, field: &'static str, exactness: Exactness) {
        self.marks.push((field, exactness));
    }

    pub(super) fn selection<O: MemberOrder>(
        &mut self,
        picks: Vec<Picked>,
        operand: &'static str,
    ) -> Selection<O> {
        if picks.is_empty() {
            return self.unread(operand);
        }
        selections::selection(picks).unwrap_or_else(|_| self.unread(operand))
    }

    pub(super) fn records<O: MemberOrder>(
        &mut self,
        records: impl IntoIterator<Item = u32>,
        operand: &'static str,
    ) -> Selection<O> {
        let picks = records
            .into_iter()
            .map(|record| self.read.pick(self.scope, record))
            .collect();
        self.selection(picks, operand)
    }

    pub(super) fn members<O: MemberOrder>(
        &mut self,
        group: Option<&DesignConstructionOperandGroup>,
        operand: &'static str,
    ) -> Selection<O> {
        let selection = group.and_then(|group| self.read.group_selection(self.scope, group));
        selection.unwrap_or_else(|| self.unread(operand))
    }

    pub(super) fn listed<O: MemberOrder>(
        &mut self,
        records: impl IntoIterator<Item = u32>,
        operand: &'static str,
    ) -> Selection<O> {
        let groups = self.read.groups(self.scope);
        let mut picks = Vec::new();
        for record in records {
            let group = groups.iter().find(|group| group.record_index == record);
            match group.filter(|group| !group.members().is_empty()) {
                Some(group) => picks.extend(self.read.members(self.scope, group)),
                None => picks.push(self.read.pick(self.scope, record)),
            }
        }
        self.selection(picks, operand)
    }

    pub(super) fn role_members<O: MemberOrder>(
        &mut self,
        admits: impl Fn(DesignOperandRole) -> bool,
        operand: &'static str,
    ) -> Selection<O> {
        let picks = self
            .read
            .groups(self.scope)
            .iter()
            .filter(|group| admits(group.role()))
            .flat_map(|group| self.read.members(self.scope, group))
            .collect();
        self.selection(picks, operand)
    }

    pub(super) fn form(&mut self, operation: DesignExtrudeOperation) -> Option<BodyForm> {
        self.inferred_form(operation, None)
    }

    pub(super) fn stored_form(
        &mut self,
        operation: DesignExtrudeOperation,
        flag: Option<crate::records::feature::path_features::DesignStoredFlag>,
    ) -> Option<BodyForm> {
        let Some(flag) = flag else {
            return self.form(operation);
        };
        let offset = flag.offset;
        let disagreement = match flag.set() {
            None => format!("its solid flag at offset {offset} stores {}", flag.value),
            Some(true) => {
                if self
                    .read
                    .outputs_are(self.scope, cadmpeg_ir::topology::BodyKind::Solid)
                {
                    return Some(BodyForm::Solid);
                }
                format!("its solid flag at offset {offset} names a solid body, and a body that the feature makes is not a resolved solid")
            }
            Some(false) if operation != DesignExtrudeOperation::NewBody => format!(
                "its solid flag at offset {offset} names a surface body, which the result operation contradicts"
            ),
            Some(false) => {
                if self
                    .read
                    .outputs_are(self.scope, cadmpeg_ir::topology::BodyKind::Sheet)
                {
                    return Some(BodyForm::Sheet);
                }
                format!("its solid flag at offset {offset} names a surface body, and a body that the feature makes is not a resolved sheet")
            }
        };
        self.inferred_form(operation, Some(disagreement))
    }

    fn inferred_form(
        &mut self,
        operation: DesignExtrudeOperation,
        disagreement: Option<String>,
    ) -> Option<BodyForm> {
        let (form, source) = match self.read.form(self.scope) {
            Some(form) if disagreement.is_none() => return Some(form),
            Some(form) => (form, "the bodies that the feature makes"),
            None if operation != DesignExtrudeOperation::NewBody => {
                (BodyForm::Solid, "the result operation")
            }
            None => {
                self.unstated(match disagreement {
                    Some(disagreement) => format!("the body form ({disagreement})").into(),
                    None => std::borrow::Cow::Borrowed("the body form"),
                });
                return None;
            }
        };
        match disagreement {
            Some(disagreement) => self.assume(
                F3dLossCode::FeatureSweepResultModeInferred,
                format_args!("the body form follows {source}; {disagreement}"),
            ),
            None => self.assume(
                F3dLossCode::FeatureSweepResultModeInferred,
                format_args!("the body form follows {source}"),
            ),
        }
        Some(form)
    }

    pub(super) fn targets(
        &mut self,
        operation: DesignExtrudeOperation,
        held: bool,
        select: impl FnOnce(&mut Self) -> SetSelection,
    ) -> Targets {
        if operation == DesignExtrudeOperation::NewBody {
            if held {
                self.unstated("the bodies of a new body");
            }
        } else if held {
            return Targets::Selected(select(self));
        } else if !self.scope.enters_empty_state() {
            self.unread.push(TARGET_BODIES);
        }
        Targets::unread(Anchor::Input)
    }

    pub(super) fn holds_bodies(&self) -> bool {
        let mut groups = self.read.groups(self.scope).iter();
        groups.any(|group| names_bodies(group.role()))
    }

    pub(super) fn group(
        &self,
        role: DesignOperandRole,
    ) -> Option<&'a DesignConstructionOperandGroup> {
        self.read.group(self.scope, role)
    }

    pub(super) fn own_parameters(&self) -> impl Iterator<Item = &'a DesignParameter> + '_ {
        let owner = ParameterOwner::Feature(self.feature.clone());
        self.parameters
            .iter()
            .copied()
            .filter(move |parameter| parameter.owner.as_ref() == Some(&owner))
    }

    fn owned_parameters(&self, kind: &ValueKind) -> impl Iterator<Item = &'a DesignParameter> + '_ {
        let kind = Some(kind.clone());
        self.own_parameters()
            .filter(move |parameter| parameter.kind == kind)
    }

    pub(super) fn held(&self, role: &str) -> Vec<&'a DesignParameter> {
        self.own_parameters()
            .filter(|parameter| pattern::has_role(parameter, role))
            .collect()
    }

    fn parameter(
        &self,
        kind: &ValueKind,
        at: impl Fn(&DesignParameter) -> bool,
    ) -> Option<&'a DesignParameter> {
        let mut found = self
            .owned_parameters(kind)
            .filter(|parameter| at(parameter));
        let parameter = found.next()?;
        found.next().is_none().then_some(parameter)
    }

    pub(super) fn owner(&self, record: u32, kind: &ValueKind) -> Option<&'a DesignParameter> {
        self.parameter(kind, |parameter| self.is_owned_by(parameter, record))
    }

    pub(super) fn is_listed_here(&self, parameter: &DesignParameter) -> bool {
        let stream = crate::ids::native_stream(&self.scope.id);
        parameter
            .native_ref
            .as_ref()
            .and_then(|id| self.places.get(id.as_str()))
            .is_some_and(|place| {
                Some(place.list.0.as_str()) == stream && place.list.1 == self.scope.record_index
            })
    }

    pub(super) fn is_owned_by(&self, parameter: &DesignParameter, record: u32) -> bool {
        self.is_listed_by(parameter, self.scope.record_index, record)
    }

    fn is_listed_by(&self, parameter: &DesignParameter, list: u32, record: u32) -> bool {
        let stream = crate::ids::native_stream(&self.scope.id);
        parameter
            .native_ref
            .as_ref()
            .and_then(|id| self.places.get(id.as_str()))
            .is_some_and(|place| {
                Some(place.list.0.as_str()) == stream
                    && place.list.1 == list
                    && place.owner_index == record
            })
    }

    pub(super) fn scalar<T>(
        &mut self,
        record: u32,
        quantity: Quantity,
        literal: impl Fn(f64) -> Option<T>,
    ) -> Option<Dimension<T>> {
        if let Some(parameter) = self.owner(record, &ValueKind::Quantity(quantity)) {
            return Some(Dimension::Parameter(parameter.id.clone()));
        }
        let owner = self.read.scalar_owner(self.scope, record)?;
        let value = literal(owner.evaluated_value().get())?;
        self.cached(record);
        Some(Dimension::Literal(value))
    }

    pub(super) fn cached(&mut self, record: u32) {
        let (missing, untyped) = match self.scope.kind() {
            DesignFeatureKind::EdgeFlange => (
                F3dLossCode::EdgeCachedParameterAssumed,
                F3dLossCode::EdgeParameterUnitAssumed,
            ),
            DesignFeatureKind::ContourFlange => (
                F3dLossCode::ContourCachedOwnerDistanceAssumed,
                F3dLossCode::ContourDistanceDatabaseUnitAssumed,
            ),
            DesignFeatureKind::Chamfer => (
                F3dLossCode::ChamferParameterValueAssumed,
                F3dLossCode::ChamferParameterUnitAssumed,
            ),
            DesignFeatureKind::Fillet => (
                F3dLossCode::FilletCachedParameterAssumed,
                F3dLossCode::FilletParameterUnitAssumed,
            ),
            _ => return,
        };
        let held = self
            .own_parameters()
            .any(|parameter| self.is_owned_by(parameter, record));
        let (code, reason) = if held {
            (untyped, "no unit of the parameter is read")
        } else {
            (missing, "no parameter of it is read")
        };
        self.assume(
            code,
            format_args!(
                "the value that owner record {record} stores is read in database units, because {reason}"
            ),
        );
    }

    pub(super) fn role(&self, role: &str, kind: &ValueKind) -> Option<&'a DesignParameter> {
        self.parameter(kind, |parameter| pattern::has_role(parameter, role))
    }

    pub(super) fn ordered(&self, roles: &[&str], quantity: Quantity) -> Vec<&'a DesignParameter> {
        let mut found = self
            .owned_parameters(&ValueKind::Quantity(quantity))
            .filter(|parameter| roles.iter().any(|role| pattern::has_role(parameter, role)))
            .collect::<Vec<_>>();
        found.sort_by_key(|parameter| {
            parameter
                .native_ref
                .as_ref()
                .and_then(|id| self.places.get(id.as_str()))
                .map(|place| place.ordinal)
        });
        found
    }

    pub(super) fn owner_record(&self, parameter: &DesignParameter) -> Option<u32> {
        let native = parameter.native_ref.as_ref()?;
        Some(self.places.get(native.as_str())?.owner_index)
    }

    pub(super) fn roles(&self, role: &str, kind: &ValueKind) -> Vec<&'a DesignParameter> {
        self.owned_parameters(kind)
            .filter(|parameter| pattern::has_role(parameter, role))
            .collect()
    }

    pub(super) fn owned<T>(
        &self,
        literal: T,
        value: f64,
        quantity: Quantity,
        record: u32,
    ) -> Dimension<T> {
        matched(
            self.owner(record, &ValueKind::Quantity(quantity)),
            literal,
            value,
        )
    }

    pub(super) fn listed_in<T>(
        &self,
        literal: T,
        value: f64,
        quantity: Quantity,
        list: u32,
        record: u32,
    ) -> Dimension<T> {
        let parameter = self.parameter(&ValueKind::Quantity(quantity), |parameter| {
            self.is_listed_by(parameter, list, record)
        });
        match matched(parameter, (), value) {
            Dimension::Parameter(id) => Dimension::Parameter(id),
            _ => Dimension::Literal(literal),
        }
    }
}

fn matched<T>(parameter: Option<&DesignParameter>, literal: T, value: f64) -> Dimension<T> {
    const EPS_PARAMETER_MATCH: f64 = 1e-9;
    let Some(parameter) = parameter else {
        return Dimension::Literal(literal);
    };
    let allowed = EPS_PARAMETER_MATCH * 1.0_f64.max(value.abs());
    match &parameter.value {
        Some(ParameterValue::Number(number)) if (number.get() - value).abs() <= allowed => {
            Dimension::Parameter(parameter.id.clone())
        }
        Some(ParameterValue::Number(number)) if (number.get() + value).abs() <= allowed => {
            Dimension::Negated(parameter.id.clone())
        }
        _ => Dimension::Literal(literal),
    }
}

#[derive(Clone, Copy)]
pub(super) struct Inputs<'a> {
    pub(super) parameters: &'a [&'a DesignParameter],
    pub(super) scopes: &'a [DesignParameterScope],
    pub(super) places: &'a HashMap<String, OwnerPlace>,
    pub(super) transfers: &'a HashMap<FeatureId, cadmpeg_ir::ids::OccurrenceId>,
}

pub(super) struct Projected {
    pub(super) marks: Vec<Mark>,
    pub(super) incomplete: BTreeSet<FeatureId>,
    pub(super) native: BTreeSet<FeatureId>,
    pub(super) bound_move_faces: BTreeSet<FeatureId>,
    pub(super) absent_limits: BTreeMap<FeatureId, AbsentLimit>,
}

struct FeatureOutcome {
    operation: Option<(FeatureOperation, bool)>,
    fallback_options: Vec<(cadmpeg_ir::design::names::CodecName, NativeOption)>,
    incomplete: bool,
    native: bool,
    bound_move_faces: bool,
    absent_limit: Option<AbsentLimit>,
    marks: Vec<Mark>,
    losses: Vec<LossNote>,
}

fn eval_feature(
    ctx: &DecodeContext<'_>,
    feature: &Feature,
    scope: &DesignParameterScope,
    read: &Read<'_>,
    inputs: &Inputs<'_>,
) -> Result<FeatureOutcome, CodecError> {
    let mut losses = Vec::new();
    let mut marks = Vec::new();
    let mut incomplete = false;
    let mut native = false;
    let mut absent_limit = None;
    let mut source = Source {
        feature: &feature.id,
        scope,
        read,
        parameters: inputs.parameters,
        places: inputs.places,
        component: feature.component.as_ref(),
        cut_occurrence: inputs.transfers.get(&feature.id),
        unread: Vec::new(),
        unstated: Vec::new(),
        marks: Vec::new(),
        assumed: Vec::new(),
        bound_move_faces: false,
        absent_limits: false,
    };
    let charged = losses.len();
    let mut operation = operation(ctx, &mut source, &mut losses)?;
    let silent = losses.len() == charged && source.unread.is_empty() && source.unstated.is_empty();
    if !scope.unclosed_construction_operand_groups.is_empty() {
        let records = scope
            .unclosed_construction_operand_groups
            .iter()
            .collect::<BTreeSet<_>>();
        source.unstated(format!(
            "the operands of each construction group that does not close, at the records {records:?}"
        ));
    }
    if let Some(FeatureOperation::Extrude(extrude)) = &operation {
        if let Some(reading) = AbsentLimit::read(extrude, &losses[charged..], &source) {
            absent_limit = Some(reading);
        }
    }
    if let Some(operation) = &operation {
        if !matches!(operation, FeatureOperation::Revolve(_)) {
            super::extrude::profile_place::charge(&mut source);
        }
        let mut selected = exactness::selected(operation, read.groups(scope))?;
        if let FeatureOperation::Extrude(extrude) = operation {
            if source
                .unstated
                .iter()
                .any(|operand| operand == "the wall thickness")
            {
                selected.native.remove("f3d:Side1WallThickness");
                selected.native.remove("f3d:Side2WallThickness");
                if matches!(
                    &extrude.output.body,
                    Some(BodyForm::Thin(wall)) if matches!(wall.thickness, Thickness::Native(_))
                ) {
                    selected.native.remove("output");
                }
            }
        }
        if selected.omitted {
            source.unread.push("the entities that a group selects");
        }
        let marked = source.marks.iter();
        let marked = marked.map(|(field, exactness)| ((*field).to_owned(), *exactness));
        let mark = |(field, exactness)| Mark {
            owner: MarkOwner::Feature(feature.id.clone()),
            field,
            exactness,
        };
        marks.extend(selected.marks.into_iter().chain(marked).map(mark));
        for record in read.design_or_body_operands(scope) {
            source.assume(
                F3dLossCode::FeatureSelectionSketchOrBodyAssumed,
                format!("the one number of the selection at record {record} names a design object and an edge or a face of the state before the feature; it is read as the design object (DR-4274)"),
            );
        }
        super::profile_operands::charge(&mut source);
        losses.append(&mut source.assumed);
        if !selected.native.is_empty() {
            native = true;
            losses.push(F3dLossCode::FeatureDesignOperandNative.note(format!(
                "feature {}: the design operation states all or part of {} in the terms of the source alone.",
                feature.id,
                Vec::from_iter(selected.native).join(", ")
            )));
        }
    }
    let Source {
        unread,
        unstated,
        bound_move_faces,
        ..
    } = source;
    let marked = !unstated.is_empty();
    if marked || !unread.is_empty() {
        incomplete = true;
        losses.push(F3dLossCode::FeatureDesignOperandOmitted.note(format!(
            "feature {}: the design operation does not state {}.",
            feature.id,
            unread
                .into_iter()
                .chain(unstated.iter().map(AsRef::as_ref))
                .collect::<Vec<_>>()
                .join(", ")
        )));
    }
    let mut fallback_options = Vec::new();
    if let Some(op) = operation.as_mut() {
        if scope.enters_empty_state() {
            first_body(op);
        }
    } else {
        incomplete = true;
        let joint = matches!(
            feature.definition.operation,
            FeatureOperation::Unresolved {
                family: cadmpeg_ir::design::feature::OperationFamily::Joint,
                ..
            }
        );
        if let Some(tessellation) = &scope.mesh_tessellation {
            fallback_options.extend(super::tessellate::options(tessellation));
            if silent {
                losses.push(F3dLossCode::FeatureNativeValueOmitted.note(format!(
                    "feature {}: the design operation states the bodies that it tessellates and the mesh bodies that it produces only as record numbers of its {} operands.",
                    feature.id,
                    tessellation.operands.len()
                )));
            }
        } else if let Some(positions) = &scope.captured_positions {
            let stated = super::captured_positions::state(ctx, scope, positions);
            if stated.options.is_none() || silent {
                losses.push(
                    F3dLossCode::FeatureNativeValueOmitted
                        .note(format!("feature {}: {}.", feature.id, stated.omitted)),
                );
            }
            fallback_options.extend(stated.options.into_iter().flatten());
        } else if silent && !joint {
            losses.push(F3dLossCode::FeatureNativeValueOmitted.note(format!(
                "feature {}: the design operation states neither the controls of its scope nor the {} records that the scope lists.",
                feature.id,
                scope.reference_members().len()
            )));
        }
    }
    Ok(FeatureOutcome {
        operation: operation.map(|op| (op, marked)),
        fallback_options,
        incomplete,
        native,
        bound_move_faces,
        absent_limit,
        marks,
        losses,
    })
}

fn apply_outcome(
    feature: &mut Feature,
    outcome: FeatureOutcome,
    projected: &mut Projected,
    losses: &mut Vec<LossNote>,
) {
    if let Some(reading) = outcome.absent_limit {
        projected.absent_limits.insert(feature.id.clone(), reading);
    }
    projected.marks.extend(outcome.marks);
    if outcome.native {
        projected.native.insert(feature.id.clone());
    }
    if outcome.bound_move_faces {
        projected.bound_move_faces.insert(feature.id.clone());
    }
    if outcome.incomplete {
        projected.incomplete.insert(feature.id.clone());
    }
    losses.extend(outcome.losses);
    if let Some((operation, marked)) = outcome.operation {
        if marked {
            feature.unstated = Some(Unstated::Members);
        }
        feature.definition.operation = operation;
    } else if !outcome.fallback_options.is_empty() {
        if let FeatureOperation::Native { native_options, .. }
        | FeatureOperation::Unresolved { native_options, .. } = &mut feature.definition.operation
        {
            for (key, option) in outcome.fallback_options {
                native_options.entry(key).or_insert(option);
            }
        }
    }
}

/// State the operation of each feature of `features` that the timeline left
/// unresolved or native and whose operands the decoder read. The operation
/// states every operand that was read, and the feature is marked where another
/// operand that the source holds has no unread form (§5.10).
pub(super) fn project(
    ctx: &DecodeContext<'_>,
    features: &mut [Feature],
    read: &Read<'_>,
    inputs: Inputs<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Projected, CodecError> {
    let mut projected = Projected {
        marks: Vec::new(),
        incomplete: BTreeSet::new(),
        native: BTreeSet::new(),
        bound_move_faces: BTreeSet::new(),
        absent_limits: BTreeMap::new(),
    };
    let mut by_id = crate::history_records::fast_map::FastMap::default();
    for scope in inputs.scopes {
        by_id
            .entry(scope.id.as_str())
            .and_modify(|entry| *entry = None)
            .or_insert(Some(scope));
    }
    let work: Vec<(usize, &DesignParameterScope)> = features
        .iter()
        .enumerate()
        .filter_map(|(idx, feature)| {
            if !matches!(
                feature.definition.operation,
                FeatureOperation::Unresolved { .. } | FeatureOperation::Native { .. }
            ) {
                return None;
            }
            let Some(Some(scope)) = feature
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                .and_then(|native| by_id.get(native))
            else {
                return None;
            };
            Some((idx, *scope))
        })
        .collect();
    let workers = cadmpeg_core::parallelism();
    if workers > 1 && features.len() >= 32 && work.len() >= 16 {
        let chunk_size = work.len().div_ceil(workers).max(8);
        let chunks: Vec<&[(usize, &DesignParameterScope)]> = work.chunks(chunk_size).collect();
        let outcomes = {
            let shared_features = &*features;
            let forks = ctx.fork_each(workers, &chunks, |local, chunk| {
                let mut batch = Vec::with_capacity(chunk.len());
                for &(idx, scope) in *chunk {
                    let outcome =
                        eval_feature(local, &shared_features[idx], scope, read, &inputs).ok()?;
                    batch.push((idx, outcome));
                }
                Some(batch)
            });
            let mut committed = Vec::with_capacity(work.len());
            let mut committed_chunks = 0;
            for fork in forks {
                if !ctx.commit_fork(&fork) {
                    break;
                }
                committed.extend(fork.value);
                committed_chunks += 1;
            }
            (committed, committed_chunks)
        };
        let (committed, committed_chunks) = outcomes;
        for (idx, outcome) in committed {
            apply_outcome(&mut features[idx], outcome, &mut projected, losses);
        }
        for chunk in &chunks[committed_chunks..] {
            for &(idx, scope) in *chunk {
                let outcome = eval_feature(ctx, &features[idx], scope, read, &inputs)?;
                apply_outcome(&mut features[idx], outcome, &mut projected, losses);
            }
        }
        return Ok(projected);
    }
    for (idx, scope) in work {
        let outcome = eval_feature(ctx, &features[idx], scope, read, &inputs)?;
        apply_outcome(&mut features[idx], outcome, &mut projected, losses);
    }
    Ok(projected)
}

fn first_body(operation: &mut FeatureOperation) {
    let boolean = match operation {
        FeatureOperation::BoundaryFill(fill) => &mut fill.boolean,
        _ => match operation.solid_output_mut() {
            Some(output) => &mut output.boolean,
            None => return,
        },
    };
    if !matches!(
        boolean,
        Some(Boolean::Apply {
            op: BooleanOp::Join,
            ..
        })
    ) {
        return;
    }
    *boolean = Some(Boolean::NewBody);
    if let Some(settings) = operation.source_settings_mut() {
        settings.insert(
            cadmpeg_ir::codec_name!("f3d:operation"),
            NativeOption::Text(Dimension::Literal(cadmpeg_core::nonblank_literal!("join"))),
        );
    }
}

fn operation(
    ctx: &DecodeContext<'_>,
    source: &mut Source<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<FeatureOperation>, CodecError> {
    let scope = source.scope;
    Ok(match scope.payload() {
        DesignScopePayload::ComponentInsert(_)
        | DesignScopePayload::CopyPaste(_)
        | DesignScopePayload::DerivedInstance(_) => super::place::place(source),
        DesignScopePayload::Native(_) if scope.kind_name() == "CutPaste" => {
            super::place::place(source)
        }
        DesignScopePayload::Native(_) if scope.mesh_operation.is_some() => scope
            .mesh_operation
            .as_ref()
            .and_then(|stored| super::mesh::mesh(stored, source)),
        DesignScopePayload::Native(_) if scope.stores_inline_mesh() => stored::inline_mesh(source),
        DesignScopePayload::GenerateFaceGroups(Some(stored)) => {
            super::mesh::face_groups(stored, source)
        }
        DesignScopePayload::BaseFeature(stored) => stored::base(stored.as_ref(), source),
        DesignScopePayload::BaseMeshFeature => stored::meshes(source),
        DesignScopePayload::Form => stored::form(source),
        DesignScopePayload::Canvas => super::image::canvas(source),
        DesignScopePayload::Decal => super::image::decal(source),
        DesignScopePayload::Combine(_) => combine(source, losses),
        DesignScopePayload::Split(stored) => {
            let extend = stored.extend_tool.map(|extend| extend.value);
            split_body(extend, source)
        }
        DesignScopePayload::SplitFace(_) => split_face(source),
        DesignScopePayload::DeleteFace => Some(delete_faces(Heal::Extend, source)),
        DesignScopePayload::SurfaceDeleteFace => Some(delete_faces(Heal::Open, source)),
        DesignScopePayload::Fillet(stored) => Some(super::treatment::fillet(stored, source)),
        DesignScopePayload::Chamfer(stored) => Some(super::treatment::chamfer(stored, source)),
        DesignScopePayload::Hole(stored) => super::hole::hole(stored, source),
        DesignScopePayload::Shell(Some(stored)) => shell(stored, source),
        DesignScopePayload::Extrude(stored) => match stored
            .as_ref()
            .filter(|stored| stored.extrude_prologue.is_some())
        {
            Some(stored) => super::extrude::extrude(stored, source, losses),
            None => {
                source.unstated("the Extrude prologue controls");
                None
            }
        },
        DesignScopePayload::Revolve(Some(stored)) => Some(super::revolve::revolve(stored, source)),
        DesignScopePayload::Sweep(Some(stored)) => super::sweep::sweep(stored, source),
        DesignScopePayload::Pipe(Some(stored)) => Some(super::sweep::pipe(stored, source)),
        DesignScopePayload::RPattern(stored) | DesignScopePayload::RectangularPattern(stored) => {
            match stored {
                Some(stored) => pattern::rectangular(stored, source),
                None => super::pattern_layouts::unread(source),
            }
        }
        DesignScopePayload::CPattern(stored) | DesignScopePayload::CircularPattern(stored) => {
            super::pattern_layouts::circular(stored.as_ref(), source)
        }
        DesignScopePayload::Mirror(stored) => {
            super::pattern_layouts::mirror(stored.as_ref(), source)
        }
        DesignScopePayload::PathPattern(stored) => {
            super::pattern_layouts::path(stored.as_ref(), source)
        }
        DesignScopePayload::JointOrigin(stored) | DesignScopePayload::CoordinateSystem(stored) => {
            super::datum::joint_origin(stored.as_ref(), source, losses)
        }
        DesignScopePayload::SurfacePatch(_) => Some(super::patch::patch(ctx, source)?),
        DesignScopePayload::BoxPrimitive(Some(_))
        | DesignScopePayload::CylinderPrimitive(Some(_))
        | DesignScopePayload::SpherePrimitive(Some(_))
        | DesignScopePayload::TorusPrimitive(Some(_)) => super::primitive::primitive(source),
        DesignScopePayload::SpirePrimitive(Some(stored))
        | DesignScopePayload::CoilPrimitive(Some(stored)) => {
            Some(super::coil::coil(stored, source))
        }
        DesignScopePayload::Thicken(stored) => Some(bodies::thicken(stored.as_ref(), source)),
        DesignScopePayload::Move(Some(stored)) => Some(bodies::move_bodies(stored, source)),
        DesignScopePayload::Modify(Some(stored)) => Some(bodies::modify(stored, source)),
        DesignScopePayload::Align(Some(stored)) => bodies::align(stored, source),
        DesignScopePayload::MoveFace(Some(stored)) => {
            Some(super::move_faces::move_faces(Some(stored), source))
        }
        DesignScopePayload::Scale(Some(stored)) => Some(bodies::scale(stored, source)),
        DesignScopePayload::RemoveBody => Some(bodies::remove_bodies(source)),
        DesignScopePayload::OffsetFaces(stored) => {
            Some(bodies::offset_faces(stored.as_ref(), source))
        }
        DesignScopePayload::SurfaceOffset(Some(stored)) => {
            Some(bodies::offset_surface(stored, source))
        }
        DesignScopePayload::ReplaceFace(stored) => {
            Some(bodies::replace_faces(stored.as_ref(), source))
        }
        DesignScopePayload::Draft(stored) => Some(super::draft::draft(stored.as_ref(), source)),
        DesignScopePayload::Loft(Some(stored)) => super::loft::loft(stored, source),
        DesignScopePayload::BoundaryFill(stored) => Some(super::boundary_fill::boundary_fill(
            stored.prefix.as_ref(),
            source,
        )),
        DesignScopePayload::SurfaceStitch(stored) => Some(surfaces::stitch(stored, source)),
        DesignScopePayload::UnStitch(stored) => Some(surfaces::unstitch(stored.as_ref(), source)),
        DesignScopePayload::SurfaceExtend(Some(stored)) => Some(surfaces::extend(stored, source)),
        DesignScopePayload::SurfaceUntrim(stored) => {
            Some(surfaces::untrim(stored.as_ref(), source))
        }
        DesignScopePayload::SurfaceRuled(stored) => Some(surfaces::ruled(stored, source)),
        DesignScopePayload::SurfaceTrim => Some(surfaces::trim(source)),
        DesignScopePayload::SilhouetteSplit(Some(stored)) => {
            Some(surfaces::silhouette(stored, source))
        }
        DesignScopePayload::Rib(Some(stored)) => Some(super::rib::rib(
            stored,
            cadmpeg_ir::design::ops::swept::RibGrowth::InPlane,
            source,
        )),
        DesignScopePayload::Web(Some(stored)) => Some(super::rib::rib(
            stored,
            cadmpeg_ir::design::ops::swept::RibGrowth::Normal,
            source,
        )),
        DesignScopePayload::ReverseNormal(stored) => {
            Some(surfaces::reverse_normal(stored.as_ref(), source))
        }
        DesignScopePayload::CopyPasteBodies(stored) => {
            Some(surfaces::copied_bodies(stored.as_ref(), source))
        }
        DesignScopePayload::Thread(Some(stored)) => super::thread::thread(stored, source),
        DesignScopePayload::Emboss(stored) => Some(super::emboss::emboss(stored.as_ref(), source)),
        DesignScopePayload::BaseFlange(_) => Some(sheet_metal::base_flange(source)),
        DesignScopePayload::Face => Some(sheet_metal::face(source)),
        DesignScopePayload::EdgeFlange(stored) => Some(sheet_metal::edge_flange(stored, source)),
        DesignScopePayload::Hem(Some(stored)) => Some(sheet_metal::hem(stored, source)),
        DesignScopePayload::ContourFlange(stored) => {
            Some(sheet_metal::contour_flange(stored.as_ref(), source))
        }
        DesignScopePayload::Unfold(stored) => Some(sheet_metal::unfold(stored.as_ref(), source)),
        DesignScopePayload::Refold(stored) => Some(sheet_metal::refold(stored.as_ref(), source)),
        DesignScopePayload::Bend(_) => Some(sheet_metal::bend(source)),
        DesignScopePayload::ConvertToSheetMetal(stored) => {
            Some(sheet_metal::convert(stored.as_ref(), source))
        }
        DesignScopePayload::Rip(Some(stored)) => Some(sheet_metal::seams::rip(stored, source)),
        DesignScopePayload::CornerClosure(Some(stored)) => {
            Some(sheet_metal::seams::corner_closure(stored, source))
        }
        DesignScopePayload::WorkPlane(Some(_)) => super::datum::plane(source),
        DesignScopePayload::WorkAxis(Some(_)) => super::datum::axis(ctx, source)?,
        DesignScopePayload::WorkPoint(Some(stored)) => super::datum::point(stored, source),
        _ if is_derived_base(scope) => stored::derived_base(source),
        _ => None,
    })
}

pub(super) fn input(
    selection: OrderedSelection,
    role: Option<(Subject, Relation)>,
) -> ConstructionInput {
    ConstructionInput {
        role: role.map(|(subject, relation)| InputRole { subject, relation }),
        reference: Some(InputReference::Picks(selection)),
        value: None,
        reversed: None,
    }
}

pub(super) fn ruled<O: MemberOrder>(selection: Selection<O>, rule: &SelectionRule) -> Selection<O> {
    let (terms, resolved) = match selection.picks {
        Picks::Unread => return selection,
        Picks::Named(seeds) => (vec![seeds], None),
        Picks::Rule {
            terms, resolved, ..
        } => (terms.into_iter().map(|term| term.seeds).collect(), resolved),
    };
    Selection {
        picks: Picks::Rule {
            terms: terms
                .into_iter()
                .map(|seeds| RuleTerm {
                    rule: rule.clone(),
                    seeds,
                    propagation: None,
                })
                .collect(),
            excluded: Vec::new(),
            resolved,
        },
        ..selection
    }
}

pub(super) fn chained<O: MemberOrder>(selection: Selection<O>, chain: bool) -> Selection<O> {
    let propagation = Some(if chain {
        Propagation::Connected {
            continuity: Some(Continuity::G1),
            angle: None,
            gap: None,
        }
    } else {
        Propagation::Off
    });
    let picks = match selection.picks {
        Picks::Named(seeds) if !seeds.as_slice().is_empty() => Picks::Rule {
            terms: vec![RuleTerm {
                rule: SelectionRule::Explicit,
                seeds,
                propagation,
            }],
            excluded: Vec::new(),
            resolved: None,
        },
        Picks::Rule {
            terms,
            excluded,
            resolved,
        } => Picks::Rule {
            terms: terms
                .into_iter()
                .map(|term| RuleTerm {
                    propagation: propagation.clone(),
                    ..term
                })
                .collect(),
            excluded,
            resolved,
        },
        picks => picks,
    };
    Selection { picks, ..selection }
}

pub(super) fn expanded<O: MemberOrder + Clone>(
    selection: Selection<O>,
    chain: bool,
    native_options: &mut NativeOptions,
) -> Selection<O> {
    let stored = match &selection.picks {
        Picks::Unread => None,
        Picks::Named(seeds) => Some((seeds, seeds)),
        Picks::Rule {
            terms, resolved, ..
        } => match terms.as_slice() {
            [term] => Some((&term.seeds, resolved.as_ref().unwrap_or(&term.seeds))),
            _ => None,
        },
    };
    let set = stored
        .filter(|_| chain)
        .map(|(seeds, set)| (seeds.as_slice().len(), set.clone()));
    let Some((seeds, set)) = set.filter(|(seeds, _)| *seeds > 0) else {
        return chained(selection, chain);
    };
    let mut selection = chained(selection, chain);
    if let Picks::Rule {
        terms, resolved, ..
    } = &mut selection.picks
    {
        *resolved = Some(set);
        if seeds > 1 {
            terms.clear();
            native_options.insert(
                cadmpeg_ir::codec_name!("f3d:tangent_chain"),
                NativeOption::Bool(Dimension::Literal(true)),
            );
        }
    }
    selection
}

pub(super) fn offset_join(rounded: bool) -> OffsetJoin {
    if rounded {
        OffsetJoin::Round
    } else {
        OffsetJoin::Sharp
    }
}

pub(super) fn output(
    operation: DesignExtrudeOperation,
    body: Option<BodyForm>,
    targets: Targets,
) -> SolidOutput {
    let op = match operation {
        DesignExtrudeOperation::Join => Some(BooleanOp::Join),
        DesignExtrudeOperation::Cut => Some(BooleanOp::Cut),
        DesignExtrudeOperation::Intersect => Some(BooleanOp::Intersect),
        DesignExtrudeOperation::NewBody => None,
    };
    SolidOutput {
        body,
        boolean: Some(op.map_or(Boolean::NewBody, |op| Boolean::Apply {
            op,
            targets: Some(targets),
        })),
    }
}

fn combine(source: &mut Source<'_>, losses: &mut Vec<LossNote>) -> Option<FeatureOperation> {
    use crate::records::feature::combine::{DesignCombineDestination, DesignCombineForm};
    let stored = source.scope.combine_operation()?;
    let mut native_options = NativeOptions::new();
    if matches!(
        stored.destination,
        DesignCombineDestination::NewComponent { .. }
    ) {
        native_options.insert(
            cadmpeg_ir::codec_name!("f3d:combine_new_component"),
            NativeOption::Bool(Dimension::Literal(true)),
        );
    }
    let operation = if stored.operation == BooleanKind::Join
        && stored.keep_tools
        && stored.form != DesignCombineForm::OperandLists
    {
        match source.read.combine_deletes_solid(source.scope) {
            Some(false) => {
                source.assume(
                    F3dLossCode::FeatureCombineKeptToolsCutAssumed,
                    "the stored Join with kept tools is read as a Cut because its history transition deletes no solid body (DR-272)",
                );
                BooleanOp::Cut
            }
            Some(true) => BooleanOp::Join,
            None => {
                source.assume(
                    F3dLossCode::FeatureCombineKeptToolsJoinAssumed,
                    "the stored Join with kept tools is retained because its history transition could not be read (DR-272)",
                );
                BooleanOp::Join
            }
        }
    } else {
        match stored.operation {
            BooleanKind::Join => BooleanOp::Join,
            BooleanKind::Cut => BooleanOp::Cut,
            BooleanKind::Intersect => BooleanOp::Intersect,
        }
    };
    let tools = source.read.combine_tools(
        (source.feature, source.scope),
        stored,
        source.component,
        losses,
    );
    Some(FeatureOperation::Combine(Box::new(Combine {
        target: Some(source.records([stored.target_record_index], "the target body")),
        tools: source.selection(tools, "the tool bodies"),
        op: Some(operation),
        tools_after: Some(if stored.keep_tools {
            ToolDisposition::Kept
        } else {
            ToolDisposition::Consumed
        }),
        new_component: None,
        native_options,
        source_settings: NativeOptions::new(),
    })))
}

fn split(
    targets: SetSelection,
    tools: SplitTool,
    method: Option<SplitMethod>,
    form: PieceForm,
    source_settings: NativeOptions,
) -> FeatureOperation {
    FeatureOperation::Split(Box::new(Split {
        mode: SplitMode::ByTools {
            targets: Some(targets),
            tools,
            method,
            kept: Some(Kept::All { form: Some(form) }),
        },
        native_options: NativeOptions::new(),
        source_settings,
    }))
}

fn split_tool(
    group: &DesignConstructionOperandGroup,
    extend: Option<bool>,
    projected: bool,
    source_settings: &mut NativeOptions,
    source: &mut Source<'_>,
) -> SplitTool {
    const OPERAND: &str = "the splitting tool";
    let picks = source.read.members(source.scope, group);
    if let Some(plane) = plane_tool(&picks, source, OPERAND) {
        if let Some(extend) = extend {
            source_settings.insert(
                cadmpeg_ir::codec_name!("f3d:extend_splitting_tool"),
                NativeOption::Bool(Dimension::Literal(extend)),
            );
        }
        return plane;
    }
    if let Some(reason) = unresolved_split_tool(&picks).filter(|_| !projected) {
        source.assume(
            F3dLossCode::FeatureSplitToolFaceUnresolved,
            format_args!("tool group {}: {reason}", group.record_index),
        );
    }
    SplitTool::Geometry {
        tools: source.selection(picks, OPERAND),
        extend: extend.map(|extend| {
            if extend {
                ToolExtension::Extended { method: None }
            } else {
                ToolExtension::Off
            }
        }),
    }
}

pub(super) fn plane_tool(
    picks: &[Picked],
    source: &mut Source<'_>,
    operand: &'static str,
) -> Option<SplitTool> {
    use cadmpeg_ir::design::selection::PickTarget;
    let [Picked {
        target: PickTarget::Datum { .. } | PickTarget::Principal { .. },
        ..
    }] = picks
    else {
        return None;
    };
    Some(SplitTool::Plane(Box::new(Construction::new(
        vec![ConstructionInput::coincident(
            source.selection(picks.to_vec(), operand),
        )],
        None,
    ))))
}

/// Why the splitting tool that `picks` select does not state its surface: a
/// member selects a Sketch curve (DR-1075), or names no face, Work Plane or
/// Sketch curve and caches no geometry.
fn unresolved_split_tool(picks: &[Picked]) -> Option<String> {
    use cadmpeg_ir::design::selection::{NativeOwner, PickTarget};
    let count =
        |test: fn(&PickTarget) -> bool| picks.iter().filter(|pick| test(&pick.target)).count();
    let curves = count(|target| {
        matches!(
            target,
            PickTarget::SketchEntity(_)
                | PickTarget::SpatialSketchEntity(_)
                | PickTarget::Native {
                    within: Some(NativeOwner::Sketch(_)),
                }
        )
    });
    if curves > 0 {
        return Some(format!(
            "{curves} member(s) select a Sketch curve, which names no face and no Work Plane, and the surface that the split cuts with is not read (DR-1075)"
        ));
    }
    let unnamed = picks
        .iter()
        .filter(|pick| {
            pick.target == PickTarget::Native { within: None }
                && pick.witness.is_none()
                && pick.resolved.as_ref().is_none_or(Vec::is_empty)
        })
        .count();
    (unnamed > 0).then(|| format!("{unnamed} member(s) name no face, Work Plane or Sketch curve"))
}

pub(crate) fn restate_split_tool_faces(
    design: &cadmpeg_ir::document::Design,
    losses: &mut Vec<LossNote>,
) {
    let code = F3dLossCode::FeatureSplitToolFaceUnresolved.kind();
    if !losses.iter().any(|loss| loss.code == code) {
        return;
    }
    let cleared: BTreeSet<String> = design
        .features
        .iter()
        .filter_map(|feature| {
            let FeatureOperation::Split(split) = &feature.definition.operation else {
                return None;
            };
            let SplitMode::ByTools {
                tools: SplitTool::Geometry { tools, .. },
                method,
                ..
            } = &split.mode
            else {
                return None;
            };
            if matches!(
                method,
                Some(SplitMethod::Project(direction))
                    if matches!(direction.as_ref(), ProjectionDirection::SketchNormal)
            ) {
                return None;
            }
            let Picks::Named(picks) = &tools.picks else {
                return None;
            };
            unresolved_split_tool(picks.as_slice())
                .is_none()
                .then(|| format!("feature {}: tool group ", feature.id))
        })
        .collect();
    if cleared.is_empty() {
        return;
    }
    losses.retain(|loss| {
        !(loss.code == code
            && cleared
                .iter()
                .any(|prefix| loss.message.starts_with(prefix)))
    });
}

/// The projection of a tool group whose members all select curves of planar
/// Sketches: a split cuts with the surface that a curve sweeps along its Sketch
/// normal. For a split of bodies this is an assumption (DR-1075).
fn sketch_split_method(picks: &[Picked]) -> Option<SplitMethod> {
    use cadmpeg_ir::design::selection::PickTarget;
    (!picks.is_empty()
        && picks
            .iter()
            .all(|pick| matches!(pick.target, PickTarget::SketchEntity(_))))
    .then(|| SplitMethod::Project(Box::new(ProjectionDirection::SketchNormal)))
}

fn spatial_split_method(picks: &[Picked], read: &Read<'_>) -> Option<SplitMethod> {
    read.spatial_curves_normal(picks).map(|normal| {
        SplitMethod::Project(Box::new(ProjectionDirection::Along(Construction::<
            kinds::Direction,
        >::new(
            Vec::new(),
            Some(normal),
        ))))
    })
}

fn split_body(extend: Option<bool>, source: &mut Source<'_>) -> Option<FeatureOperation> {
    let [tool, targets] = source.read.groups(source.scope) else {
        return None;
    };
    if targets.role() != DesignOperandRole::BODIES_A
        || source
            .scope
            .unclosed_group_precedes(tool.scope_reference_ordinal)
    {
        return None;
    }
    let (tool, targets) = (*tool, *targets);
    let mut source_settings = NativeOptions::new();
    let faces = tool
        .members()
        .iter()
        .map(|member| source.read.face(source.scope, member.value))
        .collect::<Option<Vec<_>>>()
        .filter(|_| tool.role() == DesignOperandRole::ROLE_0X9);
    let whole = |faces: &Vec<&DesignFaceOperand>| matches!(faces.as_slice(), [face] if face.recipe_program.as_slice() == [0, -1]);
    if faces.is_some_and(|faces| !whole(&faces)) {
        source.assume(
            F3dLossCode::FeatureSplitBodyFaceToolGroupAssumed,
            format_args!(
                "the face recipes of group {} are read as the splitting surfaces (DR-878)",
                tool.record_index
            ),
        );
    }
    let picks = source.read.members(source.scope, tool);
    let method = sketch_split_method(&picks);
    if method.is_some() {
        source.assume(
            F3dLossCode::FeatureSplitSketchNormalAssumed,
            "Sketch curve tools are projected along their Sketch normals",
        );
    }
    let targets = source.members(Some(targets), "the target bodies");
    let tools = split_tool(tool, extend, method.is_some(), &mut source_settings, source);
    Some(split(
        targets,
        tools,
        method,
        PieceForm::Bodies,
        source_settings,
    ))
}

/// A split of faces stores its tool group at ordinal 0 of its reference table
/// and the faces to split in a group of role 0x10.
fn split_face(source: &mut Source<'_>) -> Option<FeatureOperation> {
    use crate::records::feature::split_face::{
        DesignSplitFaceDirectionReference, DesignSplitFaceMethod, DesignSplitFaceOperation,
    };
    use cadmpeg_ir::design::selection::PickTarget;
    let groups = source.read.groups(source.scope);
    let at_start = groups
        .iter()
        .copied()
        .find(|group| group.scope_reference_ordinal == 0);
    let tool = at_start.or_else(|| {
        let mut tools = groups.iter().copied().filter(|group| {
            matches!(
                group.role(),
                DesignOperandRole::ROLE_0X9 | DesignOperandRole::ROLE_0X21
            )
        });
        tools.next().filter(|_| tools.next().is_none())
    });
    let mut faces = groups.iter().copied().filter(|group| {
        group.role() == DesignOperandRole::ROLE_0X10
            && tool.is_none_or(|tool| tool.record_index != group.record_index)
    });
    let targets = faces.next().filter(|_| faces.next().is_none());
    if tool.is_none() && targets.is_none() {
        return None;
    }
    if !is_split_partition(source.scope, groups, tool, targets) {
        source.assume(
            F3dLossCode::FeatureSplitFaceGroupsUnresolved,
            "the tool, the target faces and the direction are read although their references are no complete ordered partition of the scope (DR-572)",
        );
    }
    if source
        .scope
        .split_face_operation()
        .is_some_and(DesignSplitFaceOperation::carrier_type_assumed)
    {
        source.assume(
            F3dLossCode::FeatureSplitFaceCarrierTypeAssumed,
            "the direction record is read as a point-direction carrier although its inline type qualifier names another type (DR-575)",
        );
    }
    let targets = source.members::<Unordered>(targets, "the target faces");
    let direction = |source: &mut Source<'_>| {
        let stored = source.scope.split_face_operation()?;
        let resolved = stored
            .direction
            .as_ref()
            .and_then(|direction| direction.value)
            .and_then(|vector| source.owner_vector(vector, &stored.direction_frame));
        // A complete input run gives the selections of the direction. Otherwise
        // the carrier of the vector stands beside the inputs that are read.
        let count = stored
            .inputs
            .iter()
            .filter(|input| !matches!(input.value, DesignSplitFaceDirectionReference::Null))
            .count();
        let selected = stored.inputs_complete && count != 0;
        let references = std::iter::once(&stored.direction_reference)
            .filter(|_| !selected)
            .chain(stored.inputs.iter().map(|input| &input.value))
            .filter(|reference| !matches!(reference, DesignSplitFaceDirectionReference::Null));
        // One input is parallel to the direction. Several inputs, such as two
        // points, give it together.
        let sole = selected && count == 1;
        let role = sole.then_some((Subject::Whole, Relation::Parallel));
        let inputs = references
            .map(|reference| {
                let mut reversed = None;
                let selection = match reference.local_record_index() {
                    Some(record) if sole => {
                        let selection = stored
                            .input_selections
                            .iter()
                            .find(|selection| selection.record_index == record);
                        let (pick, against) =
                            source
                                .read
                                .direction_pick(source.scope, record, selection, resolved);
                        reversed = against;
                        source.selection(vec![pick], "the split direction")
                    }
                    Some(record) if selected => source.records([record], "the split direction"),
                    Some(record) => read::record(record),
                    None => source.unread("a reference of the split direction"),
                };
                ConstructionInput {
                    reversed,
                    ..input(selection, role.clone())
                }
            })
            .collect();
        Some(SplitMethod::Project(Box::new(ProjectionDirection::Along(
            Construction::<kinds::Direction>::new(inputs, resolved),
        ))))
    };
    let picks = tool.map_or_else(Vec::new, |tool| source.read.members(source.scope, tool));
    let curves = picks.iter().all(|pick| {
        matches!(
            pick.target,
            PickTarget::SketchEntity(_) | PickTarget::SpatialSketchEntity(_)
        )
    });
    let (extend, method) = match source.scope.split_face_operation().map_or(
        DesignSplitFaceMethod::Unresolved,
        DesignSplitFaceOperation::method,
    ) {
        DesignSplitFaceMethod::Unresolved => (None, None),
        DesignSplitFaceMethod::SurfaceIntersection { extend } => {
            let method = sketch_split_method(&picks).or_else(|| {
                let method = spatial_split_method(&picks, source.read)?;
                source.assume(
                    F3dLossCode::FeatureSplitSketchNormalAssumed,
                    "the surface intersection cuts with the surface that each curve of a spatial Sketch sweeps along the normal of the stored Sketch plane (DR-4065G)",
                );
                Some(method)
            });
            (Some(extend), Some(method.unwrap_or(SplitMethod::Intersect)))
        }
        DesignSplitFaceMethod::ClosestPoint => (
            None,
            Some(SplitMethod::Project(Box::new(
                ProjectionDirection::SurfaceNormal,
            ))),
        ),
        DesignSplitFaceMethod::AlongVector => (None, direction(source)),
    };
    if method.is_none() {
        source.unstated("the split method");
    }
    if let Some(SplitMethod::Project(direction)) = &method {
        if matches!(direction.as_ref(), ProjectionDirection::Along(along) if along.resolved.is_none())
        {
            source.unstated("the vector of the split direction");
        }
    }
    let mut source_settings = NativeOptions::new();
    let tools = match tool {
        Some(tool) => {
            let projected = curves && matches!(method, Some(SplitMethod::Project(_)));
            split_tool(tool, extend, projected, &mut source_settings, source)
        }
        None => SplitTool::Geometry {
            tools: source.unread("the splitting tool"),
            extend: None,
        },
    };
    Some(split(
        targets,
        tools,
        method,
        PieceForm::Faces,
        source_settings,
    ))
}

fn is_split_partition(
    scope: &DesignParameterScope,
    groups: &[&DesignConstructionOperandGroup],
    tool: Option<&DesignConstructionOperandGroup>,
    targets: Option<&DesignConstructionOperandGroup>,
) -> bool {
    use crate::records::feature::split_face::{
        DesignSplitFaceDirectionReference, DesignSplitFaceMethod,
    };
    let (Some(tool), Some(targets)) = (tool, targets) else {
        return false;
    };
    let stored = scope.split_face_operation();
    let grouped = [tool, targets].into_iter().flat_map(|group| {
        let members = group.members().iter().map(|member| member.value);
        std::iter::once(group.record_index).chain(members)
    });
    let directions = stored.into_iter().flat_map(|stored| {
        std::iter::once(&stored.direction_reference)
            .chain(stored.inputs.iter().map(|input| &input.value))
            .filter_map(DesignSplitFaceDirectionReference::local_record_index)
    });
    groups.len() == 2
        && tool.scope_reference_ordinal == 0
        && u32::try_from(tool.members().len() + 1) == Ok(targets.scope_reference_ordinal)
        && !tool.members().is_empty()
        && !targets.members().is_empty()
        && matches!(
            tool.role(),
            DesignOperandRole::ROLE_0X9 | DesignOperandRole::ROLE_0X21
        )
        && stored.is_none_or(|stored| {
            stored.method() != DesignSplitFaceMethod::AlongVector || stored.inputs_complete
        })
        && grouped
            .chain(directions)
            .eq(scope.reference_members().values().copied())
}

fn delete_faces(heal: Heal, source: &mut Source<'_>) -> FeatureOperation {
    let faces = match source.read.groups(source.scope) {
        [group]
            if group.scope_reference_ordinal == 0
                && group.role() == DesignOperandRole::ROLE_0X10 =>
        {
            Some(*group)
        }
        _ => None,
    };
    if !known_delete_face_frame(source.scope) {
        source.assume(
            F3dLossCode::DeleteFaceFrameControlsAssumed,
            "the controls of the frame are assumed not to change the removal of the faces and the healing of the body",
        );
    }
    let count = source
        .scope
        .reference_count_offset()
        .checked_sub(source.scope.byte_offset());
    let wide = u64::try_from(crate::layout::surface_delete_face_wide_prologue::REFERENCE_COUNT);
    if heal == Heal::Open && count == wide.ok() {
        source.assume(
            F3dLossCode::SurfaceDeleteFaceWidePrologueAssumed,
            "the wide prologue is assumed not to change the removal of the faces without healing",
        );
    }
    FeatureOperation::DeleteFaces(Box::new(DeleteFaces {
        faces: source.members(faces, "the faces to delete"),
        heal: Some(heal),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

fn assume_table(
    stored: &crate::records::feature::direct_face::DesignShellOperation,
    source: &mut Source<'_>,
) {
    let outside = stored
        .outside
        .as_ref()
        .map(|wall| wall.thickness_record_index);
    let groups = source.read.groups(source.scope).iter().filter(|group| {
        matches!(
            group.role(),
            DesignOperandRole::BODIES_A | DesignOperandRole::ROLE_0X10
        )
    });
    let listed = groups
        .flat_map(|group| {
            std::iter::once(group.record_index)
                .chain(group.members().iter().map(|member| member.value))
        })
        .chain([stored.thickness_record_index])
        .chain(outside)
        .collect::<BTreeSet<_>>();
    let table = source.scope.reference_members().values();
    let table = table.copied().collect::<BTreeSet<_>>();
    if table != listed {
        let others = table.difference(&listed).collect::<BTreeSet<_>>();
        let missing = listed.difference(&table).collect::<BTreeSet<_>>();
        source.assume(
            F3dLossCode::FeatureShellTableMembersAssumed,
            format_args!(
                "the shell is read from its body and removed-face groups and its walls although the reference table also names the records {others:?} and leaves out {missing:?} (DR-330)"
            ),
        );
    }
}

fn shell(
    stored: &crate::records::feature::direct_face::DesignShellOperation,
    source: &mut Source<'_>,
) -> Option<FeatureOperation> {
    let mm = stored.thickness.get() * MM_PER_CM;
    let thickness = match stored.outside.as_ref() {
        None => Thickness::OneSide {
            value: Some(source.owned(
                PositiveLength::new(mm)?,
                mm,
                Quantity::LENGTH,
                stored.thickness_record_index,
            )),
            side: Some(if stored.outward {
                WallSide::Outside
            } else {
                WallSide::Inside
            }),
        },
        Some(outside) => {
            let outer = outside.thickness.get() * MM_PER_CM;
            Thickness::Offsets {
                outside: Some(source.owned(
                    Length::new(outer)?,
                    outer,
                    Quantity::LENGTH,
                    outside.thickness_record_index,
                )),
                inside: Some(source.owned(
                    Length::new(mm)?,
                    mm,
                    Quantity::LENGTH,
                    stored.thickness_record_index,
                )),
            }
        }
    };
    let body_group = source.group(DesignOperandRole::BODIES_A);
    let removed = source.group(DesignOperandRole::ROLE_0X10);
    let mut native_options = NativeOptions::new();
    let bodies = body_group.map(|group| source.members(Some(group), "the shelled bodies"));
    assume_table(stored, source);
    if body_group.is_some() && removed.is_some() {
        source.assume(
            F3dLossCode::FeatureShellGroupRolesAssumed,
            "the group of removed faces and the group of bodies are both read as operands",
        );
    }
    let removes_nothing =
        !source.read.groups(source.scope).iter().any(|group| {
            group.role() == DesignOperandRole::ROLE_0X10 && !group.members().is_empty()
        });
    let unclosed_groups = &source.scope.unclosed_construction_operand_groups;
    let unclosed = match stored.group_record_index {
        Some(group) => unclosed_groups.contains(&group),
        None => !unclosed_groups.is_empty(),
    };
    let removed = match removed {
        None if bodies.is_some() && removes_nothing && !unclosed => {
            selections::selection(Vec::new()).unwrap_or_else(|_| selections::unread())
        }
        removed => {
            let operand = if removed.is_none() && !removes_nothing {
                "the removed faces (DR-3805)"
            } else if removed.is_none() && unclosed {
                "the removed faces, because the construction group that can hold them does not close"
            } else {
                "the removed faces"
            };
            let removed = source.members(removed, operand);
            expanded(removed, stored.tangent_chain, &mut native_options)
        }
    };
    Some(FeatureOperation::Shell(Box::new(ShellFeature {
        bodies,
        removed,
        thickness: Some(thickness),
        faces: Vec::new(),
        join: stored.rounded_corners.map(offset_join),
        face_meeting: None,
        native_options,
        source_settings: NativeOptions::new(),
    })))
}

#[cfg(test)]
mod parallel_project_tests {
    use super::*;
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
    use cadmpeg_ir::design::feature::{FeatureDefinition, OperationFamily};

    #[test]
    fn parallel_project_matches_serial_eval_and_preserves_refusals() {
        let count = 40_u32;
        let scopes: Vec<DesignParameterScope> = (1..=count)
            .map(|record| {
                DesignParameterScope::empty(
                    &format!("f3d:Design/BulkStream.dat:design-parameter-scope#{record}"),
                    DesignFeatureKind::Extrude,
                    record,
                )
            })
            .collect();
        let records = super::super::records::Records::default();
        let read_sketches = super::super::sketch::Sketches::default();
        let feature_ids = BTreeSet::new();
        let def_id = ProductDefinitionId::mint("f3d:model:component#root").unwrap();
        let spanned = BTreeSet::new();
        let definitions = BTreeMap::new();
        let operand_keys = crate::tree::operand_keys::OperandKeys::new(&[], &[], &[]);
        let occ_places = super::super::joint::Places::new(&[], &[], &operand_keys);
        let index = read::Index::new(&records, &[], None, (&[], &[], &[]), &[]);
        let read = Read::new(
            &index,
            &read_sketches,
            &feature_ids,
            read::Scope {
                definition: &def_id,
                spanned: &spanned,
                definitions: &definitions,
                places: &occ_places,
                inserted: None,
            },
        );
        let places = HashMap::new();
        let transfers = HashMap::new();
        let inputs = Inputs {
            parameters: &[],
            scopes: &scopes,
            places: &places,
            transfers: &transfers,
        };
        let make_features = || -> Vec<Feature> {
            scopes
                .iter()
                .map(|scope| Feature {
                    id: crate::record_ids::neutral_feature_id(scope),
                    name: None,
                    suppressed: None,
                    definition: FeatureDefinition {
                        operation: FeatureOperation::Unresolved {
                            family: OperationFamily::Extrude,
                            native_options: NativeOptions::new(),
                            source_settings: NativeOptions::new(),
                        },
                        assembly: None,
                        refine: None,
                        fuzzy_tolerance: None,
                    },
                    placement: None,
                    component: None,
                    driven_by: None,
                    unstated: None,
                    native_ref: cadmpeg_ir::native::native_record_id(scope.id.clone()),
                })
                .collect()
        };

        let mut parallel_features = make_features();
        let mut parallel_losses = Vec::new();
        let arena_p = DecodeArena::new();
        let (ctx_p, _) =
            DecodeContext::from_root_bytes(b"p", &arena_p, &DecodePolicy::desktop()).unwrap();
        let parallel_out = project(
            &ctx_p,
            &mut parallel_features,
            &read,
            inputs,
            &mut parallel_losses,
        )
        .unwrap();

        let mut serial_features = make_features();
        let mut serial_losses = Vec::new();
        let mut serial_out = Projected {
            marks: Vec::new(),
            incomplete: BTreeSet::new(),
            native: BTreeSet::new(),
            bound_move_faces: BTreeSet::new(),
            absent_limits: BTreeMap::new(),
        };
        let arena_s = DecodeArena::new();
        let (ctx_s, _) =
            DecodeContext::from_root_bytes(b"s", &arena_s, &DecodePolicy::desktop()).unwrap();
        for (feature, scope) in serial_features.iter_mut().zip(&scopes) {
            let outcome = eval_feature(&ctx_s, feature, scope, &read, &inputs).unwrap();
            apply_outcome(feature, outcome, &mut serial_out, &mut serial_losses);
        }

        assert_eq!(parallel_features, serial_features);
        assert_eq!(parallel_losses, serial_losses);
        assert_eq!(parallel_out.marks, serial_out.marks);
        assert_eq!(parallel_out.incomplete, serial_out.incomplete);
        assert_eq!(parallel_out.native, serial_out.native);
        assert_eq!(parallel_out.bound_move_faces, serial_out.bound_move_faces);

        let mut tiny_policy = DecodePolicy::desktop();
        tiny_policy.limits.max_entities = 0;
        let arena_r = DecodeArena::new();
        let (ctx_r, _) = DecodeContext::from_root_bytes(b"r", &arena_r, &tiny_policy).unwrap();
        let mut fused_features = make_features();
        let mut fused_losses = Vec::new();
        let fused_out = project(
            &ctx_r,
            &mut fused_features,
            &read,
            inputs,
            &mut fused_losses,
        )
        .unwrap();
        assert_eq!(fused_out.incomplete, serial_out.incomplete);
        assert_eq!(fused_losses, serial_losses);
    }
}
