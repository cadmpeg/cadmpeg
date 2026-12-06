// SPDX-License-Identifier: Apache-2.0
//! Select graph rows in source order by whether their identities are kept.

use cadmpeg_ir::attributes::AttributeTarget;

/// Whether `keep` keeps the owner of each of `rows`, in order.
pub(super) fn row_mask<T>(rows: &[T], keep: impl Fn(&T) -> bool) -> Vec<bool> {
    rows.iter().map(keep).collect()
}

fn target_selected(target: &AttributeTarget, keep: &impl Fn(&str) -> bool) -> bool {
    let id = match target {
        AttributeTarget::Document => return true,
        AttributeTarget::Body(id) => id.as_str(),
        AttributeTarget::Face(id) => id.as_str(),
        AttributeTarget::Shell(id) => id.as_str(),
        AttributeTarget::Loop(id) => id.as_str(),
        AttributeTarget::Coedge(id) => id.as_str(),
        AttributeTarget::Edge(id) => id.as_str(),
        AttributeTarget::Vertex(id) => id.as_str(),
        AttributeTarget::Region(id) => id.as_str(),
        AttributeTarget::Surface(id) => id.as_str(),
        AttributeTarget::Curve(id) => id.as_str(),
        AttributeTarget::Point(id) => id.as_str(),
        AttributeTarget::Feature(id) => id.as_str(),
        AttributeTarget::Sketch(id) => id.as_str(),
        AttributeTarget::Parameter(id) => id.as_str(),
        AttributeTarget::ProductDefinition(id) => id.as_str(),
        AttributeTarget::Occurrence(id) => id.as_str(),
        AttributeTarget::Tessellation(id) => id.as_str(),
        AttributeTarget::Record { id, .. } => id.as_str(),
        AttributeTarget::Pmi(id) => id.as_str(),
        AttributeTarget::Drawing(id) => id.as_str(),
        AttributeTarget::Configuration(id) => id.as_str(),
    };
    keep(id)
}

/// Whether `keep` keeps the target of each of `rows`, in order. A link to
/// the document is kept.
pub(super) fn link_mask<T>(
    rows: &[T],
    keep: &impl Fn(&str) -> bool,
    target: impl Fn(&T) -> &AttributeTarget,
) -> Vec<bool> {
    rows.iter()
        .map(|row| target_selected(target(row), keep))
        .collect()
}

/// Keeps the rows of `rows` that `mask` marks, in order.
pub(super) fn retain_masked<T>(rows: &mut Vec<T>, mask: Vec<bool>) {
    let mut mask = mask.into_iter();
    rows.retain(|_| mask.next().unwrap_or(false));
}

#[cfg(test)]
mod tests;
