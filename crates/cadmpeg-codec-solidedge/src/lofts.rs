// SPDX-License-Identifier: Apache-2.0
//! Lofted protrusions (`docs/formats/solidedge.md` §5.3): a
//! `JMLoftedProtrusionFunction` feature names its section profiles in loft
//! order, stated as a loft through the section sketches.
//!
//! The guide curves and the closed option follow §5.3. A feature with fewer
//! than two stated sections stays unresolved and adds
//! `feature.extent-unread`.

use std::collections::BTreeMap;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::swept::{Guide, Loft, LoftShape, Section, SectionForm};
use cadmpeg_ir::design::selection::Picks;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;

use crate::extents::{double_slot, is, output, slot};
use crate::features::{feature_id, feature_indices, part_functions, Listed};
use crate::layout::loft_slots;
use crate::loss::SolidEdgeLossCode;
use crate::proxy::{edge_selection, PROXY_CLASS};
use crate::psm::{Cluster, Object, TypeTable};
use crate::sketches::loft_guides::loft_guides;
use crate::sketches::{
    loft_section_words, profiles_selection, LOFT_CUTOUT_FUNCTION, LOFT_FUNCTION,
    LOFT_SECTION_STRIDE,
};

/// The fewest sections a loft has.
const MIN_SECTIONS: usize = 2;
/// Bytes from the end of the function name to the two extent slots of a loft
/// with no section; each section adds [`LOFT_SECTION_STRIDE`] (§5.3).
const FIRST_EXTENT_AFTER_NAME_BASE: usize = loft_slots::FIRST_EXTENT;
const SECOND_EXTENT_AFTER_NAME_BASE: usize = loft_slots::SECOND_EXTENT;
/// The extent values of an open and of a closed loft (§5.3).
const EXTENT_OPEN: f64 = 44.0;
const EXTENT_CLOSED: f64 = 47.0;

/// Whether an extent slot of a loft with `sections` sections names an object.
fn names_extent(object: &Object<'_>, end: usize, sections: usize) -> bool {
    let Some(span) = sections.checked_mul(LOFT_SECTION_STRIDE) else {
        return false;
    };
    [FIRST_EXTENT_AFTER_NAME_BASE, SECOND_EXTENT_AFTER_NAME_BASE]
        .into_iter()
        .filter_map(|base| base.checked_add(span))
        .any(|after| slot(object, end, after).is_ok_and(|id| id != 0))
}

/// Whether the two extent slots of a loft with `sections` sections state a
/// closed loft; `None` where a slot is empty or the slots disagree.
fn closed(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    sections: usize,
) -> Option<bool> {
    let span = sections.checked_mul(LOFT_SECTION_STRIDE)?;
    let value = |base: usize| {
        double_slot(
            cluster,
            types,
            object,
            end,
            base.checked_add(span)?,
            "loft extent",
        )
        .ok()
    };
    let first = value(FIRST_EXTENT_AFTER_NAME_BASE)?;
    let second = value(SECOND_EXTENT_AFTER_NAME_BASE)?;
    if is(first, EXTENT_CLOSED) && is(second, EXTENT_CLOSED) {
        Some(true)
    } else if is(first, EXTENT_OPEN) && is(second, EXTENT_OPEN) {
        Some(false)
    } else {
        None
    }
}

