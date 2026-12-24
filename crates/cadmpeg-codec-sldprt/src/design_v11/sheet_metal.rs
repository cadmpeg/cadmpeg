// SPDX-License-Identifier: Apache-2.0
//! Sheet-metal defaults held by the template feature.

use std::collections::HashMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::container::{Container, Folder, OrderedKind, Rollback};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::SheetMetalRuleId;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ops::sheet_metal::{
    BendAllowance, BendSpec, RadiusSide, SheetMetal, SheetMetalKind, SheetMetalRule,
};
use cadmpeg_ir::design::ops::sketch::{Sketch, SpatialSketch};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::selection::{Anchor, Members, PickTarget, Picks, SetSelection};
use cadmpeg_ir::ids::ProductDefinitionId;

use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::report::loss::LossNote;

use super::parameters::Entries;
use super::swept::Context;
use super::tree::Timeline;
use super::{base_flange, convert, edge_flange};
use crate::history::flat_sketches::pairs;
use crate::history::parameters::sheet_thickness_name;
use crate::loss::SldprtLossCode;
use crate::records::FeatureHistory;
use crate::resolved_features::base_flanges::BaseFlange;
use crate::resolved_features::conversions::Conversion;
use crate::resolved_features::edge_flanges::EdgeFlange;
use crate::resolved_features::sheet_classes::{BODY_CLASS, TEMPLATE_CLASS};
use crate::resolved_features::template_dimensions::{same_length, TemplateDimensions};

/// The position in `features` of the feature that the record `native_ref`
/// names, when its operation is still native.
pub(super) fn native_position(features: &[Feature], native_ref: &str) -> Option<usize> {
    features
        .iter()
        .position(|feature| {
            feature
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some(native_ref)
        })
        .filter(|&at| {
            matches!(
                features[at].definition.operation,
                FeatureOperation::Native { .. }
            )
        })
}

/// Restate a native `operation` as a sheet-metal one of `kind` that keeps its
/// native values. `false` for another operation.
pub(super) fn restate_native(operation: &mut FeatureOperation, kind: SheetMetalKind) -> bool {
    let FeatureOperation::Native {
        native_options,
        source_settings,
        ..
    } = operation
    else {
        return false;
    };
    *operation = FeatureOperation::SheetMetal(Box::new(SheetMetal {
        kind,
        allowance: None,
        native_options: std::mem::take(native_options),
        source_settings: std::mem::take(source_settings),
    }));
    true
}

/// What the sheet-metal features are typed from besides the timeline.
#[derive(Default)]
pub(super) struct Inputs<'a> {
    pub(super) base_flanges: &'a [BaseFlange],
    pub(super) edge_flanges: &'a [EdgeFlange],
    pub(super) rules: &'a [SheetMetalRule],
    pub(super) conversions: &'a [Conversion],
    /// The history records of the templates whose thickness a body's
    /// sheet-metal feature restates as another value ([`overridden_templates`]).
    pub(super) overridden: &'a [String],
    /// The body sheet-metal records that restate a template's values, each
    /// with the template's history record ([`restatements`]).
    pub(super) restated: &'a [Restatement],
}

/// A body's sheet-metal record and the template record whose values it
/// copies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Restatement {
    pub(super) body: String,
    pub(super) template: String,
}

/// What typing the base flanges states.
#[derive(Default)]
pub(super) struct Typed {
    /// The quantity of each parameter a wall binds.
    pub(super) bound: Vec<(ParameterId, Quantity)>,
    pub(super) notes: Vec<LossNote>,
}

/// Type the base flanges that start a sheet, and name the base flange that
/// each edge flange follows. The edge flanges themselves are typed once the
/// design parameters exist ([`edge_flange::project`]).
pub(super) fn project(
    features: &mut [Feature],
    context: &Context<'_>,
    inputs: &Inputs<'_>,
) -> Typed {
    let walls = base_flange::project(features, context, inputs);
    edge_flange::name(features, context, inputs.edge_flanges, inputs.base_flanges);
    let converted = convert::project(features, context, inputs.conversions);
    let mut out = Typed::default();
    out.notes.extend(project_templates(features, inputs.rules));
    out.notes.extend(project_restatements(
        features,
        inputs.rules,
        inputs.restated,
    ));
    out.bound.extend(walls.bound);
    out.bound.extend(converted.bound.iter().cloned());
    out.notes.extend(convert::notes(&converted));
    out.notes.extend(base_flange::note(&walls.unprojected));
    out.notes
        .extend(base_flange::first_flag_note(&walls.first_flag_unread));
    out
}

