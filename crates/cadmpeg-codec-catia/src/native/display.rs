// SPDX-License-Identifier: Apache-2.0
//! Display names and display properties of the records of an object graph
//! (`catia.md` §7.3.2 and §7.4).

use std::cell::LazyCell;
use std::collections::{BTreeMap, HashMap};

use super::entity_record::CatiaEntityRecord;
use super::feature_tree::compact_entries;
use super::properties::Properties;
use super::{CatiaCatalog, CatiaNative, CatiaObjectGraph, CatiaValueBlock};
use crate::design_v11::classes::is_sketch;
use crate::sketch::geometry::{
    is_drawn_class, CENTERLINE_MARK, CONSTRUCTION_MARK, FIT_POINT_CLASS, PROJECTED_CLASSES,
};
use crate::value_block::{groups, Property};

/// `VPGlobal` bit of an explicit show attribute.
const SHOW_STATED: u8 = 0x01;
/// `VPGlobal` bit of a hidden record, read where [`SHOW_STATED`] is set.
const NO_SHOW: u8 = 0x08;

/// The attribute sets that can hold a color, in the order that selects the
/// color of a record.
const COLORED: [&str; 5] = ["VPMesh", "VPLine", "VPPoint", "VPEdge", "VPAsm"];
/// Attribute-set bit of a color, `<red:u8> <green:u8> <blue:u8>`.
const COLOR: u8 = 0x01;
/// Attribute-set bit of an opacity byte.
const OPACITY: u8 = 0x02;
/// Attribute-set bit of the symbol byte of a point.
const SYMBOL: u8 = 0x04;
/// Attribute-set bit of the line-type byte.
const LINE_TYPE: u8 = 0x08;
/// Attribute-set bit of the thickness byte.
const THICKNESS: u8 = 0x10;
/// The attribute set of the edges of a body or a set.
pub(crate) const EDGES: &str = "VPEdge";
/// The attribute set of a product component.
pub(crate) const COMPONENT: &str = "VPAsm";
/// Bit of a component's attribute set for a byte that names, by their bits,
/// the attributes that pass to the content of the component.
const PASSED: u8 = 0x20;

/// The user's name of a record: the text of its `MMAlias` facet.
pub(crate) fn alias<'c>(
    entity: &'c CatiaEntityRecord,
    catalog: &'c CatiaCatalog,
) -> Option<&'c str> {
    stated_text(&Properties::read(entity, catalog), "MMAlias")
}

/// The text of the property `name`, where it is not blank.
pub(crate) fn stated_text<'c>(properties: &Properties<'c>, name: &str) -> Option<&'c str> {
    let text = properties.text(name)?.entry.value.as_str();
    (!text.trim().is_empty()).then_some(text)
}

/// The name of a record: its alias, or else the entry of its second field
/// where that entry is not the record's class or subtype.
pub(crate) fn display_name<'c>(
    entity: &'c CatiaEntityRecord,
    catalog: &'c CatiaCatalog,
) -> Option<&'c str> {
    alias(entity, catalog).or_else(|| {
        let (class, second) = compact_entries(entity.definition_prefix(), catalog)?;
        let (class, second) = (class.value.as_str(), second.value.as_str());
        let subtype = second == class || (class, second) == ("GSMTool", "Open_body");
        (!subtype && !second.trim().is_empty()).then_some(second)
    })
}

/// The display properties of one record.
#[derive(Debug, Default)]
pub(crate) struct RecordDisplay<'n> {
    /// The explicit show state. `None` where the record states none.
    pub(crate) shown: Option<bool>,
    /// The stored colors, in the order of [`COLORED`].
    pub(crate) colors: Vec<StoredColor>,
    /// The color of the [`COMPONENT`] set.
    pub(crate) component: Option<ComponentColor>,
    /// The name of each stored property that states a look or a value that no
    /// neutral field has.
    pub(crate) unread: Vec<&'n str>,
}

