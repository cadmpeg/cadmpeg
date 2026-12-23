// SPDX-License-Identifier: Apache-2.0
//! Values of operations that remain native in the design layer.

use std::collections::{BTreeMap, HashSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sheet_metal::{BendAllowance, SheetMetalKind, SheetMetalRule};
use cadmpeg_ir::design::options::{BlankText, BodyForm, NativeOption, Thickness, ThinWall};
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Angle;

use super::ops::source::SourceForm;
use super::parameters::Entries;
use super::typed::{listed, named};
use crate::classification::{classify, FeatureClass};
use crate::loss::SldprtLossCode;
use crate::records::FeatureHistory;

/// Property that marks a net blend whose reference cells were read.
const NET_BLEND_FIRST_CELL: &str = "NetBlendReferenceCell1";

/// What the typed design already states, so that it is not repeated as native values.
pub(super) struct Stated<'a> {
    /// Sketch block instances, by native record id.
    pub(super) instances: HashSet<&'a str>,
    /// Of those, the ones whose insertion, angle and scale are all stated.
    pub(super) complete_instances: HashSet<&'a str>,
    /// Sheet-metal rules, whose thickness, bend radius and K-factor are typed.
    pub(super) rules: &'a [SheetMetalRule],
}

/// The parameters a sheet-metal rule states as its thickness, bend radius or
/// K-factor. Those have a typed place, so they are not native options too.
fn rule_parameters(rules: &[SheetMetalRule]) -> HashSet<&ParameterId> {
    fn stated<T>(dimension: &Dimension<T>) -> Option<&ParameterId> {
        match dimension {
            Dimension::Parameter(id) => Some(id),
            _ => None,
        }
    }
    rules
        .iter()
        .flat_map(|rule| {
            let factor = match &rule.allowance {
                Some(BendAllowance::KFactor(factor)) => stated(factor),
                _ => None,
            };
            [
                rule.thickness.as_ref().and_then(stated),
                rule.bend.radius.as_ref().and_then(stated),
                factor,
            ]
        })
        .flatten()
        .collect()
}