fn project_templates(features: &mut [Feature], rules: &[SheetMetalRule]) -> Vec<LossNote> {
    let mut notes = Vec::new();
    for feature in features {
        let FeatureOperation::Native {
            native_options,
            source_settings,
            ..
        } = &mut feature.definition.operation
        else {
            continue;
        };
        let Some(rule) = rules
            .iter()
            .find(|rule| rule.native_ref.is_some() && rule.native_ref == feature.native_ref)
        else {
            continue;
        };
        let native_options = std::mem::take(native_options);
        let source_settings = std::mem::take(source_settings);
        feature.definition.operation = FeatureOperation::SheetMetal(Box::new(SheetMetal {
            kind: SheetMetalKind::ApplyRule {
                rule: rule.id.clone(),
                bodies: None,
            },
            allowance: None,
            native_options,
            source_settings,
        }));
        notes.push(SldprtLossCode::DesignSheetTemplateFieldsUnread.note(
            "the sheet-metal template retains body selection, relief and remaining settings in its native record",
        ));
    }
    notes
}

/// Type each body sheet-metal record that restates its template as the
/// template's rule applied to the state's sheet-metal bodies.
fn project_restatements(
    features: &mut [Feature],
    rules: &[SheetMetalRule],
    restated: &[Restatement],
) -> Vec<LossNote> {
    let mut notes = Vec::new();
    for restatement in restated {
        let body = cadmpeg_ir::native::native_record_id(restatement.body.clone());
        let template = cadmpeg_ir::native::native_record_id(restatement.template.clone());
        let Some(rule) = rules
            .iter()
            .find(|rule| rule.native_ref.is_some() && rule.native_ref == template)
        else {
            continue;
        };
        let Some(feature) = features
            .iter_mut()
            .find(|feature| feature.native_ref.is_some() && feature.native_ref == body)
        else {
            continue;
        };
        let FeatureOperation::Native {
            native_options,
            source_settings,
            ..
        } = &mut feature.definition.operation
        else {
            continue;
        };
        let native_options = std::mem::take(native_options);
        let source_settings = std::mem::take(source_settings);
        feature.definition.operation = FeatureOperation::SheetMetal(Box::new(SheetMetal {
            kind: SheetMetalKind::ApplyRule {
                rule: rule.id.clone(),
                bodies: None,
            },
            allowance: None,
            native_options,
            source_settings,
        }));
        notes.push(SldprtLossCode::DesignSheetTemplateFieldsUnread.note(
            "the body sheet-metal record restates its template's rule; its body selection and remaining settings stay in its native record",
        ));
    }
    notes
}

/// The numbered dimensions that a body's sheet-metal record copies from its
/// template.
const COPIED_DIMENSIONS: [&str; 4] = ["D1", "D2", "D3", "D6"];

/// The Keywords type token of a sheet-metal feature.
const SHEET_METAL_TOKEN: &str = "Sheet-Metal";

/// A body's sheet-metal record: one of class `moSheetMetal_c`, or one that
/// names no class and has the sheet-metal type token.
fn is_body_record(feature: &crate::records::Feature) -> bool {
    match feature.input_class.as_deref() {
        Some(class) => class == BODY_CLASS,
        None => feature.kind.eq_ignore_ascii_case(SHEET_METAL_TOKEN),
    }
}

/// The body sheet-metal records that restate a template. A record restates a
/// template of its history when every dimension it holds is a copy of the
/// template's `D1`, `D2`, `D3` or `D6` with an equal value, and it holds at
/// least one. Of several such templates it restates the nearest one before it,
/// and where none lies before it, the only one. `dimensions` reads the name
/// and the value of each dimension of a history record. A record with a
/// thickness, a `D7`, another dimension or a differing value changes what the
/// template set and stays native.
pub(super) fn restatements(
    histories: &[FeatureHistory],
    dimensions: impl Fn(&str) -> Vec<(String, Option<f64>)>,
) -> Vec<Restatement> {
    let mut found = Vec::new();
    for history in histories {
        let templates = history
            .features
            .iter()
            .enumerate()
            .filter(|(_, feature)| feature.input_class.as_deref() == Some(TEMPLATE_CLASS))
            .map(|(position, feature)| (position, feature, dimensions(&feature.id)))
            .collect::<Vec<_>>();
        for (position, feature) in history.features.iter().enumerate() {
            if !is_body_record(feature) {
                continue;
            }
            let own = dimensions(&feature.id);
            let copied = |template: &[(String, Option<f64>)]| {
                !own.is_empty()
                    && own.iter().all(|(name, value)| {
                        let first = template
                            .iter()
                            .find(|(other, _)| other == name)
                            .and_then(|(_, value)| *value);
                        COPIED_DIMENSIONS.contains(&name.as_str())
                            && value
                                .zip(first)
                                .is_some_and(|(copy, first)| same_length(copy, first))
                    })
            };
            let equal = templates
                .iter()
                .filter(|(_, _, values)| copied(values))
                .collect::<Vec<_>>();
            let chosen = equal
                .iter()
                .rev()
                .find(|(before, _, _)| *before < position)
                .or_else(|| (equal.len() == 1).then(|| &equal[0]));
            if let Some((_, template, _)) = chosen {
                found.push(Restatement {
                    body: feature.id.clone(),
                    template: template.id.clone(),
                });
            }
        }
    }
    found
}