/// The color of one attribute set of a record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StoredColor {
    pub(crate) set: &'static str,
    pub(crate) rgba: [u8; 4],
    /// The record has this color where a user gave it none.
    pub(crate) unchanged: bool,
}

/// The color that a product component states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ComponentColor {
    pub(crate) rgba: [u8; 4],
    /// The color passes to the content of the component.
    pub(crate) passes: bool,
}

/// Properties that mark a record and state no look. Their one value is 1.
const MARKS: [&str; 5] = [
    "CATCkeRelationVersion",
    "ContextualPart",
    "FromArtToShape",
    "FromCATPart",
    "IsRoot",
];
/// Properties that move the text of a constraint. The value zero moves none.
const TEXT_OFFSETS: [&str; 3] = [
    "center_offset",
    "vertical_callout_offset",
    "vertical_offset",
];

/// Whether `value`, which is not inline, states nothing that a user can
/// change: a null value, a mark, or a text that is not moved.
fn states_nothing(key: &str, value: &[u8]) -> bool {
    match value {
        [0x81] => true,
        [0x83..=0x86, 0x82] => MARKS.contains(&key),
        [0x87, 0xe8] => TEXT_OFFSETS.contains(&key),
        _ => false,
    }
}

/// Whether the bytes of a `VPGlobal` value other than the show state are those
/// of a record that a user did not change.
fn plain_global(value: &[u8]) -> bool {
    let other = |flags: u8| flags & !(SHOW_STATED | NO_SHOW);
    match *value {
        [flags] => other(flags) == 0,
        [flags, 0x00] => matches!(other(flags), 0x00 | 0x22),
        [flags, 0xff, 0x00] => matches!(other(flags), 0xc4 | 0xe6),
        _ => false,
    }
}

/// A record that has an attribute set, for the look that a user did not
/// change.
#[derive(Clone, Copy)]
struct Subject<'n> {
    class: &'n str,
    /// The first `MngFlgs` octet of a sketch element.
    marks: u8,
}

impl<'n> Subject<'n> {
    fn of(entity: &'n CatiaEntityRecord, catalog: &'n CatiaCatalog) -> Self {
        let class = entity
            .compact_class
            .as_ref()
            .map_or("", |class| class.name.as_str());
        let marks = if is_drawn_class(class) {
            let properties = Properties::read(entity, catalog);
            properties.octets("MngFlgs").first().copied().unwrap_or(0)
        } else {
            0
        };
        Self { class, marks }
    }

    /// The color in the attribute set `set`.
    fn color(self, set: &str) -> Option<[u8; 3]> {
        match (set, self.class) {
            ("VPLine" | "VPPoint", class) if PROJECTED_CLASSES.contains(&class) => Some(YELLOW),
            ("VPPoint", class)
                if is_drawn_class(class) && self.marks & IMPORTED_POINT_MARK != 0 =>
            {
                Some(YELLOW)
            }
            ("VPLine", EXPLICIT_AXIS) => Some(GREEN),
            ("VPLine", class) if is_sketch(class) => Some(WHITE),
            ("VPLine", class) if is_drawn_class(class) => {
                Some(if self.marks & CONSTRUCTION_MARK != 0 {
                    GRAY
                } else {
                    WHITE
                })
            }
            ("VPPoint", FIT_POINT_CLASS) => Some(WHITE),
            ("VPPoint", class) if is_drawn_class(class) => Some(GRAY),
            (EDGES, class) if FILLED_SETS.contains(&class) => Some(BLACK),
            _ => None,
        }
    }

    /// Whether `rgb` is an unchanged color in the attribute set `set`.
    fn unchanged_color(self, set: &str, rgb: [u8; 3]) -> bool {
        self.color(set) == Some(rgb)
            || (matches!(set, "VPLine" | "VPPoint")
                && is_drawn_class(self.class)
                && self.marks & (CONSTRUCTION_MARK | CENTERLINE_MARK | IMPORTED_POINT_MARK) == 0
                && rgb == BLACK)
    }

