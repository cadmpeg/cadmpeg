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
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::swept::{Guide, Loft, LoftShape, Section, SectionForm};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;

use crate::extents::{double_slot, is, output, profile_selection, slot, PART_CLASS};
use crate::features::{feature_id, function_span, Kind, Listed};
use crate::layout::loft_slots;
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, Object, TypeTable};
use crate::sketches::loft_guides::loft_guides;
use crate::sketches::{loft_section_words, stated_sketch, LOFT_FUNCTION, LOFT_SECTION_STRIDE};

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
    owner: &FeatureId,
    object: &Object<'_>,
    end: usize,
    losses: &mut Vec<LossNote>,
) -> Result<FeatureOperation, String> {
    let mut sections = Vec::new();
    for word in loft_section_words(cluster, types, object, end) {
        let profile = word.map_err(|()| "the feature block holds no section slot".to_owned())?;
        let sketch = stated_sketch(ir, owner, profile, "section")?;
        sections.push(Section {
            form: SectionForm::Profile(profile_selection(&sketch)?),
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
    let mut guides = Vec::new();
    let stored = loft_guides(cluster, types, object, end, sections.len());
    for word in stored.words {
        let profile = word.map_err(|()| "the guide list does not read".to_owned())?;
        let sketch = stated_sketch(ir, owner, profile, "guide")?;
        guides.push(Guide {
            path: profile_selection(&sketch)?,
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
    Ok(FeatureOperation::Loft(Box::new(Loft {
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
        output: output(false),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    })))
}

/// State the loft of each lofted protrusion whose sections are stated
/// sketches. A feature that does not read keeps its unresolved operation and
/// adds `feature.extent-unread`.
pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    for entry in listed {
        let Kind::Function(Some(function)) = &entry.kind else {
            continue;
        };
        if function != LOFT_FUNCTION {
            continue;
        }
        let Some(object) = cluster.object(entry.object) else {
            continue;
        };
        if types.class_name(object.form, object.flags) != Some(PART_CLASS) {
            continue;
        }
        let Some((_, end)) = function_span(&object) else {
            continue;
        };
        let id = feature_id(entry.object);
        match loft(cluster, types, ir, &id, &object, end, losses) {
            Ok(operation) => {
                let extent_unread = matches!(&operation, FeatureOperation::Loft(loft)
                    if loft.shape.closed.is_none()
                        && names_extent(&object, end, loft.sections.len()));
                if let Some(feature) = ir.design.features.iter_mut().find(|f| f.id == id) {
                    if extent_unread {
                        feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
                    }
                    feature.definition.operation = operation;
                }
                if extent_unread {
                    losses.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
                        "the extent objects of loft feature object {:#x} state neither an open \
                         nor a closed loft",
                        entry.object
                    )));
                }
            }
            Err(reason) => losses.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
                "the loft of feature object {:#x} ({function}) does not read: {reason}; the \
                 feature stays unresolved",
                entry.object
            ))),
        }
    }
}

#[cfg(test)]
mod tests;