fn loft(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    ir: &CadIr,
    object: &Object<'_>,
    end: usize,
    cut: bool,
    losses: &mut Vec<LossNote>,
) -> Result<(FeatureOperation, bool), String> {
    let owner = &feature_id(object.id);
    let mut sections = Vec::new();
    let mut incomplete = false;
    let mut proxy_sections = 0_usize;
    for word in loft_section_words(cluster, types, object, end) {
        let profile = word.map_err(|()| "the feature block holds no section slot".to_owned())?;
        let selection = if let Some(proxy) = cluster
            .object(profile)
            .filter(|obj| types.class_name(obj.form, obj.flags) == Some(PROXY_CLASS))
        {
            let (selection, stated) = edge_selection(&proxy);
            if matches!(selection.picks, Picks::Unread) {
                return Err("the section proxy stores no readable edge".to_owned());
            }
            if !stated {
                incomplete = true;
                losses.push(SolidEdgeLossCode::FeatureSelectionUnread.note(format!(
                    "loft feature object {:#x}: a record of section proxy {profile:#x} does not read",
                    object.id
                )));
            }
            proxy_sections += 1;
            selection
        } else {
            profiles_selection(ir, cluster, types, owner, &[profile], false, "section")?
        };
        sections.push(Section {
            form: SectionForm::Profile(selection),
            flip: None,
            seam: None,
            condition: None,
            trim_support: None,
            spine_point: None,
        });
    }
    if sections.len() < MIN_SECTIONS {
        return Err(format!(
            "the feature names {} section profile(s)",
            sections.len()
        ));
    }
    if proxy_sections > 0 {
        losses.push(SolidEdgeLossCode::FeatureLoftProxySectionAssumed.note(format!(
            "loft feature object {:#x}: {proxy_sections} section(s) read from stored topology-proxy edge records without a link to their creating feature; an edit of that feature does not update the section",
            object.id
        )));
    }
    if cut {
        losses.push(SolidEdgeLossCode::FeatureLoftCutoutAssumed.note(format!(
            "loft feature object {:#x}: the lofted cutout uses the section, extent and guide layout of a lofted protrusion with a cut boolean; unstated cutout options could differ",
            object.id
        )));
    }
    let mut guides = Vec::new();
    let stored = loft_guides(cluster, types, object, end, sections.len());
    for word in stored.words {
        let profile = word.map_err(|()| "the guide list does not read".to_owned())?;
        let selection = profiles_selection(ir, cluster, types, owner, &[profile], false, "guide")?;
        guides.push(Guide {
            path: selection,
            tangency: None,
            influence: None,
        });
    }
    if stored.assumed {
        losses.push(SolidEdgeLossCode::FeatureLoftGuidesAssumed.note(format!(
            "loft feature object {:#x}: the profiles that an operand list after the sections names are assumed to be guide curves",
            object.id
        )));
    }
    let closed = closed(cluster, types, object, end, sections.len()).map(Dimension::Literal);
    Ok((
        FeatureOperation::Loft(Box::new(Loft {
            start: None,
            sections,
            end: None,
            cross: Vec::new(),
            spine: None,
            guides,
            correspondence: None,
            shape: LoftShape {
                style: None,
                max_degree: None,
                rebuild: None,
                ruled: None,
                closed,
                relimit: None,
                merge_tangent_faces: None,
                smoothing: None,
                section_law: None,
            },
            output: output(cut),
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        })),
        incomplete,
    ))
}

/// State the loft of each lofted protrusion or cutout whose sections are
/// stated sketches or readable edge proxies. A feature that does not read
/// keeps its unresolved operation and adds `feature.extent-unread`.
pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let feature_indices = feature_indices(&ir.design.features);
    for (object_id, function, object, end) in part_functions(cluster, types, listed, |function| {
        matches!(function, LOFT_FUNCTION | LOFT_CUTOUT_FUNCTION)
    }) {
        let id = feature_id(object_id);
        let cut = function == LOFT_CUTOUT_FUNCTION;
        match loft(cluster, types, ir, &object, end, cut, losses) {
            Ok((operation, incomplete)) => {
                let extent_unread = matches!(&operation, FeatureOperation::Loft(loft)
                    if loft.shape.closed.is_none()
                        && names_extent(&object, end, loft.sections.len()));
                if let Some(feature) = feature_indices
                    .get(&id)
                    .and_then(|&index| ir.design.features.get_mut(index))
                {
                    if extent_unread || incomplete {
                        feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
                    }
                    feature.definition.operation = operation;
                }
                if extent_unread {
                    losses.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
                        "the extent objects of loft feature object {object_id:#x} state neither an open \
                         nor a closed loft"
                    )));
                }
            }
            Err(reason) => losses.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
                "the loft of feature object {object_id:#x} ({function}) does not read: {reason}; the \
                 feature stays unresolved"
            ))),
        }
    }
}

#[cfg(test)]
mod tests;
