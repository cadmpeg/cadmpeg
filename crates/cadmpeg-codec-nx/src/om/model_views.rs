// SPDX-License-Identifier: Apache-2.0
//! The named views of a `model` section, and the view that the display showed
//! at the last save (`siemens_nx.md` §7.1).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;

use cadmpeg_ir::math::Vector3;

use super::field_forms::{read_link, read_list, read_string, FieldString, Link, NO_OBJECT};
use super::model_objects::{parse_matrix, read_om_scalar, read_saves, ModelObjectTable};
use super::number_token::{read_index, read_number, read_short};
use super::TypeDefinition;

const VIEW_CLASS: &str = "UGS::VIEW_base";
const DEFAULT_ROW_CLASS: &str = "UGS::RM_creation_display_data";
const NAME_CLASS: &str = "UGS::NAMREC";
const LAYOUT_PLACE_CLASS: &str = "UGS::LAYOUT_member_view";

const VIEW_TYPE: i64 = 60;
const LAYOUT_TYPE: i64 = 61;
const MODEL_VIEW: i64 = 7;
const SECTION_VIEW: i64 = 17;
/// The state of an object that the part has now.
const PRESENT: i64 = 3;

const NAME_AREA: i64 = 0x7_0166;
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
    let section = table.map(|table| Section { table, classes });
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
        .filter(|&&index| !section.is_absent(index))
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
    let section = Section { table, classes };
    let (layouts, complete) = section.chain(&section.chain_heads()?, LAYOUT_TYPE);
    complete.then_some(())?;
    let mut caches = Vec::new();
    for layout in layouts {
        caches.extend(section.layout(layout)?.caches);
    }
    caches.into_iter().min()
}

struct Section<'a> {
    table: &'a ModelObjectTable<'a>,
    classes: &'a [TypeDefinition<'a>],
}

struct Layout {
    caches: Vec<usize>,
    /// Whether it is the layout of the drawing sheets.
    sheets: bool,
}

/// The fields that every object with a type number starts with.
struct Head {
    name: Option<String>,
    matrix: Option<usize>,
    kind: i64,
    subtype: i64,
    state: i64,
}

impl<'a> Section<'a> {
    fn record(&self, index: usize) -> Option<Fields<'a>> {
        let (bytes, source_offset) = self.table.object(index)?;
        Some(Fields {
            bytes,
            source_offset,
            at: 0,
            own: index,
            classes: self.classes,
        })
    }

    /// The first object of each type, from the part record. The first link of
    /// the section names that record.
    fn chain_heads(&self) -> Option<Vec<(i64, usize)>> {
        let mut fields = self.record(target(self.record(0)?.link()?)?)?;
        fields.read(read_saves)?;
        let heads = fields.list(Fields::link)?;
        fields.list(|row| {
            (row.class()? == DEFAULT_ROW_CLASS).then_some(())?;
            for _ in 0..3 {
                row.read(read_number)?;
            }
            for _ in 0..2 {
                row.read(read_short)?;
            }
            row.byte()
        })?;
        for _ in 0..3 {
            fields.link()?;
        }
        let types = fields.list(|types| types.read(read_number))?;
        (types.len() == heads.len()).then_some(())?;
        types
            .into_iter()
            .zip(heads)
            .map(|(kind, head)| Some((kind, target(head)?)))
            .collect()
    }

    /// The objects of one type, each of which links to the next, and whether
    /// the last of them ends the chain.
    fn chain(&self, heads: &[(i64, usize)], kind: i64) -> (Vec<usize>, bool) {
        let mut records = Vec::new();
        let mut seen = BTreeSet::new();
        let mut next = heads
            .iter()
            .find_map(|&(listed, head)| (listed == kind).then_some(head));
        while let Some(index) = next {
            if !seen.insert(index) {
                return (records, false);
            }
            records.push(index);
            let link = self.record(index).and_then(|mut fields| {
                fields.read(read_saves)?;
                fields.link()
            });
            next = match link {
                Some(Link::Record(index)) => Some(index),
                Some(Link::Null) => None,
                Some(Link::Row) | None => return (records, false),
            };
        }
        (records, true)
    }

    /// Whether the object is a view that the part does not have now.
    fn is_absent(&self, index: usize) -> bool {
        self.record(index)
            .and_then(|mut fields| fields.head())
            .is_some_and(|head| head.kind == VIEW_TYPE && head.state != PRESENT)
    }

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
        let (matrix, _) = self.table.object(head.matrix?)?;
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

