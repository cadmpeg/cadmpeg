// SPDX-License-Identifier: Apache-2.0
//! The construction geometry, sweeps, shells, body operations and patterns of
//! a Fusion timeline in the v11 design layer (§6.2 to §6.5), read from the
//! scope records and their operand records.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::ids::document_prefix;
use cadmpeg_f3d_native::records::feature::combine::BooleanKind;
use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionInput, InputReference, InputRole, Relation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::NameKind;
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
    Anchor, Continuity, MemberOrder, Members, OrderedSelection, Picked, Picks, Propagation,
    RuleTerm, Selection, SelectionRule, SetSelection, Unordered,
};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{FiniteReal, Length, PositiveLength};
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::Exactness;

use super::captured_positions::Captured;
use super::exactness::{self, Mark, MarkOwner};
use super::extrude::absent_limit::AbsentLimit;
use super::parameters::OwnerPlace;
use super::read::{
    self, group_picks, group_rule, unheld_face_edges, unheld_loop_edges, Read, Together,
};
use super::{bodies, pattern, selections, sheet_metal, stored, surfaces};
use crate::design::feature_project::delete_face::known_delete_face_frame;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::derived_base::is_derived_base;
use cadmpeg_f3d_native::records::feature::direction_frame::DesignDirectionFrame;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayload,
};
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;

#[cfg(test)]
pub(super) mod tests;

pub(super) use crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE as MM_PER_CM;

pub(super) const TARGET_BODIES: &str = "the target bodies";

