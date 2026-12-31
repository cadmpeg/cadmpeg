// SPDX-License-Identifier: Apache-2.0
//! Extrudes.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::text::NamedCount;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, Planar, PlanarCurve, SketchEntity};
use cadmpeg_ir::design::ops::swept::{Extrude, ExtrudeDirection, ExtrudeDraft, ExtrudeOrigin};
use cadmpeg_ir::design::options::{
    Boolean, BooleanOp, LimitOffset, NativeOption, NativeOptions, SolidOutput, SymmetricMeasure,
};
use cadmpeg_ir::design::selection::{Picked, SetSelection, Witness};
use cadmpeg_ir::geometry::InlineSurface;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};

use super::super::profile_check::Unchecked;
use super::super::read::selections::Stored;
use super::super::typed::{profile_unchecked, sketch_empty};
use super::offset_witness;
use super::picks::{coincident, named, text};
use super::sizes::{Value, ANGLE, LENGTH};
use super::swept::{source_boolean, Profiles, SourceBoolean};
use super::Reader;
use crate::carchive::reader::WalkedEntity;
use crate::classification::{native_object_class, NativeClassKind};
use crate::history::classify::{is_legacy_history_extrusion, source_depth};
use crate::history::extrude_direction::{label, points, Curve, Reach, Swept};
use crate::history::literals::{
    parse_angle_rad, parse_dimension_display_length, parse_vector3, valid_direction,
};
use crate::loss::SldprtLossCode;
use crate::resolved_features::extrusion_start::StartCondition;
use crate::resolved_features::terminations::{
    EndSpec, FaceCondition, SecondDirection, SecondEnd, Termination, WalkedFace,
};
use crate::sole::sole;
use crate::stored::{millimetres, NATIVE_TO_IR};

#[derive(Default)]
pub(super) struct Losses {
    pub(super) profiles: Profiles,
    assumed: Vec<(FeatureId, ParameterId)>,
    draft_sense: Vec<FeatureId>,
    offset_sense: Vec<FeatureId>,
    second_depth: Vec<FeatureId>,
    travel_flag_differs: Vec<FeatureId>,
    termination_unread: Vec<FeatureId>,
    contradicted: Vec<String>,
    overruled: Vec<String>,
    reversal_assumed: Vec<String>,
    direction_side: Vec<FeatureId>,
    start_normal: Vec<FeatureId>,
    entered: Vec<(String, &'static str, &'static str)>,
    operation_assumed: Vec<FeatureId>,
    thin_cuts: Vec<FeatureId>,
    start_assumed: Vec<FeatureId>,
    /// The `moICE_c` extrudes read as cuts though no token, trailer, or form
    /// code states their operation.
    cut_assumed: Vec<FeatureId>,
}

impl Losses {
    pub(super) fn notes(&self) -> Vec<LossNote> {
        let mut notes = Vec::new();
        let mut note = |code: SldprtLossCode, features: &[FeatureId], what: &str| {
            if !features.is_empty() {
                notes.push(code.note(format!(
                    "{} extrudes retain their {what}: {}",
                    features.len(),
                    NamedCount::of(features)
                )));
            }
        };
        note(
            SldprtLossCode::DesignExtrudeDraftSenseUnread,
            &self.draft_sense,
            "draft angle as a native option because its taper sense is not established",
        );
        note(
            SldprtLossCode::DesignExtrudeOffsetSenseUnread,
            &self.offset_sense,
            "face offset as a native option because its sense is not established",
        );
        if !self.second_depth.is_empty() {
            notes.push(
                SldprtLossCode::DesignExtrudeSecondDepthAssumed.note(format!(
                "{} extrudes store a blind second direction and no dimension of it, and are read \
                 as starting on their start plane: {}",
                self.second_depth.len(),
                NamedCount::of(&self.second_depth)
            )),
            );
        }
        if !self.travel_flag_differs.is_empty() {
            notes.push(
                SldprtLossCode::DesignExtrudeReversalTravelDiffers.note(format!(
                    "{} extrudes store a first-direction travel that states the side opposite to \
                 their reversal flag; the travel outranks the flag and the solid outranks the \
                 travel: {}",
                    self.travel_flag_differs.len(),
                    NamedCount::of(&self.travel_flag_differs),
                )),
            );
        }
        if !self.termination_unread.is_empty() {
            notes.push(SldprtLossCode::DesignExtrudeTerminationUnread.note(format!(
                "{} extrudes have no resolved end condition or terminating operand: {}",
                self.termination_unread.len(),
                NamedCount::of(&self.termination_unread)
            )));
        }
        if !self.assumed.is_empty() {
            notes.push(SldprtLossCode::DesignExtrudeDepthAssumed.note(format!(
                "{} extrudes bind their blind depth to their record's only dimension, which is \
                 named neither Depth nor D1: {}",
                self.assumed.len(),
                NamedCount::of(self.assumed.iter().map(|(feature, parameter)| {
                    format!("{} ({})", feature.as_str(), parameter.as_str())
                })),
            )));
        }
        notes.extend(self.contradicted.iter().map(|extrude| {
            SldprtLossCode::FeatureExtrudeReversalContradicted.note(format!(
                "Extrusion {extrude} travels along the profile normal, as its solid shows, \
                 against the reversal its record states, by its flag or its stored travel."
            ))
        }));
        notes.extend(self.overruled.iter().map(|extrude| {
            SldprtLossCode::FeatureExtrudeReversalContradicted.note(format!(
                "Extrusion {extrude} travels against the profile normal, as its solid shows, \
                 though its record states no reversal, by its flag or its stored travel."
            ))
        }));
        notes.extend(self.entered.iter().map(|(cut, shown, witness)| {
            SldprtLossCode::FeatureExtrudeReversalContradicted.note(format!(
                "Cut {cut} travels as {shown} shows, against the side its {witness} states."
            ))
        }));
        if !self.direction_side.is_empty() {
            notes.push(
                SldprtLossCode::DesignExtrudeDirectionSideAssumed.note(format!(
                    "{} extrudes along a named direction have no profile normal that gives their \
                 side: {}. Assumed: they travel along the vector of the reference, or against it \
                 where their reversal word is 1.",
                    self.direction_side.len(),
                    NamedCount::of(&self.direction_side),
                )),
            );
        }
        if !self.start_normal.is_empty() {
            notes.push(SldprtLossCode::DesignExtrudeStartOffsetNormal.note(format!(
                "{} extrudes along a named direction start at a plane whose offset is stored \
                 along the profile normal: {}. Their origins state that length as the offset \
                 along the direction.",
                self.start_normal.len(),
                NamedCount::of(&self.start_normal),
            )));
        }
        if !self.reversal_assumed.is_empty() {
            notes.push(SldprtLossCode::FeatureExtrudeReversalAssumed.note(format!(
                "{} extrusion(s) travel against the profile normal on the reversal flag their \
                 records state alone, as the solid neither holds nor contradicts that travel: \
                 {}. Assumed: the flag gives the side of the first direction.",
                self.reversal_assumed.len(),
                NamedCount::of(self.reversal_assumed.iter().cloned()),
            )));
        }
        if !self.operation_assumed.is_empty() {
            notes.push(SldprtLossCode::DesignExtrudeOperationAssumed.note(format!(
                "{} extrudes subtract on form code 1 or 5 of their moICE_c object, which \
                 objects that add material can also store: {}",
                self.operation_assumed.len(),
                NamedCount::of(&self.operation_assumed),
            )));
        }
        if !self.thin_cuts.is_empty() {
            notes.push(SldprtLossCode::DesignThinCutOperationAssumed.note(format!(
                "{} extrudes of the class of a thin cut write no operation, or that of a join: \
                 {}. Assumed: they subtract, as their class says.",
                self.thin_cuts.len(),
                NamedCount::of(&self.thin_cuts),
            )));
        }
        if !self.start_assumed.is_empty() {
            notes.push(SldprtLossCode::DesignExtrudeStartAssumed.note(format!(
                "{} extrudes start on their profile plane, which no start object of their \
                 feature-input object states: {}",
                self.start_assumed.len(),
                NamedCount::of(&self.start_assumed),
            )));
        }
        if !self.cut_assumed.is_empty() {
            notes.push(SldprtLossCode::FeatureExtrudeCutAssumed.note(format!(
                "{} moICE_c extrusion(s) write form code 11 in every lane and state their \
                 Boolean operation by no type token or trailer: {}. Assumed: they subtract, \
                 as most moICE_c form codes that state an operation do.",
                self.cut_assumed.len(),
                NamedCount::of(&self.cut_assumed),
            )));
        }
        let (empty, unchecked): (Vec<_>, Vec<_>) = self
            .profiles
            .unchecked
            .iter()
            .partition(|(_, _, why)| *why == Unchecked::NoProfileCurve);
        notes.extend(sketch_empty(&empty));
        notes.extend(profile_unchecked(
            SldprtLossCode::DesignExtrudeProfileUnchecked,
            "extrudes",
            &unchecked,
        ));
        notes
    }
}

