// SPDX-License-Identifier: Apache-2.0
//! The v11 design layer of a Part Studio, read from its stored feature definitions.
//!
//! Every Part Studio whose history the reader admits is one scope (§5.1) at
//! its root definition, with one ordered `Timeline` container (§5.2) whose
//! members are the features in `features.json` order. Each model feature has
//! a design feature under its own id (§5.10). A feature takes its typed
//! operation (§6) from its stored controls and selections. A loss names
//! each active input whose design field could not be stated.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId};
use cadmpeg_ir::design::options::{BodyForm, NativeOption, NativeOptions};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::CadIr;
use cadmpeg_ir::ExternalDocument;
use serde_json::Value;

use super::history::{History, OffsetPlane};
use super::parameter::{self, Kind, Parameter};
use super::parameter_usage::ParameterUsage;
use super::refusal::{Cause, Control, Reading, Refusal};
use super::thin::Thin;
use super::{expression, features, id, topology, RollbackBar};
use crate::loss::OnshapeLossCode;
use operation::Fallback;

pub(in crate::reader) mod assembly;
mod constraints;
mod operation;
mod options;
pub(super) mod parameters;
mod sketches;

#[derive(Debug)]
pub(super) enum Read {
    Refused,
    Frozen(Value),
    Thin(Box<Thin>),
    Plane(OffsetPlane),
    Variable,
    Stated,
}

#[derive(Debug)]
pub(super) struct Legacy {
    pub(super) note: LossNote,
    pub(super) reason: String,
    pub(super) cause: Cause,
}

