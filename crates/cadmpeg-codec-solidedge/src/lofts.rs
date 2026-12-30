// SPDX-License-Identifier: Apache-2.0
//! Lofted protrusions (`docs/formats/solidedge.md` §5.3): a
//! `JMLoftedProtrusionFunction` feature names its section profiles in loft
//! order, stated as a loft through the section sketches.
//!
//! The guide curves and the closed option follow §5.3. A feature with fewer
//! than two stated sections stays unresolved and adds
//! `feature.extent-unread`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::swept::{Guide, Loft, LoftShape, Section};
use cadmpeg_ir::design::selection::{Anchor, OrderedSelection, Picks, Selection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;

use crate::extents::{output, slot, FeatureSlots};
use crate::feature_list::{feature_id, project_part_functions, Listed};
use crate::layout::loft_slots;
use crate::loss::SolidEdgeLossCode;
use crate::proxy::{edge_selection, PROXY_CLASS};
use crate::psm::{Cluster, Object, TypeTable};
use crate::sketches::loft_guides::loft_guides;
use crate::sketches::{
    loft_section_words, profiles_selection, LOFT_CUTOUT_FUNCTION, LOFT_FUNCTION,
    LOFT_SECTION_STRIDE,
};
use crate::slots::is;
use crate::slots::ScalarSlot::Double;

const MIN_SECTIONS: usize = 2;
/// Bytes from the end of the function name to the two extent slots of a loft
/// with no section; each section adds [`LOFT_SECTION_STRIDE`] (§5.3).
const FIRST_EXTENT_AFTER_NAME_BASE: usize = loft_slots::FIRST_EXTENT;
const SECOND_EXTENT_AFTER_NAME_BASE: usize = loft_slots::SECOND_EXTENT;
/// The extent values of an open and of a closed loft (§5.3).
const EXTENT_OPEN: f64 = 44.0;
const EXTENT_CLOSED: f64 = 47.0;

fn names_extent(object: &Object<'_>, end: usize, sections: usize) -> bool {
    let Some(span) = sections.checked_mul(LOFT_SECTION_STRIDE) else {
        return false;
    };
    [FIRST_EXTENT_AFTER_NAME_BASE, SECOND_EXTENT_AFTER_NAME_BASE]
        .into_iter()
        .filter_map(|base| base.checked_add(span))
        .any(|after| slot(object, end, after).is_ok_and(|id| id != 0))
}

pub(crate) fn closed(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    sections: usize,
    bases: [usize; 2],
) -> Option<bool> {
    let span = sections.checked_mul(LOFT_SECTION_STRIDE)?;
    let slots = FeatureSlots::new(cluster, types, object, end);
    let value = |base: usize| {
        slots
            .scalar(base.checked_add(span)?, "loft extent", Double)
            .ok()
    };
    let first = value(bases[0])?;
    let second = value(bases[1])?;
    if is(first, EXTENT_CLOSED) && is(second, EXTENT_CLOSED) {
        Some(true)
    } else if is(first, EXTENT_OPEN) && is(second, EXTENT_OPEN) {
        Some(false)
    } else {
        None
    }
}

pub(crate) struct Operands {
    pub(crate) sections: Vec<Section>,
    guides: Vec<Guide>,
    pub(crate) incomplete: bool,
}

pub(crate) fn operands(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    cut: bool,
    select: impl Fn(u32, &str) -> Result<OrderedSelection, String>,
    losses: &mut Vec<LossNote>,
) -> Result<Operands, String> {
    let mut sections = Vec::new();
    let mut section_losses = Vec::new();
    let mut readable_sections = 0_usize;
    let mut incomplete = false;
    let mut proxy_sections = 0_usize;
    for word in loft_section_words(cluster, types, object, end) {
        let unread_slot =
            |reason: String, section_losses: &mut Vec<LossNote>, incomplete: &mut bool| {
                *incomplete = true;
                section_losses.push(SolidEdgeLossCode::FeatureSelectionUnread.note(format!(
                    "loft feature object {:#x}: {reason}; the loft keeps its other sections",
                    object.id
                )));
                Selection::new(Anchor::Input, Picks::Unread)
            };
        let Ok(profile) = word else {
            sections.push(Section::of(unread_slot(
                "the feature block holds no section slot".to_owned(),
                &mut section_losses,
                &mut incomplete,
            )));
            continue;
        };
        let selection = if let Some(proxy) = cluster.object_of_class(types, profile, PROXY_CLASS) {
            let (selection, stated) = edge_selection(&proxy);
            if matches!(selection.picks, Picks::Unread) {
                sections.push(Section::of(unread_slot(
                    "the section proxy stores no readable edge".to_owned(),
                    &mut section_losses,
                    &mut incomplete,
                )));
                continue;
            }
            if !stated {
                incomplete = true;
                section_losses.push(SolidEdgeLossCode::FeatureSelectionUnread.note(format!(
                    "loft feature object {:#x}: a record of section proxy {profile:#x} does not read",
                    object.id
                )));
            }
            proxy_sections = proxy_sections
                .checked_add(1)
                .ok_or_else(|| "the loft section count overflowed".to_owned())?;
            selection
        } else {
            match select(profile, "section") {
                Ok(selection) => selection,
                Err(reason) => {
                    sections.push(Section::of(unread_slot(
                        reason,
                        &mut section_losses,
                        &mut incomplete,
                    )));
                    continue;
                }
            }
        };
        readable_sections = readable_sections
            .checked_add(1)
            .ok_or_else(|| "the loft section count overflowed".to_owned())?;
        sections.push(Section::of(selection));
    }
    if sections.len() < MIN_SECTIONS || readable_sections == 0 {
        return Err(format!(
            "the feature names {readable_sections} readable section profile(s) out of {}",
            sections.len()
        ));
    }
    losses.extend(section_losses);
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
        let path = word
            .map_err(|()| "the guide list does not read to its end".to_owned())
            .and_then(|profile| select(profile, "guide"));
        match path {
            Ok(path) => guides.push(Guide::new(path)),
            Err(reason) => {
                incomplete = true;
                losses.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
                    "loft feature object {:#x}: {reason}; the loft states its sections and its \
                     other guides",
                    object.id
                )));
            }
        }
    }
    if stored.assumed {
        losses.push(SolidEdgeLossCode::FeatureLoftGuidesAssumed.note(format!(
            "loft feature object {:#x}: the profiles that an operand list after the sections names are assumed to be guide curves",
            object.id
        )));
    }
    Ok(Operands {
        sections,
        guides,
        incomplete,
    })
}

