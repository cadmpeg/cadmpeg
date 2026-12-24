// SPDX-License-Identifier: Apache-2.0
//! The v11 design layer of a Part Studio, read from its stored feature definitions.
//!
//! Every Part Studio whose history the reader admits is one scope (§5.1) at
//! its root definition, with one ordered `Timeline` container (§5.2) whose
//! members are the features in `features.json` order. Each model feature has
//! a design feature under its own id (§5.10). A feature takes its typed
//! operation (§6) from its stored controls and selections. A loss names
//! each active input whose design field could not be stated.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::options::{BodyForm, NativeOption, NativeOptions};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::products::{ExternalDocument, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::CadIr;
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

/// What the reader reads of a feature record.
#[derive(Debug)]
pub(super) enum Read {
    Refused,
    Frozen(Value),
    Thin(Box<Thin>),
    Plane(OffsetPlane),
    Variable,
    Stated,
}

/// The loss of a feature whose history form is refused.
#[derive(Debug)]
pub(super) struct Legacy {
    pub(super) note: LossNote,
    pub(super) reason: String,
    pub(super) cause: Cause,
}

impl Legacy {
    /// Whether the loss names the cause `cause`.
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

/// One feature record, with its quantities evaluated in the preceding
/// variable environment.
#[derive(Debug)]
pub(super) struct Source<'a> {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) record: &'a Value,
    ordinal: usize,
    /// The suppression the record states.
    pub(super) suppressed: Option<bool>,
    /// The final bodies the record of the feature makes.
    pub(super) outputs: Vec<BodyId>,
    pub(super) read: Read,
    pub(super) usage: ParameterUsage<'a>,
    quantities: BTreeMap<&'static str, f64>,
    pub(super) legacy: Option<Legacy>,
    pub(super) parameters: Vec<Parameter>,
    pub(super) dependencies: BTreeMap<String, BTreeMap<String, String>>,
    pub(super) dependency_identities: DependencyIdentities,
    pub(super) derived: Option<super::derived::Captured>,
}

/// The feature records of a Part Studio, in history order.
#[derive(Debug, Default)]
pub(super) struct Sources<'a> {
    pub(super) features: Vec<Source<'a>>,
    /// The variable assignments without an id, by their position.
    pub(super) unidentified: Vec<(usize, &'a Value)>,
    /// Variable names that became ambiguous at a given timeline slot.
    pub(super) ambiguous_variables: BTreeMap<String, Option<usize>>,
    /// The row of each variable the captured local variable table names once.
    pub(super) variable_rows: BTreeMap<String, usize>,
    /// External Variable Studios registered for `RefTarget::External`.
    pub(super) external_variable_studios: Vec<super::variables::ExternalVariableStudio>,
}