pub(super) fn names_bodies(role: DesignOperandRole) -> bool {
    matches!(
        role,
        DesignOperandRole::BODIES_A | DesignOperandRole::BODIES_B
    )
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum UnboundLink {
    Owner(u32),
    Parameter(cadmpeg_ir::design::ids::ParameterId),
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
    severed: RefCell<BTreeSet<u32>>,
    charged_links: RefCell<BTreeSet<UnboundLink>>,
    pub(super) bound_move_faces: bool,
    absent_limits: bool,
}

/// The readings of a stored value whose frame is assumed.
const FRAME_UNREAD: &str = "is stated as stored, in the frame of the component that owns the feature, although the locators of its record are not read";
const FRAME_UNSTATED: &str = "is stated as stored, in the frame of the component that owns the feature, although its record names no locators";
const FRAME_UNPLACED: &str = "is stated as stored, in the frame of the component that owns the feature, although the locator of that component names no operation table";
const FRAME_TURNED: &str = "is taken from the frame of the component that its record names into that of the component that owns the feature";

/// What the parameter of an operand's owner record gives.
pub(super) enum Bound<T> {
    /// The record has no parameter of the quantity.
    Unowned,
    Owned(Option<Dimension<T>>),
}

impl<T> Bound<T> {
    pub(super) fn value(self) -> Option<Dimension<T>> {
        match self {
            Self::Unowned => None,
            Self::Owned(value) => value,
        }
    }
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
            severed: RefCell::default(),
            charged_links: RefCell::default(),
            bound_move_faces: false,
            absent_limits: true,
        }
    }

    /// The component that the feature works in: the one that it states, or the
    /// definition of its scope. A feature of an archive member that states none
    /// has its model owner, where that reads.
    pub(super) fn home(&self) -> Option<&'a ProductDefinitionId> {
        if self.lacks_member_component() {
            self.read.member_owners.get(self.feature)
        } else {
            Some(self.component.unwrap_or(self.read.definition()))
        }
    }

    /// Whether the feature belongs to an archive member and states no component.
    pub(super) fn lacks_member_component(&self) -> bool {
        self.component.is_none() && self.is_of_member()
    }

    pub(super) fn is_of_member(&self) -> bool {
        !document_prefix(&self.scope.id).is_empty()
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
        self.assumed.push(self.assumption(code, text));
    }

    pub(super) fn assumption(&self, code: F3dLossCode, text: impl std::fmt::Display) -> LossNote {
        code.note(format!("feature {}: {text}.", self.feature))
            .with_entity(self.feature.as_str())
    }

    pub(super) fn owner_vector(
        &mut self,
        vector: [FiniteReal; 3],
        frame: &DesignDirectionFrame,
    ) -> Option<UnitVector3> {
        let unit = |vector: [FiniteReal; 3]| {
            let [x, y, z] = vector.map(FiniteReal::get);
            UnitVector3::normalized(Vector3::new(x, y, z))
        };
        let stored = unit(vector)?;
        let split_face = self.scope.kind() == DesignFeatureKind::SplitFace;
        let (resolved, assumed) = match frame {
            DesignDirectionFrame::Owner => (stored, None),
            DesignDirectionFrame::Unplaced { .. } => {
                (stored, (!split_face).then_some(FRAME_UNPLACED))
            }
            DesignDirectionFrame::Located { assumed, .. } => {
                match frame.vector(vector).and_then(unit) {
                    Some(resolved) => {
                        let (rv, sv) = (Vector3::from(resolved), Vector3::from(stored));
                        let turn = Vector3::new(rv.x - sv.x, rv.y - sv.y, rv.z - sv.z).norm();
                        if turn > self.read.tolerances.angular.get() {
                            (resolved, (split_face || *assumed).then_some(FRAME_TURNED))
                        } else {
                            (stored, None)
                        }
                    }
                    None => (stored, Some(FRAME_UNREAD)),
                }
            }
            DesignDirectionFrame::Unstated => {
                let one_frame = self.read.registers_one_component(self.scope);
                (stored, (!one_frame).then_some(FRAME_UNSTATED))
            }
            DesignDirectionFrame::Unread => (stored, Some(FRAME_UNREAD)),
        };
        if let Some(reading) = assumed {
            self.assume_reading("the vector of the direction", reading);
        }
        Some(resolved)
    }

    fn assume_reading(&mut self, value: &str, reading: &str) {
        self.assume(
            F3dLossCode::FeatureDirectionFrameAssumed,
            format_args!("{value} {reading} (DR-4642)"),
        );
    }

    /// Charge `value`, whose stored numbers have the frames `frames`, where one
    /// of these frames is assumed.
    pub(super) fn assume_frames<'f>(
        &mut self,
        frames: impl IntoIterator<Item = &'f DesignDirectionFrame>,
        value: &str,
    ) {
        let reading = frames.into_iter().find_map(|frame| match frame {
            DesignDirectionFrame::Owner => None,
            DesignDirectionFrame::Located { assumed, .. } => {
                (*assumed && frame.moves()).then_some(FRAME_TURNED)
            }
            DesignDirectionFrame::Unplaced { .. } => Some(FRAME_UNPLACED),
            DesignDirectionFrame::Unstated => {
                let one_frame = self.read.registers_one_component(self.scope);
                (!one_frame).then_some(FRAME_UNSTATED)
            }
            DesignDirectionFrame::Unread => Some(FRAME_UNREAD),
        });
        if let Some(reading) = reading {
            self.assume_reading(value, reading);
        }
    }

    /// Charge a position on a reconstructed plane whose point-data record has the
    /// stated frame `frame`: that the plane has this frame too is assumed.
    pub(super) fn assume_plane_frame(&mut self, frame: &DesignDirectionFrame) {
        if matches!(frame, DesignDirectionFrame::Located { assumed: false, .. }) && frame.moves() {
            self.assume_reading(
                "a position",
                "is on a reconstructed plane, which is read in the frame of the component that the point-data record names",
            );
        }
    }

    pub(super) fn charge_zero(&mut self, parameter: Option<&DesignParameter>, operand: &str) {
        let Some(parameter) = parameter.filter(|parameter| {
            matches!(&parameter.value, Some(ParameterValue::Number(value)) if value.get() == 0.0)
                && parameter.definition.expression().is_some()
                && !super::rib::literal_zero(parameter)
        }) else {
            return;
        };
        let link = self.owner_record(parameter).map_or_else(
            || UnboundLink::Parameter(parameter.id.clone()),
            UnboundLink::Owner,
        );
        if !self.charged_links.borrow_mut().insert(link) {
            return;
        }
        self.assume(
            F3dLossCode::FeatureParameterValueUnbound,
            format_args!(
                "the expression of parameter {} gives its {operand} the value 0; the operation has no {operand} and does not name the parameter",
                parameter.id
            ),
        );
    }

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

    /// The selection of the members of the groups at `records`, in that order.
    /// Where the input state does not hold all that a group selects, no set is
    /// stated.
    pub(super) fn listed<O: MemberOrder>(
        &mut self,
        records: impl IntoIterator<Item = u32>,
        operand: &'static str,
    ) -> Selection<O> {
        let listed = self.operands_at::<O>(records);
        self.combined(listed, false, operand)
    }

    /// As [`Self::listed`], and a set that the input state holds is stated.
    pub(super) fn listed_sets<O: MemberOrder>(
        &mut self,
        records: impl IntoIterator<Item = u32>,
        operand: &'static str,
    ) -> Selection<O> {
        let listed = self.operands_at::<O>(records);
        self.combined(listed, true, operand)
    }

    fn operands_at<O: MemberOrder>(&self, records: impl IntoIterator<Item = u32>) -> Listed {
        let groups = self.read.groups(self.scope);
        let mut listed = Listed::default();
        for record in records {
            let group = groups.iter().find(|group| group.record_index == record);
            match group.filter(|group| !group.members().is_empty()) {
                Some(group) => listed.add(
                    self.read.members(self.scope, group),
                    Read::together::<O>(self.scope, group),
                ),
                None => listed.add::<O>(vec![self.read.pick(self.scope, record)], Together::Alone),
            }
        }
        listed
    }

    /// The selection of the picks of `listed`. It states the sets that the
    /// groups select where `sets` and the input state holds all of them.
    pub(super) fn combined<O: MemberOrder>(
        &mut self,
        listed: Listed,
        sets: bool,
        operand: &'static str,
    ) -> Selection<O> {
        let selection = self.selection::<O>(listed.seeds, operand);
        let resolved = if listed.unheld {
            None
        } else {
            let held = (sets && listed.held)
                .then(|| Members::new(listed.set).ok())
                .flatten();
            if held.is_none() {
                return selection;
            }
            held
        };
        let picks = match selection.picks {
            Picks::Named(seeds) => group_picks(seeds, resolved),
            picks => picks,
        };
        Selection { picks, ..selection }
    }

    pub(super) fn role_members<O: MemberOrder>(
        &mut self,
        admits: impl Fn(DesignOperandRole) -> bool,
        operand: &'static str,
    ) -> Selection<O> {
        let mut listed = Listed::default();
        let groups = self.read.groups(self.scope);
        for group in groups.iter().filter(|group| admits(group.role())) {
            listed.add(
                self.read.members(self.scope, group),
                Read::together::<O>(self.scope, group),
            );
        }
        self.combined(listed, false, operand)
    }

    pub(super) fn form(&mut self, operation: DesignExtrudeOperation) -> Option<BodyForm> {
        self.inferred_form(operation, None, None)
    }

    pub(super) fn stored_form(
        &mut self,
        operation: DesignExtrudeOperation,
        flag: Option<cadmpeg_f3d_native::records::feature::path_features::DesignStoredFlag>,
    ) -> Option<BodyForm> {
        let Some(flag) = flag else {
            return self.form(operation);
        };
        let offset = flag.offset;
        let named = flag.set().map(|solid| {
            if solid {
                BodyForm::Solid
            } else {
                BodyForm::Sheet
            }
        });
        let disagreement = match &named {
            None => format!("its solid flag at offset {offset} stores {}", flag.value),
            Some(BodyForm::Sheet) if operation != DesignExtrudeOperation::NewBody => format!(
                "its solid flag at offset {offset} names a surface body, which the result operation contradicts"
            ),
            Some(form) if self.read.form(self.scope).as_ref() == Some(form) => return named,
            Some(BodyForm::Sheet) => format!("its solid flag at offset {offset} names a surface body, and a body that the feature makes is not a resolved sheet"),
            Some(_) => format!("its solid flag at offset {offset} names a solid body, and a body that the feature makes is not a resolved solid"),
        };
        self.inferred_form(operation, named, Some(disagreement))
    }

    fn inferred_form(
        &mut self,
        operation: DesignExtrudeOperation,
        named: Option<BodyForm>,
        disagreement: Option<String>,
    ) -> Option<BodyForm> {
        let (form, source) = match (self.read.form(self.scope), named) {
            (Some(form), _) if disagreement.is_none() => return Some(form),
            (Some(form), _) => (form, "the bodies that the feature makes"),
            (None, _) if operation != DesignExtrudeOperation::NewBody => {
                (BodyForm::Solid, "the result operation")
            }
            (None, Some(form)) => (form, "its solid flag"),
            (None, None) => {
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

    pub(super) fn unread_targets(&mut self) -> Targets {
        if !self.scope.enters_empty_state() {
            self.unread.push(TARGET_BODIES);
        }
        Targets::unread(Anchor::Input)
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
        } else {
            return self.unread_targets();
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
        self.place_in_list(parameter, self.scope.record_index)
            .is_some()
    }

    pub(super) fn is_owned_by(&self, parameter: &DesignParameter, record: u32) -> bool {
        self.is_listed_by(parameter, self.scope.record_index, record)
    }

    fn is_listed_by(&self, parameter: &DesignParameter, list: u32, record: u32) -> bool {
        self.place_in_list(parameter, list)
            .is_some_and(|place| place.owner_index == record)
    }

    fn place_in_list(&self, parameter: &DesignParameter, list: u32) -> Option<&OwnerPlace> {
        let stream = cadmpeg_f3d_native::ids::native_stream(&self.scope.id);
        parameter
            .native_ref
            .as_ref()
            .and_then(|id| self.places.get(id.as_str()))
            .filter(|place| Some(place.list.0.as_str()) == stream && place.list.1 == list)
    }

    pub(super) fn scalar<T>(
        &mut self,
        record: u32,
        quantity: Quantity,
        literal: impl Fn(f64) -> Option<T>,
    ) -> Option<Dimension<T>> {
        if let Bound::Owned(value) = self.bound_value(record, quantity, &literal) {
            return value;
        }
        let value = literal(self.stored_value(record)?)?;
        self.cached(record);
        Some(Dimension::Literal(value))
    }

    /// The value that owner record `record` stores, in database units.
    fn stored_value(&self, record: u32) -> Option<f64> {
        let owner = self.read.scalar_owner(self.scope, record)?;
        Some(owner.evaluated_value().get())
    }

    /// The value of an operand whose owner record has a parameter of
    /// `quantity`: that parameter where it agrees with the stored value, and
    /// otherwise the stored value, which `literal` reads.
    pub(super) fn bound_value<T>(
        &self,
        record: u32,
        quantity: Quantity,
        literal: impl Fn(f64) -> Option<T>,
    ) -> Bound<T> {
        let Some(parameter) = self.owner(record, &ValueKind::Quantity(quantity)) else {
            return Bound::Unowned;
        };
        let scale = match quantity {
            Quantity::LENGTH => Some(MM_PER_CM),
            Quantity::ANGLE | Quantity::REAL => Some(1.0),
            _ => None,
        };
        let compared = self
            .stored_value(record)
            .zip(scale)
            .filter(|_| matches!(parameter.value, Some(ParameterValue::Number(_))));
        let Some((stored, scale)) = compared else {
            return Bound::Owned(Some(Dimension::Parameter(parameter.id.clone())));
        };
        Bound::Owned(match matched(Some(parameter), (), stored * scale) {
            Dimension::Parameter(id) => Some(Dimension::Parameter(id)),
            Dimension::Negated(id) => Some(Dimension::Negated(id)),
            Dimension::Literal(()) => {
                self.sever(self.scope.record_index, record);
                literal(stored).map(Dimension::Literal)
            }
        })
    }

    /// The parameter of owner record `record`, unless the record stores another
    /// value than it has.
    pub(super) fn agreeing(&self, record: u32, kind: &ValueKind) -> Option<&'a DesignParameter> {
        let parameter = self.owner(record, kind)?;
        let ValueKind::Quantity(quantity) = kind else {
            return Some(parameter);
        };
        match self.bound_value(record, *quantity, |_| None::<()>) {
            Bound::Owned(Some(Dimension::Parameter(_))) => Some(parameter),
            _ => None,
        }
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
            _ => (
                F3dLossCode::FeatureCachedParameterAssumed,
                F3dLossCode::FeatureParameterUnitAssumed,
            ),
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
        let stated = self.linked(literal, value, quantity, record);
        if matches!(stated, Dimension::Literal(_)) {
            self.sever(self.scope.record_index, record);
        }
        stated
    }

    pub(super) fn counted(&self, count: u32, record: u32) -> Dimension<u32> {
        let parameter = self
            .owner(record, &ValueKind::Integer)
            .filter(|parameter| parameter.value == Some(ParameterValue::Integer(i64::from(count))));
        match parameter {
            Some(parameter) => Dimension::Parameter(parameter.id.clone()),
            None => {
                self.sever(self.scope.record_index, record);
                Dimension::Literal(count)
            }
        }
    }

    fn sever(&self, list: u32, record: u32) {
        if self
            .own_parameters()
            .any(|parameter| self.is_listed_by(parameter, list, record))
            && self
                .charged_links
                .borrow_mut()
                .insert(UnboundLink::Owner(record))
        {
            self.severed.borrow_mut().insert(record);
        }
    }

    pub(super) fn linked<T>(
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
            _ => {
                self.sever(list, record);
                Dimension::Literal(literal)
            }
        }
    }
}