impl Legacy {
    fn covers(&self, cause: &Cause) -> bool {
        self.cause == *cause && !matches!(cause, Cause::Other | Cause::Form)
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct DependencyIdentities {
    pub(super) feature_ids: Vec<String>,
    pub(super) operation_ids: Vec<String>,
}

impl DependencyIdentities {
    pub(super) fn is_empty(&self) -> bool {
        self.feature_ids.is_empty() && self.operation_ids.is_empty()
    }
}

#[derive(Debug)]
pub(super) struct Source<'a> {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) record: &'a Value,
    ordinal: usize,
    pub(super) suppressed: Option<bool>,
    pub(super) outputs: Vec<BodyId>,
    pub(super) read: Read,
    pub(super) usage: ParameterUsage<'a>,
    quantities: BTreeMap<&'static str, f64>,
    pub(super) revolve_angle: Option<f64>,
    pub(super) legacy: Option<Legacy>,
    pub(super) parameters: Vec<Parameter>,
    owned_from_history: Vec<(&'static str, cadmpeg_ir::design::ids::ParameterId)>,
    pub(super) dependencies: BTreeMap<String, BTreeMap<String, String>>,
    pub(super) dependency_identities: DependencyIdentities,
    pub(super) derived: Option<super::derived::Captured>,
    assumed: std::cell::RefCell<Vec<(OnshapeLossCode, String)>>,
}

#[derive(Debug, Default)]
pub(super) struct Sources<'a> {
    pub(super) features: Vec<Source<'a>>,
    pub(super) unidentified: Vec<(usize, &'a Value)>,
    pub(super) unbound_variables: BTreeMap<String, Vec<Option<usize>>>,
    pub(super) variable_rows: BTreeMap<String, usize>,
    pub(super) external_variable_studios: Vec<super::variables::ExternalVariableStudio>,
}

impl<'a> Source<'a> {
    fn producer(&self, key: &str, selected: &str) -> Option<FeatureId> {
        let owners = self.dependencies.get(key)?;
        let value = owners
            .get(selected)
            .or_else(|| cadmpeg_core::agreement::unanimous(owners.values()))?;
        FeatureId::mint(super::id("feature", value)).ok()
    }

    pub(super) fn read(
        id: String,
        name: &str,
        record: &'a Value,
        ordinal: usize,
        usage: ParameterUsage<'a>,
        history: &History,
    ) -> Self {
        let revolve_angle = (record.get("featureType").and_then(Value::as_str) == Some("revolve"))
            .then(|| evaluated(record, "angle", history))
            .flatten();
        let mut source = Self {
            id,
            name: name.to_owned(),
            record,
            ordinal,
            suppressed: None,
            outputs: Vec::new(),
            read: Read::Refused,
            usage,
            quantities: BTreeMap::new(),
            revolve_angle,
            legacy: None,
            parameters: Vec::new(),
            owned_from_history: Vec::new(),
            dependencies: BTreeMap::new(),
            dependency_identities: DependencyIdentities::default(),
            derived: None,
            assumed: std::cell::RefCell::default(),
        };
        for &(key, ..) in quantity_roles(record) {
            if !source.quantity_active(key) {
                continue;
            }
            if let Some(value) = evaluated(record, key, history) {
                source.quantities.insert(key, value);
            }
        }
        source
    }

    fn kind(&self) -> Option<&str> {
        self.record.get("featureType").and_then(Value::as_str)
    }

    pub(super) fn owned_parameter(
        &self,
        role: &str,
    ) -> Option<cadmpeg_ir::design::ids::ParameterId> {
        self.parameters
            .iter()
            .rev()
            .find_map(|parameter| {
                let Kind::Quantity(actual) = parameter.kind else {
                    return None;
                };
                (actual == role
                    && parameter
                        .owner
                        .as_ref()
                        .is_some_and(|owner| owner.as_str() == self.id))
                .then(|| parameter.id.clone())
            })
            .or_else(|| {
                self.owned_from_history
                    .iter()
                    .rev()
                    .find_map(|(actual, id)| (*actual == role).then(|| id.clone()))
            })
    }

    pub(super) fn independently_projected(record: &Value) -> bool {
        operation::independently_projected(record)
    }

    fn states(&self, operation: &FeatureOperation, control: Control) -> bool {
        use cadmpeg_ir::design::ops::shared::{Limit, Span};
        match (control, operation) {
            (Control::PeerCombine, FeatureOperation::Combine(combine)) => combine.target.is_none(),
            (Control::LimitOffset, FeatureOperation::Extrude(extrude)) => {
                matches!(extrude.span.as_ref(), Some(Span::Between { end, .. })
                    if matches!(end.as_ref(), Limit::ToGeometry { offset: Some(_), .. }))
            }
            (Control::Draft, FeatureOperation::Extrude(extrude)) => extrude
                .draft
                .as_ref()
                .is_some_and(|draft| draft.end.is_some()),
            (Control::SecondDirection, FeatureOperation::Extrude(extrude)) => {
                self.symmetric_extrude() == Ok(true)
                    || matches!(extrude.span.as_ref(), Some(Span::Between { start, .. })
                        if !matches!(start.as_ref(), Limit::AtOrigin))
            }
            (Control::SecondDirectionDraft, FeatureOperation::Extrude(_)) => {
                self.symmetric_extrude() == Ok(true)
            }
            _ => false,
        }
    }

    /// Charges `code` for a reading that the stated operation rests on.
    fn assume(&self, code: OnshapeLossCode, reading: impl Into<String>) {
        self.assumed.borrow_mut().push((code, reading.into()));
    }

    fn unread(&self) -> NativeOptions {
        options::stored(
            super::rows(self.record, "parameters")
                .unwrap_or_default()
                .iter()
                .filter(|row| {
                    row["parameterId"]
                        .as_str()
                        .is_some_and(|key| !self.usage.read(key))
                }),
        )
    }

    fn stored(&self) -> NativeOptions {
        options::stored(super::rows(self.record, "parameters").unwrap_or_default())
    }

    fn hole_key(&self, key: &'static str) -> &'static str {
        features::hole_key(self.record, key)
    }

    fn peek_tag(&self, key: &'static str) -> Option<&str> {
        features::value(self.record, self.hole_key(key))
    }

    fn tag(&self, key: &'static str) -> Option<&str> {
        let value = self.peek_tag(key)?;
        self.usage.account(&[self.hole_key(key)]);
        Some(value)
    }

    fn symmetric_extrude(&self) -> Reading<bool> {
        Ok(features::symmetric_extrude(self.record)?
            && matches!(
                self.peek_tag("endBound"),
                Some("BLIND" | "THROUGH_ALL" | "SYMMETRIC")
            ))
    }

    fn peek_flag(&self, key: &'static str) -> Reading<bool> {
        features::enabled(self.record, self.hole_key(key))
    }

    fn flag(&self, key: &'static str) -> Reading<bool> {
        let value = self.peek_flag(key)?;
        self.usage.account(&[self.hole_key(key)]);
        Ok(value)
    }

    fn required_flag(&self, key: &'static str) -> Reading<bool> {
        features::required_flag(self.record, self.hole_key(key), &self.usage)
    }

    /// Accounts for each quantity row that the stated form does not use.
    fn account_inactive_quantities(&self) {
        for &(key, ..) in quantity_roles(self.record) {
            if !self.quantity_active(key) {
                self.usage.account(&[key, self.hole_key(key)]);
            }
        }
    }

    fn quantity<Q>(&self, key: &'static str, convert: impl FnOnce(f64) -> Option<Q>) -> Reading<Q> {
        let value = self.quantity_value(key, convert)?;
        self.usage.account(&[self.hole_key(key)]);
        Ok(value)
    }

    fn quantity_value<Q>(
        &self,
        key: &'static str,
        convert: impl FnOnce(f64) -> Option<Q>,
    ) -> Reading<Q> {
        self.usage.account(&[self.hole_key(key)]);
        self.quantities
            .get(key)
            .copied()
            .and_then(convert)
            .ok_or_else(|| {
                Refusal::new(
                    Cause::Parameter(key.to_owned()),
                    format!("{key} has no resolved quantity in range"),
                )
            })
    }
}

/// Charges the parameters `keys` of `owner`, whose values its native options lose.
fn unstated_values(notes: &mut Vec<LossNote>, owner: &str, keys: &str) {
    note(
        notes,
        OnshapeLossCode::DesignParameterUnprojected,
        owner,
        &format!("the stored options do not state the value of: {keys}"),
    );
}

/// The value of the quantity row `key` of `record`, in the unit of its role.
pub(super) fn evaluated(record: &Value, key: &str, history: &History) -> Option<f64> {
    let &(.., dimension) = quantity_roles(record)
        .iter()
        .find(|(known, ..)| *known == key)?;
    let row = features::parameter(record, features::hole_key(record, key)).ok()?;
    expression::value(row, dimension, history)
}

type QuantityRole = (&'static str, &'static str, expression::Dimension);

/// The parameter rows of a blind hole's depth and tip angle.
const BLIND_DEPTH_ROW: &str = "holeDepth";
const BLIND_TIP_ROW: &str = "tipAngle";

/// The head that a hole's `style` names, with the parameter rows that size it.
#[derive(Debug, Clone, Copy)]
enum HeadRows {
    Plain,
    Counterbore {
        diameter: &'static str,
        depth: &'static str,
    },
    Countersink {
        diameter: &'static str,
        angle: &'static str,
    },
}

impl HeadRows {
    const COUNTERBORE: Self = Self::Counterbore {
        diameter: "cBoreDiameter",
        depth: "cBoreDepth",
    };
    const COUNTERSINK: Self = Self::Countersink {
        diameter: "cSinkDiameter",
        angle: "cSinkAngle",
    };
    const ALL: [Self; 3] = [Self::Plain, Self::COUNTERBORE, Self::COUNTERSINK];

    fn of(style: Option<&str>) -> Option<Self> {
        match style? {
            "SIMPLE" => Some(Self::Plain),
            "C_BORE" => Some(Self::COUNTERBORE),
            "C_SINK" => Some(Self::COUNTERSINK),
            _ => None,
        }
    }

    fn reads(self, key: &str) -> bool {
        match self {
            Self::Plain => false,
            Self::Counterbore { diameter, depth } => [diameter, depth].contains(&key),
            Self::Countersink { diameter, angle } => [diameter, angle].contains(&key),
        }
    }
}

/// The end that a hole's `endStyle` names, with the parameter rows that size
/// it.
#[derive(Debug, Clone, Copy)]
enum EndRows {
    Through,
    Blind {
        depth: &'static str,
        tip: &'static str,
    },
}

impl EndRows {
    const BLIND: Self = Self::Blind {
        depth: BLIND_DEPTH_ROW,
        tip: BLIND_TIP_ROW,
    };

    fn of(end_style: Option<&str>) -> Option<Self> {
        match end_style? {
            "THROUGH" | "THROUGH_ALL" => Some(Self::Through),
            "BLIND" => Some(Self::BLIND),
            _ => None,
        }
    }

    fn reads(self, key: &str) -> bool {
        match self {
            Self::Through => false,
            Self::Blind { depth, tip } => [depth, tip].contains(&key),
        }
    }
}

fn quantity_roles(record: &Value) -> &'static [QuantityRole] {
    use expression::Dimension::{Angle, Count, Length, Scalar};
    match record.get("featureType").and_then(Value::as_str) {
        Some("helix") => &[
            ("revolutions", "Turns", Scalar),
            ("helicalPitch", "Pitch", Length),
            ("height", "Height", Length),
            ("startAngle", "StartAngle", Angle),
        ],
        Some("extrude") => &[
            ("depth", "AlongDistance", Length),
            ("thickness", "MidplaneThickness", Length),
            ("thickness1", "FirstWallThickness", Length),
            ("thickness2", "SecondWallThickness", Length),
            ("offsetDistance", "LimitOffset", Length),
            ("startOffsetDistance", "StartOffset", Length),
            ("secondDirectionDepth", "AgainstDistance", Length),
            ("draftAngle", "DraftAngle", Angle),
            ("secondDirectionDraftAngle", "AgainstDraftAngle", Angle),
        ],
        Some("revolve") => &[
            ("angle", "AlongAngle", Angle),
            ("angleBack", "AgainstAngle", Angle),
        ],
        Some("fillet") => &[
            ("radius", "Radius", Length),
            ("otherRadius", "OtherRadius", Length),
            ("nonCircularRadius", "NonCircularRadius", Length),
            ("width", "Width", Length),
        ],
        Some("chamfer") => &[
            ("width", "Distance", Length),
            ("width1", "FirstDistance", Length),
            ("width2", "SecondDistance", Length),
            ("angle", "Angle", Angle),
        ],
        Some("hole") => &[
            ("majorDiameter", "MajorDiameter", Length),
            ("tappedDepth", "TappedDepth", Length),
            ("holeDiameter", "Diameter", Length),
            ("tapDrillDiameter", "Diameter", Length),
            ("cBoreDiameter", "CounterboreDiameter", Length),
            ("cBoreDepth", "CounterboreDepth", Length),
            ("cSinkDiameter", "CountersinkDiameter", Length),
            ("cSinkAngle", "CountersinkAngle", Angle),
            ("holeDepth", "Depth", Length),
            ("tipAngle", "TipAngle", Angle),
        ],
        Some("sheetMetalStart") => &[
            ("thickness", "Thickness", Length),
            ("radius", "Radius", Length),
            ("kFactor", "KFactor", Scalar),
            ("minimalClearance", "MinimalClearance", Length),
            ("depth", "AlongDistance", Length),
            ("secondDirectionDepth", "AgainstDistance", Length),
        ],
        Some("sheetMetalFlange") => &[
            ("distance", "Distance", Length),
            ("bendAngle", "Angle", Angle),
            ("bendRadius", "Radius", Length),
        ],
        Some("sheetMetalCornerBreak") => {
            &[("radius", "Radius", Length), ("width", "Distance", Length)]
        }
        Some("sheetMetalHem") => &[
            ("length", "Length", Length),
            ("innerRadius", "Radius", Length),
            ("tipGap", "Gap", Length),
            ("angle", "Angle", Angle),
        ],
        Some("moveFace") => &[
            ("offsetDistance", "OffsetDistance", Length),
            ("translationDistance", "TranslationDistance", Length),
            ("angle", "Angle", Angle),
        ],
        Some("linearPattern") => &[
            ("distance", "Distance", Length),
            ("distanceTwo", "SecondDistance", Length),
            ("instanceCount", "Count", Count),
            ("instanceCountTwo", "SecondCount", Count),
        ],
        Some("circularPattern") => &[("angle", "Angle", Angle), ("instanceCount", "Count", Count)],
        Some("transform") => &[
            ("dx", "TranslationX", Length),
            ("dy", "TranslationY", Length),
            ("dz", "TranslationZ", Length),
            ("angle", "AlongAngle", Angle),
        ],
        Some("thicken") => &[
            ("thickness", "MidplaneThickness", Length),
            ("thickness1", "FirstWallThickness", Length),
            ("thickness2", "SecondWallThickness", Length),
        ],
        Some("shell") => &[("thickness", "Thickness", Length)],
        Some("offsetSurface") => &[("offset", "OffsetDistance", Length)],
        Some("extendSurface") => &[("extendDistance", "ExtendDistance", Length)],
        Some("sweep") => &[
            ("angle", "TwistAngle", Angle),
            ("turns", "TwistTurns", Scalar),
            ("pitch", "TwistPitch", Length),
            ("scaleFactor", "ScaleFactor", Scalar),
        ],
        Some("cPlane") => &[("offset", "OffsetDistance", Length)],
        Some("loft") => &[
            ("startMagnitude", "StartMagnitude", Scalar),
            ("endMagnitude", "EndMagnitude", Scalar),
        ],
        _ => &[],
    }
}

impl Source<'_> {
    fn tapped_hole(&self) -> bool {
        features::standard_row(self.record)
            .is_some_and(|(_, standard)| standard["type"] == "Tapped")
    }

    /// Whether the thread runs through the whole of a through hole, which
    /// leaves the tapped depth without use.
    fn tapped_through(&self) -> Reading<bool> {
        Ok(
            matches!(self.peek_tag("endStyle"), Some("THROUGH" | "THROUGH_ALL"))
                && self.peek_flag("isTappedThrough")?,
        )
    }

    fn hole_diameter_key(&self) -> &'static str {
        if self.tapped_hole()
            && features::parameter(self.record, self.hole_key("tapDrillDiameter")).is_ok()
        {
            "tapDrillDiameter"
        } else {
            "holeDiameter"
        }
    }