/// The length in metres that the object stream states for the thickness and
/// `D1` parameters of each sheet-metal template whose records state one, by
/// parameter. The parameter's Keywords text rounds that length.
pub(super) fn exact_lengths(
    histories: &[FeatureHistory],
    templates: &[TemplateDimensions],
    timeline: &Timeline,
    entries: &Entries<'_>,
) -> HashMap<ParameterId, f64> {
    template_lengths(histories, templates)
        .into_iter()
        .filter_map(|(record, name, metres)| {
            let owner = timeline.features_by_record.get(record)?;
            Some((entries.owned(owner, name)?.clone(), metres))
        })
        .collect()
}

/// The history record, the parameter name and the length in metres of the
/// thickness and of the bend radius `D1` that the object stream states for
/// each template of `templates`.
fn template_lengths<'a>(
    histories: &'a [FeatureHistory],
    templates: &[TemplateDimensions],
) -> Vec<(&'a str, &'a str, f64)> {
    let records = histories
        .iter()
        .flat_map(|history| &history.features)
        .map(|record| (record.id.as_str(), record))
        .collect::<HashMap<_, _>>();
    let mut lengths = Vec::new();
    for template in templates {
        let Some(record) = records.get(template.feature.as_str()) else {
            continue;
        };
        let thickness = sheet_thickness_name(record).zip(template.thickness);
        let radius = template.radius.map(|metres| ("D1", metres));
        for (name, metres) in thickness.into_iter().chain(radius) {
            lengths.push((record.id.as_str(), name, metres));
        }
    }
    lengths
}

/// The template's thickness parameter: `Thickness`, else `Dicke`. A
/// `Dicke` parameter beside `Thickness` is returned second, as unused.
fn thickness_parameter<'a>(
    entries: &'a Entries<'_>,
    owner: &FeatureId,
) -> (Option<&'a ParameterId>, Option<&'a ParameterId>) {
    match (
        entries.owned(owner, "Thickness"),
        entries.owned(owner, "Dicke"),
    ) {
        (Some(id), unused) => (Some(id), unused),
        (None, localized) => (localized, None),
    }
}

pub(super) fn rules(
    histories: &[FeatureHistory],
    timeline: &Timeline,
    entries: &Entries<'_>,
    scope: &ProductDefinitionId,
    allowances: &[(String, [u8; 5])],
    losses: &mut Vec<LossNote>,
) -> Vec<SheetMetalRule> {
    histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|feature| match feature.input_class.as_deref() {
            Some(TEMPLATE_CLASS) => true,
            // A body's sheet-metal feature after a template holds numbered
            // copies only; one that names its own thickness holds the
            // defaults of a part without a template.
            Some(BODY_CLASS) => sheet_thickness_name(feature).is_some(),
            _ => false,
        })
        .filter_map(|feature| {
            let owner = timeline.features_by_record.get(&feature.id)?;
            let thickness = match sheet_thickness_name(feature)
                .and_then(|name| entries.owned(owner, name))
            {
                Some(named) => Some(named.clone()),
                None => {
                    let (bound, unused) = thickness_parameter(entries, owner);
                    if let Some(unused) = unused {
                        losses.push(SldprtLossCode::DesignSheetThicknessNameConflict.note(format!(
                            "{}: the template states both Thickness and Dicke; Thickness is bound and the Dicke parameter {} is not",
                            feature.id, unused
                        )));
                    }
                    bound.cloned()
                }
            };
            let radius = entries.owned(owner, "D1").cloned();
            if thickness.is_none() && radius.is_none() {
                return None;
            }
            let unique_name = histories.iter().flat_map(|history| &history.features)
                .filter(|other| other.name == feature.name).count() == 1;
            let allowance = (unique_name && k_factor_form(allowances, &feature.name))
                .then(|| entries.owned(owner, "D2").cloned())
                .flatten()
                .map(|id| BendAllowance::KFactor(Dimension::Parameter(id)));
            if allowance.is_none() {
                losses.push(SldprtLossCode::DesignSheetAllowanceUnread.note(
                    "the sheet-metal allowance form or its D2 parameter is unresolved; the native feature retains the allowance",
                ));
            }
            Some(SheetMetalRule {
                id: SheetMetalRuleId::from(cadmpeg_ir::ids::Identity::compose(
                    &cadmpeg_ir::identity_namespace!("sldprt", "model", "sheet-metal-rule"),
                    cadmpeg_ir::ids::IdentityKey::encode_segment(owner.as_str()),
                )),
                scope: scope.clone(),
                name: None,
                thickness: thickness.map(Dimension::Parameter),
                bend: BendSpec {
                    // `D1` is the inner radius (sldprt.md §2, sheet metal).
                    radius_side: radius.is_some().then_some(RadiusSide::Inside),
                    radius: radius.map(Dimension::Parameter),
                    relief: None,
                },
                allowance,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
                native_ref: cadmpeg_ir::native::native_record_id(feature.id.clone()),
            })
        })
        .collect()
}

