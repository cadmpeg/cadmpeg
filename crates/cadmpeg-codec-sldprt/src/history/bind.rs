// SPDX-License-Identifier: Apache-2.0
//! Sketch binding for history nodes.

use crate::design_read::nodes::{Node, Profile, Role};
use crate::records::FeatureHistory;
use crate::sole::sole;
use cadmpeg_core::text::NamedCount;

/// Bind each sketch feature to the one sketch of its name, and a feature without a sketch of its
/// own to the feature whose sketch it reuses. `reused` gives the name of that feature where the
/// object of the reuse names it. Else the name and the record of the reuse show it.
pub(crate) fn bind_unique_sketch_feature<'a>(
    nodes: &mut [Node],
    sketches: &[crate::design_read::sketches::Sketch],
    histories: &[FeatureHistory],
    reused: impl Fn(&str) -> Option<&'a str>,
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
        let Some(sketch) = sole(
            sketches
                .iter()
                .filter(|sketch| sketch.name.as_deref() == Some(name)),
        ) else {
            continue;
        };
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
        let name = nodes[index].name.as_deref();
        let stated = name.and_then(&reused);
        let Some(base_name) = stated.or_else(|| name.and_then(sketch_alias_base_name)) else {
            continue;
        };
        let alias = native_features.get(nodes[index].native_ref.as_str());
        let Some(base) = sole(sketch_nodes.iter().copied().filter(|&base| {
            nodes[base].name.as_deref() == Some(base_name)
                && (stated.is_some()
                    || alias
                        .zip(native_features.get(nodes[base].native_ref.as_str()))
                        .is_some_and(|(alias, base)| repeats_sketch_record(alias, base)))
        })) else {
            continue;
        };
        let dependency = nodes[base].id.clone();
        nodes[index].references.push(dependency);
        if bound.iter().any(|(index, _)| *index == base) {
            nodes[index].repeats = Some(nodes[base].id.clone());
        }
    }
}

pub(crate) fn repeats_sketch_record(
    alias: &crate::records::Feature,
    base: &crate::records::Feature,
) -> bool {
    let compatible_class = alias.input_class == base.input_class
        || (alias.input_class.is_none()
            && base.input_class.as_deref() == Some("moProfileFeature_c")
            && crate::records::is_dissected_profile_feature(alias));
    alias.xml_tag == base.xml_tag
        && compatible_class
        && alias.parameters == base.parameters
        && alias.content == base.content
}

pub(crate) fn sketch_alias_base_name(name: &str) -> Option<&str> {
    let (base, suffix) = name.rsplit_once('<')?;
    let ordinal = suffix.strip_suffix('>')?;
    (!base.is_empty() && !ordinal.is_empty() && ordinal.bytes().all(|byte| byte.is_ascii_digit()))
        .then_some(base)
}

/// The records of the features that list the record `child` among their children.
fn parents<'a>(child: &'a str, histories: &'a [FeatureHistory]) -> impl Iterator<Item = &'a str> {
    let features = histories.iter().flat_map(|history| &history.features);
    let mut own = features.clone();
    let source = own.find(|feature| feature.id == child);
    let source = source.and_then(crate::records::Feature::source_value);
    let holding = features.filter(move |feature| {
        let children = feature.properties.get("DissectableChildren");
        let mut children = children
            .into_iter()
            .flat_map(|children| children.split(','));
        source.is_some_and(|source| {
            children.any(|child| child.trim().parse().is_ok_and(|child: u32| source == child))
        })
    });
    holding.map(|feature| feature.id.as_str())
}

/// One note naming the sketch features that take every contour of the sketch that they reuse.
/// `chosen` says whether the walk read the contours that the sketch feature of a name takes; an
/// extrude or a revolve of such a feature takes those.
pub(crate) fn reused_contours_note(
    nodes: &[Node],
    histories: &[FeatureHistory],
    chosen: impl Fn(&str) -> bool,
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
        .filter(|node| {
            let taken = |profile: &Profile| *profile == Profile::Record(node.native_ref.clone());
            let applied = nodes.iter().any(|user| {
                matches!(&user.role, Role::Extrude(profile) | Role::Revolve(profile)
                    if taken(profile))
            });
            let swept = nodes
                .iter()
                .any(|user| matches!(&user.role, Role::Sweep { profile, .. } if taken(profile)));
            // A loft or another feature lists its profile among its children only.
            let elsewhere = parents(&node.native_ref, histories).any(|parent| {
                let mut nodes = nodes.iter();
                let parent = nodes.find(|node| node.native_ref == parent);
                parent.is_some_and(|parent| {
                    !matches!(parent.role, Role::Extrude(_) | Role::Revolve(_))
                })
            });
            let reads = applied && node.name.as_deref().is_some_and(&chosen);
            !reads || swept || elsewhere
        })
        .map(|node| node.id.as_str());
    let reused = NamedCount::of(reused);
    (!reused.is_empty()).then(|| {
        crate::loss::SldprtLossCode::SketchReuseContoursAssumed.note(format!(
            "{} sketch feature(s) reuse the contours of another sketch through a contour chooser that the decoder does not read; each takes every contour of that sketch: {reused}",
            reused.count()
        ))
    })
}