    fn quantity_active(&self, key: &str) -> bool {
        let tag = |key| self.peek_tag(key);
        let flag = |key| self.peek_flag(key) == Ok(true);
        match (self.kind(), key) {
            (Some("moveFace"), "offsetDistance") => {
                tag("moveFaceType").unwrap_or("OFFSET") == "OFFSET"
            }
            (Some("moveFace"), "translationDistance") => tag("moveFaceType") == Some("TRANSLATE"),
            (Some("moveFace"), "angle") => tag("moveFaceType") == Some("ROTATE"),
            (Some("extrude" | "sheetMetalStart"), "depth") => {
                matches!(tag("endBound"), Some("BLIND" | "SYMMETRIC"))
            }
            (Some("extrude"), "thickness") => tag("bodyType") == Some("THIN") && flag("midplane"),
            (Some("extrude"), "thickness1" | "thickness2") => {
                tag("bodyType") == Some("THIN") && !flag("midplane")
            }
            (Some("extrude"), "secondDirectionDepth" | "secondDirectionDraftAngle") => {
                self.symmetric_extrude() != Ok(true)
                    && flag("hasSecondDirection")
                    && if key == "secondDirectionDepth" {
                        tag("secondDirectionBound") == Some("BLIND")
                    } else {
                        flag("hasSecondDirectionDraft")
                    }
            }
            (Some("extrude"), "draftAngle") => flag("hasDraft"),
            (Some("extrude"), "offsetDistance") => {
                flag("hasOffset")
                    && !matches!(tag("endBound"), Some("BLIND" | "THROUGH_ALL" | "SYMMETRIC"))
            }
            (Some("extrude"), "startOffsetDistance") => {
                flag("startOffset") && tag("startOffsetBound") == Some("BLIND")
            }
            (Some("revolve"), "angle") => {
                matches!(
                    features::revolve_extent(self.record),
                    Ok(features::RevolveExtent::Blind)
                ) && !self.revolve_angle.is_some_and(features::is_full_turn)
            }
            (Some("revolve"), "angleBack") => flag("hasStartBound"),
            (Some("fillet"), "radius") => tag("blendControlType") != Some("WIDTH"),
            (Some("fillet"), "width") => tag("blendControlType") == Some("WIDTH"),
            (Some("fillet"), "otherRadius") => {
                flag("isAsymmetric") && tag("blendControlType") != Some("WIDTH")
            }
            (Some("sheetMetalCornerBreak"), "radius") => tag("blendType") == Some("FILLET"),
            (Some("sheetMetalCornerBreak"), "width") => tag("blendType") == Some("CHAMFER"),
            (Some("chamfer"), "width1" | "width2") => tag("chamferType") == Some("TWO_OFFSETS"),
            (Some("chamfer"), "width") => tag("chamferType") != Some("TWO_OFFSETS"),
            (Some("chamfer"), "angle") => {
                matches!(tag("chamferType"), Some("OFFSET_ANGLE" | "DISTANCE_ANGLE"))
            }
            (Some("hole"), _) if HeadRows::ALL.iter().any(|head| head.reads(key)) => {
                HeadRows::of(tag("style")).is_some_and(|head| head.reads(key))
            }
            (Some("hole"), _) if EndRows::BLIND.reads(key) => {
                EndRows::of(tag("endStyle")).is_some_and(|end| end.reads(key))
                    && (key != BLIND_TIP_ROW || features::tip_angle_preset(self.record).is_none())
            }
            (Some("hole"), "majorDiameter") => self.tapped_hole(),
            (Some("hole"), "tapDrillDiameter" | "holeDiameter") => key == self.hole_diameter_key(),
            (Some("hole"), "tappedDepth") => {
                self.tapped_hole() && self.tapped_through() != Ok(true)
            }
            (Some("transform"), "dx" | "dy" | "dz") => {
                tag("transformType") == Some("TRANSLATION_3D")
            }
            (Some("transform"), "angle") => tag("transformType") == Some("ROTATION"),
            (Some("thicken"), "thickness") => flag("midplane"),
            (Some("thicken"), "thickness1" | "thickness2") => !flag("midplane"),
            (Some("sweep"), "scaleFactor") => flag("hasScale"),
            (Some("sweep"), "turns" | "angle" | "pitch") => {
                flag("hasTwist")
                    && !matches!(tag("profileControl"), Some("LOCK_FACES" | "LOCK_DIRECTION"))
                    && key
                        == match tag("twistType") {
                            Some("ANGLE") => "angle",
                            Some("PITCH") => "pitch",
                            _ => "turns",
                        }
            }
            (Some("cPlane"), "offset") => tag("cplaneType") == Some("OFFSET"),
            (Some("loft"), "startMagnitude") => tag("startCondition") == Some("NORMAL_TO_PROFILE"),
            (Some("loft"), "endMagnitude") => tag("endCondition") == Some("NORMAL_TO_PROFILE"),
            _ => true,
        }
    }

