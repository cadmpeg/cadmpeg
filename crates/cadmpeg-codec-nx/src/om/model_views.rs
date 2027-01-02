// SPDX-License-Identifier: Apache-2.0
//! The named views of a `model` section, and the view that the display showed
//! at the last save (`siemens_nx.md` §7.1).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::math::Vector3;

use super::model_objects::{parse_matrix, ModelObjectTable};
use super::number_token::{read_number, read_short};
use super::object_fields::{target, Objects, Section};
use super::TypeDefinition;

const VIEW_CLASS: &str = "UGS::VIEW_base";
const LAYOUT_PLACE_CLASS: &str = "UGS::LAYOUT_member_view";

const VIEW_TYPE: i64 = 60;
const LAYOUT_TYPE: i64 = 61;
const MODEL_VIEW: i64 = 7;
const SECTION_VIEW: i64 = 17;

const MATRIX_AREA: i64 = 0x4001_0061;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ViewKind {
    Model,
    /// A model view that a plane cuts.
    Section,
    /// A view that is not one of the model, such as that of a drawing sheet.
    Other,
}

/// One view record. The lengths are in the unit of the part.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ModelView {
    pub(crate) source_offset: u64,
    pub(crate) name: String,
    pub(crate) kind: ViewKind,
    /// The directions to the right, up, and to the viewer.
    pub(crate) axes: [Vector3; 3],
    /// The point at the center of the view.
    pub(crate) center: Vector3,
    pub(crate) height: f64,
    /// From the center to the front of the view volume.
    pub(crate) depth: f64,
    /// Whether the display showed the view at the last save.
    pub(crate) shown: bool,
}

/// The views of a `model` section.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ModelViews {
    pub(crate) views: Vec<ModelView>,
    /// The number of view records that do not read. A view that the part does
    /// not have now is none of them.
    pub(crate) unread: usize,
    /// Whether the chain of view records reads to its end.
    pub(crate) complete: bool,
}

/// Reads the views of a section, whose object table can be missing. `None` for
/// a section without a view class.
pub(crate) fn model_views(
    table: Option<&ModelObjectTable<'_>>,
    classes: &[TypeDefinition<'_>],
) -> Option<ModelViews> {
    classes.iter().find(|class| class.name == VIEW_CLASS)?;
    let section = table.map(|table| Section {
        objects: Objects::Model(table),
        classes,
    });
    let Some((section, heads)) = section.and_then(|section| {
        let heads = section.chain_heads()?;
        Some((section, heads))
    }) else {
        return Some(ModelViews {
            views: Vec::new(),
            unread: 0,
            complete: false,
        });
    };
    let (records, complete) = section.chain(&heads, VIEW_TYPE);
    let shown = section.shown_view(&section.chain(&heads, LAYOUT_TYPE).0);
    let views = records
        .iter()
        .filter(|&&index| !section.is_absent(index, VIEW_TYPE))
        .map(|&index| section.view(index, shown == Some(index)))
        .collect::<Vec<_>>();
    Some(ModelViews {
        unread: views.iter().filter(|view| view.is_none()).count(),
        views: views.into_iter().flatten().collect(),
        complete,
    })
}

/// The place of the first cache of a layout. `None` if a layout does not read,
/// or if no layout has a cache.
pub(crate) fn first_layout_cache(
    table: &ModelObjectTable<'_>,
    classes: &[TypeDefinition<'_>],
) -> Option<usize> {
    let section = Section {
        objects: Objects::Model(table),
        classes,
    };
    let (layouts, complete) = section.chain(&section.chain_heads()?, LAYOUT_TYPE);
    complete.then_some(())?;
    let mut caches = Vec::new();
    for layout in layouts {
        caches.extend(section.layout(layout)?.caches);
    }
    caches.into_iter().min()
}

struct Layout {
    caches: Vec<usize>,
    /// Whether it is the layout of the drawing sheets.
    sheets: bool,
}

impl Section<'_> {
    fn view(&self, index: usize, shown: bool) -> Option<ModelView> {
        let mut fields = self.record(index)?;
        let head = fields.head()?;
        (head.kind == VIEW_TYPE).then_some(())?;
        // The line font and width, the color, and the layer.
        fields.read(read_number)?;
        fields.read(read_short)?;
        fields.read(read_short)?;
        let origin = fields.scalars::<3>()?;
        let [_, _, bottom, top, _, front] = fields.scalars::<6>()?;
        let height = top - bottom;
        (height > 0.0 && front >= 0.0).then_some(())?;
        let (matrix, _) = self
            .objects
            .object(target(*head.area(MATRIX_AREA).first()?)?)?;
        let axes = parse_matrix(matrix)?;
        let [right, up, viewer] = axes;
        let [x, y, z] = origin;
        let along = |component: fn(Vector3) -> f64| {
            -(component(right) * x + component(up) * y + component(viewer) * z)
        };
        let center = Vector3::new(
            along(|axis| axis.x),
            along(|axis| axis.y),
            along(|axis| axis.z),
        );
        Some(ModelView {
            source_offset: fields.source_offset,
            name: head.name?,
            kind: match head.subtype {
                MODEL_VIEW => ViewKind::Model,
                SECTION_VIEW => ViewKind::Section,
                _ => ViewKind::Other,
            },
            axes,
            center,
            height,
            depth: front,
            shown,
        })
    }

    /// The view in the cache of the one model layout that has a cache.
    fn shown_view(&self, layouts: &[usize]) -> Option<usize> {
        super::unique_candidate(layouts.iter().filter_map(|&layout| {
            let mut cache = self.record(self.model_layout_cache(layout)?)?;
            cache.link()?;
            target(cache.link()?)
        }))
    }

    fn model_layout_cache(&self, index: usize) -> Option<usize> {
        let layout = self.layout(index)?;
        (!layout.sheets).then_some(())?;
        layout.caches.first().copied()
    }

    fn layout(&self, index: usize) -> Option<Layout> {
        let mut fields = self.record(index)?;
        (fields.head()?.kind == LAYOUT_TYPE).then_some(())?;
        fields.list(|place| {
            (place.class()? == LAYOUT_PLACE_CLASS).then_some(())?;
            place.scalars::<4>()?;
            place.link()
        })?;
        let caches = fields.list(|caches| target(caches.link()?))?;
        fields.link()?;
        fields.read(read_short)?;
        let sheets = fields.byte()? != 0;
        Some(Layout { caches, sheets })
    }
}

#[cfg(test)]
mod tests;