pub(super) fn project(
    features: &mut [Feature],
    parameters: &[DesignParameter],
    histories: &[FeatureHistory],
    parameter_histories: &[FeatureHistory],
    entries: &Entries<'_>,
    typed: &Stated<'_>,
    losses: &mut Vec<LossNote>,
) {
    let ruled = rule_parameters(typed.rules);
    for history in histories {
        let roles = crate::history::classify::HistoryRoles::new(&history.features);
        for record in &history.features {
            if roles.scene_role_is_assumed(record) {
                losses.push(SldprtLossCode::FeatureSceneRoleAssumed.note(format!(
                    "record {}: history type {:?} is read as a non-geometric light; its native record is retained.",
                    record.id, record.kind
                )));
            }
        }
    }
    let mut records = BTreeMap::new();
    for record in histories.iter().flat_map(|history| &history.features) {
        records
            .entry(record.id.as_str())
            .and_modify(|entry| *entry = None)
            .or_insert(Some(record));
    }
    let parameters = parameters
        .iter()
        .map(|parameter| (&parameter.id, parameter))
        .collect::<BTreeMap<_, _>>();
    let mut parameter_records = BTreeMap::new();
    for record in parameter_histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|record| crate::history::classify::is_thin_revolve(record))
    {
        parameter_records
            .entry(record.id.as_str())
            .and_modify(|entry| *entry = None)
            .or_insert(Some(record));
    }
    let mut retained = Vec::new();
    for feature in features {
        let stated = matches!(
            feature.definition.operation,
            FeatureOperation::Stored { .. } | FeatureOperation::SheetMetal(_)
        );
        let lofted = matches!(feature.definition.operation, FeatureOperation::Loft(_));
        let swept = matches!(feature.definition.operation, FeatureOperation::Revolve(_));
        let mut walled = false;
        let span_parameters = match &feature.definition.operation {
            FeatureOperation::Revolve(revolve) => {
                let mut stated = span_parameters(revolve.span.as_ref());
                if let Some(BodyForm::Thin(wall)) = &revolve.output.body {
                    walled = true;
                    stated.extend(wall_parameter(wall));
                }
                stated
            }
            _ => Vec::new(),
        };
        let open_form = matches!(
            feature.definition.operation,
            FeatureOperation::ImplicitSweep(_)
                | FeatureOperation::BoundaryFill(_)
                | FeatureOperation::MoveFaces(_)
                | FeatureOperation::Curve(_)
                | FeatureOperation::Mesh(_)
        );
        let native_options = match &mut feature.definition.operation {
            FeatureOperation::Native { native_options, .. }
            | FeatureOperation::Stored { native_options, .. } => native_options,
            FeatureOperation::SheetMetal(sheet)
                if matches!(
                    sheet.kind,
                    SheetMetalKind::ApplyRule { .. }
                        | SheetMetalKind::FlatPattern { .. }
                        | SheetMetalKind::Native(_)
                ) =>
            {
                &mut sheet.native_options
            }
            FeatureOperation::Loft(loft) => &mut loft.native_options,
            FeatureOperation::Revolve(revolve) => &mut revolve.native_options,
            FeatureOperation::ImplicitSweep(sweep) => &mut sweep.native_options,
            FeatureOperation::BoundaryFill(fill) => &mut fill.native_options,
            FeatureOperation::MoveFaces(moved) => &mut moved.native_options,
            FeatureOperation::Curve(curve) => &mut curve.native_options,
            FeatureOperation::Mesh(mesh) => &mut mesh.native_options,
            _ => continue,
        };
        let record = feature
            .native_ref
            .as_ref()
            .and_then(|id| records.get(id.as_str()));
        let Some(Some(record)) = record else {
            continue;
        };
        let thin_revolve = crate::history::classify::is_thin_revolve(record);
        if (swept && !thin_revolve) || (open_form && SourceForm::of(record).is_none()) {
            continue;
        }
        if lofted && record.input_class.as_deref() != Some("moNetBlend_c") {
            continue;
        }
        if record.input_class.as_deref() == Some("moNetBlend_c") {
            let kept = record
                .properties
                .keys()
                .any(|name| name.as_str() == NET_BLEND_FIRST_CELL);
            let cells = if kept {
                "net blend reference cells and controls remain native"
            } else {
                "net blend reference cells and controls were not found and are dropped"
            };
            losses.push(SldprtLossCode::FeatureNetBlendInputsUnresolved.note(format!(
                "feature {}: {cells}; contact, direction and synchronization inputs are unresolved; the decoder reads the boundary feature as a loft (sldprt-open-items.md EV-58).", feature.id
            )));
        } else if record.input_class.is_none()
            && record.xml_tag.eq_ignore_ascii_case("Feature")
            && record.parameters.is_empty()
            && record.properties.is_empty()
            && record.content.is_empty()
            && record.text.is_none()
            && classify(record).is_none()
        {
            losses.push(SldprtLossCode::FeatureClasslessRoleUnresolved.note(format!(
                "feature {}: native history type {:?} has no bound input class, decoded operands or resolved tree role.",
                feature.id, record.kind
            )));
        }
        if record.input_class.as_deref() == Some("moSplitBody_c") {
            losses.push(SldprtLossCode::SplitBodyOperandsUnread.note(format!(
                "feature {}: moSplitBody_c source bodies, tools and retained pieces are unread.",
                feature.id
            )));
        }
        if thin_revolve {
            let kept = if walled {
                "the wall type and D3 state the wall; a second wall length D4 stays a native \
                 value, and the end controls are unread"
            } else {
                "unitless D3 and D4 displays use millimetres and their length scalars use metres; \
                 the thin revolve keeps its wall lengths as native values because wall placement \
                 and end controls are unread"
            };
            losses.push(SldprtLossCode::FeatureThinRevolveRetained.note(format!(
                "feature {}: {kept} (sldprt-open-items.md EV-70).",
                feature.id
            )));
        }
        let values = parameter_records
            .get(record.id.as_str())
            .and_then(|record| *record)
            .unwrap_or(record);
        for name in values.parameters.keys() {
            let parameter = entries.owned(&feature.id, name.as_str());
            if parameter.is_some_and(|id| span_parameters.contains(id) || ruled.contains(id)) {
                // The span of the revolve or the sheet-metal rule states this value.
                continue;
            }
            let option = parameter
                .and_then(|id| parameters.get(id).copied())
                .and_then(binding);
            let key = CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), name.as_str());
            match (key, option) {
                (Some(key), Some(option)) => {
                    native_options.insert(key, option);
                }
                _ => losses.push(SldprtLossCode::DesignNativeValueOmitted.note(format!(
                    "feature {}: native parameter {} is not stated in the design operation.",
                    feature.id, name
                ))),
            }
        }
        let missing = match classify(record) {
            Some(FeatureClass::SketchBlockDefinition) => Some("the block definition operands"),
            Some(FeatureClass::SketchBlockInstance)
                if typed.complete_instances.contains(record.id.as_str()) =>
            {
                None
            }
            Some(FeatureClass::SketchBlockInstance)
                if typed.instances.contains(record.id.as_str()) =>
            {
                Some("the full instance placement")
            }
            Some(FeatureClass::SketchBlockInstance) => {
                Some("the block definition reference or instance placement")
            }
            _ => None,
        };
        if let Some(missing) = missing {
            losses.push(SldprtLossCode::DesignNativeValueOmitted.note(format!(
                "feature {}: the native design operation does not state {missing}.",
                feature.id,
            )));
        }
        for (name, value) in &record.properties {
            let option = match NonBlankString::new(value.clone()) {
                Some(value) => Some(NativeOption::Text(Dimension::Literal(value))),
                None => BlankText::new(value.clone()).map(NativeOption::Blank),
            };
            let Some((key, option)) =
                CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), name.as_str()).zip(option)
            else {
                losses.push(SldprtLossCode::DesignNativeValueOmitted.note(format!(
                    "feature {}: source property {} cannot be stated.",
                    feature.id, name
                )));
                continue;
            };
            if let std::collections::btree_map::Entry::Vacant(entry) = native_options.entry(key) {
                entry.insert(option);
            } else {
                losses.push(SldprtLossCode::DesignNativeValueOmitted.note(format!(
                    "feature {}: source property {} conflicts with a native parameter.",
                    feature.id, name
                )));
            }
        }
        let native_loss = match record.kind.as_str() {
            "Attribute" => Some(SldprtLossCode::FeatureAttributeNativeRetained),
            "Sketch Picture" => Some(SldprtLossCode::FeatureSketchPictureNativeRetained),
            "Annotations" => Some(SldprtLossCode::FeatureAnnotationsNativeRetained),
            "Weldment" => Some(SldprtLossCode::FeatureWeldmentNativeRetained),
            "Coincident" => Some(SldprtLossCode::FeatureCoincidentNativeRetained),
            "Surface-Imported" => Some(SldprtLossCode::FeatureImportedSurfaceNativeRetained),
            _ => None,
        };
        if let Some(code) = native_loss {
            losses.push(code.note(format!(
                "feature {}: {} retains its native values; the design operation is incomplete.",
                feature.id, record.kind
            )));
        }
        let base_body = record.input_class.as_deref() == Some(super::operation::BASE_BODY_CLASS)
            || record.kind.eq_ignore_ascii_case("Imported");
        let holds_values = !native_options.is_empty() || !record.content.is_empty();
        if !stated
            && !swept
            && !open_form
            && (base_body || (classify(record).is_none() && holds_values))
        {
            retained.push(named(&feature.id, feature.name.as_deref()));
        }
    }
    if !retained.is_empty() {
        losses.push(SldprtLossCode::FeatureNativeKindRetained.note(format!(
            "{} features keep their native kind, and the design states no operation, stored body \
             or text of them: {}",
            retained.len(),
            listed(retained.into_iter())
        )));
    }
}