    pub(super) fn report_evaluated_variables(
        &self,
        history: &History,
        report: &mut super::Report,
    ) -> Reading<()> {
        let native = super::text(self.record, "featureId")?;
        for row in super::rows(self.record, "parameters").unwrap_or_default() {
            let Some(key) = row.get("parameterId").and_then(Value::as_str) else {
                continue;
            };
            let reads_variable = row
                .get("expression")
                .and_then(Value::as_str)
                .is_some_and(|expression| expression.contains('#'));
            if !reads_variable
                || !features::stated_parameter(self.record, key)
                    .is_some_and(|parameter| self.quantity_active(parameter))
            {
                continue;
            }
            let id = super::id("parameter", &format!("{native}/{key}"));
            let driven = history
                .parameters
                .iter()
                .chain(&self.parameters)
                .any(|parameter| {
                    parameter
                        .owner
                        .as_ref()
                        .is_some_and(|owner| owner.as_str() == self.id)
                        && parameter.id.as_str() == id
                });
            if !driven {
                report.push_coded(
                    &self.name,
                    OnshapeLossCode::VariableEvaluated,
                    format!("{key} uses Part Studio variables; kept as its evaluated value, since driving this value from a parameter is not supported yet"),
                );
            }
        }
        Ok(())
    }

    pub(super) fn prepare_quantities(&mut self, history: &History) -> Reading<()> {
        let native = super::text(self.record, "featureId")?;
        parameter::owner(native)?;
        for &(key, role, dimension) in quantity_roles(self.record) {
            let row = self.hole_key(key);
            if features::parameter(self.record, row).is_err() || !self.quantity_active(key) {
                continue;
            }
            let id = parameter::mint(&format!("{native}/{row}"))?;
            if let Some(known) = history.parameters.iter().rfind(|known| known.id == id) {
                if let Kind::Quantity(role) = known.kind {
                    if known
                        .owner
                        .as_ref()
                        .is_some_and(|owner| owner.as_str() == self.id)
                    {
                        self.owned_from_history.push((role, known.id.clone()));
                    }
                }
                continue;
            }
            let role = if matches!(self.kind(), Some("extrude" | "sheetMetalStart"))
                && key == "depth"
                && self.symmetric_extrude()?
            {
                features::extrude_depth_role(true)
            } else {
                role
            };
            if let Some(parameter) =
                features::formula(self.record, self.ordinal, row, role, dimension, history)?
            {
                self.parameters.push(parameter);
            }
        }
        Ok(())
    }
}