fn matched<T>(parameter: Option<&DesignParameter>, literal: T, value: f64) -> Dimension<T> {
    let Some(parameter) = parameter else {
        return Dimension::Literal(literal);
    };
    match &parameter.value {
        Some(ParameterValue::Number(number))
            if cadmpeg_ir::scalar::scalar_close(number.get(), value) =>
        {
            Dimension::Parameter(parameter.id.clone())
        }
        Some(ParameterValue::Number(number))
            if cadmpeg_ir::scalar::scalar_close(number.get(), -value) =>
        {
            Dimension::Negated(parameter.id.clone())
        }
        _ => Dimension::Literal(literal),
    }
}

#[derive(Clone, Copy)]
pub(super) struct Inputs<'a, 's> {
    pub(super) parameters: &'a [&'a DesignParameter],
    pub(super) scopes: &'s [DesignParameterScope],
    pub(super) places: &'a HashMap<String, OwnerPlace>,
    pub(super) transfers: &'a HashMap<FeatureId, cadmpeg_ir::ids::OccurrenceId>,
}

pub(super) struct Projected<'a> {
    pub(super) marks: Vec<Mark>,
    pub(super) incomplete: BTreeSet<FeatureId>,
    pub(super) native: BTreeSet<FeatureId>,
    pub(super) bound_move_faces: BTreeSet<FeatureId>,
    pub(super) absent_limits: BTreeMap<FeatureId, AbsentLimit>,
    pub(super) captured: Vec<Captured<'a>>,
    /// The sketches that the operations own, with their entities.
    pub(super) sketches: super::sketch::Sketches,
}

