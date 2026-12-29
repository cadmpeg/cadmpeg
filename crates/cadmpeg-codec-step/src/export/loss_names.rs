// SPDX-License-Identifier: Apache-2.0
//! The names by which a loss calls the records that it reports.

use std::collections::BTreeMap;

use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::selection::{OccurrencePath, StepRef};
use cadmpeg_ir::presentation::PresentationItem;
use cadmpeg_ir::references::InstanceTarget;

fn occurrence_path(path: &OccurrencePath) -> String {
    let steps = path
        .0
        .iter()
        .map(|step| match &step.occurrence {
            StepRef::Occurrence(id) => id.as_str().to_owned(),
            StepRef::Native(name) => match &name.value {
                NativeNameValue::Text(text) => format!("{}:{}", name.codec.as_str(), text.as_str()),
                NativeNameValue::Integers(nums) => format!("{}:{nums:?}", name.codec.as_str()),
                NativeNameValue::Bytes(_) => format!("{}:<bytes>", name.codec.as_str()),
            },
        })
        .collect::<Vec<_>>()
        .join("/");
    format!("[{steps}]")
}

/// The kind of a layer item, and its identity.
fn layer_item(item: &PresentationItem) -> (&'static str, &str) {
    match item {
        PresentationItem::Body { body } => ("body", body.as_str()),
        PresentationItem::Face { face } => ("face", face.as_str()),
        PresentationItem::Edge { edge } => ("edge", edge.as_str()),
        PresentationItem::Vertex { vertex } => ("vertex", vertex.as_str()),
        PresentationItem::Point { point } => ("point", point.as_str()),
        PresentationItem::Curve { curve } => ("curve", curve.as_str()),
        PresentationItem::Surface { surface } => ("surface", surface.as_str()),
        PresentationItem::Product { product } => ("product", product.as_str()),
        PresentationItem::Occurrence { occurrence } => ("occurrence", occurrence.as_str()),
        PresentationItem::Pmi { annotation } => ("PMI annotation", annotation.as_str()),
        PresentationItem::Tessellation { tessellation } => ("mesh", tessellation.as_str()),
        PresentationItem::PointCloud { point_cloud } => ("point cloud", point_cloud.as_str()),
        PresentationItem::Source { source_id } => ("source item", source_id.as_str()),
    }
}

/// `items` by kind, as `2 mesh (a, b), 1 point cloud (c)`.
pub(super) fn layer_items(items: &[PresentationItem]) -> String {
    let mut kinds = BTreeMap::<_, Vec<_>>::new();
    for item in items {
        let (kind, id) = layer_item(item);
        kinds.entry(kind).or_default().push(id);
    }
    let kinds = kinds
        .iter()
        .map(|(kind, ids)| format!("{} {kind} ({})", ids.len(), ids.join(", ")));
    kinds.collect::<Vec<_>>().join(", ")
}

/// `items` by kind, including occurrence path text when present.
pub(super) fn layer_item_targets(items: &[InstanceTarget<PresentationItem>]) -> String {
    let mut kinds = BTreeMap::<_, Vec<String>>::new();
    for item in items {
        let (kind, id) = layer_item(&item.entity);
        let label = match &item.path {
            Some(path) if !path.0.is_empty() => format!("{id} at {}", occurrence_path(path)),
            _ => id.to_owned(),
        };
        kinds.entry(kind).or_default().push(label);
    }
    let kinds = kinds
        .iter()
        .map(|(kind, ids)| format!("{} {kind} ({})", ids.len(), ids.join(", ")));
    kinds.collect::<Vec<_>>().join(", ")
}