fn note(notes: &mut Vec<LossNote>, code: OnshapeLossCode, subject: &str, detail: &str) {
    notes.push(code.note(format!("{detail}; subject: {subject}")));
}

pub(super) fn project<'a>(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    notes: &mut Vec<LossNote>,
    bar: &RollbackBar,
    sources: &Sources<'a>,
    history: &History,
    inputs: &topology::Inputs<'a>,
) -> Result<Vec<(String, String)>, CodecError> {
    let mut thin_refused = Vec::new();
    if sources.features.is_empty() {
        return Ok(thin_refused);
    }
    let charge = cadmpeg_core::decode::u64_from_index(sources.features.len())
        .checked_add(2)
        .ok_or_else(|| CodecError::malformed("design timeline entity charge overflows"))?;
    ctx.charge_entities(charge, "Onshape design timeline")?;
    let malformed = |reason: String| CodecError::malformed(reason);
    super::reserve_history(&mut ir.design.features, sources.features.len())
        .map_err(CodecError::from)?;
    let sketched = sketches::project(ctx, ir, inputs, sources)?;
    for (constraint, reason) in &sketched.native {
        note(
            notes,
            OnshapeLossCode::ConstraintNotSupported,
            constraint.as_str(),
            &format!("{reason}; the design states the constraint native"),
        );
    }
    for (constraint, keys) in &sketched.unstated {
        unstated_values(notes, constraint.as_str(), keys);
    }
    let part_studio = cadmpeg_ir::ids::ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("onshape", "model", "product-definition"),
        cadmpeg_ir::identity_key!("part-studio"),
    );
    let definition = ir
        .root_definition(ctx, part_studio, cadmpeg_ir::ExternalDocument::default())?
        .id
        .clone();
    for source in &sources.features {
        if source.kind() == Some("sheetMetalStart") {
            ir.design.sheet_metal_rules.push(
                operation::sheet_metal::rule(source, definition.clone())
                    .map_err(|reason| malformed(reason.to_string()))?,
            );
        }
    }
    let stated_sketches: BTreeSet<&str> = ir
        .design
        .sketches
        .iter()
        .map(|sketch| sketch.id.as_str())
        .collect();
    let stated_entities: BTreeMap<&str, &str> = ir
        .design
        .sketch_entities
        .iter()
        .map(|entity| (entity.id.as_str(), entity.sketch.as_str()))
        .collect();
    let (parameters, texts) = parameters::project(&history.parameters, &definition, sources);
    let arrangements = cadmpeg_ir::design::regions::Arrangements::default();
    let mut designed = Vec::with_capacity(sources.features.len());
    let mut preceding = BTreeSet::new();
    let mut seeds = BTreeSet::new();
    for source in &sources.features {
        let name = source.name.as_str();
        let feature = FeatureId::mint(source.id.as_str())
            .map_err(|_| malformed("the feature id is not an id".to_owned()))?;
        let context = operation::Context {
            sources,
            sketches: &stated_sketches,
            entities: &stated_entities,
            preceding: &preceding,
            seeds: &seeds,
            curves: &ir.design.sketch_entities,
            arrangements: &arrangements,
            topology: inputs,
        };
        let typed = operation::project(source, &context);
        let legacy = source.legacy.as_ref();
        let restated = match (&typed, legacy) {
            (
                Ok(operation),
                Some(Legacy {
                    cause: Cause::Control(control),
                    ..
                }),
            ) => source.states(operation, *control),
            (Ok(FeatureOperation::Revolve(revolve)), Some(legacy))
                if OnshapeLossCode::HistoryNotSupported.matches(&legacy.note) =>
            {
                matches!(revolve.output.body, Some(BodyForm::Sheet))
            }
            (Ok(FeatureOperation::Extrude(extrude)), Some(legacy))
                if OnshapeLossCode::HistoryNotSupported.matches(&legacy.note) =>
            {
                matches!(extrude.output.body, Some(BodyForm::Sheet))
            }
            _ => false,
        };
        if let Some(legacy) = legacy.filter(|_| !restated) {
            if typed.is_err() || source.suppressed != Some(true) {
                notes.push(legacy.note.clone());
            } else if !matches!(&legacy.cause, Cause::Parameter(key) if source.usage.reports(key)) {
                note(
                    notes,
                    OnshapeLossCode::DesignParameterUnprojected,
                    name,
                    &format!(
                        "{}; the suppressed feature keeps its stored operation",
                        legacy.reason
                    ),
                );
            }
        }
        let projected = typed.is_ok();
        let operation = match typed {
            Ok(operation) => {
                for (code, reading) in source.assumed.take() {
                    note(notes, code, name, &reading);
                }
                operation
            }
            Err(Fallback { operation, refusal }) => {
                // A refusal of one parameter already reports it.
                let causes = [
                    legacy.map(|legacy| legacy.cause.clone()),
                    refusal.as_ref().map(|refusal| refusal.0.cause.clone()),
                ];
                match refusal.map(|refusal| *refusal) {
                    Some((refusal, _)) if matches!(source.read, Read::Thin(_)) => {
                        thin_refused.push((source.id.clone(), refusal.reason));
                    }
                    Some((refusal, code))
                        if !legacy.is_some_and(|legacy| legacy.covers(&refusal.cause)) =>
                    {
                        note(
                            notes,
                            code,
                            name,
                            &format!(
                                "{}; the design states the stored parameters that have a value",
                                refusal.reason
                            ),
                        );
                    }
                    _ => {}
                }
                let rows = super::rows(source.record, "parameters").unwrap_or_default();
                let mut unstated = options::unstated(rows);
                unstated.retain(|key| {
                    !causes.iter().any(
                        |cause| matches!(cause, Some(Cause::Parameter(refused)) if refused == key),
                    )
                });
                if !unstated.is_empty() && !matches!(source.read, Read::Variable) {
                    unstated_values(notes, name, &unstated.join(", "));
                }
                operation
            }
        };
        if !features::is_custom(source.record)
            && (projected || matches!(source.read, Read::Variable))
        {
            source.usage.report(name, notes);
        }
        if let FeatureOperation::Sketch(sketch) = &operation {
            preceding.insert(sketch.as_str().to_owned());
        }
        if projected && source.suppressed != Some(true) {
            seeds.insert(source.id.clone());
        }
        let typed_operation = !matches!(
            operation,
            FeatureOperation::Native { .. } | FeatureOperation::Unresolved { .. }
        );
        let unstated =
            sketched.unread.contains(&feature) || typed_operation && source.usage.unread();
        let mut operation = operation;
        if let Some(settings) = operation.source_settings_mut() {
            write_dependency_identities(settings, &source.dependency_identities);
        }
        designed.push(Feature {
            unstated: unstated.then_some(Unstated::Members),
            name: Some(source.name.clone()),
            suppressed: source.suppressed.map(Dimension::Literal),
            ..Feature::new(
                feature,
                cadmpeg_ir::design::feature::FeatureDefinition::new(operation),
            )
        });
    }
    for (source, feature) in sources.features.iter().zip(&designed) {
        if let FeatureOperation::Sketch(sketch_id) = &feature.definition.operation {
            if let Some(sketch) = ir.design.sketches.iter_mut().find(|s| s.id == *sketch_id) {
                write_dependency_identities(
                    &mut sketch.source_settings,
                    &source.dependency_identities,
                );
            }
        }
    }
    ir.design.features.extend(designed);
    ctx.charge_entities(
        cadmpeg_core::decode::u64_from_index(parameters.len()),
        "Onshape design parameters",
    )?;
    ir.design.parameters.extend(parameters);
    notes.extend(
        cadmpeg_ir::design::ops::sheet_metal::refuse_k_factors_outside_sheet(
            &mut ir.design.sheet_metal_rules,
            &ir.design.parameters,
        )
        .into_iter()
        .map(|refused| OnshapeLossCode::SheetMetalControlsAssumed.note(refused)),
    );
    for parameter in texts {
        note(
            notes,
            OnshapeLossCode::ParameterExpressionText,
            parameter.as_str(),
            "the parameter's expression stays Onshape source text",
        );
    }
    for source in sources.features.iter().filter(|source| {
        super::derived::is_derived(source.record) && !features::is_custom(source.record)
    }) {
        let identity = match &source.derived {
            Some(captured) => Ok((
                captured.document_id.as_str(),
                captured.version_id.as_str(),
                captured.element_id.as_str(),
            )),
            None => super::derived::reference(source.record),
        };
        let Ok((document, version, element)) = identity else {
            continue;
        };
        let id = external_definition_id(document, version, element).map_err(malformed)?;
        let retained = sources.features.iter().any(|candidate| {
            candidate
                .derived
                .as_ref()
                .is_some_and(|captured| captured.definition == id)
        });
        if !retained {
            register_external_definition(
                ctx,
                ir,
                id,
                document,
                version,
                element,
                "Onshape linked definition",
            )?;
        }
    }
    for ext in &sources.external_variable_studios {
        register_external_definition(
            ctx,
            ir,
            ext.definition.clone(),
            &ext.document_id,
            &ext.version_id,
            &ext.element_id,
            "Onshape linked variable studio",
        )?;
    }
    let current = install_scope(ir, bar, &definition).map_err(malformed)?;
    ir.separate_unproduced_bodies();
    inputs.evaluations(ctx, ir, &definition)?;
    assign_feature_components(ir, sources, &definition);
    name_bodies(ir, sources, current);
    Ok(thin_refused)
}