/// The history records of the templates whose thickness a body's sheet-metal
/// feature in the same history states as another value: a feature whose
/// Keywords record lists `D7` and whose `D7` scalar differs from the
/// thickness the template's cells state. Both values are metres of the
/// object stream. A body feature whose Keywords record lists no `D7` can
/// hold a `D7` scalar that is not the sheet's thickness, and a suppressed
/// one states nothing. The stream does not tie a body's feature to the base
/// flange that starts the body (open item DR-1261), so one disagreeing body
/// marks the template.
pub(super) fn overridden_templates(
    histories: &[FeatureHistory],
    templates: &[TemplateDimensions],
    bodies: &HashMap<String, f64>,
) -> Vec<String> {
    let mut overridden = Vec::new();
    for history in histories {
        let stated = history
            .features
            .iter()
            .filter(|record| record.input_class.as_deref() == Some(BODY_CLASS))
            .filter(|record| !record.suppressed && record.parameters.contains_key(BODY_THICKNESS))
            .filter_map(|record| bodies.get(&record.id).copied())
            .collect::<Vec<_>>();
        for template in history
            .features
            .iter()
            .filter(|record| record.input_class.as_deref() == Some(TEMPLATE_CLASS))
        {
            let Some(thickness) = templates
                .iter()
                .find(|item| item.feature == template.id)
                .and_then(|item| item.thickness)
            else {
                continue;
            };
            if stated.iter().any(|body| !same_length(*body, thickness)) {
                overridden.push(template.id.clone());
            }
        }
    }
    overridden
}

/// The Keywords name of the thickness that a body's sheet-metal feature
/// states.
const BODY_THICKNESS: &str = "D7";

/// The sketches of each flat pattern, by sketch feature, with the flat
/// pattern's feature ([`flat_sketches::pairs`] states the binding).
pub(super) fn flat_sketches(
    histories: &[FeatureHistory],
    by_record: &HashMap<String, FeatureId>,
) -> HashMap<FeatureId, FeatureId> {
    histories
        .iter()
        .flat_map(|history| pairs(history, |flat| by_record.contains_key(&flat.id)))
        .filter_map(|(sketch, flat)| {
            Some((
                by_record.get(&sketch.id)?.clone(),
                by_record.get(&flat.id)?.clone(),
            ))
        })
        .collect()
}

/// State, on each sketch and each unresolved sketch operation that belongs to
/// a flat pattern, that flat pattern's feature in the source setting
/// `sldprt:flat_pattern`. The flat state regenerates these sketches, so the
/// fact has no design meaning (Rule N case (b)) and is a source setting.
pub(super) fn mark_flat_sketches(
    owners: &HashMap<FeatureId, FeatureId>,
    features: &mut [Feature],
    sketches: &mut [Sketch],
    spatial: &mut [SpatialSketch],
) {
    if owners.is_empty() {
        return;
    }
    let option = |owner: &FeatureId| {
        NonBlankString::new(owner.as_str())
            .map(|owner| NativeOption::Text(Dimension::Literal(owner)))
    };
    let key = cadmpeg_ir::codec_name!("sldprt:flat_pattern");
    for sketch in sketches {
        if let Some(value) = owners.get(&sketch.owner).and_then(option) {
            sketch.source_settings.insert(key.clone(), value);
        }
    }
    for sketch in spatial {
        if let Some(value) = owners.get(&sketch.owner).and_then(option) {
            sketch.source_settings.insert(key.clone(), value);
        }
    }
    for feature in features {
        let FeatureOperation::Unresolved {
            family: OperationFamily::Sketch | OperationFamily::SpatialSketch,
            source_settings,
            ..
        } = &mut feature.definition.operation
        else {
            continue;
        };
        if let Some(value) = owners.get(&feature.id).and_then(option) {
            source_settings.insert(key.clone(), value);
        }
    }
}

pub(super) fn is_flat(feature: &Feature) -> bool {
    matches!(&feature.definition.operation, FeatureOperation::SheetMetal(sheet)
        if matches!(sheet.kind, SheetMetalKind::FlatPattern { .. }))
}

