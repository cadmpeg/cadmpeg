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
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::selection::{Anchor, Members, PickTarget, Picked, Picks, SetSelection};
use cadmpeg_ir::ids::ProductDefinitionId;

use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::report::loss::LossNote;

use super::parameters::Entries;
use super::swept::Context;
use super::tree::Timeline;
use super::typed::{counted_note, profile_unchecked};
use super::{base_flange, convert, edge_flange};
use crate::carchive::reader::FixedFace;
use crate::history::flat_sketches::pairs;
use crate::history::parameters::sheet_thickness_name;
use crate::loss::SldprtLossCode;
use crate::records::FeatureHistory;
use crate::resolved_features::base_flanges::BaseFlange;
use crate::resolved_features::conversions::Conversion;
use crate::resolved_features::edge_flanges::EdgeFlange;
use crate::resolved_features::hems::Hem;
use crate::resolved_features::template_dimensions::{same_length, TemplateDimensions};
use crate::sheet_classes::{BODY_CLASS, TEMPLATE_CLASS};
use crate::sole::{sole, unanimous};

pub(super) fn position(features: &[Feature], record: &str) -> Option<usize> {
    crate::sole::sole(
        features
            .iter()
            .enumerate()
            .filter(|(_, feature)| {
                feature
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
                    == Some(record)
            })
            .map(|(at, _)| at),
    )
}

pub(super) fn native_position(features: &[Feature], native_ref: &str) -> Option<usize> {
    position(features, native_ref).filter(|&at| {
        matches!(
            features[at].definition.operation,
            FeatureOperation::Native { .. }
        )
    })
}

pub(super) fn restate_native(operation: &mut FeatureOperation, kind: SheetMetalKind) -> bool {
    super::replace_native(operation, |native_options, source_settings| {
        FeatureOperation::SheetMetal(Box::new(SheetMetal {
            native_options,
            source_settings,
            ..SheetMetal::new(kind)
        }))
    })
}

#[derive(Default)]
pub(super) struct Inputs<'a> {
    pub(super) base_flanges: &'a [BaseFlange],
    pub(super) edge_flanges: &'a [EdgeFlange],
    pub(super) hems: &'a [Hem],
    pub(super) rules: &'a [SheetMetalRule],
    pub(super) conversions: &'a [Conversion],
    pub(super) overridden: &'a [Override],
    pub(super) restated: &'a [Restatement],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Restatement {
    pub(super) body: String,
    pub(super) template: String,
}

/// A template whose thickness the sheet-metal feature of a body replaces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Override {
    pub(super) template: String,
    /// The record of the body, where one feature makes a sheet and one body states a thickness.
    pub(super) body: Option<String>,
    /// The thickness of the body.
    pub(super) thickness: Option<ParameterId>,
}

#[derive(Default)]
pub(super) struct Typed {
    pub(super) bound: Vec<(ParameterId, Quantity)>,
    pub(super) notes: Vec<LossNote>,
}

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
    out.notes.extend(note(
        SldprtLossCode::DesignSheetWallUnread,
        "base flanges stay native",
        &walls.unprojected,
    ));
    out.notes
        .extend(base_flange::first_flag_note(&walls.first_flag_unread));
    out.notes
        .extend(base_flange::attached_note(&walls.attached));
    out.notes.extend(profile_unchecked(
        SldprtLossCode::DesignSheetWallProfileUnchecked,
        "sheet-metal base flanges",
        &walls.unchecked.iter().collect::<Vec<_>>(),
    ));
    out
}

fn apply_rule(rule: &SheetMetalRule) -> SheetMetalKind {
    SheetMetalKind::ApplyRule {
        rule: rule.id.clone(),
        bodies: None,
    }
}

fn project_templates(features: &mut [Feature], rules: &[SheetMetalRule]) -> Vec<LossNote> {
    let mut notes = Vec::new();
    for feature in features {
        let Some(rule) = rules
            .iter()
            .find(|rule| rule.native_ref.is_some() && rule.native_ref == feature.native_ref)
        else {
            continue;
        };
        if !restate_native(&mut feature.definition.operation, apply_rule(rule)) {
            continue;
        }
        notes.push(SldprtLossCode::DesignSheetTemplateFieldsUnread.note(
            "the sheet-metal template retains body selection, relief and remaining settings in its native record",
        ));
    }
    notes
}