enum FeatureUpdate<'s> {
    Operation {
        operation: FeatureOperation,
        unstated_members: bool,
    },
    Tessellation(&'s DesignParameterScope),
}

struct FeatureOutcome<'s> {
    feature_index: usize,
    marks: Vec<Mark>,
    incomplete: bool,
    native: bool,
    bound_move_faces: bool,
    absent_limit: Option<(FeatureId, AbsentLimit)>,
    captured: Option<Captured<'s>>,
    sketch: Option<(
        cadmpeg_ir::design::ops::sketch::Sketch,
        Vec<cadmpeg_ir::design::ops::sketch::SketchEntity<cadmpeg_ir::design::ops::sketch::Planar>>,
    )>,
    losses: Vec<LossNote>,
    update: Option<FeatureUpdate<'s>>,
}

fn project_feature<'s>(
    ctx: &DecodeContext<'_>,
    feature_index: usize,
    feature: &Feature,
    scope: &'s DesignParameterScope,
    read: &Read<'_>,
    inputs: Inputs<'_, 's>,
) -> Result<FeatureOutcome<'s>, CodecError> {
    let Inputs {
        parameters,
        places,
        transfers,
        ..
    } = inputs;
    let mut source = Source {
        feature: &feature.id,
        scope,
        read,
        parameters,
        places,
        component: feature.component.as_ref(),
        cut_occurrence: transfers.get(&feature.id),
        unread: Vec::new(),
        unstated: Vec::new(),
        marks: Vec::new(),
        assumed: Vec::new(),
        severed: RefCell::default(),
        charged_links: RefCell::default(),
        bound_move_faces: false,
        absent_limits: false,
    };
    let mut losses = Vec::new();
    let mut marks = Vec::new();
    let mut incomplete = false;
    let mut native = false;
    let mut absent_limit = None;
    let mut captured = None;
    let mut sketch = None;

    let operation = operation(ctx, &mut source, &mut losses)?;
    let silent = losses.is_empty() && source.unread.is_empty() && source.unstated.is_empty();
    stored::left_out(&mut source, &mut losses);
    if !scope.unclosed_construction_operand_groups.is_empty() {
        let records = scope
            .unclosed_construction_operand_groups
            .iter()
            .collect::<BTreeSet<_>>();
        source.unstated(format!(
            "the operands of each construction group that does not close, at the records {records:?}"
        ));
    }
    let mut operation = operation;
    let standing = match &mut operation {
        Some(operation) => super::datum_contexts::state(ctx, operation, &mut source)?,
        None => BTreeSet::new(),
    };
    if let Some(FeatureOperation::Extrude(extrude)) = &operation {
        if let Some(reading) = AbsentLimit::read(extrude, &losses, &source) {
            absent_limit = Some((feature.id.clone(), reading));
        }
        sketch = super::extrude::cap_sketch::owned(scope, &feature.id);
    }
    if let Some(operation) = &operation {
        if !matches!(operation, FeatureOperation::Revolve(_)) {
            super::extrude::profile_place::charge(&standing, &mut source);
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
        let severed = source.severed.take();
        if !severed.is_empty() {
            losses.push(F3dLossCode::FeatureParameterValueUnbound.note(format!(
                "feature {}: the parameter of owner record(s) {} has another value than the operation, no known unit, or no unique binding; the operation states its value without the parameter.",
                feature.id,
                severed
                    .iter()
                    .map(u32::to_string)
                    .collect::<cadmpeg_core::text::NamedCount>()
            )).with_entity(feature.id.as_str()));
        }
        if !selected.native.is_empty() {
            native = true;
            losses.push(super::state_picks::native_operand_loss(
                &feature.id,
                &selected.native,
            ));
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
        losses.push(super::omitted_operands_loss(
            &feature.id,
            unread.into_iter().chain(unstated.iter().map(AsRef::as_ref)),
        ));
    }
    let update = if let Some(mut operation) = operation {
        if scope.enters_empty_state() {
            first_body(&mut operation);
        }
        Some(FeatureUpdate::Operation {
            operation,
            unstated_members: marked,
        })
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
            if silent {
                losses.push(
                    F3dLossCode::FeatureNativeValueOmitted
                        .note(format!(
                            "feature {}: the design operation states the bodies that it tessellates and the mesh bodies that it produces only as record numbers of its {} operands.",
                            feature.id,
                            tessellation.operands.len()
                        ))
                        .with_entity(feature.id.as_str()),
                );
            }
            Some(FeatureUpdate::Tessellation(scope))
        } else if let Some(positions) = &scope.captured_positions {
            let component = feature.component.as_ref();
            captured = Some(Captured {
                feature: feature.id.clone(),
                component: component.unwrap_or_else(|| read.definition()).clone(),
                scope,
                positions,
                silent,
            });
            None
        } else {
            if silent && !joint {
                losses.push(
                    F3dLossCode::FeatureNativeValueOmitted
                        .note(format!(
                            "feature {}: the design operation states neither the controls of its scope nor the {} records that the scope lists.",
                            feature.id,
                            scope.reference_members().len()
                        ))
                        .with_entity(feature.id.as_str()),
                );
            }
            None
        }
    };
    Ok(FeatureOutcome {
        feature_index,
        marks,
        incomplete,
        native,
        bound_move_faces,
        absent_limit,
        captured,
        sketch,
        losses,
        update,
    })
}