    /// The line type and the thickness.
    fn line(self) -> Option<[u8; 2]> {
        if is_drawn_class(self.class) {
            return Some(if self.marks & CONSTRUCTION_MARK != 0 {
                [3, 1]
            } else if self.marks & CENTERLINE_MARK != 0 {
                [4, 1]
            } else {
                [1, 2]
            });
        }
        match self.class {
            EXPLICIT_AXIS => Some([4, 2]),
            class if FILLED_SETS.contains(&class) => Some([1, 2]),
            _ => None,
        }
    }

    /// Whether `attributes`, without the color and an opacity beside it, state
    /// the look that a user did not change.
    fn plain(self, attributes: &[u8]) -> bool {
        let Some((flags, mut stored)) = attributes.split_first() else {
            return false;
        };
        let black = flags & COLOR != 0 && stored.get(..3) == Some(&BLACK);
        if flags & COLOR != 0 {
            stored = stored.get(3..).unwrap_or_default();
        }
        let mut next = |bit: u8| {
            if flags & bit == 0 {
                return Some(None);
            }
            let (value, rest) = stored.split_first()?;
            stored = rest;
            Some(Some(*value))
        };
        let read = (|| {
            Some((
                next(OPACITY)?,
                next(SYMBOL)?,
                [next(LINE_TYPE)?, next(THICKNESS)?],
                next(PASSED)?,
            ))
        })();
        let Some((opacity, symbol, line, passed)) = read else {
            return false;
        };
        let symbols = if self.class == FIT_POINT_CLASS {
            [8, 6]
        } else {
            [8, 8]
        };
        let plain_line = line == [None; 2]
            || self.line().is_some_and(|plain| line == plain.map(Some))
            || (black
                && is_drawn_class(self.class)
                && self.marks & (CONSTRUCTION_MARK | CENTERLINE_MARK) == 0
                && line == [Some(1), Some(1)]);
        flags & !(COLOR | OPACITY | SYMBOL | LINE_TYPE | THICKNESS | PASSED) == 0
            && stored.is_empty()
            && (flags & COLOR != 0 || opacity.is_none_or(|opacity| opacity == 0xff))
            && symbol.is_none_or(|symbol| symbols.contains(&symbol))
            && plain_line
            && passed.is_none_or(|passed| passed == 0)
    }
}

const WHITE: [u8; 3] = [0xff; 3];
const GRAY: [u8; 3] = [0x8c; 3];
const YELLOW: [u8; 3] = [0xff, 0xff, 0];
const GREEN: [u8; 3] = [0, 0xff, 0];
const BLACK: [u8; 3] = [0; 3];
/// The `MngFlgs` bit of a projected sketch point.
const IMPORTED_POINT_MARK: u8 = 0x40;

/// The class of an axis line that its position defines.
const EXPLICIT_AXIS: &str = "GSMAxisExplicit";
/// The classes of the bodies and the sets that display their edges.
const FILLED_SETS: [&str; 2] = ["MechanicalTool", "HybridBody"];