fn project_restatements(
    features: &mut [Feature],
    rules: &[SheetMetalRule],
    restated: &[Restatement],
) -> Vec<LossNote> {
    let mut notes = Vec::new();
    for restatement in restated {
        let template = cadmpeg_ir::native::native_record_id(restatement.template.clone());
        let Some(rule) = rules
            .iter()
            .find(|rule| rule.native_ref.is_some() && rule.native_ref == template)
        else {
            continue;
        };
        let Some(at) = position(features, restatement.body.as_str()) else {
            continue;
        };
        let feature = &mut features[at];
        if !restate_native(&mut feature.definition.operation, apply_rule(rule)) {
            continue;
        }
        notes.push(SldprtLossCode::DesignSheetTemplateFieldsUnread.note(
            "the body sheet-metal record restates its template's rule; its body selection and remaining settings stay in its native record",
        ));
    }
    notes
}

/// State the native operation of `feature` as the sheet-metal operation
/// `kind`, with its native values, and that the document does not state all
/// its operands. An operation that is not native stays as it is.
pub(super) fn typed(feature: &mut Feature, kind: SheetMetalKind) {
    if restate_native(&mut feature.definition.operation, kind) {
        feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
    }
}

/// The note of `code` that names the sheet-metal features that `what`
/// describes, each with the reason or the operands beside it.
pub(super) fn note<S: AsRef<str>>(
    code: SldprtLossCode,
    what: &str,
    features: &[(FeatureId, S)],
) -> Option<LossNote> {
    counted_note(
        code,
        features,
        format_args!("sheet-metal {what}"),
        |(feature, why)| format!("{} ({})", feature.as_str(), why.as_ref()),
    )
}

/// The rule of the walls among `features`, where all of them name one.
pub(super) fn one_rule(features: &[Feature]) -> Option<SheetMetalRuleId> {
    let rules = features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::SheetMetal(sheet) => match &sheet.kind {
                SheetMetalKind::Wall { rule, .. } => Some(rule.as_ref()),
                _ => None,
            },
            _ => None,
        });
    unanimous(rules)?.cloned()
}

const COPIED_DIMENSIONS: [&str; 4] = ["D1", "D2", "D3", "D6"];

const SHEET_METAL_TOKEN: &str = "Sheet-Metal";