/// Names each feature's owning definition where the Part Studio scope spans
/// several definitions (§5.1).
fn assign_feature_components(
    ir: &mut CadIr,
    sources: &Sources<'_>,
    root_definition: &cadmpeg_ir::ids::ProductDefinitionId,
) {
    let spanned: BTreeSet<String> = ir
        .spanned_definitions(root_definition)
        .into_iter()
        .map(str::to_owned)
        .collect();
    if spanned.len() < 2 {
        return;
    }
    let listed: std::collections::HashMap<_, _> = cadmpeg_ir::products::first_listing(
        (ir.model.product_definitions.iter())
            .filter(|definition| spanned.contains(definition.id.as_str())),
        |definition| &definition.bodies,
    );
    let body_owners: BTreeMap<BodyId, cadmpeg_ir::ids::ProductDefinitionId> = listed
        .into_iter()
        .map(|(body, definition)| (body.clone(), definition.id.clone()))
        .collect();
    for (source, feature) in sources.features.iter().zip(&mut ir.design.features) {
        let mut owners = source
            .outputs
            .iter()
            .filter_map(|body| body_owners.get(body))
            .cloned();
        let component = if let Some(first) = owners.next() {
            if owners.all(|other| other == first) {
                first
            } else {
                root_definition.clone()
            }
        } else {
            root_definition.clone()
        };
        feature.component = Some(component);
    }
}