pub(super) fn extrude(mut reader: Reader<'_>) -> FeatureOperation {
    let context = reader.context;
    let objects = &context.read.objects;
    let record = reader.record;
    let spec = objects.end_specs.get(&record.id);
    let termination = spec.and_then(|spec| spec.termination.as_ref());
    let source_op = source_boolean(record);
    let lane_op = objects.lane_operations.get(&record.id);
    if let (Some(source), Some(lane)) = (&source_op, lane_op) {
        let agrees = matches!(source, SourceBoolean::Apply(op) if op == lane);
        if !agrees {
            reader.configuration_conflict();
        }
    }
    if let (Some(condition), Some(termination)) =
        (record.properties.get("EndCondition"), termination)
    {
        use crate::history::parameters::EndConditionToken as Token;
        let agrees = matches!(
            (Token::parse(condition), termination),
            (
                Some(Token::Blind),
                Termination::Blind { .. } | Termination::BlindTwoDirections { .. }
            ) | (
                Some(Token::TwoSided),
                Termination::BlindTwoDirections { .. }
            ) | (Some(Token::Symmetric), Termination::Symmetric)
                | (Some(Token::ThroughAllBoth), Termination::ThroughAllBoth)
                | (Some(Token::ThroughAll), Termination::ThroughAll)
                | (Some(Token::ThroughNext), Termination::ThroughNext)
                | (Some(Token::ToVertex), Termination::ToVertex { .. })
                | (
                    Some(Token::ToFace),
                    Termination::Face {
                        condition: FaceCondition::ToFace,
                        ..
                    } | Termination::Plane {
                        condition: FaceCondition::ToFace,
                        ..
                    } | Termination::Body {
                        condition: FaceCondition::ToFace,
                        ..
                    }
                )
                | (
                    Some(Token::OffsetFromFace),
                    Termination::Face {
                        condition: FaceCondition::OffsetFromFace,
                        ..
                    } | Termination::Plane {
                        condition: FaceCondition::OffsetFromFace,
                        ..
                    } | Termination::Body {
                        condition: FaceCondition::OffsetFromFace,
                        ..
                    }
                )
        );
        if !agrees {
            reader.configuration_conflict();
        }
    }
    if spec.is_some() && termination.is_none() && record.properties.contains_key("EndCondition") {
        reader.configuration_conflict();
    }
    if spec.is_some() && record.properties.contains_key("EndCondition2") {
        use crate::history::parameters::EndConditionToken as Token;
        let agrees = matches!(
            (
                record
                    .properties
                    .get("EndCondition2")
                    .and_then(|s| Token::parse(s)),
                termination
            ),
            (
                Some(Token::Blind),
                Some(Termination::BlindTwoDirections {
                    second: SecondDirection::Blind { .. },
                    ..
                })
            ) | (
                Some(Token::ThroughAll),
                Some(Termination::BlindTwoDirections {
                    second: SecondDirection::ThroughAll,
                    ..
                })
            )
        );
        if !agrees {
            reader.configuration_conflict();
        }
    }
    let new_body = lane_op.is_none() && matches!(source_op, Some(SourceBoolean::NewBody));
    let explicit = match source_op {
        Some(SourceBoolean::Apply(op)) => Some(op),
        _ => None,
    };
    let stated_by_trailer = explicit.is_some();
    let op = if new_body {
        None
    } else {
        lane_op
            .cloned()
            .or(explicit)
            .or_else(|| context.read.extrusion_operation(record))
    };
    let thin_cut = !new_body && op.is_none() && record.input_class.as_deref() == Some(THIN_CUT);
    let op = if thin_cut {
        let feature = reader.feature.id.clone();
        reader.out.extrudes.thin_cuts.push(feature);
        Some(BooleanOp::Cut)
    } else {
        op
    };
    if lane_op.is_some_and(|lane| op.as_ref() == Some(lane))
        && objects.assumed_operations.contains(&record.id)
    {
        let feature = reader.feature.id.clone();
        reader.out.extrudes.operation_assumed.push(feature);
    }
    if !stated_by_trailer && op == Some(BooleanOp::Cut) && objects.form_11_cuts.contains(&record.id)
    {
        reader
            .out
            .extrudes
            .cut_assumed
            .push(reader.feature.id.clone());
    }
    let sheet = record.input_class.as_deref().map(native_object_class)
        == Some(NativeClassKind::SurfaceExtrusion);
    let mut native_options = NativeOptions::new();
    let mut span = if spec.is_some()
        && termination.is_none()
        && record.properties.contains_key("EndCondition")
    {
        reader
            .out
            .extrudes
            .termination_unread
            .push(reader.feature.id.clone());
        reader.unread("where an extrude ends");
        Span::one_side(Limit::Unread)
    } else {
        reader.span(termination, &mut native_options)
    };
    let depth_is_sole = matches!(reader.out.extrudes.assumed.last(),
        Some((feature, _)) if *feature == reader.feature.id);
    let walled = record.parameters.contains_key("D5") && !depth_is_sole;
    let solid = !sheet && !walled && !reader.thin();
    let sketch = reader.profile_sketch();
    let stored = spec
        .and_then(|spec| spec.travel)
        .zip(sketch.as_ref())
        .and_then(|(travel, sketch)| reader.stored_reversal(sketch, travel));
    let sided = !matches!(
        termination,
        Some(Termination::Symmetric | Termination::ThroughAllBoth)
    );
    let cut = !sheet
        && sided
        && matches!(op, Some(BooleanOp::Cut))
        && matches!(&span, Span::Between { .. });
    if let (Some(travel_side), Some(reversed)) = (stored, spec.and_then(|spec| spec.reversed)) {
        let inward = sketch
            .as_ref()
            .and_then(|sketch| context.stored.get(sketch))
            .is_some_and(|placed| placed.inward);
        let flag_side = if cut { reversed == inward } else { reversed };
        if flag_side != travel_side {
            let feature = reader.feature.id.clone();
            reader.out.extrudes.travel_flag_differs.push(feature);
        }
    }
    if stored.is_none()
        && spec.is_some_and(|spec| spec.reversed == Some(true))
        && !matches!(op, Some(BooleanOp::Join))
        && !sheet
        && sided
        && !cut
    {
        reader.unread("the side of a reversed cut");
    }
    let cuts_outside =
        spec.is_some_and(|spec| spec.outside) && matches!(op, Some(BooleanOp::Cut)) && !sheet;
    let reversed = spec.is_some_and(|spec| spec.reversed == Some(true))
        && (sheet || matches!(op, Some(BooleanOp::Join)));
    let direction = if let Some(value) = record.properties.get("Direction") {
        match parse_vector3(value)
            .filter(|direction| valid_direction(*direction))
            .and_then(UnitVector3::normalized)
        {
            Some(direction) => Some(ExtrudeDirection::Along {
                direction: Box::new(super::datum::resolved(direction)),
                lengths_along_normal: None,
            }),
            None => {
                reader.unread("the direction of an extrude");
                None
            }
        }
    } else if let Some(against) = cut
        .then(|| {
            let outside = spec.is_some_and(|spec| spec.outside);
            let drafted = sketch
                .as_ref()
                .and_then(|sketch| reader.drafted_side(sketch, &span, outside));
            if drafted.is_some() {
                reader.inferred("definition.operation.value.direction");
            }
            drafted.or_else(|| reader.cut_side(sketch.as_ref(), spec, stored, &span))
        })
        .flatten()
    {
        Some(ExtrudeDirection::ProfileNormal {
            reversed: against.then_some(Dimension::Literal(true)),
        })
    } else if cut && spec.is_some() {
        None
    } else if let Some(stored) = stored.filter(|_| !matches!(op, Some(BooleanOp::Join))) {
        Some(ExtrudeDirection::ProfileNormal {
            reversed: stored.then_some(Dimension::Literal(true)),
        })
    } else {
        let claim = stored.unwrap_or(reversed);
        let swept = sketch
            .as_ref()
            .and_then(|sketch| reader.travel(sketch, sheet, claim, &span));
        let stated = stored.is_some() || spec.is_some_and(|spec| spec.reversed.is_some());
        reader.direction(
            DirectionClaim {
                reversed: claim,
                stored: stored.is_some(),
                stated,
                kind: if cut {
                    ExtrudeKind::Cut
                } else {
                    ExtrudeKind::Boss
                },
            },
            swept.as_ref(),
        )
    };
    let direction = spec
        .filter(|_| !record.properties.contains_key("Direction"))
        .and_then(|spec| reader.offset_direction(spec, sketch.as_ref(), direction.as_ref(), &span))
        .or(direction);
    let side = direction.clone();
    let direction = match spec.filter(|_| !record.properties.contains_key("Direction")) {
        Some(spec) => reader.named_direction(spec, sketch.as_ref(), direction),
        None => direction,
    };
    let origin = match spec.and_then(|spec| spec.start) {
        Some(StartCondition::Offset) => {
            let origin =
                spec.and_then(|spec| reader.start_offset(spec, sketch.as_ref(), side.as_ref()));
            if origin.is_some() && side != direction {
                let feature = reader.feature.id.clone();
                reader.out.extrudes.start_normal.push(feature);
            }
            origin
        }
        Some(StartCondition::Unresolved) => spec.and_then(|spec| reader.start(spec)),
        Some(StartCondition::ProfilePlane) => Some(ExtrudeOrigin::ProfilePlane),
        None => {
            if spec.is_some() {
                let feature = reader.feature.id.clone();
                reader.out.extrudes.start_assumed.push(feature);
            }
            Some(ExtrudeOrigin::ProfilePlane)
        }
    };
    let profile = sketch
        .clone()
        .and_then(|sketch| reader.profile(&sketch, solid, |out| &mut out.extrudes.profiles))
        .or_else(|| reader.profile_feature());
    let mut output = if new_body && !sheet {
        SolidOutput {
            body: reader.form(false),
            boolean: Some(Boolean::NewBody),
            ..SolidOutput::new()
        }
    } else {
        reader.output(sheet, op.as_ref(), false)
    };
    if walled && !reader.thin() {
        reader.unread("the body form of an extrude");
        output.body = None;
    }
    if reader.thin() {
        if let Some(radius) = reader.named_size("D7", &LENGTH, Length::new) {
            let name = cadmpeg_ir::codec_name!("sldprt:thin_fillet_radius");
            native_options.insert(name, NativeOption::Length(radius));
            reader.out.thin_corners.push(reader.feature.id.clone());
        }
    }
    if record.input_class.as_deref() == Some(GUSSET_CLASS) {
        let shape = reader.kept_dimensions().into_iter();
        native_options.extend(shape.filter(|(name, _)| name.as_str() != "sldprt:D1"));
        reader.out.gussets.push(reader.feature.id.clone());
    }
    let travel = sketch
        .as_ref()
        .zip(direction.as_ref())
        .and_then(|(sketch, direction)| reader.first_travel(sketch, direction));
    reader.offset_limits(&mut span, travel, &mut native_options);
    let drafted = record.parameters.contains_key("D3") && !depth_is_sole;
    let second_drafted = matches!(&span, Span::Between { start, .. } if **start != Limit::AtOrigin)
        && reader.draft_angle("D4").is_some();
    let adds_volume = match op {
        _ if sheet => None,
        Some(BooleanOp::Cut) => Some(cuts_outside),
        Some(BooleanOp::Join) => Some(true),
        None if new_body => Some(true),
        _ => None,
    };
    let draft = adds_volume
        .filter(|_| drafted || second_drafted)
        .and_then(|adds| reader.draft(&span, sketch.as_ref(), direction.as_ref(), adds));
    let mut senseless = false;
    if draft.as_ref().is_none_or(|draft| draft.end.is_none()) {
        if drafted {
            reader.unread("the draft of an extrude");
        }
        if let Some(value) = reader.named_size("D3", &ANGLE, Angle::new) {
            native_options.insert(
                cadmpeg_ir::codec_name!("sldprt:draft_angle"),
                NativeOption::Angle(value),
            );
            senseless = true;
        }
    }
    if draft.as_ref().is_none_or(|draft| draft.start.is_none()) {
        if let Some(value) = reader.named_size("D4", &ANGLE, Angle::new) {
            native_options.insert(
                cadmpeg_ir::codec_name!("sldprt:second_draft_angle"),
                NativeOption::Angle(value),
            );
            reader.unread("the draft of an extrude");
            senseless = true;
        }
    }
    if senseless {
        let feature = reader.feature.id.clone();
        reader.out.extrudes.draft_sense.push(feature);
    }
    FeatureOperation::Extrude(Box::new(Extrude {
        direction,
        origin,
        span: Some(span),
        draft,
        outside: cuts_outside.then_some(Dimension::Literal(true)),
        native_options,
        ..Extrude::new(
            profile.unwrap_or_else(|| reader.unread_picks(super::EXTRUDE_PROFILE)),
            output,
        )
    }))
}

