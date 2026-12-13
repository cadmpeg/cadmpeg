// SPDX-License-Identifier: Apache-2.0
//! Sheet-metal defaults held by the template feature.

use std::collections::HashMap;

use cadmpeg_ir::design::container::{Container, Folder, OrderedKind, Rollback};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ids::SheetMetalRuleId;
use cadmpeg_ir::design::ops::sheet_metal::{
    BendAllowance, BendSpec, SheetMetal, SheetMetalKind, SheetMetalRule,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::ids::ProductDefinitionId;

use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::report::loss::LossNote;

use super::parameters::Entries;
use super::swept::Context;
use super::tree::Timeline;
use super::{base_flange, edge_flange};
use crate::loss::SldprtLossCode;
use crate::records::{FeatureHistory, FeatureInputLane};
use crate::resolved_features::base_flanges::BaseFlange;
use crate::resolved_features::edge_flanges::EdgeFlange;
use crate::resolved_features::template_dimensions;

/// What the sheet-metal features are typed from besides the timeline.
#[derive(Default)]
pub(super) struct Inputs<'a> {
    pub(super) base_flanges: &'a [BaseFlange],
    pub(super) edge_flanges: &'a [EdgeFlange],
    pub(super) rules: &'a [SheetMetalRule],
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
    let mut out = Typed::default();
    out.notes.extend(project_templates(features, inputs.rules));
    out.bound.extend(walls.bound);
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
            native_options,
            source_settings,
        }));
        notes.push(SldprtLossCode::DesignSheetTemplateFieldsUnread.note(
            "the sheet-metal template retains body selection, bend radius side, relief and remaining settings in its native record",
        ));
    }
    notes
}

/// The length in metres that the object stream states for the `Thickness`
/// and `D1` parameters of each sheet-metal template whose records state one,
/// by parameter. The parameter's Keywords text rounds that length.
pub(super) fn exact_lengths(
    histories: &[FeatureHistory],
    lanes: &[FeatureInputLane],
    timeline: &Timeline,
    entries: &Entries<'_>,
) -> HashMap<ParameterId, f64> {
    let mut exact = HashMap::new();
    for template in template_dimensions::read(histories, lanes) {
        let Some(owner) = timeline.features_by_record.get(&template.feature) else {
            continue;
        };
        for (name, metres) in [("Thickness", template.thickness), ("D1", template.radius)] {
            if let (Some(id), Some(metres)) = (entries.owned(owner, name), metres) {
                exact.insert(id.clone(), metres);
            }
        }
    }
    exact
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
        .filter(|feature| feature.input_class.as_deref() == Some("moTemplateSheetMetal_c"))
        .filter_map(|feature| {
            let owner = timeline.features_by_record.get(&feature.id)?;
            let thickness = entries.owned(owner, "Thickness").cloned();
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
                    radius: radius.map(Dimension::Parameter),
                    radius_side: None,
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

pub(super) fn is_flat(feature: &Feature) -> bool {
    matches!(&feature.definition.operation, FeatureOperation::SheetMetal(sheet)
        if matches!(sheet.kind, SheetMetalKind::FlatPattern { .. }))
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
    use super::k_factor_form;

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
}