/// The object of the section that `link` names.
fn target(link: Link) -> Option<usize> {
    match link {
        Link::Record(index) => Some(index),
        Link::Null | Link::Row => None,
    }
}

/// The fields of one object, from its first byte.
struct Fields<'a> {
    bytes: &'a [u8],
    source_offset: u64,
    at: usize,
    own: usize,
    classes: &'a [TypeDefinition<'a>],
}

impl<'a> Fields<'a> {
    fn read<T>(&mut self, read: impl FnOnce(&'a [u8], &mut usize) -> Option<T>) -> Option<T> {
        read(self.bytes, &mut self.at)
    }

    fn byte(&mut self) -> Option<u8> {
        let byte = *self.bytes.get(self.at)?;
        self.at = self.at.checked_add(1)?;
        Some(byte)
    }

    fn link(&mut self) -> Option<Link> {
        let own = self.own;
        self.read(|bytes, at| read_link(bytes, at, own))
    }

    /// The class of a held object.
    fn class(&mut self) -> Option<&'a str> {
        let ordinal = self.read(read_index)?;
        Some(self.classes.get(ordinal)?.name)
    }

    fn scalars<const N: usize>(&mut self) -> Option<[f64; N]> {
        let mut values = [0.0; N];
        for value in &mut values {
            *value = self.read(read_om_scalar)?;
        }
        Some(values)
    }

    fn list<T>(&mut self, mut item: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        let mut items = Vec::new();
        for _ in 0..self.read(read_list)? {
            items.push(item(self)?);
        }
        Some(items)
    }

    fn head(&mut self) -> Option<Head> {
        self.read(read_saves)?;
        self.link()?;
        let (mut name, mut matrix) = (None, None);
        // The classes of a chain stand before the fields of its last object.
        for option in self.chain_classes()?.into_iter().rev() {
            (option == "UGS::OM::OptPointerValue").then_some(())?;
            (self.link()? == Link::Row).then_some(())?;
            for area in self.chain_classes()?.into_iter().rev() {
                let id = self.read(read_number)?;
                match area {
                    "UGS::RM_one_link_record_area" => {
                        let link = self.link()?;
                        if id == MATRIX_AREA {
                            matrix = target(link);
                        }
                    }
                    "UGS::RM_link_record_area" => {
                        self.list(Self::link)?;
                    }
                    "UGS::RM_one_complex_record_area" => {
                        (self.class()? == NAME_CLASS).then_some(())?;
                        let text = match self.read(read_string)? {
                            FieldString::Empty => "",
                            FieldString::Own(text) => std::str::from_utf8(text).ok()?,
                            FieldString::Listed => return None,
                        };
                        self.read(read_number)?;
                        if id == NAME_AREA {
                            name = Some(text.to_owned());
                        }
                    }
                    "UGS::RM_one_int_record_area" => {
                        self.read(read_number)?;
                    }
                    "UGS::RM_int_record_area" => {
                        self.list(|items| items.read(read_number))?;
                    }
                    "UGS::RM_double_record_area" => {
                        self.list(Self::scalars::<1>)?;
                    }
                    _ => return None,
                }
            }
        }
        let kind = self.read(read_short)?;
        let subtype = self.read(read_short)?;
        let state = self.read(read_short)?;
        self.read(read_short)?;
        Some(Head {
            name,
            matrix,
            kind,
            subtype,
            state,
        })
    }

    fn chain_classes(&mut self) -> Option<Vec<&'a str>> {
        let mut classes = Vec::new();
        while *self.bytes.get(self.at)? != NO_OBJECT {
            classes.push(self.class()?);
        }
        self.byte()?;
        Some(classes)
    }
}

#[cfg(test)]
mod tests;