const EPS_NAMED_DIRECTION_SIDE: f64 = 1.0e-6;

const GUSSET_CLASS: &str = "moGusset_c";

const THIN_CUT: &str = "moCutThin_c";

const STARTS_AT: &str = "where an extrude starts";
const ENDS_AT: &str = "the face an extrude ends at";

const DEPTHS: [[&str; 2]; 2] = [["Depth", "D1"], ["Depth2", "D2"]];

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExtrudeKind {
    Boss,
    Cut,
}

#[derive(Clone, Copy)]
struct DirectionClaim {
    reversed: bool,
    stored: bool,
    stated: bool,
    kind: ExtrudeKind,
}

impl Reader<'_> {
    /// The direction of the start offset of a symmetric extrude whose profile plane is not placed.
    /// The extrude goes to both sides of its start, so only the offset has a side.
    fn offset_direction(
        &self,
        spec: &EndSpec,
        sketch: Option<&SketchId>,
        direction: Option<&ExtrudeDirection>,
        span: &Span<Length>,
    ) -> Option<ExtrudeDirection> {
        let symmetric = matches!(span, Span::Symmetric { .. });
        let offset = spec.start == Some(StartCondition::Offset);
        if !symmetric || !offset || spec.direction.is_some() || spec.travel.is_some() {
            return None;
        }
        let known = sketch.zip(direction);
        if known.is_some_and(|(sketch, side)| self.first_travel(sketch, side).is_some()) {
            return None;
        }
        let [x, y, z] = spec.start_offset.as_ref()?.span?;
        let offset = UnitVector3::normalized(cadmpeg_ir::math::Vector3::new(x, y, z))?;
        Some(ExtrudeDirection::Along {
            direction: Box::new(super::datum::resolved(offset)),
            lengths_along_normal: None,
        })
    }

    fn start_offset(
        &mut self,
        spec: &EndSpec,
        sketch: Option<&SketchId>,
        direction: Option<&ExtrudeDirection>,
    ) -> Option<ExtrudeOrigin> {
        let Some(offset) = spec.start_offset.as_ref() else {
            self.unread(STARTS_AT);
            return None;
        };
        let travel = spec.travel.filter(|_| spec.direction.is_none());
        let travel = travel.or_else(|| {
            sketch
                .zip(direction)
                .and_then(|(sketch, direction)| self.first_travel(sketch, direction))
                .map(|travel| (*travel.as_raw()).into())
        });
        let along = offset.span.zip(travel).and_then(|(span, travel)| {
            let span = UnitVector3::normalized(Vector3::new(span[0], span[1], span[2]))?;
            let travel = UnitVector3::normalized(Vector3::new(travel[0], travel[1], travel[2]))?;
            ExtrudeDirection::reversal_against_normal(span, travel).map(|reversed| !reversed)
        });
        let zero = self.record.parameters.get(offset.dimension.as_str());
        let zero = zero
            .and_then(|text| parse_dimension_display_length(text))
            .is_some_and(|size| size.get() == 0.0);
        let Some(along) = along.or(zero.then_some(true)) else {
            self.unread("the side of the profile plane where an extrude starts");
            return None;
        };
        let Some(distance) = self.named_size(&offset.dimension, &LENGTH, Length::new) else {
            self.unread(STARTS_AT);
            return None;
        };
        let distance = if along {
            distance
        } else {
            distance.opposite(Length::negated)
        };
        Some(ExtrudeOrigin::Offset(distance))
    }

    fn start(&mut self, spec: &EndSpec) -> Option<ExtrudeOrigin> {
        if let Some(face) = &spec.start_face {
            return Some(ExtrudeOrigin::Faces {
                faces: self.face(None, Some(face), None, STARTS_AT),
                offset: None,
            });
        }
        let start = spec.start_entity.as_ref();
        let picked = start.and_then(|start| self.vertex_entity(&start.entity, start.point));
        let Some(picks) = named(std::iter::once(picked)) else {
            self.unread(STARTS_AT);
            return None;
        };
        let reference = self.selection(picks);
        let datum = start.is_some_and(|start| matches!(start.entity, WalkedEntity::Datum(_)));
        Some(if datum {
            ExtrudeOrigin::Plane(coincident(reference))
        } else {
            let mut vertex = coincident(reference);
            let point = start.and_then(|start| match start.entity {
                WalkedEntity::SketchPoint { held, .. } => start.point.or(held),
                _ => start.point,
            });
            vertex.resolved = point.and_then(millimetres);
            ExtrudeOrigin::Point(vertex)
        })
    }

    fn offset_limits(
        &mut self,
        span: &mut Span<Length>,
        travel: Option<UnitVector3>,
        native_options: &mut NativeOptions,
    ) {
        let Span::Between { start, end } = span else {
            return;
        };
        for (side, limit) in [end, start].into_iter().enumerate() {
            let Some(NativeOption::Length(distance)) = native_options.get(&face_offset(side))
            else {
                continue;
            };
            let name = self.offset_name(side);
            let read = self.context.read;
            let points = name.map_or_else(Vec::new, |name| read.measured(self.record, name));
            let shown = travel.zip(name).and_then(|(travel, name)| {
                let travel = if side == 0 { travel } else { travel.negated() };
                if !points.is_empty() {
                    return offset_witness::measured(&points, travel);
                }
                let Limit::ToGeometry { target, .. } = &**limit else {
                    return None;
                };
                let distance = read.stored_length(self.record, name)?;
                offset_witness::solid(self, target, travel, distance * NATIVE_TO_IR)
            });
            if shown.is_some() && points.is_empty() {
                self.inferred("definition.operation.value.span");
            }
            let signed = shown.map(|shown| {
                let signed = if shown.beyond {
                    distance.clone()
                } else {
                    distance.clone().opposite(Length::negated)
                };
                if shown.translated {
                    LimitOffset::Translated(signed)
                } else {
                    LimitOffset::Distance(signed)
                }
            });
            match (&mut **limit, signed) {
                (Limit::ToGeometry { offset, .. }, Some(signed)) => {
                    *offset = Some(signed);
                    native_options.remove(&face_offset(side));
                }
                _ => {
                    self.out.extrudes.offset_sense.push(self.feature.id.clone());
                    self.unread("the sense of an extrude's offset from its face");
                }
            }
        }
    }

    fn offset_name(&self, side: usize) -> Option<&str> {
        let parameters = &self.record.parameters;
        let depth = DEPTHS[side]
            .into_iter()
            .find(|name| parameters.contains_key(*name));
        depth.or_else(|| {
            let name = sole(parameters.keys())?;
            Some(name.as_str())
        })
    }

    fn draft(
        &mut self,
        span: &Span<Length>,
        sketch: Option<&SketchId>,
        direction: Option<&ExtrudeDirection>,
        adds: bool,
    ) -> Option<ExtrudeDraft> {
        let travel = self.first_travel(sketch?, direction?)?;
        let one_way = matches!(span, Span::Between { start, .. } if **start == Limit::AtOrigin);
        let (end, start) = if one_way {
            let radians = self.draft_angle("D3")?;
            let narrows = super::draft_witness::narrows(self, travel, radians, adds)?;
            (self.draft_side("D3", narrows), None)
        } else {
            let symmetric = matches!(span, Span::Symmetric { .. });
            let [first, second] = self.side_drafts(sketch?, travel, symmetric, adds)?;
            if symmetric && first != second {
                return None;
            }
            let first = first.and_then(|narrows| self.draft_side("D3", narrows));
            let second = second.filter(|_| !symmetric);
            let second = second.and_then(|narrows| self.draft_side("D4", narrows));
            (first, second)
        };
        let draft = ExtrudeDraft::for_span(Some(span), end, start, false, None, None)?;
        self.inferred("definition.operation.value.draft");
        Some(draft)
    }

    fn draft_angle(&self, name: &str) -> Option<f64> {
        let Value(read) = self.value(name, &ANGLE, Angle::new)?;
        let radians = read.or_else(|| parse_angle_rad(self.record.parameters.get(name)?))?;
        Some(radians.get())
    }

    fn draft_side(&mut self, name: &str, narrows: bool) -> Option<Dimension<Angle>> {
        let angle = self.named_size(name, &ANGLE, Angle::new)?;
        Some(if narrows {
            angle
        } else {
            angle.opposite(Angle::negated)
        })
    }

    fn side_drafts(
        &self,
        sketch: &SketchId,
        travel: UnitVector3,
        symmetric: bool,
        adds: bool,
    ) -> Option<[Option<bool>; 2]> {
        let (origin, _, _) = self.context.stored.get(sketch)?.frame?;
        let first = self.draft_angle("D3");
        let second = if symmetric {
            first
        } else {
            self.draft_angle("D4")
        };
        let leans = super::draft_witness::leans_by_side(self, origin.get(), travel)?;
        super::draft_witness::narrow_sides(&leans, [first, second], adds)
    }

    fn drafted_side(&self, sketch: &SketchId, span: &Span<Length>, adds: bool) -> Option<bool> {
        if !matches!(span, Span::Between { start, .. } if **start != Limit::AtOrigin) {
            return None;
        }
        let (_, normal, _) = self.context.stored.get(sketch)?.frame?;
        let normal = UnitVector3::normalized(normal.get())?;
        let fits = |travel| {
            let drafts = self.side_drafts(sketch, travel, false, adds);
            drafts.is_some_and(|sides| sides.iter().any(Option::is_some))
        };
        match (fits(normal), fits(normal.negated())) {
            (true, false) => Some(false),
            (false, true) => Some(true),
            _ => None,
        }
    }

    fn first_travel(&self, sketch: &SketchId, direction: &ExtrudeDirection) -> Option<UnitVector3> {
        match direction {
            ExtrudeDirection::ProfileNormal { reversed } => {
                let (_, normal, _) = self.context.stored.get(sketch)?.frame?;
                let normal = UnitVector3::normalized(normal.get())?;
                match reversed {
                    None | Some(Dimension::Literal(false)) => Some(normal),
                    Some(Dimension::Literal(true)) => Some(normal.negated()),
                    Some(_) => None,
                }
            }
            ExtrudeDirection::Along { direction, .. } => direction.resolved,
        }
    }

    fn named_direction(
        &mut self,
        spec: &EndSpec,
        sketch: Option<&SketchId>,
        side: Option<ExtrudeDirection>,
    ) -> Option<ExtrudeDirection> {
        let Some(named) = spec.direction else {
            return side;
        };
        let travel = side
            .as_ref()
            .zip(sketch)
            .and_then(|(side, sketch)| self.first_travel(sketch, side));
        let [x, y, z] = named;
        let vector = Vector3::new(x, y, z);
        let parallel = UnitVector3::normalized(vector)
            .zip(travel)
            .and_then(|(named, travel)| ExtrudeDirection::reversal_against_normal(named, travel));
        if parallel.is_some() {
            return side;
        }
        let against = match travel.map(|travel| vector.dot(*travel.as_raw())) {
            Some(cosine) if cosine.abs() > EPS_NAMED_DIRECTION_SIDE => cosine < 0.0,
            None if side.is_none() => return None,
            _ => {
                let feature = self.feature.id.clone();
                self.out.extrudes.direction_side.push(feature);
                spec.reversed == Some(true)
            }
        };
        let [x, y, z] = named.map(|value| if against { -value } else { value });
        let Some(direction) = UnitVector3::normalized(Vector3::new(x, y, z)) else {
            self.unread("the direction of an extrude");
            return None;
        };
        Some(ExtrudeDirection::Along {
            direction: Box::new(super::datum::resolved(direction)),
            lengths_along_normal: None,
        })
    }

    fn stored_reversal(&self, sketch: &SketchId, travel: [f64; 3]) -> Option<bool> {
        let (_, normal, _) = self.context.stored.get(sketch)?.frame?;
        let normal = UnitVector3::normalized(normal.get())?;
        let travel = UnitVector3::normalized(Vector3::new(travel[0], travel[1], travel[2]))?;
        ExtrudeDirection::reversal_against_normal(travel, normal)
    }

    fn cut_side(
        &mut self,
        sketch: Option<&SketchId>,
        spec: Option<&EndSpec>,
        stored: Option<bool>,
        span: &Span<Length>,
    ) -> Option<bool> {
        let inward = sketch
            .and_then(|sketch| self.context.stored.get(sketch))
            .is_some_and(|stored| stored.inward);
        let flag = spec
            .and_then(|spec| spec.reversed)
            .map(|reversed| reversed == inward);
        let (witness, record) = match (stored, flag) {
            (Some(stored), _) => ("stored travel", Some(stored)),
            (None, flag) => ("reversal flag", flag),
        };
        let swept =
            sketch.and_then(|sketch| self.travel(sketch, false, record == Some(true), span));
        let solid = &self.context.solid;
        let outside = spec.is_some_and(|spec| spec.outside);
        let face = swept
            .as_ref()
            .filter(|swept| !outside && matches!(swept.reach, Reach::OneSided { .. }))
            .and_then(|swept| solid.entry(swept));
        let shown = match face {
            Some(face) => Some((face, "the stored face around its opening")),
            None => record.and_then(|record| {
                let holds = solid.verdict(swept.as_ref()?)?;
                Some((record == holds, "its end caps"))
            }),
        };
        let Some((side, evidence)) = shown else {
            let two_directions =
                matches!(span, Span::Between { start, .. } if !matches!(**start, Limit::AtOrigin));
            if record.is_none() && spec.is_some() {
                self.unread("the side of a cut");
            } else if two_directions && stored.is_none() {
                if record == Some(true) {
                    let cut = label(self.feature.name.as_deref(), self.feature.id.as_str());
                    self.out.extrudes.reversal_assumed.push(cut);
                } else if spec.is_some_and(|spec| spec.reversed == Some(true)) {
                    self.unread("the side of a reversed cut");
                }
            }
            return record;
        };
        if record != Some(side) {
            self.inferred("definition.operation.value.direction");
        }
        if record.is_some_and(|record| record != side) {
            let cut = label(self.feature.name.as_deref(), self.feature.id.as_str());
            self.out.extrudes.entered.push((cut, evidence, witness));
        }
        Some(side)
    }

    fn direction(
        &mut self,
        claim: DirectionClaim,
        swept: Option<&Swept>,
    ) -> Option<ExtrudeDirection> {
        let DirectionClaim {
            reversed,
            stored,
            stated,
            kind,
        } = claim;
        let solid = &self.context.solid;
        let verdict = swept.and_then(|swept| solid.verdict(swept));
        let contradicted = verdict == Some(false);
        let two_sided = swept.is_some_and(|swept| matches!(swept.reach, Reach::TwoSided { .. }));
        if contradicted && !reversed {
            if kind == ExtrudeKind::Cut && !stored && !two_sided {
                self.unread("the direction of an extrude that its solid contradicts");
                return None;
            }
            let extrude = label(self.feature.name.as_deref(), self.feature.id.as_str());
            if stated {
                self.out.extrudes.overruled.push(extrude);
            } else {
                self.out.extrudes.contradicted.push(extrude);
            }
            self.inferred("definition.operation.value.direction");
            return Some(ExtrudeDirection::ProfileNormal {
                reversed: Some(Dimension::Literal(true)),
            });
        }
        if contradicted || (two_sided && verdict == Some(true)) {
            self.inferred("definition.operation.value.direction");
        }
        if reversed && !stored && verdict.is_none() {
            let extrude = label(self.feature.name.as_deref(), self.feature.id.as_str());
            self.out.extrudes.reversal_assumed.push(extrude);
        } else if reversed && contradicted {
            let extrude = label(self.feature.name.as_deref(), self.feature.id.as_str());
            self.out.extrudes.contradicted.push(extrude);
        }
        Some(ExtrudeDirection::ProfileNormal {
            reversed: (reversed && !contradicted).then_some(Dimension::Literal(true)),
        })
    }

    fn travel(
        &self,
        sketch: &SketchId,
        sheet: bool,
        reversed: bool,
        span: &Span<Length>,
    ) -> Option<Swept> {
        let context = self.context;
        let objects = &context.read.objects;
        let spec = objects.end_specs.get(&self.record.id);
        let unplaced = matches!(
            spec.and_then(|spec| spec.start),
            Some(StartCondition::Offset | StartCondition::Unresolved)
        );
        if unplaced || self.feature.is_suppressed() {
            return None;
        }
        let op = context.read.extrusion_operation(self.record);
        let adds = match op {
            _ if sheet => true,
            Some(BooleanOp::Join) => true,
            Some(BooleanOp::Cut) => false,
            _ => return None,
        };
        let Span::Between { start, end } = span else {
            return None;
        };
        let (first, second) = match spec.and_then(|spec| spec.termination.as_ref()) {
            Some(Termination::Blind { depth_m }) => (*depth_m, None),
            Some(Termination::BlindTwoDirections { depth_m, second }) => (
                *depth_m,
                match second {
                    SecondDirection::Blind { depth_m } => *depth_m,
                    SecondDirection::ThroughAll | SecondDirection::Unresolved => None,
                },
            ),
            _ => (None, None),
        };
        let depth = |limit: &Limit<Length>, lane: Option<f64>| match limit {
            Limit::Amount(amount) => {
                let read = self.amount(amount).map(Length::get);
                read.or_else(|| lane.map(|depth_m| depth_m * NATIVE_TO_IR))
            }
            _ => None,
        };
        let reach = match (&**start, &**end) {
            (Limit::AtOrigin, end) => Reach::OneSided {
                reversed,
                depth: depth(end, first),
            },
            (start, end) => Reach::TwoSided {
                reversed,
                first: depth(end, first)?,
                second: depth(start, second)?,
            },
        };
        let stored = context.stored.get(sketch)?;
        let frame = stored.frame?;
        let (origin, normal, _) = frame;
        Some(Swept {
            origin: origin.get(),
            normal: normal.get(),
            points: self
                .curves(sketch, &stored.loops)
                .and_then(|curves| points(frame, &curves)),
            adds,
            reach,
        })
    }

    fn curves(&self, sketch: &SketchId, loops: &[Vec<SketchEntityId>]) -> Option<Vec<Curve>> {
        let mut drawn = HashMap::new();
        for entity in self.context.entities {
            if &entity.sketch == sketch {
                drawn.insert(&entity.id, entity);
            }
        }
        let entities = if loops.is_empty() {
            let entities = self.context.entities.iter();
            let profile = entities.filter(|entity| {
                &entity.sketch == sketch
                    && entity.construction != Some(true)
                    && !matches!(
                        &entity.definition,
                        EntityDefinition::Free(PlanarCurve::Point(_))
                    )
            });
            profile.collect::<Vec<_>>()
        } else {
            let mut seen = HashSet::new();
            let uses = loops.iter().flatten();
            let once = uses.filter(|id| seen.insert(*id));
            let entities = once.map(|id| drawn.get(id).copied());
            entities.collect::<Option<Vec<_>>>()?
        };
        entities.into_iter().map(curve).collect()
    }

    fn span(
        &mut self,
        termination: Option<&Termination>,
        native_options: &mut NativeOptions,
    ) -> Span<Length> {
        let word = |attribute: &str| {
            let words = &self.record.properties;
            words.get(attribute).filter(|_| termination.is_none())
        };
        let (condition, second) = (
            word("EndCondition").cloned(),
            word("EndCondition2").cloned(),
        );
        let worded = condition
            .as_deref()
            .and_then(|condition| worded_termination(condition, second.as_deref()));
        let termination = termination.or(worded.as_ref());
        let end = match termination {
            Some(Termination::Symmetric) => {
                let amount = self.depth(0).or_else(|| self.sole_depth());
                if amount.is_none() {
                    self.unread("the depth of an extrude");
                }
                return Span::symmetric_partial(amount, Some(SymmetricMeasure::Total));
            }
            Some(Termination::ThroughAllBoth) => return Span::each_side(Limit::ThroughAll),
            Some(Termination::BlindTwoDirections { depth_m, second }) => {
                let parameters = &self.record.parameters;
                let second_only = DEPTHS[1].iter().any(|name| parameters.contains_key(*name));
                let end = self
                    .depth(0)
                    .or_else(|| self.lane_depth(0, *depth_m))
                    .or_else(|| (!second_only).then(|| self.sole_depth()).flatten());
                let start = match second {
                    SecondDirection::Blind { depth_m } => self
                        .depth(1)
                        .or_else(|| self.lane_depth(1, *depth_m))
                        .map(Limit::Amount),
                    SecondDirection::ThroughAll => Some(Limit::ThroughAll),
                    SecondDirection::Unresolved => None,
                };
                return Span::between(self.limit(start), self.limit(end.map(Limit::Amount)));
            }
            Some(termination) => self.end(termination, 0, true, native_options),
            None => match condition {
                Some(condition) => self.named_end(&condition, native_options),
                None => self.unstated_depth(),
            },
        };
        let walked = self.context.read.objects.end_specs.get(&self.record.id);
        if let Some(second) = walked.and_then(|spec| spec.second.as_ref()) {
            let start = match second {
                SecondEnd::Read(second) => {
                    let sized = matches!(
                        termination,
                        Some(
                            Termination::Blind { .. }
                                | Termination::Face {
                                    condition: FaceCondition::OffsetFromFace,
                                    ..
                                }
                                | Termination::Plane {
                                    condition: FaceCondition::OffsetFromFace,
                                    ..
                                }
                                | Termination::Body {
                                    condition: FaceCondition::OffsetFromFace,
                                    ..
                                }
                        )
                    );
                    let start = self.end(second, 1, !sized, native_options);
                    let blind = matches!(second, Termination::Blind { depth_m: None });
                    if start.is_none() && blind {
                        self.out.extrudes.second_depth.push(self.feature.id.clone());
                        self.inferred("definition.operation.value.span");
                        Some(Limit::AtOrigin)
                    } else {
                        start
                    }
                }
                SecondEnd::Unread => None,
            };
            return Span::between(self.limit(start), self.limit(end));
        }
        let start = match second.as_deref() {
            Some("ThroughAll") => Some(Limit::ThroughAll),
            Some("Blind") => self.depth(1).map(Limit::Amount),
            Some(_) => None,
            None => Some(Limit::AtOrigin),
        };
        Span::between(self.limit(start), self.limit(end))
    }

    fn end(
        &mut self,
        termination: &Termination,
        side: usize,
        sole: bool,
        native_options: &mut NativeOptions,
    ) -> Option<Limit<Length>> {
        let condition = match termination {
            Termination::Blind { depth_m } => {
                return self
                    .depth(side)
                    .or_else(|| sole.then(|| self.sole_depth()).flatten())
                    .or_else(|| self.lane_depth(side, *depth_m))
                    .map(Limit::Amount);
            }
            Termination::ThroughAll => return Some(Limit::ThroughAll),
            Termination::ThroughNext => return Some(Limit::Next),
            Termination::ToVertex {
                reference,
                point,
                entity,
                foreign,
            } => {
                let foreign = foreign
                    .as_ref()
                    .and_then(|vertex| self.foreign_vertex(vertex));
                let named = entity
                    .as_ref()
                    .and_then(|entity| self.vertex_entity(entity, *point));
                let held = match entity {
                    Some(WalkedEntity::SketchPoint { held, .. }) if named.is_some() => *held,
                    _ => None,
                };
                return self.vertex(reference, foreign.or(named), point.or(held));
            }
            Termination::Symmetric
            | Termination::ThroughAllBoth
            | Termination::BlindTwoDirections { .. } => return None,
            Termination::Plane { condition, .. }
            | Termination::Face { condition, .. }
            | Termination::Body { condition, .. } => condition,
        };
        if *condition == FaceCondition::OffsetFromFace {
            self.record_face_offset(side, sole, native_options);
        }
        let target = match termination {
            Termination::Face {
                reference,
                selection,
                walked,
                ..
            } => self.face(
                selection.as_deref(),
                walked.as_ref(),
                reference.as_str(),
                ENDS_AT,
            ),
            Termination::Plane { feature, .. } => {
                let plane = self.entity(&WalkedEntity::Datum(*feature));
                let reference = match named(std::iter::once(plane)) {
                    Some(picks) => self.selection(picks),
                    None => self.unread_picks(ENDS_AT),
                };
                return Some(Limit::ToPlane(coincident(reference)));
            }
            Termination::Body { body, .. } => {
                if *condition == FaceCondition::ToFace {
                    let depth = DEPTHS[side].into_iter().find_map(|name| {
                        self.kept(name, &LENGTH, Length::new, NativeOption::Length)
                    });
                    native_options.extend(depth);
                }
                let body = self.entity(body);
                match named(std::iter::once(body)) {
                    Some(picks) => self.selection(picks),
                    None => self.unread_picks(ENDS_AT),
                }
            }
            _ => return None,
        };
        Some(Limit::ToGeometry {
            target,
            offset: None,
            extend: None,
            far: None,
        })
    }

    fn record_face_offset(&mut self, side: usize, sole: bool, native_options: &mut NativeOptions) {
        let offset = self
            .depth(side)
            .or_else(|| sole.then(|| self.sole_depth()).flatten());
        match offset {
            Some(offset) => {
                native_options.insert(face_offset(side), NativeOption::Length(offset));
            }
            None => self.unread("the offset of an extrude from its face"),
        }
    }

    fn named_end(
        &mut self,
        condition: &str,
        native_options: &mut NativeOptions,
    ) -> Option<Limit<Length>> {
        use crate::history::parameters::EndConditionToken as Token;
        let named_by = |attribute: &str| self.record.properties.get(attribute).cloned();
        match Token::parse(condition) {
            Some(Token::ToVertex) => {
                let reference = named_by("Vertex")?;
                self.vertex(&reference, None, None)
            }
            Some(token @ (Token::ToFace | Token::OffsetFromFace)) => {
                let reference = named_by("Face");
                if token == Token::OffsetFromFace {
                    self.record_face_offset(0, true, native_options);
                }
                let picks = named(std::iter::once(text(&reference?, None)))?;
                Some(Limit::ToGeometry {
                    target: self.selection(picks),
                    offset: None,
                    extend: None,
                    far: None,
                })
            }
            _ => None,
        }
    }

    fn limit(&mut self, limit: Option<Limit<Length>>) -> Limit<Length> {
        limit.unwrap_or_else(|| {
            self.out
                .extrudes
                .termination_unread
                .push(self.feature.id.clone());
            self.unread("where an extrude ends");
            Limit::Unread
        })
    }

    fn unstated_depth(&mut self) -> Option<Limit<Length>> {
        let record = self.record;
        let named = DEPTHS[0].iter().any(|name| {
            record.parameters.contains_key(*name)
                || self.context.entries.owned(&self.feature.id, name).is_some()
        });
        let blind = named
            || is_legacy_history_extrusion(record)
            || (record.input_class.as_deref() == Some("moExtrusion_c")
                && source_depth(record).is_some());
        if !blind {
            return None;
        }
        let depth = self.depth(0).or_else(|| self.sole_depth());
        depth.map(Limit::Amount)
    }

    fn depth(&mut self, side: usize) -> Option<Dimension<Length>> {
        DEPTHS[side]
            .iter()
            .find_map(|name| self.named_size(name, &LENGTH, length))
    }

    fn sole_depth(&mut self) -> Option<Dimension<Length>> {
        let name = sole(self.record.parameters.keys())?;
        let depth = self.named_size(name.as_str(), &LENGTH, length)?;
        if let Dimension::Parameter(parameter) = &depth {
            let assumed = (self.feature.id.clone(), parameter.clone());
            self.out.extrudes.assumed.push(assumed);
            self.inferred("definition.operation.value.span");
        }
        Some(depth)
    }

    fn lane_depth(&mut self, side: usize, depth_m: Option<f64>) -> Option<Dimension<Length>> {
        let depth = PositiveLength::new(depth_m? * NATIVE_TO_IR)?;
        self.bind(DEPTHS[side][1], &LENGTH, Some(Length::from(depth)))
    }

    fn vertex(
        &mut self,
        reference: &str,
        picked: Option<Picked>,
        point_m: Option<[f64; 3]>,
    ) -> Option<Limit<Length>> {
        let picked = picked.or_else(|| text(reference, None));
        let picks = named(std::iter::once(picked))?;
        let mut vertex = coincident(self.selection(picks));
        vertex.resolved = point_m.and_then(millimetres);
        Some(Limit::ToPoint(vertex))
    }

    fn face(
        &mut self,
        selection: Option<&str>,
        walked: Option<&WalkedFace>,
        reference: Option<&str>,
        clause: &'static str,
    ) -> SetSelection {
        if let Some(WalkedFace {
            list,
            foreign: Some(foreign),
            plane,
        }) = walked
        {
            let picked = self.foreign(list, foreign).map(|picked| Picked {
                witness: plane.as_deref().map(|plane| Witness {
                    surface: Some(InlineSurface::Plane(*plane)),
                    ..Witness::default()
                }),
                ..picked
            });
            if let Some(picks) = named(std::iter::once(picked)) {
                return self.selection(picks);
            }
        }
        let read = self.context.read;
        let own = walked.filter(|walked| walked.foreign.is_none());
        let selected = selection.and_then(|selection| read.face(selection));
        if selected.as_ref().is_none_or(|face| face.hops.len() != 1) {
            if let Some(picked) = own.and_then(|face| self.named_face(&face.list)) {
                if let Some(picks) = named(std::iter::once(Some(picked))) {
                    return self.selection(picks);
                }
            }
        }
        let stored = selected.or_else(|| {
            Some(Stored {
                hops: std::slice::from_ref(&own?.list),
                path: String::new(),
                owner: None,
                producers: &[],
            })
        });
        let faces = stored.and_then(|face| self.faces(std::iter::once(&face)));
        faces.unwrap_or_else(|| {
            let mut unread = self.unread_picks(clause);
            unread.native = reference.and_then(|text| vec![text.to_owned()].try_into().ok());
            unread
        })
    }
}