fn apply_outcome<'s>(
    outcome: FeatureOutcome<'s>,
    features: &mut [Feature],
    projected: &mut Projected<'s>,
    losses: &mut Vec<LossNote>,
) {
    let feature = &mut features[outcome.feature_index];
    projected.marks.extend(outcome.marks);
    if outcome.incomplete {
        projected.incomplete.insert(feature.id.clone());
    }
    if outcome.native {
        projected.native.insert(feature.id.clone());
    }
    if outcome.bound_move_faces {
        projected.bound_move_faces.insert(feature.id.clone());
    }
    if let Some((feature_id, reading)) = outcome.absent_limit {
        projected.absent_limits.insert(feature_id, reading);
    }
    if let Some(captured) = outcome.captured {
        projected.captured.push(captured);
    }
    if let Some((sketch, entities)) = outcome.sketch {
        projected.sketches.records.push(sketch);
        projected.sketches.entities.extend(entities);
    }
    losses.extend(outcome.losses);
    match outcome.update {
        Some(FeatureUpdate::Operation {
            operation,
            unstated_members,
        }) => {
            if unstated_members {
                feature.unstated = Some(Unstated::Members);
            }
            feature.definition.operation = operation;
        }
        Some(FeatureUpdate::Tessellation(scope)) => {
            if let Some(tessellation) = &scope.mesh_tessellation {
                if let FeatureOperation::Native { native_options, .. }
                | FeatureOperation::Unresolved { native_options, .. } =
                    &mut feature.definition.operation
                {
                    for (key, option) in super::tessellate::options(tessellation) {
                        native_options.entry(key).or_insert(option);
                    }
                }
            }
        }
        None => {}
    }
}