fn register_external_definition(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    id: cadmpeg_ir::ids::ProductDefinitionId,
    document: &str,
    version: &str,
    element: &str,
    label: &'static str,
) -> Result<(), CodecError> {
    if ir
        .model
        .product_definitions
        .iter()
        .any(|definition| definition.id == id)
    {
        return Ok(());
    }
    ctx.charge_entities(1, label)?;
    ir.model.product_definitions.push(ProductDefinition::new(
        id,
        Storage::External(ExternalDocument {
            document_id: NonBlankString::new(document),
            version: NonBlankString::new(version),
            object: NonBlankString::new(element),
            ..ExternalDocument::default()
        }),
    ));
    Ok(())
}

pub(super) fn external_definition_id(
    document: &str,
    version: &str,
    element: &str,
) -> super::Mapping<cadmpeg_ir::ids::ProductDefinitionId> {
    cadmpeg_ir::ids::ProductDefinitionId::mint(id(
        "definition",
        &format!("{document}/{version}/{element}"),
    ))
    .map_err(|_| "the pinned Part Studio identity is invalid".into())
}

fn write_dependency_identities(settings: &mut NativeOptions, identities: &DependencyIdentities) {
    if identities.is_empty() {
        return;
    }
    let text_list = |items: &[String]| -> NativeOption {
        NativeOption::List(
            items
                .iter()
                .filter_map(|item| NonBlankString::new(item.clone()))
                .map(|text| NativeOption::Text(Dimension::Literal(text)))
                .collect(),
        )
    };
    if !identities.feature_ids.is_empty() {
        settings.insert(
            cadmpeg_ir::codec_name!("onshape:dependency_feature_ids"),
            text_list(&identities.feature_ids),
        );
    }
    if !identities.operation_ids.is_empty() {
        settings.insert(
            cadmpeg_ir::codec_name!("onshape:dependency_operation_ids"),
            text_list(&identities.operation_ids),
        );
    }
}