fn worded_termination(condition: &str, second: Option<&str>) -> Option<Termination> {
    use crate::history::parameters::EndConditionToken as Token;
    Some(match Token::parse(condition)? {
        Token::Blind => Termination::Blind { depth_m: None },
        Token::TwoSided => Termination::BlindTwoDirections {
            depth_m: None,
            second: match second {
                None => SecondDirection::Blind { depth_m: None },
                Some(word) => match Token::parse(word) {
                    Some(Token::Blind) => SecondDirection::Blind { depth_m: None },
                    Some(Token::ThroughAll) => SecondDirection::ThroughAll,
                    _ => SecondDirection::Unresolved,
                },
            },
        },
        Token::Symmetric => Termination::Symmetric,
        Token::ThroughAll => Termination::ThroughAll,
        Token::ThroughAllBoth => Termination::ThroughAllBoth,
        Token::ThroughNext => Termination::ThroughNext,
        _ => return None,
    })
}

fn face_offset(side: usize) -> CodecName {
    if side == 0 {
        cadmpeg_ir::codec_name!("sldprt:face_offset")
    } else {
        cadmpeg_ir::codec_name!("sldprt:second_face_offset")
    }
}

fn curve(entity: &SketchEntity<Planar>) -> Option<Curve> {
    let curve = match &entity.definition {
        EntityDefinition::Free(curve) => curve,
        EntityDefinition::Defined { solved, .. } => solved.as_ref()?,
    };
    Some(match curve {
        PlanarCurve::Point(point) => Curve::Point(point.get()),
        PlanarCurve::Line { start, end } => Curve::Line(start.get(), end.get()),
        PlanarCurve::Circle { center, radius } => Curve::circle(*center, *radius),
        PlanarCurve::Arc {
            center,
            radius,
            start,
            end,
        } => Curve::arc(*center, *radius, [*start, *end]),
        PlanarCurve::Ellipse {
            center,
            major,
            radii,
            range,
        } => {
            let [u, v] = major.get();
            Curve::ellipse(*center, *radii, v.atan2(u), *range)
        }
        _ => return None,
    })
}

fn length(value: f64) -> Option<Length> {
    PositiveLength::new(value).map(Length::from)
}