impl<'n> RecordDisplay<'n> {
    fn new(
        group: &[Property<'_>],
        catalog: &'n CatiaCatalog,
        entity: Option<&'n CatiaEntityRecord>,
    ) -> Self {
        let mut display = Self::default();
        let subject = LazyCell::new(|| Some(Subject::of(entity?, catalog)));
        for property in group {
            let key = catalog
                .entries
                .get(property.key)
                .map(|entry| entry.value.as_str());
            let unread = match (key, property.inline) {
                (Some("VPGlobal"), Some(value @ [flags, ..])) => {
                    if flags & SHOW_STATED != 0 {
                        display.shown = Some(flags & NO_SHOW == 0);
                    }
                    !plain_global(value)
                }
                (Some(key), Some(attributes)) => {
                    let (color, unread) = if key == COMPONENT {
                        let (component, unread) = component_color(attributes);
                        display.component = component;
                        (attribute_color(attributes).0, unread)
                    } else {
                        attribute_color(attributes)
                    };
                    let set = COLORED.into_iter().find(|set| *set == key);
                    if let (Some(set), Some(color)) = (set, color) {
                        let [red, green, blue, opacity] = color;
                        let unchanged = opacity == 0xff
                            && subject.is_some_and(|subject| {
                                subject.unchanged_color(set, [red, green, blue])
                            });
                        display.colors.push(StoredColor {
                            set,
                            rgba: color,
                            unchanged,
                        });
                    }
                    let plain = || {
                        key != COMPONENT && subject.is_some_and(|subject| subject.plain(attributes))
                    };
                    set.is_none() || (unread && !plain())
                }
                (Some(key), None) => !states_nothing(key, property.value),
                (None, _) => true,
            };
            if unread {
                display.unread.push(key.unwrap_or("unnamed"));
            }
        }
        display
            .colors
            .sort_by_key(|color| COLORED.iter().position(|key| *key == color.set));
        display
    }

    /// The color of the record's surfaces.
    pub(crate) fn surface_color(&self) -> Option<[u8; 4]> {
        let first = self.colors.first()?;
        (first.set == "VPMesh").then_some(first.rgba)
    }
}

/// The color of an attribute set, and whether the set holds another attribute
/// than a color and its opacity.
///
/// The first byte has one bit for each stored attribute, and the attributes
/// follow in bit order.
fn attribute_color(attributes: &[u8]) -> (Option<[u8; 4]>, bool) {
    let (color, opacity) = match *attributes {
        [flags, red, green, blue, opacity, ..] if flags & (COLOR | OPACITY) == COLOR | OPACITY => {
            ([red, green, blue], opacity)
        }
        [flags, red, green, blue, ..] if flags & (COLOR | OPACITY) == COLOR => {
            ([red, green, blue], 0xff)
        }
        _ => return (None, true),
    };
    let [red, green, blue] = color;
    let unread = attributes[0] & !(COLOR | OPACITY) != 0;
    (Some([red, green, blue, opacity]), unread)
}

/// The color of a component's attribute set, and whether the set holds an
/// attribute that has no reading. A passed color has no place for an opacity
/// that does not pass.
fn component_color(attributes: &[u8]) -> (Option<ComponentColor>, bool) {
    let (Some(rgba), unread) = attribute_color(attributes) else {
        return (None, true);
    };
    let flags = attributes[0];
    let own = ComponentColor {
        rgba,
        passes: false,
    };
    if flags & PASSED == 0 {
        return (Some(own), unread);
    }
    let Some(mask) = passed_attributes(attributes) else {
        return (Some(own), true);
    };
    let (color, opacity) = (mask & COLOR != 0, mask & OPACITY != 0);
    let [red, green, blue, alpha] = rgba;
    let dropped = color && !opacity && alpha != 0xff;
    let unread = flags & !(COLOR | OPACITY | PASSED) != 0 || (opacity && !color) || dropped;
    let alpha = if color && !opacity { 0xff } else { alpha };
    let component = ComponentColor {
        rgba: [red, green, blue, alpha],
        passes: color,
    };
    (Some(component), unread)
}

/// The byte of bit [`PASSED`]. It follows the attributes of the lower bits and
/// names only stored attributes.
fn passed_attributes(attributes: &[u8]) -> Option<u8> {
    let (flags, stored) = attributes.split_first()?;
    let color = if flags & COLOR != 0 { 3 } else { 0 };
    let length = color + (flags & !COLOR).count_ones();
    let (mask, _) = stored.split_last()?;
    (u32::try_from(stored.len()) == Ok(length) && mask & !flags == 0).then_some(*mask)
}

/// One `7C0B` value block and the display properties that it stores.
pub(crate) struct BlockDisplay<'n> {
    pub(crate) block: &'n CatiaValueBlock,
    pub(crate) graph: Option<&'n CatiaObjectGraph>,
    /// One entry for each group, in stored order. `None` where a byte of the
    /// block belongs to no group.
    groups: Option<Vec<RecordDisplay<'n>>>,
    /// The entity record that each group describes. Empty where the groups and
    /// the entity records of the graph differ in number.
    entities: Vec<&'n CatiaEntityRecord>,
    /// The position of each entity's group.
    positions: BTreeMap<u32, usize>,
}