/// States the fixed face of each flat pattern that its object names, a face of
/// the folded state after the folded timeline, and gives a loss for each flat
/// pattern without one. `named` gives the stored list of the face that the
/// object of a flat pattern names.
pub(super) fn fix_faces(
    timeline: &mut Timeline,
    named: impl Fn(&Feature) -> Option<Vec<u32>>,
    names: &super::names::Names<'_>,
) -> Vec<LossNote> {
    let folded = folded_members(timeline);
    let folded = |feature: &FeatureId| {
        let mut members = folded.iter();
        members.any(|member| matches!(member, Member::Feature(id) if id == feature))
    };
    let mut losses = Vec::new();
    for feature in timeline
        .features
        .iter_mut()
        .filter(|feature| is_flat(feature))
    {
        let picked = named(feature).and_then(|list| {
            let mut picked = super::sketch::pick(PickTarget::Entity(names.face(&list, folded)?));
            picked.native = Some(super::names::native(&list));
            Members::new(vec![picked]).ok()
        });
        let Some(picked) = picked else {
            losses.push(SldprtLossCode::DesignFlatPatternFixedUnread.note(format!(
                "feature {}: the flat-pattern fixed face is not resolved.",
                feature.id
            )));
            continue;
        };
        if let FeatureOperation::SheetMetal(sheet) = &mut feature.definition.operation {
            let after = super::container_id(cadmpeg_ir::identity_key!("timeline"));
            sheet.kind = SheetMetalKind::FlatPattern {
                fixed: Some(SetSelection {
                    at: Anchor::Pinned(Position::After(Member::Container(after))),
                    picks: Picks::Named(picked),
                    native: None,
                }),
            };
        }
    }
    losses
}

pub(super) fn folded_members(timeline: &Timeline) -> Vec<Member> {
    timeline
        .features
        .iter()
        .filter(|feature| !is_flat(feature))
        .map(|feature| Member::Feature(feature.id.clone()))
        .collect()
}

pub(super) fn folded_count(timeline: &Timeline, built: usize) -> usize {
    timeline
        .features
        .iter()
        .take(built)
        .filter(|feature| !is_flat(feature))
        .count()
}

pub(super) fn folded_folders(timeline: &Timeline) -> Vec<Folder> {
    let positions = timeline
        .features
        .iter()
        .enumerate()
        .filter(|(_, feature)| !is_flat(feature))
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    timeline
        .folders
        .iter()
        .filter_map(|folder| {
            if folder_has_flat(timeline, folder) {
                return None;
            }
            let start = usize::try_from(folder.first).ok()?;
            let end = usize::try_from(folder.last).ok()?;
            let first = positions.iter().position(|index| *index >= start)?;
            let last = positions.iter().rposition(|index| *index <= end)?;
            if first > last {
                return None;
            }
            Some(Folder {
                name: folder.name.clone(),
                first: u32::try_from(first).ok()?,
                last: u32::try_from(last).ok()?,
            })
        })
        .collect()
}

pub(super) fn flat_timeline(timeline: &Timeline) -> Option<Container> {
    let members = timeline
        .features
        .iter()
        .filter(|feature| is_flat(feature))
        .map(|feature| Member::Feature(feature.id.clone()))
        .collect::<Vec<_>>();
    if members.is_empty() {
        return None;
    }
    Some(Container::Ordered {
        id: super::container_id(cadmpeg_ir::identity_key!("flat-pattern")),
        kind: OrderedKind::Timeline,
        name: None,
        members,
        folders: Vec::new(),
        rollback: Some(Rollback::End),
        placement: None,
    })
}

pub(super) fn folder_has_flat(timeline: &Timeline, folder: &Folder) -> bool {
    timeline
        .features
        .iter()
        .enumerate()
        .any(|(index, feature)| {
            u32::try_from(index).is_ok_and(|index| index >= folder.first && index <= folder.last)
                && is_flat(feature)
        })
}

fn k_factor_form(allowances: &[(String, [u8; 5])], name: &str) -> bool {
    let mut matching = allowances
        .iter()
        .filter(|(owner, _)| owner == name)
        .peekable();
    matching.peek().is_some() && matching.all(|(_, bytes)| *bytes == [1, 0, 0, 0, 1])
}

#[cfg(test)]
mod tests {
    use super::{
        flat_sketches, k_factor_form, mark_flat_sketches, overridden_templates, restatements,
        template_lengths, Restatement,
    };
    use crate::history::project::neutral_feature_id;
    use crate::records::{Feature as Record, FeatureHistory, FeatureSource};
    use crate::resolved_features::template_dimensions::TemplateDimensions;
    use crate::test_support::history::bare_feature;
    use cadmpeg_core::text::NonBlankString;
    use cadmpeg_ir::design::feature::{
        Feature, FeatureDefinition, FeatureOperation, OperationFamily,
    };
    use cadmpeg_ir::design::ids::FeatureId;
    use std::collections::HashMap;

    fn record(id: u32, source: u32, kind: &str, class: Option<&str>) -> Record {
        Record {
            source_id: FeatureSource::try_from(source.to_string().as_str()).ok(),
            ordinal: id,
            name: format!("Name{id}"),
            kind: kind.into(),
            input_class: class.map(str::to_owned),
            ..bare_feature(&format!("sldprt:history:feature#{id}"))
        }
    }

