// SPDX-License-Identifier: Apache-2.0
//! Sketch binding for history nodes.

use crate::design_read::nodes::{Node, Role};
use crate::records::FeatureHistory;
/// Bind each sketch feature to the only sketch of its name, or the only sketch
/// feature to the only sketch, and identify features that repeat it.
pub(crate) fn bind_unique_sketch_feature(
    nodes: &mut [Node],
    sketches: &[crate::design_read::sketches::Sketch],
    histories: &[FeatureHistory],
) {
    let native_features = crate::records::HistoryFeatures::new(histories);
    let sketch_nodes = nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| matches!(node.role, Role::Sketch(_)))
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    let mut bound = Vec::new();
    for &index in &sketch_nodes {
        let Some(name) = nodes[index].name.as_deref() else {
            continue;
        };
        if sketch_nodes
            .iter()
            .filter(|other| nodes[**other].name.as_deref() == Some(name))
            .count()
            != 1
        {
            continue;
        }
        let mut matches = sketches
            .iter()
            .filter(|sketch| sketch.name.as_deref() == Some(name));
        let Some(sketch) = matches.next() else {
            continue;
        };
        if matches.next().is_some() {
            continue;
        }
        bound.push((index, sketch));
    }
    if bound.is_empty() {
        if let ([index], [sketch]) = (sketch_nodes.as_slice(), sketches) {
            bound.push((*index, sketch));
        }
    }
    for &(index, sketch) in &bound {
        nodes[index].role = Role::Sketch(Some(sketch.id.clone()));
    }
    // A sketch that reuses another sketch's contours can hold no geometry of
    // its own.
    let profileless = |node: &Node| {
        matches!(&node.role, Role::Sketch(Some(id)) if sketches
            .iter()
            .find(|sketch| &sketch.id == id)
            .is_some_and(|sketch| sketch.profiles.is_empty()))
    };
    for &index in &sketch_nodes {
        if !nodes[index].is_unbound_sketch() && !profileless(&nodes[index]) {
            continue;
        }
        let Some(base_name) = nodes[index]
            .name
            .as_deref()
            .and_then(sketch_alias_base_name)
        else {
            continue;
        };
        let alias = native_features.get(nodes[index].native_ref.as_str());
        let mut candidates = sketch_nodes.iter().copied().filter(|&base| {
            nodes[base].name.as_deref() == Some(base_name)
                && alias
                    .zip(native_features.get(nodes[base].native_ref.as_str()))
                    .is_some_and(|(alias, base)| repeats_sketch_record(alias, base))
        });
        let Some(base) = candidates.next() else {
            continue;
        };
        if candidates.next().is_some() {
            continue;
        }
        let dependency = nodes[base].id.clone();
        nodes[index].references.push(dependency);
        if bound.iter().any(|(index, _)| *index == base) {
            nodes[index].repeats = Some(nodes[base].id.clone());
        }
    }
}

/// Whether the sketch record `alias` repeats the record `base`: both have the
/// same XML element tag, feature-input class, parameters, and content.
pub(crate) fn repeats_sketch_record(
    alias: &crate::records::Feature,
    base: &crate::records::Feature,
) -> bool {
    let compatible_class = alias.input_class == base.input_class
        || (alias.input_class.is_none()
            && base.input_class.as_deref() == Some("moProfileFeature_c")
            && crate::resolved_features::component_paths::is_dissected_profile_feature(alias));
    alias.xml_tag == base.xml_tag
        && compatible_class
        && alias.parameters == base.parameters
        && alias.content == base.content
}

/// The base name of a sketch alias `<base><n>`, for decimal `n`.
pub(crate) fn sketch_alias_base_name(name: &str) -> Option<&str> {
    let (base, suffix) = name.rsplit_once('<')?;
    let ordinal = suffix.strip_suffix('>')?;
    (!base.is_empty() && !ordinal.is_empty() && ordinal.bytes().all(|byte| byte.is_ascii_digit()))
        .then_some(base)
}

/// The note naming each sketch feature that repeats another sketch while its
/// own sketch closes no profile: it takes every contour of the sketch it
/// repeats, where its contour chooser can take some of them.
pub(crate) fn reused_contours_note(
    nodes: &[Node],
    sketches: &[crate::design_read::sketches::Sketch],
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    let reused = nodes
        .iter()
        .filter(|node| node.repeats.is_some())
        .filter(|node| {
            matches!(&node.role, Role::Sketch(Some(id)) if sketches
                .iter()
                .any(|sketch| &sketch.id == id && sketch.profiles.is_empty()))
        })
        .map(|node| node.id.as_str())
        .collect::<Vec<_>>();
    (!reused.is_empty()).then(|| {
        crate::loss::SldprtLossCode::SketchReuseContoursAssumed.note(format!(
            "{} sketch feature(s) reuse the contours of another sketch through a contour chooser that the decoder does not read; each takes every contour of that sketch: {}",
            reused.len(),
            reused.join(", ")
        ))
    })
}