/// The parameters that the limits of `span` bind.
/// The parameter that states the thickness of `wall`.
fn wall_parameter(wall: &ThinWall) -> Option<ParameterId> {
    let (Thickness::OneSide {
        value: Some(value), ..
    }
    | Thickness::Symmetric(value)) = &wall.thickness
    else {
        return None;
    };
    match value {
        Dimension::Parameter(parameter) => Some(parameter.clone()),
        _ => None,
    }
}

fn span_parameters(span: Option<&Span<Angle>>) -> Vec<ParameterId> {
    let Some(Span::Between { start, end }) = span else {
        return Vec::new();
    };
    [start, end]
        .into_iter()
        .filter_map(|limit| match limit.as_ref() {
            Limit::Amount(Dimension::Parameter(id) | Dimension::Negated(id)) => Some(id.clone()),
            _ => None,
        })
        .collect()
}

fn binding(parameter: &DesignParameter) -> Option<NativeOption> {
    let id = parameter.id.clone();
    Some(match parameter.kind.as_ref()? {
        ValueKind::Quantity(Quantity::LENGTH) => NativeOption::Length(Dimension::Parameter(id)),
        ValueKind::Quantity(Quantity::ANGLE) => NativeOption::Angle(Dimension::Parameter(id)),
        ValueKind::Quantity(Quantity::REAL) => NativeOption::Real(Dimension::Parameter(id)),
        ValueKind::Integer => NativeOption::Integer(Dimension::Parameter(id)),
        ValueKind::Boolean => NativeOption::Bool(Dimension::Parameter(id)),
        ValueKind::Text => NativeOption::Text(Dimension::Parameter(id)),
        ValueKind::Quantity(_) | ValueKind::Native(_) => return None,
    })
}
