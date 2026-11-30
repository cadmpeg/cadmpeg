// SPDX-License-Identifier: Apache-2.0
//! Sheet-metal defaults held by the template feature.

use std::collections::HashMap;

use cadmpeg_ir::design::container::{Container, Folder, OrderedKind, Rollback};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::SheetMetalRuleId;
use cadmpeg_ir::design::ops::sheet_metal::{
    BendAllowance, BendSpec, SheetMetalKind, SheetMetalRule,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::features::ParameterId;
use cadmpeg_ir::ids::ProductDefinitionId;

use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::features::evaluation::FeatureInputTopology;
use cadmpeg_ir::report::loss::LossNote;

use super::parameters::Entries;
use super::swept::Context;
use super::tree::Timeline;
use super::{base_flange, edge_flange};
use crate::design_read::DesignRead;
use crate::loss::SldprtLossCode;
use crate::records::{FeatureHistory, FeatureInputLane};
use crate::resolved_features::base_flanges::BaseFlange;
use crate::resolved_features::edge_flanges::EdgeFlange;
use crate::resolved_features::template_dimensions::{self, TemplateDimensions};

/// What the sheet-metal features are typed from besides the timeline.
pub(super) struct Inputs<'a> {
    pub(super) base_flanges: &'a [BaseFlange],
    pub(super) edge_flanges: &'a [EdgeFlange],
    pub(super) rules: &'a [SheetMetalRule],
    pub(super) templates: &'a [TemplateDimensions],
    /// The decoder's feature of each timeline feature.
    pub(super) model_features: &'a [cadmpeg_ir::features::Feature],
}

/// What typing the base flanges and the edge flanges states.
#[derive(Default)]
pub(super) struct Typed {
    /// The quantity of each parameter a wall or a flange binds.
    pub(super) bound: Vec<(ParameterId, Quantity)>,
    pub(super) notes: Vec<LossNote>,
    /// The input topology of each typed flange.
    pub(super) inputs: Vec<FeatureInputTopology>,
}

/// Type the base flanges that start a sheet, then the edge flanges that grow
/// from their edges.
pub(super) fn project(
    features: &mut [Feature],
    context: &Context<'_>,
    stated: &DesignRead,
    geometry: &Topology,
    inputs: &Inputs<'_>,
) -> Typed {
    let walls = base_flange::project(features, context, inputs);
    let flanges = edge_flange::project(
        features,
        context,
        stated,
        &edge_flange::Brep {
            surfaces: &geometry.surfaces,
            faces: &geometry.faces,
            loops: &geometry.loops,
            coedges: &geometry.coedges,
            edges: &geometry.edges,
            vertices: &geometry.vertices,
            points: &geometry.points,
        },
        inputs,
    );
    let mut out = Typed::default();
    out.bound.extend(walls.bound);
    out.bound.extend(flanges.bound);
    out.notes.extend(base_flange::note(&walls.unprojected));
    out.notes.extend(edge_flange::note(&flanges.unprojected));
    out.inputs = flanges.inputs;
    out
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
                native_ref: Some(feature.id.clone()),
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