fn is_body_record(feature: &crate::records::Feature) -> bool {
    match feature.input_class.as_deref() {
        Some(class) => class == BODY_CLASS,
        None => feature.kind.eq_ignore_ascii_case(SHEET_METAL_TOKEN),
    }
}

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
                .or_else(|| sole(&equal));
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
            // `D1` is the inner radius (sldprt.md §2, sheet metal).
            Some(SheetMetalRule {
                thickness: thickness.map(Dimension::Parameter),
                allowance,
                native_ref: cadmpeg_ir::native::native_record_id(feature.id.clone()),
                ..SheetMetalRule::new(
                    SheetMetalRuleId::from(cadmpeg_ir::ids::Identity::compose(
                        &cadmpeg_ir::identity_namespace!("sldprt", "model", "sheet-metal-rule"),
                        cadmpeg_ir::ids::IdentityKey::encode_segment(owner.as_str()),
                    )),
                    scope.clone(),
                    BendSpec {
                        radius_side: radius.is_some().then_some(RadiusSide::Inside),
                        radius: radius.map(Dimension::Parameter),
                        ..BendSpec::new()
                    },
                )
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
/// marks the template. The body is known where one feature of the history
/// makes a sheet and one body states a thickness.
pub(super) fn overridden_templates(
    histories: &[FeatureHistory],
    templates: &[TemplateDimensions],
    bodies: &HashMap<String, f64>,
    flanges: &[BaseFlange],
) -> Vec<Override> {
    let mut overridden = Vec::new();
    for history in histories {
        let stated = history
            .features
            .iter()
            .filter(|record| record.input_class.as_deref() == Some(BODY_CLASS))
            .filter(|record| !record.suppressed && record.parameters.contains_key(BODY_THICKNESS))
            .filter_map(|record| Some((record.id.as_str(), *bodies.get(&record.id)?)))
            .collect::<Vec<_>>();
        let makers = history.features.iter().filter(|record| {
            let class = record.input_class.as_deref();
            let attached = |flange: &BaseFlange| flange.attached && flange.feature == record.id;
            !record.suppressed
                && class.is_some_and(|class| SHEET_MAKER_CLASSES.contains(&class))
                && !flanges.iter().any(attached)
        });
        let one_maker = makers.count() == 1;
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
            if stated
                .iter()
                .any(|(_, body)| !same_length(*body, thickness))
            {
                overridden.push(Override {
                    template: template.id.clone(),
                    body: sole(&stated)
                        .filter(|_| one_maker)
                        .map(|(body, _)| (*body).to_owned()),
                    thickness: None,
                });
            }
        }
    }
    overridden
}

pub(super) const BODY_THICKNESS: &str = "D7";
/// The classes of the features that can make a sheet-metal body.
const SHEET_MAKER_CLASSES: [&str; 2] = ["moSMBaseFlange_c", "moSolidToSheetMetal_c"];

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

pub(super) fn fix_faces(
    timeline: &mut Timeline,
    named: impl Fn(&Feature) -> Option<FixedFace>,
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
        let face = named(feature);
        let differs = face.as_ref().is_some_and(|face| face.differs);
        let picked = face.and_then(|FixedFace { list, .. }| {
            let mut picked = Picked::new(PickTarget::Entity(names.face(&list, folded)?));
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
        if differs {
            losses.push(SldprtLossCode::DesignFlatPatternFixedAssumed.note(format!(
                "feature {}: the object of the flat pattern names two faces, and no field that \
                 tells which one is fixed is known; the first is taken.",
                feature.id
            )));
        }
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
    let (folders, _) = Folder::keep_members(
        timeline
            .folders
            .iter()
            .filter(|folder| !folder_has_flat(timeline, folder)),
        timeline.features.iter().map(|feature| !is_flat(feature)),
    );
    folders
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
    use super::{flat_sketches, overridden_templates, restatements, template_lengths, Restatement};
    use crate::history::project::neutral_feature_id;
    use crate::records::{Feature as Record, FeatureHistory, FeatureSource};
    use crate::resolved_features::base_flanges::BaseFlange;
    use crate::resolved_features::template_dimensions::TemplateDimensions;
    use crate::test_support::history::bare_feature;
    use cadmpeg_core::text::NonBlankString;
    use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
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
        for (producer, stated, differs) in [
            (10, true, false),
            (10, true, true),
            (11, false, false),
            (99, false, false),
        ] {
            let mut timeline = crate::design_v11::tree::timeline(&histories).unwrap();
            let named = |feature: &Feature| {
                let list = vec![40, producer, 7, 0, 0, 0];
                (feature.id == id(3)).then_some(super::FixedFace { list, differs })
            };
            let losses = super::fix_faces(&mut timeline, named, &names);
            let assumed = crate::loss::SldprtLossCode::DesignFlatPatternFixedAssumed.kind();
            let (assumed, unread): (Vec<_>, Vec<_>) =
                losses.iter().partition(|note| note.code == assumed);
            assert_eq!(assumed.len(), usize::from(differs));
            assert_eq!(unread.len(), if stated { 1 } else { 2 });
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
        overridden_templates(&histories, &templates, &bodies, &[])
            .into_iter()
            .map(|marked| marked.template)
            .collect()
    }

    #[test]
    fn the_thickness_of_a_body_is_that_of_the_one_feature_that_makes_a_sheet() {
        let body_of = |makers: usize, suppressed: bool, attached: bool| {
            let mut body = record(2, 11, "Label A", BODY);
            body.parameters
                .insert(NonBlankString::new("D7").expect("a name"), "2".to_owned());
            let mut records = vec![record(1, 10, "Label A", TEMPLATE), body];
            for (id, source) in [(3, 12), (4, 13)].into_iter().take(makers) {
                let mut flange = record(id, source, "Label B", Some("moSMBaseFlange_c"));
                flange.suppressed = suppressed && id == 4;
                records.push(flange);
            }
            let flanges = [BaseFlange {
                feature: "sldprt:history:feature#4".into(),
                profile: None,
                template: None,
                attached,
                side: None,
                flag_unread: false,
            }];
            let templates = [TemplateDimensions {
                feature: "sldprt:history:feature#1".into(),
                thickness: Some(0.0015),
                radius: None,
            }];
            let bodies = HashMap::from([("sldprt:history:feature#2".to_owned(), 0.002)]);
            let marked = overridden_templates(&history(records), &templates, &bodies, &flanges);
            marked
                .into_iter()
                .map(|marked| marked.body)
                .collect::<Vec<_>>()
        };
        let body = [Some("sldprt:history:feature#2".to_owned())];
        assert_eq!(body_of(1, false, false), body);
        assert_eq!(body_of(2, false, false), [None]);
        assert_eq!(body_of(2, true, false), body);
        assert_eq!(body_of(2, false, true), body);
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
}