    fn history(features: Vec<Record>) -> [FeatureHistory; 1] {
        [crate::test_support::history::history(features)]
    }

    fn id(record: u32) -> FeatureId {
        neutral_feature_id(&format!("sldprt:history:feature#{record}")).expect("id")
    }

    fn by_record(histories: &[FeatureHistory]) -> HashMap<String, FeatureId> {
        histories
            .iter()
            .flat_map(|history| &history.features)
            .map(|record| {
                (
                    record.id.clone(),
                    neutral_feature_id(&record.id).expect("id"),
                )
            })
            .collect()
    }

    const PROFILE: Option<&str> = Some("moProfileFeature_c");

    #[test]
    fn the_two_profile_features_before_a_flat_pattern_belong_to_it() {
        let histories = history(vec![
            record(1, 10, "Sketch", PROFILE),
            record(2, 11, "Boss-Extrude", Some("moExtrusion_c")),
            record(3, 12, "Sketch", PROFILE),
            record(4, 13, "Sketch", Some("mo3DProfileFeature_c")),
            record(5, 14, "Flat-Pattern", Some("moTemplateFlatPattern_c")),
        ]);
        let found = flat_sketches(&histories, &by_record(&histories));
        assert_eq!(found.len(), 2);
        assert_eq!(found.get(&id(3)), Some(&id(5)));
        assert_eq!(found.get(&id(4)), Some(&id(5)));
    }

    /// The object of a flat pattern names its fixed face, a face of the folded
    /// state. A face of a feature outside the folded timeline is not fixed.
    #[test]
    fn a_flat_pattern_states_its_fixed_face_after_the_folded_timeline() {
        use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;
        use cadmpeg_ir::design::selection::{Anchor, Picks};

        let histories = history(vec![
            record(1, 10, "Base-Flange", Some("moSMBaseFlange_c")),
            record(2, 11, "Flat-Pattern", Some("moTemplateFlatPattern_c")),
            record(3, 12, "Flat-Pattern", Some("moFlatPattern_c")),
        ]);
        let records = by_record(&histories);
        let names = crate::design_v11::names::Names::new(
            crate::design_v11::tests::no_ids(),
            &histories,
            &records,
        );
        for (producer, stated) in [(10, true), (11, false), (99, false)] {
            let mut timeline = crate::design_v11::tree::timeline(&histories).unwrap();
            let named =
                |feature: &Feature| (feature.id == id(3)).then(|| vec![40, producer, 7, 0, 0, 0]);
            let losses = super::fix_faces(&mut timeline, named, &names);
            assert_eq!(losses.len(), if stated { 1 } else { 2 });
            let flat = timeline.features.iter().find(|row| row.id == id(3));
            let FeatureOperation::SheetMetal(sheet) = &flat.unwrap().definition.operation else {
                panic!("a sheet-metal feature")
            };
            let SheetMetalKind::FlatPattern { fixed } = &sheet.kind else {
                panic!("a flat pattern")
            };
            assert_eq!(fixed.is_some(), stated);
            if let Some(fixed) = fixed {
                assert!(matches!(fixed.at, Anchor::Pinned(_)));
                assert!(matches!(&fixed.picks, Picks::Named(picks) if picks.as_slice().len() == 1));
            }
        }
    }

    #[test]
    fn records_without_a_class_bind_by_their_kind() {
        let histories = history(vec![
            record(1, 20, "Sketch", None),
            record(2, 21, "Sketch", None),
            record(3, 22, "Flat-Pattern", None),
            record(4, 23, "Sketch", None),
        ]);
        let found = flat_sketches(&histories, &by_record(&histories));
        assert_eq!(found.len(), 2);
        assert_eq!(found.get(&id(1)), Some(&id(3)));
        assert_eq!(found.get(&id(2)), Some(&id(3)));
    }

    #[test]
    fn a_run_stops_at_a_record_that_is_no_profile_feature_and_at_two_sketches() {
        let histories = history(vec![
            record(1, 30, "Sketch", PROFILE),
            record(2, 31, "Sketch", PROFILE),
            record(3, 32, "Sketch", PROFILE),
            record(4, 33, "Flat-Pattern", Some("moFlatPattern_c")),
            record(5, 34, "Fillet", Some("moFillet_c")),
            record(6, 35, "Sketch", PROFILE),
            record(7, 36, "Flat-Pattern", Some("moFlatPattern_c")),
        ]);
        let found = flat_sketches(&histories, &by_record(&histories));
        assert_eq!(found.len(), 3);
        assert_eq!(found.get(&id(2)), Some(&id(4)));
        assert_eq!(found.get(&id(3)), Some(&id(4)));
        assert_eq!(found.get(&id(6)), Some(&id(7)));
        assert!(!found.contains_key(&id(1)));
    }