/// State the operation of each feature of `features` that the timeline left
/// unresolved or native and whose operands the decoder read. The operation
/// states every operand that was read, and the feature is marked where another
/// operand that the source holds has no unread form (§5.10).
pub(super) fn project<'s>(
    ctx: &DecodeContext<'_>,
    features: &mut [Feature],
    read: &Read<'_>,
    inputs: Inputs<'_, 's>,
    losses: &mut Vec<LossNote>,
) -> Result<Projected<'s>, CodecError> {
    let mut projected = Projected {
        marks: Vec::new(),
        incomplete: BTreeSet::new(),
        native: BTreeSet::new(),
        bound_move_faces: BTreeSet::new(),
        absent_limits: BTreeMap::new(),
        captured: Vec::new(),
        sketches: super::sketch::Sketches::default(),
    };
    let mut by_id = HashMap::with_capacity(inputs.scopes.len());
    for scope in inputs.scopes {
        cadmpeg_core::decode::insert_unique(&mut by_id, scope.id.as_str(), scope);
    }
    let eligible: Vec<(usize, &'s DesignParameterScope)> = features
        .iter()
        .enumerate()
        .filter_map(|(index, feature)| {
            if !matches!(
                feature.definition.operation,
                FeatureOperation::Unresolved { .. } | FeatureOperation::Native { .. }
            ) {
                return None;
            }
            let scope = feature
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                .and_then(|native| by_id.get(native))
                .copied()
                .flatten()?;
            Some((index, scope))
        })
        .collect();
    let workers = cadmpeg_core::parallelism();
    let mut committed_chunks = 0usize;
    let chunk_size = if workers >= 2 && eligible.len() >= 2 {
        let target = workers.checked_mul(4).unwrap_or(workers).max(1);
        match eligible
            .len()
            .abs_diff(1)
            .checked_div(target)
            .and_then(|q| q.checked_add(1))
        {
            Some(size) => size.max(1),
            None => 0,
        }
    } else {
        0
    };
    let chunks: Vec<&[(usize, &'s DesignParameterScope)]> = if chunk_size > 0 {
        eligible.chunks(chunk_size).collect()
    } else {
        Vec::new()
    };
    if !chunks.is_empty() {
        let forks = ctx.fork_each(workers, &chunks, |local_ctx, chunk| {
            let mut outcomes = Vec::with_capacity(chunk.len());
            for &(feature_index, scope) in *chunk {
                let outcome = project_feature(
                    local_ctx,
                    feature_index,
                    &features[feature_index],
                    scope,
                    read,
                    inputs,
                )
                .ok()?;
                outcomes.push(outcome);
            }
            Some(outcomes)
        });
        for fork in forks {
            if !ctx.commit_fork(&fork) {
                break;
            }
            for outcome in fork.value {
                apply_outcome(outcome, features, &mut projected, losses);
            }
            committed_chunks = committed_chunks
                .checked_add(1_usize)
                .ok_or_else(|| CodecError::malformed("chunk count overflow"))?;
        }
    }
    let start = committed_chunks
        .checked_mul(chunk_size)
        .unwrap_or(eligible.len())
        .min(eligible.len());
    for &(feature_index, scope) in &eligible[start..] {
        let outcome = project_feature(
            ctx,
            feature_index,
            &features[feature_index],
            scope,
            read,
            inputs,
        )?;
        apply_outcome(outcome, features, &mut projected, losses);
    }
    Ok(projected)
}

fn first_body(operation: &mut FeatureOperation) {
    if operation.promote_leading_new_body().is_none() {
        return;
    }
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
        DesignScopePayload::Fillet(_) if scope.reference_members().is_empty() => None,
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
        DesignScopePayload::SurfaceStitch(stored) => {
            Some(surfaces::stitch(stored.as_ref(), source))
        }
        DesignScopePayload::UnStitch(stored) => Some(surfaces::unstitch(stored.as_ref(), source)),
        DesignScopePayload::SurfaceExtend(Some(stored)) => Some(surfaces::extend(stored, source)),
        DesignScopePayload::SurfaceUntrim(stored) => {
            Some(surfaces::untrim(stored.as_ref(), source))
        }
        DesignScopePayload::SurfaceRuled(Some(stored)) => Some(surfaces::ruled(stored, source)),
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
        ..ConstructionInput::new()
    }
}