/// Name each body that one typed feature of the first `current` timeline
/// members makes by that feature (§5.7).
fn name_bodies(ir: &mut CadIr, sources: &Sources<'_>, current: usize) {
    let produced = sources
        .features
        .iter()
        .zip(&ir.design.features)
        .take(current)
        .filter(|(_, feature)| {
            matches!(
                feature.definition.operation,
                FeatureOperation::Extrude(_)
                    | FeatureOperation::Revolve(_)
                    | FeatureOperation::Sweep(_)
            )
        });
    let claims = produced.flat_map(|(source, feature)| {
        let outputs = source.outputs.iter();
        outputs.map(|body| (body.clone(), feature.id.clone()))
    });
    ir.design.names.name_produced_bodies(claims);
}

fn install_scope(
    ir: &mut CadIr,
    bar: &RollbackBar,
    definition: &cadmpeg_ir::ids::ProductDefinitionId,
) -> Result<usize, String> {
    let timeline = ContainerId::mint(id("container", "Part Studio")).map_err(|e| e.to_string())?;
    let members: Vec<_> = ir
        .design
        .features
        .iter()
        .map(|feature| Member::Feature(feature.id.clone()))
        .collect();
    let barred = bar.0.iter().find_map(|native| {
        let member = id("feature", native);
        ir.design
            .features
            .iter()
            .position(|feature| feature.id.as_str() == member)
    });
    let built = barred.unwrap_or(members.len());
    let (rollback, at) = Rollback::built_through(&timeline, &members, Some(built));
    let current = CurrentState {
        bodies: ir
            .geometry
            .bodies
            .iter()
            .map(|body| body.id.clone())
            .collect(),
        ..CurrentState::new(at, EvaluationStatus::Current)
    };
    ir.design.containers.push(Container::Ordered {
        id: timeline.clone(),
        name: None,
        kind: OrderedKind::Timeline,
        members,
        folders: Vec::new(),
        rollback,
        placement: None,
    });
    ir.design.scopes.push(DesignScope {
        roots: vec![timeline],
        current: vec![current],
        ..DesignScope::new(definition.clone())
    });
    Ok(built)
}