    #[test]
    fn a_name_plays_no_part_and_a_shared_identifier_binds_nothing() {
        let mut named = record(1, 40, "Sketch", PROFILE);
        named.name = "Bend-Lines1".into();
        let histories = history(vec![
            named,
            record(2, 41, "Sketch", PROFILE),
            record(3, 42, "Flat-Pattern", None),
            record(4, 50, "Sketch", PROFILE),
            record(5, 50, "Sketch", PROFILE),
            record(6, 51, "Flat-Pattern", None),
        ]);
        let found = flat_sketches(&histories, &by_record(&histories));
        assert_eq!(found.len(), 2);
        assert!(found.contains_key(&id(1)) && found.contains_key(&id(2)));
        assert!(!found.contains_key(&id(4)) && !found.contains_key(&id(5)));
    }

    #[test]
    fn an_unresolved_sketch_of_a_flat_pattern_states_it_and_others_state_nothing() {
        let feature = |id: &FeatureId, family| Feature {
            unstated: None,
            id: id.clone(),
            name: None,
            suppressed: None,
            definition: FeatureDefinition {
                operation: FeatureOperation::unresolved(family),
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            native_ref: None,
        };
        let mut features = [
            feature(&id(1), OperationFamily::Sketch),
            feature(&id(2), OperationFamily::Sketch),
            feature(&id(1), OperationFamily::Extrude),
        ];
        let owners = HashMap::from([(id(1), id(9))]);
        mark_flat_sketches(&owners, &mut features, &mut [], &mut []);
        let settings = |feature: &Feature| match &feature.definition.operation {
            FeatureOperation::Unresolved {
                source_settings, ..
            } => source_settings.len(),
            _ => usize::MAX,
        };
        assert_eq!(settings(&features[0]), 1);
        assert_eq!(settings(&features[1]), 0);
        assert_eq!(settings(&features[2]), 0);
    }

    const TEMPLATE: Option<&str> = Some("moTemplateSheetMetal_c");
    const BODY: Option<&str> = Some("moSheetMetal_c");

    fn marked(body: f64, suppressed: bool) -> Vec<String> {
        marked_with(body, suppressed, true)
    }

    fn marked_with(body: f64, suppressed: bool, listed: bool) -> Vec<String> {
        let mut body_record = record(2, 11, "Label A", BODY);
        body_record.suppressed = suppressed;
        if listed {
            body_record
                .parameters
                .insert(NonBlankString::new("D7").expect("a name"), "2".to_owned());
        }
        let histories = history(vec![record(1, 10, "Label A", TEMPLATE), body_record]);
        let templates = [TemplateDimensions {
            feature: "sldprt:history:feature#1".into(),
            thickness: Some(0.0015),
            radius: None,
        }];
        let bodies = HashMap::from([("sldprt:history:feature#2".to_owned(), body)]);
        overridden_templates(&histories, &templates, &bodies)
    }

    #[test]
    fn a_body_thickness_other_than_the_templates_marks_the_template() {
        assert_eq!(
            marked(0.002, false),
            vec!["sldprt:history:feature#1".to_owned()]
        );
        assert!(marked(0.0015, false).is_empty());
        assert!(marked(0.0015 * (1.0 + 1.0e-12), false).is_empty());
        assert!(marked(0.002, true).is_empty());
        assert!(marked_with(0.002, false, false).is_empty());
    }

    #[test]
    fn no_template_thickness_or_no_body_thickness_marks_nothing() {
        let mut body = record(2, 11, "Label A", BODY);
        body.parameters
            .insert(NonBlankString::new("D7").expect("a name"), "2".to_owned());
        let histories = history(vec![record(1, 10, "Label A", TEMPLATE), body]);
        let unread = [TemplateDimensions {
            feature: "sldprt:history:feature#1".into(),
            thickness: None,
            radius: None,
        }];
        let bodies = HashMap::from([("sldprt:history:feature#2".to_owned(), 0.002)]);
        assert!(overridden_templates(&histories, &unread, &bodies).is_empty());
        let read = [TemplateDimensions {
            thickness: Some(0.0015),
            ..unread[0].clone()
        }];
        assert!(overridden_templates(&histories, &read, &HashMap::new()).is_empty());
    }

    #[test]
    fn a_templates_exact_thickness_goes_to_its_dimension_of_any_name() {
        let mut template = record(1, 10, "Label A", TEMPLATE);
        template.parameters = [("Label B", "1.3"), ("D1", "R3.7"), ("D2", "0.5")]
            .into_iter()
            .map(|(name, text)| (NonBlankString::new(name).expect("a name"), text.to_owned()))
            .collect();
        let histories = history(vec![template]);
        let templates = [TemplateDimensions {
            feature: "sldprt:history:feature#1".into(),
            thickness: Some(0.0013),
            radius: Some(0.0037),
        }];
        assert_eq!(
            template_lengths(&histories, &templates),
            vec![
                ("sldprt:history:feature#1", "Label B", 0.0013),
                ("sldprt:history:feature#1", "D1", 0.0037),
            ]
        );
    }

    #[test]
    fn allowance_requires_agreement_of_complete_forms() {
        let known = ("Rule".to_owned(), [1, 0, 0, 0, 1]);
        let other = ("Rule".to_owned(), [2, 0, 0, 0, 1]);
        assert!(k_factor_form(std::slice::from_ref(&known), "Rule"));
        assert!(!k_factor_form(&[], "Rule"));
        assert!(!k_factor_form(std::slice::from_ref(&known), "Other"));
        assert!(!k_factor_form(&[known.clone(), other], "Rule"));
        for index in 0..5 {
            let mut changed = known.clone();
            changed.1[index] ^= 1;
            assert!(!k_factor_form(&[changed], "Rule"));
        }
    }

    fn restated(body_names: &[&str], differing: Option<&str>) -> Vec<Restatement> {
        let histories = history(vec![
            record(1, 10, "Label A", TEMPLATE),
            record(2, 11, "Label B", BODY),
        ]);
        restatements(&histories, |record| {
            let names: &[&str] = if record == "sldprt:history:feature#1" {
                &["D1", "D2", "D3", "D6", "Label C"]
            } else {
                body_names
            };
            names
                .iter()
                .map(|name| {
                    let own = match *name {
                        "D1" => 0.001,
                        "D2" => 0.44,
                        _ => 0.0,
                    };
                    let changed = record == "sldprt:history:feature#2" && differing == Some(name);
                    let value = if changed { own + 1.0 } else { own };
                    ((*name).to_owned(), Some(value))
                })
                .collect()
        })
    }

    #[test]
    fn a_body_record_of_equal_copies_restates_the_template() {
        assert_eq!(
            restated(&["D1", "D2", "D3", "D6"], None),
            vec![Restatement {
                body: "sldprt:history:feature#2".into(),
                template: "sldprt:history:feature#1".into(),
            }]
        );
        assert_eq!(restated(&["D1", "D2"], None).len(), 1);
    }

    #[test]
    fn a_body_record_without_a_class_restates_by_its_type_token() {
        let histories = history(vec![
            record(1, 10, "Sheet-Metal", TEMPLATE),
            record(2, 11, "Sheet-Metal", None),
            record(3, 12, "Label A", None),
            record(4, 13, "Sheet-Metal", Some("moFlatPattern_c")),
        ]);
        let value = |_: &str| vec![("D1".to_owned(), Some(1.0))];
        let found = restatements(&histories, value);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].body, "sldprt:history:feature#2");
    }

    #[test]
    fn a_body_record_that_differs_or_adds_a_dimension_restates_nothing() {
        for name in ["D1", "D2", "D3", "D6"] {
            assert!(restated(&["D1", "D2", "D3", "D6"], Some(name)).is_empty());
        }
        assert!(restated(&["D1", "D7"], None).is_empty());
        assert!(restated(&["D1", "Label D"], None).is_empty());
        assert!(restated(&[], None).is_empty());
    }

    #[test]
    fn a_body_record_before_the_only_template_restates_it_and_before_two_restates_none() {
        let mut histories = history(vec![
            record(2, 11, "Label B", BODY),
            record(1, 10, "Label A", TEMPLATE),
        ]);
        let value = |_: &str| vec![("D1".to_owned(), Some(1.0))];
        assert_eq!(restatements(&histories, value).len(), 1);
        histories[0]
            .features
            .push(record(3, 12, "Label A", TEMPLATE));
        assert!(restatements(&histories, value).is_empty());
    }

    #[test]
    fn a_restatement_uses_the_nearest_equal_preceding_template() {
        let histories = history(vec![
            record(1, 10, "Label A", TEMPLATE),
            record(2, 11, "Label B", TEMPLATE),
            record(3, 12, "Label C", BODY),
        ]);
        let found = restatements(&histories, |_| vec![("D1".into(), Some(1.0))]);
        assert_eq!(
            found,
            vec![Restatement {
                body: "sldprt:history:feature#3".into(),
                template: "sldprt:history:feature#2".into(),
            }]
        );
    }

    #[test]
    fn an_unread_dimension_does_not_establish_a_restatement() {
        let histories = history(vec![
            record(1, 10, "Label A", TEMPLATE),
            record(2, 11, "Label B", BODY),
        ]);
        for unread in ["sldprt:history:feature#1", "sldprt:history:feature#2"] {
            assert!(restatements(&histories, |id| {
                vec![("D1".into(), (id != unread).then_some(1.0))]
            })
            .is_empty());
        }
    }
}