pub(crate) fn operation(
    operands: Operands,
    closed: Option<bool>,
    output: cadmpeg_ir::design::options::SolidOutput,
) -> FeatureOperation {
    FeatureOperation::Loft(Box::new(Loft {
        sections: operands.sections,
        guides: operands.guides,
        ..Loft::new(
            LoftShape {
                closed: closed.map(Dimension::Literal),
                ..LoftShape::new()
            },
            output,
        )
    }))
}

pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    project_part_functions(
        cluster,
        types,
        listed,
        |function| matches!(function, LOFT_FUNCTION | LOFT_CUTOUT_FUNCTION),
        ir,
        losses,
        |_, function, object, end, ir, losses| {
            let object_id = object.id;
            let cut = function == LOFT_CUTOUT_FUNCTION;
            let owner = &feature_id(object_id);
            let select = |profile, what: &str| {
                profiles_selection(ir, cluster, types, owner, &[profile], false, what)
            };
            let operands = operands(cluster, types, object, end, cut, select, losses)
                .map_err(|reason| (
                    SolidEdgeLossCode::FeatureExtentUnread,
                    format!("the loft of feature object {object_id:#x} ({function}) does not read: {reason}; the feature stays unresolved"),
                ))?;
            let incomplete = operands.incomplete;
            let closed = closed(
                cluster,
                types,
                object,
                end,
                operands.sections.len(),
                [FIRST_EXTENT_AFTER_NAME_BASE, SECOND_EXTENT_AFTER_NAME_BASE],
            );
            let operation = operation(operands, closed, output(cut));
            let extent_unread = matches!(&operation, FeatureOperation::Loft(loft)
                if loft.shape.closed.is_none()
                    && names_extent(object, end, loft.sections.len()));
            if extent_unread {
                losses.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
                    "the extent objects of loft feature object {object_id:#x} state neither an open \
                     nor a closed loft"
                )));
            }
            Ok((operation, incomplete || extent_unread))
        },
    );
}

#[cfg(test)]
mod tests;