/// The picks of several operands, and the entities that they select.
#[derive(Default)]
pub(super) struct Listed {
    seeds: Vec<Picked>,
    set: Vec<Picked>,
    /// Whether a group selects more than its members name.
    held: bool,
    /// Whether the input state does not hold all that a group selects.
    unheld: bool,
}

impl Listed {
    pub(super) fn is_empty(&self) -> bool {
        self.seeds.is_empty()
    }

    /// Add an operand that `seeds` name, whose group selects `together`.
    pub(super) fn add<O: MemberOrder>(&mut self, seeds: Vec<Picked>, together: Together<O>) {
        let set = match together {
            Together::Alone => seeds.clone(),
            Together::Held(held) => {
                self.held = true;
                held.into_vec()
            }
            Together::Unheld => {
                self.unheld = true;
                Vec::new()
            }
        };
        for pick in set {
            let listed = self.set.iter().any(|other| {
                other.target == pick.target
                    && other.context == pick.context
                    && other.native == pick.native
                    && other.domain == pick.domain
            });
            if !listed {
                self.set.push(pick);
            }
        }
        self.seeds.extend(seeds);
    }
}

pub(super) fn ruled<O: MemberOrder>(selection: Selection<O>, rule: &SelectionRule) -> Selection<O> {
    let (terms, resolved, unheld) = match selection.picks {
        Picks::Unread => return selection,
        Picks::Named(seeds) => (vec![seeds], None, false),
        Picks::Rule {
            terms, resolved, ..
        } => {
            let unheld = resolved.is_none() && terms.iter().any(|term| term.rule == group_rule());
            let seeds = terms.into_iter().map(|term| term.seeds).collect();
            (seeds, resolved, unheld)
        }
    };
    // The faces or loops of a set that is not held stay apart from a complete
    // list.
    let rule = match rule {
        SelectionRule::Of {
            kind: NameKind::Edge,
        } if unheld => unheld_face_edges(),
        SelectionRule::LoopEdges if unheld => unheld_loop_edges(),
        _ => rule.clone(),
    };
    Selection {
        picks: Picks::Rule {
            terms: terms
                .into_iter()
                .map(|seeds| RuleTerm::new(rule.clone(), seeds))
                .collect(),
            excluded: Vec::new(),
            resolved,
        },
        ..selection
    }
}

pub(super) fn chained<O: MemberOrder>(selection: Selection<O>, chain: bool) -> Selection<O> {
    let propagation = if chain {
        Propagation::Connected {
            continuity: Some(Continuity::G1),
            angle: None,
            gap: None,
        }
    } else {
        Propagation::Off
    };
    propagated(selection, propagation)
}