impl<'a> Source<'a> {
    fn producer(&self, key: &str, selected: &str) -> Option<FeatureId> {
        let owners = self.dependencies.get(key)?;
        let value = owners.get(selected).or_else(|| {
            let mut values = owners.values();
            let first = values.next()?;
            values.all(|other| other == first).then_some(first)
        })?;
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
            legacy: None,
            parameters: Vec::new(),
            dependencies: BTreeMap::new(),
            dependency_identities: DependencyIdentities::default(),
            derived: None,
        };
        for &(key, _, dimension) in quantity_roles(record) {
            let Ok(row) = features::parameter(record, source.hole_key(key)) else {
                continue;
            };
            if !source.quantity_active(key) {
                continue;
            }
            let value = row
                .get("expression")
                .and_then(Value::as_str)
                .and_then(|text| expression::evaluate(text, dimension, history).ok())
                .map(|evaluated| evaluated.value)
                .or_else(|| expression::stored(row, dimension));
            if let Some(value) = value {
                source.quantities.insert(key, value);
            }
        }
        source
    }

    fn kind(&self) -> Option<&str> {
        self.record.get("featureType").and_then(Value::as_str)
    }

    pub(super) fn independently_projected(record: &Value) -> bool {
        !features::is_custom(record)
            && matches!(
                record.get("featureType").and_then(Value::as_str),
                Some(
                    "extrude"
                        | "revolve"
                        | "sweep"
                        | "loft"
                        | "fillet"
                        | "chamfer"
                        | "shell"
                        | "hole"
                        | "booleanBodies"
                        | "moveFace"
                        | "split"
                        | "splitPart"
                        | "deleteFace"
                        | "linearPattern"
                        | "circularPattern"
                        | "deleteBodies"
                        | "transform"
                        | "mirror"
                        | "thicken"
                        | "draft"
                        | "rib"
                        | "enclose"
                        | "offsetSurface"
                        | "extendSurface"
                        | "fill"
                        | "boundarySurface"
                        | "ruledSurface"
                )
            )
    }

    /// Whether `operation` states the control that its history form refuses.
    fn states(&self, operation: &FeatureOperation, control: Control) -> bool {
        use cadmpeg_ir::design::ops::shared::{Limit, Span};
        match (control, operation) {
            (Control::PeerCombine, FeatureOperation::Combine(combine)) => combine.target.is_none(),
            (Control::HollowShell | Control::OutwardShell, FeatureOperation::Shell(_))
            | (Control::SweepBoolean, FeatureOperation::Sweep(_)) => true,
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
            (Control::SweepProfile, FeatureOperation::Sweep(sweep)) => {
                sweep.controls.orientation.is_some()
            }
            (Control::SweepScale, FeatureOperation::Sweep(sweep)) => {
                sweep.controls.scaling.is_some()
            }
            _ => false,
        }
    }

    /// The stored parameters that no design field states.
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

    /// The stored parameters.
    fn stored(&self) -> NativeOptions {
        options::stored(super::rows(self.record, "parameters").unwrap_or_default())
    }

    fn hole_key(&self, key: &'static str) -> &'static str {
        if self.kind() != Some("hole")
            || !(features::enabled(self.record, "isV2") == Ok(true)
                || features::value(self.record, "holeVersion") == Some("V3"))
        {
            return key;
        }
        let versioned = match key {
            "style" => "styleV2",
            "endStyle" => "endStyleV2",
            "holeDiameter" => "holeDiameterV2",
            "tapDrillDiameter" => "tapDrillDiameterV2",
            "majorDiameter" => "majorDiameterV2",
            "cBoreDiameter" => "cBoreDiameterV2",
            "cBoreDepth" => "cBoreDepthV2",
            "cSinkDiameter" => "cSinkDiameterV2",
            "cSinkAngle" => "cSinkAngleV2",
            "holeDepth" => "holeDepthV2",
            "tipAngle" => "tipAngleV2",
            "depthToTip" => "depthToTipV2",
            "tappedDepth" => "tappedDepthV2",
            "isTappedThrough" => "isTappedThroughV2",
            _ => return key,
        };
        if features::parameter(self.record, versioned).is_ok() {
            versioned
        } else {
            key
        }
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

type QuantityRole = (&'static str, &'static str, expression::Dimension);

fn quantity_roles(record: &Value) -> &'static [QuantityRole] {
    use expression::Dimension::{Angle, Count, Length, Scalar};
    match record.get("featureType").and_then(Value::as_str) {
        Some("helix") => &[
            ("revolutions", "Turns", Count),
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
        _ => &[],
    }
}

impl Source<'_> {
    fn quantity_active(&self, key: &str) -> bool {
        let tag = |key| self.peek_tag(key);
        let flag = |key| self.peek_flag(key) == Ok(true);
        match (self.kind(), key) {
            (Some("moveFace"), "offsetDistance") => {
                tag("moveFaceType").unwrap_or("OFFSET") == "OFFSET"
            }
            (Some("moveFace"), "translationDistance") => tag("moveFaceType") == Some("TRANSLATE"),
            (Some("moveFace"), "angle") => tag("moveFaceType") == Some("ROTATE"),
            (Some("extrude"), "depth") => matches!(tag("endBound"), Some("BLIND" | "SYMMETRIC")),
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
                !flag("fullRevolve") && tag("revolveType") != Some("FULL")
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
            (Some("hole"), "cBoreDiameter" | "cBoreDepth") => tag("style") == Some("C_BORE"),
            (Some("hole"), "cSinkDiameter" | "cSinkAngle") => tag("style") == Some("C_SINK"),
            (Some("hole"), "holeDepth") => tag("endStyle") == Some("BLIND"),
            (Some("hole"), "tipAngle") => {
                tag("endStyle") == Some("BLIND")
                    && features::tip_angle_preset(self.record).is_none()
            }
            (Some("hole"), "majorDiameter" | "tapDrillDiameter") => {
                features::tapped_standard(self.record)
                    || features::parameter(self.record, "isoHoleTableEx")
                        .is_ok_and(|row| row["value"]["type"] == "Tapped")
            }
            (Some("hole"), "holeDiameter") => {
                !(features::tapped_standard(self.record)
                    || features::parameter(self.record, "isoHoleTableEx")
                        .is_ok_and(|row| row["value"]["type"] == "Tapped"))
                    || features::parameter(self.record, self.hole_key("tapDrillDiameter")).is_err()
            }
            (Some("hole"), "tappedDepth") => {
                (features::tapped_standard(self.record)
                    || features::parameter(self.record, "isoHoleTableEx")
                        .is_ok_and(|row| row["value"]["type"] == "Tapped"))
                    && !(matches!(tag("endStyle"), Some("THROUGH" | "THROUGH_ALL"))
                        && flag("isTappedThrough"))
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
            _ => true,
        }
    }

    pub(super) fn prepare_quantities(&mut self, history: &History) -> Reading<()> {
        let native = super::text(self.record, "featureId")?;
        parameter::owner(native)?;
        for &(key, role, dimension) in quantity_roles(self.record) {
            if features::parameter(self.record, key).is_err() || !self.quantity_active(key) {
                continue;
            }
            let id = parameter::mint(&format!("{native}/{key}"))?;
            if history.parameters.iter().any(|known| known.id == id) {
                continue;
            }
            let role =
                if self.kind() == Some("extrude") && key == "depth" && self.symmetric_extrude()? {
                    "TotalDistance"
                } else {
                    role
                };
            if let Some(parameter) =
                features::formula(self.record, self.ordinal, key, role, dimension, history)?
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

/// Project the design layer of the Part Studio `ir` from its feature records
/// `sources` and their `history`, with `bar` its rollback bar. The
/// result names the thin extrudes whose design feature fell back to their
/// family, with the reason.
///
/// # Errors
///
/// A resource refusal, or a design record the IR refuses.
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
    ctx.charge_entities(
        cadmpeg_core::decode::u64_from_index(sources.features.len()) + 2,
        "Onshape design timeline",
    )?;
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
    let definition = owner(ctx, ir)?;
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
    let owned: BTreeMap<(&str, &str), &cadmpeg_ir::design::ids::ParameterId> = history
        .parameters
        .iter()
        .chain(
            sources
                .features
                .iter()
                .flat_map(|source| &source.parameters),
        )
        .filter_map(|parameter| {
            let Kind::Quantity(role) = parameter.kind else {
                return None;
            };
            Some(((parameter.owner.as_ref()?.as_str(), role), &parameter.id))
        })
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
            owned: &owned,
            curves: &ir.design.sketch_entities,
            arrangements: &arrangements,
            topology: inputs,
        };
        let typed = operation::project(source, &context);
        let legacy = source.legacy.as_ref();
        let restated = match (&typed, legacy) {
            (
                Ok((operation, _)),
                Some(Legacy {
                    cause: Cause::Control(control),
                    ..
                }),
            ) => source.states(operation, *control),
            (Ok((FeatureOperation::Revolve(revolve), _)), Some(legacy))
                if OnshapeLossCode::HistoryNotSupported.matches(&legacy.note) =>
            {
                matches!(revolve.output.body, Some(BodyForm::Sheet))
            }
            (Ok((FeatureOperation::Extrude(extrude), _)), Some(legacy))
                if OnshapeLossCode::HistoryNotSupported.matches(&legacy.note) =>
            {
                matches!(extrude.output.body, Some(BodyForm::Sheet))
            }
            (Ok((FeatureOperation::Loft(_), _)), Some(legacy)) if legacy.cause == Cause::Form => {
                true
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
            Ok((operation, assumed)) => {
                if let Some(reason) = operation::mirror_plane_unresolved(source, &operation) {
                    note(notes, OnshapeLossCode::MirrorPlaneUnresolved, name, &reason);
                }
                if let Some(assumed) = operation::face_extension_assumed(&operation) {
                    note(
                        notes,
                        OnshapeLossCode::ExtrudeFaceExtensionAssumed,
                        name,
                        assumed,
                    );
                }
                if let FeatureOperation::SheetMetal(sheet) = &operation {
                    for assumed in operation::sheet_metal::flange_placement_assumed(&sheet.kind) {
                        note(
                            notes,
                            OnshapeLossCode::SheetMetalFlangePlacementAssumed,
                            name,
                            assumed,
                        );
                    }
                }
                if matches!(operation, FeatureOperation::Split(_)) {
                    if let Some(assumed) = operation::split_side_assumed(source) {
                        note(notes, OnshapeLossCode::SplitSideAssumed, name, assumed);
                    }
                    let tools = operation::retained_split_tools(source, &context);
                    if !tools.is_empty() {
                        note(
                            notes,
                            OnshapeLossCode::SplitConsumedToolRetained,
                            name,
                            &format!(
                                "split retains sheet or wire body tools consumed by the source: {}",
                                tools.join(", ")
                            ),
                        );
                    }
                }
                if let Some((code, assumed)) = assumed {
                    note(notes, code, name, assumed);
                }
                operation
            }
            Err(Fallback { operation, refusal }) => {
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
                operation
            }
        };
        if let FeatureOperation::Sweep(sweep) = &operation {
            if sweep.controls.scaling.is_some() {
                note(
                    notes,
                    OnshapeLossCode::SweepScaleAssumed,
                    name,
                    "the sweep uses a linear ramp from unity to the stored end scale",
                );
            }
        }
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
        attach_dependency_identities(&mut operation, &source.dependency_identities);
        designed.push(Feature {
            unstated: unstated.then_some(Unstated::Members),
            id: feature,
            name: Some(source.name.clone()),
            suppressed: source.suppressed.map(Dimension::Literal),
            definition: cadmpeg_ir::design::feature::FeatureDefinition {
                operation,
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            native_ref: None,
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
        if retained
            || ir
                .model
                .product_definitions
                .iter()
                .any(|definition| definition.id == id)
        {
            continue;
        }
        ctx.charge_entities(1, "Onshape linked definition")?;
        ir.model.product_definitions.push(ProductDefinition::new(
            id,
            Storage::External(ExternalDocument {
                document_id: NonBlankString::new(document),
                version: NonBlankString::new(version),
                object: NonBlankString::new(element),
                ..ExternalDocument::default()
            }),
        ));
    }
    for ext in &sources.external_variable_studios {
        if ir
            .model
            .product_definitions
            .iter()
            .any(|definition| definition.id == ext.definition)
        {
            continue;
        }
        ctx.charge_entities(1, "Onshape linked variable studio")?;
        ir.model.product_definitions.push(ProductDefinition::new(
            ext.definition.clone(),
            Storage::External(ExternalDocument {
                document_id: NonBlankString::new(ext.document_id.clone()),
                version: NonBlankString::new(ext.version_id.clone()),
                object: NonBlankString::new(ext.element_id.clone()),
                ..ExternalDocument::default()
            }),
        ));
    }
    let current = install_scope(ir, bar, &definition).map_err(malformed)?;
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
    let mut body_owners: BTreeMap<BodyId, cadmpeg_ir::ids::ProductDefinitionId> = BTreeMap::new();
    for definition in &ir.model.product_definitions {
        if spanned.contains(definition.id.as_str()) {
            for body in &definition.bodies {
                body_owners.insert(body.clone(), definition.id.clone());
            }
        }
    }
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

fn attach_dependency_identities(
    operation: &mut FeatureOperation,
    identities: &DependencyIdentities,
) {
    if identities.is_empty() {
        return;
    }
    let settings = match operation {
        FeatureOperation::Datum(op) => &mut op.source_settings,
        FeatureOperation::Extrude(op) => &mut op.source_settings,
        FeatureOperation::Revolve(op) => &mut op.source_settings,
        FeatureOperation::Sweep(op) => &mut op.source_settings,
        FeatureOperation::HelicalSweep(op) => &mut op.source_settings,
        FeatureOperation::Loft(op) => &mut op.source_settings,
        FeatureOperation::Fillet(op) => &mut op.source_settings,
        FeatureOperation::Chamfer(op) => &mut op.source_settings,
        FeatureOperation::Shell(op) => &mut op.source_settings,
        FeatureOperation::Draft(op) => &mut op.source_settings,
        FeatureOperation::Thicken(op) => &mut op.source_settings,
        FeatureOperation::Offset(op) => &mut op.source_settings,
        FeatureOperation::Hole(op) => &mut op.source_settings,
        FeatureOperation::Pattern(op) => &mut op.source_settings,
        FeatureOperation::Combine(op) => &mut op.source_settings,
        FeatureOperation::Split(op) => &mut op.source_settings,
        FeatureOperation::DeleteBodies(op) => &mut op.source_settings,
        FeatureOperation::TransformBodies(op) => &mut op.source_settings,
        FeatureOperation::MoveFaces(op) => &mut op.source_settings,
        FeatureOperation::DeleteFaces(op) => &mut op.source_settings,
        FeatureOperation::Extend(op) => &mut op.source_settings,
        FeatureOperation::SheetMetal(op) => &mut op.source_settings,
        FeatureOperation::Stored {
            source_settings, ..
        }
        | FeatureOperation::Unresolved {
            source_settings, ..
        }
        | FeatureOperation::Native {
            source_settings, ..
        } => source_settings,
        _ => return,
    };
    write_dependency_identities(settings, identities);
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
    let mut producers = BTreeMap::new();
    for (source, feature) in sources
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
        })
    {
        for body in &source.outputs {
            producers
                .entry(body.clone())
                .and_modify(|producer: &mut Option<_>| *producer = None)
                .or_insert_with(|| Some(feature.id.clone()));
        }
    }
    let mut entries = ir.design.names.entries().clone();
    for (body, producer) in producers {
        let Some(feature) = producer else { continue };
        entries.insert(
            cadmpeg_ir::design::refs::EntityRef::Body(body),
            cadmpeg_ir::design::names::NameEntry {
                name: Some(cadmpeg_ir::design::names::TopoName::Generated {
                    kind: cadmpeg_ir::design::names::NameKind::Body,
                    feature,
                    role: Some(cadmpeg_ir::design::names::GenerationRole::Body),
                    generator: None,
                    index: None,
                }),
                native: None,
            },
        );
    }
    ir.design.names = entries.into();
}

/// State the Part Studio's timeline and scope over its design features, and
/// give the number of members before the rollback bar.
fn install_scope(
    ir: &mut CadIr,
    bar: &RollbackBar,
    definition: &cadmpeg_ir::ids::ProductDefinitionId,
) -> Result<usize, String> {
    let container = id("container", "Part Studio");
    let bodies: Vec<_> = ir.geometry.bodies.iter().map(|body| &body.id).collect();
    let members: Vec<_> = ir
        .design
        .features
        .iter()
        .map(|feature| json!({"kind":"feature","value":feature.id}))
        .collect();
    let count = members.len();
    // The bar stands before the first kept member at or after the stored
    // rollback feature. The current state is the state before the bar.
    let barred = bar.0.iter().find_map(|native| {
        let member = id("feature", native);
        ir.design
            .features
            .iter()
            .position(|feature| feature.id.as_str() == member)
    });
    let (rollback, at) = match barred {
        Some(0) => (
            json!({"kind":"before","value":members[0]}),
            json!({"kind":"start","value":container}),
        ),
        Some(index) => (
            json!({"kind":"before","value":members[index]}),
            json!({"kind":"after","value":members[index - 1]}),
        ),
        None => (
            json!({"kind":"end"}),
            json!({"kind":"after","value":members[members.len() - 1]}),
        ),
    };
    push(
        &mut ir.design.containers,
        json!({"kind":"ordered","value":{"id":container,"kind":"timeline","members":members,"folders":[],"rollback":rollback}}),
    )?;
    push(
        &mut ir.design.scopes,
        json!({"definition":definition,"roots":[container],"active_arrangements":[],"occurrences":{},"unproduced":[],
        "current":[{"at":at,"bodies":bodies,"poses":[],"status":"current"}]}),
    )?;
    Ok(barred.unwrap_or(count))
}

/// Adds the record that `row` states.
fn push<T: serde::de::DeserializeOwned>(arena: &mut Vec<T>, row: Value) -> Result<(), String> {
    arena.push(
        json::from_value(row)
            .map_err(|e| format!("the resolved construction is not supported yet ({e})"))?,
    );
    Ok(())
}

/// The Part Studio's root definition, stated where the STEP export states
/// none.
fn owner(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
) -> Result<cadmpeg_ir::ids::ProductDefinitionId, CodecError> {
    let placed: BTreeSet<_> = ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| occurrence.prototype.clone())
        .collect();
    if let Some(root) = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root() && !placed.contains(&definition.id))
    {
        return Ok(root.id.clone());
    }
    let stated = cadmpeg_ir::ids::ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("onshape", "model", "product-definition"),
        cadmpeg_ir::identity_key!("part-studio"),
    );
    ir.state_root_definition(
        ctx,
        stated.clone(),
        cadmpeg_ir::products::ExternalDocument::default(),
    )?;
    Ok(stated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
    use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
    use cadmpeg_ir::design::feature::{
        Feature, FeatureDefinition, FeatureOperation, OperationFamily,
    };
    use cadmpeg_ir::design::ids::{ContainerId, FeatureId};
    use cadmpeg_ir::design::refs::{Member, Position};
    use cadmpeg_ir::design::scope::DesignScope;
    use cadmpeg_ir::ids::ProductDefinitionId;
    use cadmpeg_ir::products::{
        ExternalDocument, ProductDefinition, ProductDefinitionKind, Storage,
    };
    use cadmpeg_ir::report::Severity;

    fn feature_source(native: &str, outputs: Vec<BodyId>) -> Source<'static> {
        let record = Box::leak(Box::new(cadmpeg_core::json!({
            "featureId": native,
            "featureType": "extrude",
            "parameters": []
        })));
        let mut source = Source::read(
            id("feature", native),
            native,
            record,
            0,
            ParameterUsage::new(record),
            &History::default(),
        );
        source.outputs = outputs;
        source
    }

    fn unresolved_feature(native: &str) -> Feature {
        Feature {
            id: FeatureId::mint(id("feature", native)).unwrap(),
            name: Some(native.to_owned()),
            suppressed: None,
            definition: FeatureDefinition {
                operation: FeatureOperation::Unresolved {
                    family: OperationFamily::Extrude,
                    native_options: cadmpeg_ir::design::options::NativeOptions::new(),
                    source_settings: cadmpeg_ir::design::options::NativeOptions::new(),
                },
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            unstated: None,
            native_ref: None,
        }
    }

    #[test]
    fn feature_component_assigns_owning_definitions_only_when_scope_spans_several() {
        let mut single_ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let root_id: ProductDefinitionId = id("definition", "root").try_into().unwrap();
        let body_a = single_ir.geometry.bodies[0].id.clone();
        single_ir.model.product_definitions = vec![ProductDefinition {
            bodies: vec![body_a.clone()],
            ..ProductDefinition::root(root_id.clone(), ExternalDocument::default())
        }];
        let single_sources = Sources {
            features: vec![feature_source("single", vec![body_a.clone()])],
            ..Sources::default()
        };
        single_ir.design.features = vec![unresolved_feature("single")];
        let container_id: ContainerId = id("container", "timeline").try_into().unwrap();
        single_ir.design.containers.push(Container::Ordered {
            id: container_id.clone(),
            name: None,
            kind: OrderedKind::Timeline,
            members: vec![Member::Feature(single_ir.design.features[0].id.clone())],
            folders: Vec::new(),
            rollback: Some(Rollback::End),
            placement: None,
        });
        single_ir.design.scopes.push(DesignScope {
            definition: root_id.clone(),
            roots: vec![container_id.clone()],
            active_configuration: None,
            active_arrangements: BTreeSet::new(),
            occurrences: BTreeMap::new(),
            current: vec![CurrentState {
                at: Position::After(Member::Feature(single_ir.design.features[0].id.clone())),
                bodies: vec![body_a.clone()],
                poses: BTreeMap::new(),
                status: EvaluationStatus::Current,
                native_ref: None,
            }],
            unproduced: BTreeSet::new(),
            unstated: None,
        });

        assign_feature_components(&mut single_ir, &single_sources, &root_id);
        assert_eq!(single_ir.design.features[0].component, None);
        single_ir.finalize();
        let single_report = cadmpeg_ir::validate::validate_neutral(&single_ir).unwrap();
        assert!(
            !single_report
                .findings
                .iter()
                .any(|f| f.severity == Severity::Error),
            "{:#?}",
            single_report.findings
        );

        let mut multi_ir = single_ir.clone();
        let mut second_body = multi_ir.geometry.bodies[0].clone();
        second_body.id = id("body", "second").try_into().unwrap();
        let body_b = second_body.id.clone();
        multi_ir.geometry.bodies.push(second_body);
        let part_a: ProductDefinitionId = id("definition", "part-a").try_into().unwrap();
        let part_b: ProductDefinitionId = id("definition", "part-b").try_into().unwrap();
        multi_ir.model.product_definitions = vec![
            ProductDefinition::root(root_id.clone(), ExternalDocument::default()),
            ProductDefinition {
                kind: Some(ProductDefinitionKind::Part),
                bodies: vec![body_a.clone()],
                ..ProductDefinition::new(part_a.clone(), Storage::Embedded)
            },
            ProductDefinition {
                kind: Some(ProductDefinitionKind::Part),
                bodies: vec![body_b.clone()],
                ..ProductDefinition::new(part_b.clone(), Storage::Embedded)
            },
        ];
        multi_ir.design.features = vec![
            unresolved_feature("sketch"),
            unresolved_feature("extrude-a"),
            unresolved_feature("extrude-b"),
        ];
        multi_ir.design.containers[0] = Container::Ordered {
            id: container_id,
            name: None,
            kind: OrderedKind::Timeline,
            members: multi_ir
                .design
                .features
                .iter()
                .map(|f| Member::Feature(f.id.clone()))
                .collect(),
            folders: Vec::new(),
            rollback: Some(Rollback::End),
            placement: None,
        };
        multi_ir.design.scopes[0].current[0] = CurrentState {
            at: Position::After(Member::Feature(multi_ir.design.features[2].id.clone())),
            bodies: vec![body_a.clone(), body_b.clone()],
            poses: BTreeMap::new(),
            status: EvaluationStatus::Current,
            native_ref: None,
        };
        let multi_sources = Sources {
            features: vec![
                feature_source("sketch", Vec::new()),
                feature_source("extrude-a", vec![body_a]),
                feature_source("extrude-b", vec![body_b]),
            ],
            ..Sources::default()
        };

        assign_feature_components(&mut multi_ir, &multi_sources, &root_id);
        assert_eq!(multi_ir.design.features[0].component, Some(root_id));
        assert_eq!(multi_ir.design.features[1].component, Some(part_a));
        assert_eq!(multi_ir.design.features[2].component, Some(part_b));
        multi_ir.finalize();
        let multi_report = cadmpeg_ir::validate::validate_neutral(&multi_ir).unwrap();
        assert!(
            !multi_report
                .findings
                .iter()
                .any(|f| f.severity == Severity::Error),
            "{:#?}",
            multi_report.findings
        );
    }
}