impl<'n> BlockDisplay<'n> {
    /// The display properties of each value block.
    pub(crate) fn all(native: &'n CatiaNative) -> Vec<Self> {
        let mut entities = BTreeMap::<&str, Vec<&CatiaEntityRecord>>::new();
        for entity in &native.entity_records {
            entities
                .entry(entity.object_graph.as_str())
                .or_default()
                .push(entity);
        }
        for records in entities.values_mut() {
            records.sort_by_key(|entity| entity.ordinal);
        }
        let graphs = native
            .object_graphs
            .iter()
            .rev()
            .map(|graph| (graph.id.as_str(), graph))
            .collect::<HashMap<_, _>>();
        let catalogs = native
            .catalogs
            .iter()
            .rev()
            .map(|catalog| (catalog.id.as_str(), catalog))
            .collect::<HashMap<_, _>>();
        native
            .value_blocks
            .iter()
            .map(|block| {
                let graph = block
                    .object_graph
                    .as_ref()
                    .and_then(|id| graphs.get(id.as_str()).copied());
                let catalog = catalogs.get(block.catalog.as_str()).copied();
                let stored = groups(&block.payload);
                let entities = graph
                    .and_then(|graph| entities.get(graph.id.as_str()))
                    .filter(|records| Some(records.len()) == stored.as_ref().map(Vec::len))
                    .cloned()
                    .unwrap_or_default();
                let groups = catalog.zip(stored).map(|(catalog, stored)| {
                    stored
                        .iter()
                        .enumerate()
                        .map(|(position, group)| {
                            RecordDisplay::new(group, catalog, entities.get(position).copied())
                        })
                        .collect::<Vec<_>>()
                });
                let entities = if groups.is_some() {
                    entities
                } else {
                    Vec::new()
                };
                let positions = entities
                    .iter()
                    .enumerate()
                    .map(|(position, entity)| (entity.entity_id, position))
                    .collect();
                Self {
                    block,
                    graph,
                    groups,
                    entities,
                    positions,
                }
            })
            .collect()
    }

    /// Whether every byte of the block belongs to a group.
    pub(crate) fn is_read(&self) -> bool {
        self.groups.is_some()
    }

    /// Whether the block states the display properties of its entities.
    pub(crate) fn names_entities(&self) -> bool {
        !self.entities.is_empty()
    }

    /// The display properties that the blocks of `graph` state for `entity`.
    pub(crate) fn in_graph<'d>(
        displays: &'d [Self],
        graph: &str,
        entity: u32,
    ) -> Option<&'d RecordDisplay<'n>> {
        displays
            .iter()
            .filter(|display| display.graph.is_some_and(|stored| stored.id == graph))
            .find_map(|display| display.record(entity))
    }

    /// The display properties of `entity`.
    pub(crate) fn record(&self, entity: u32) -> Option<&RecordDisplay<'n>> {
        self.groups.as_ref()?.get(*self.positions.get(&entity)?)
    }

    /// Each group and the entity record that it describes, in stored order.
    pub(crate) fn records(
        &self,
    ) -> impl Iterator<Item = (Option<&'n CatiaEntityRecord>, &RecordDisplay<'n>)> + '_ {
        self.groups
            .iter()
            .flatten()
            .enumerate()
            .map(|(position, record)| (self.entities.get(position).copied(), record))
    }

    /// The key that the design records of `entity` have.
    pub(crate) fn record_key(&self, entity: &CatiaEntityRecord) -> Option<String> {
        Some(record_key(self.graph?.byte_offset, entity.entity_id))
    }
}

/// The key that the design records of an entity of a graph have.
pub(crate) fn record_key(graph_offset: u64, entity_id: u32) -> String {
    format!("{graph_offset:010}-{entity_id:010}")
}

#[cfg(test)]
mod tests;