/// `selection` with `propagation` on each of its terms.
pub(super) fn propagated<O: MemberOrder>(
    selection: Selection<O>,
    propagation: Propagation,
) -> Selection<O> {
    let propagation = Some(propagation);
    let picks = match selection.picks {
        Picks::Named(seeds) if !seeds.as_slice().is_empty() => Picks::Rule {
            terms: vec![RuleTerm {
                propagation,
                ..RuleTerm::new(SelectionRule::Explicit, seeds)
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
        } => match (terms.as_slice(), resolved) {
            ([term], Some(set)) => Some((&term.seeds, set)),
            // The group selects more than its seeds, and that set is not held.
            ([term], None)
                if ![group_rule(), unheld_face_edges(), unheld_loop_edges()]
                    .contains(&term.rule) =>
            {
                Some((&term.seeds, &term.seeds))
            }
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

/// The Boolean of a result operation. A new body has none.
pub(super) fn boolean_op(operation: DesignExtrudeOperation) -> Option<BooleanOp> {
    match operation {
        DesignExtrudeOperation::Join => Some(BooleanOp::Join),
        DesignExtrudeOperation::Cut => Some(BooleanOp::Cut),
        DesignExtrudeOperation::Intersect => Some(BooleanOp::Intersect),
        DesignExtrudeOperation::NewBody => None,
    }
}

pub(super) fn output(
    operation: DesignExtrudeOperation,
    body: Option<BodyForm>,
    targets: Targets,
) -> SolidOutput {
    SolidOutput {
        body,
        boolean: Some(
            boolean_op(operation).map_or(Boolean::NewBody, |op| Boolean::Apply {
                op,
                targets: Some(targets),
            }),
        ),
        ..SolidOutput::new()
    }
}

fn combine(source: &mut Source<'_>, losses: &mut Vec<LossNote>) -> Option<FeatureOperation> {
    use cadmpeg_f3d_native::records::feature::combine::{
        DesignCombineDestination, DesignCombineForm,
    };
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
        op: Some(operation),
        tools_after: Some(if stored.keep_tools {
            ToolDisposition::Kept
        } else {
            ToolDisposition::Consumed
        }),
        native_options,
        ..Combine::new(source.selection(tools, "the tool bodies"))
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
        source_settings,
        ..Split::new(SplitMode::ByTools {
            targets: Some(targets),
            tools,
            method,
            kept: Some(Kept::All { form: Some(form) }),
        })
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
    let unresolved = unresolved_split_tool(&picks).filter(|_| !projected);
    let extension = extend.map(|extend| {
        if extend {
            ToolExtension::Extended { method: None }
        } else {
            ToolExtension::Off
        }
    });
    let tool = SplitTool::of(source.selection(picks, OPERAND), extension);
    if matches!(tool, SplitTool::Plane(_)) {
        if let Some(extend) = extend {
            source_settings.insert(
                cadmpeg_ir::codec_name!("f3d:extend_splitting_tool"),
                NativeOption::Bool(Dimension::Literal(extend)),
            );
        }
    } else if let Some(reason) = unresolved {
        let note = F3dLossCode::FeatureSplitToolFaceUnresolved
            .note(format!(
                "feature {}: tool group {}: {reason}.",
                source.feature, group.record_index
            ))
            .with_entity(source.feature.as_str());
        source.assumed.push(note);
    }
    tool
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

pub(super) fn restate_split_tool_faces(
    design: &cadmpeg_ir::document::Design,
    losses: &mut Vec<LossNote>,
) {
    let code = F3dLossCode::FeatureSplitToolFaceUnresolved.kind();
    if !losses.iter().any(|loss| loss.code == code) {
        return;
    }
    let cleared: BTreeSet<&FeatureId> = design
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
                .then_some(&feature.id)
        })
        .collect();
    if cleared.is_empty() {
        return;
    }
    losses.retain(|loss| {
        !(loss.code == code && cleared.iter().any(|feature| loss.is_about(feature)))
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
    use cadmpeg_f3d_native::records::feature::split_face::{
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
    use cadmpeg_f3d_native::records::feature::split_face::{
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
        && tool
            .members()
            .len()
            .checked_add(1_usize)
            .and_then(|n| u32::try_from(n).ok())
            == Some(targets.scope_reference_ordinal)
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
        heal: Some(heal),
        ..DeleteFaces::new(source.members(faces, "the faces to delete"))
    }))
}

fn assume_table(
    stored: &cadmpeg_f3d_native::records::feature::direct_face::DesignShellOperation,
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
    stored: &cadmpeg_f3d_native::records::feature::direct_face::DesignShellOperation,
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
        thickness: Some(thickness),
        join: stored.rounded_corners.map(offset_join),
        native_options,
        ..ShellFeature::new(removed)
    })))
}
