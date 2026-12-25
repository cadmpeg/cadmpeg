// SPDX-License-Identifier: Apache-2.0
//! Composition of a root layer stack into a stage (spec §8).
//!
//! Each stage prim holds its sites: the prim and variant bodies that give it
//! opinions, from strong to weak. The sites of one path in one layer stack
//! are a node, and the arcs of a node come from its composed list
//! operations. Arcs add sites from the layer stack of their layer, or from
//! the layer stack of the layer that their asset names; arcs to layers that
//! did not open stay as [`External`] arcs on the prim. Attribute and metadata
//! lookups resolve the strongest opinion over the sites.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use crate::layers::Layers;
use crate::text::syntax::{
    AttributeField, AttributeSpec, AttributeValue, DictionaryValue, Layer, ListOp, MetaItem,
    MetaValue, Number, PathList, PrimBody, PrimSpec, PropertySpec, Reference, RelationshipField,
    RelationshipSpec, Specifier, Value,
};

/// Passes that recompute variant selections after a pass adds sites.
const SELECTION_PASSES: usize = 4;

/// How a site joins its prim (§8.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Origin {
    /// The prim's own specification in its namespace, or a namespace
    /// child of one.
    Local,
    /// A site an arc adds.
    Arc,
}

/// One source of opinions for a prim.
#[derive(Debug, Clone)]
pub(crate) struct Site<'l> {
    pub(crate) metadata: &'l [MetaItem],
    pub(crate) body: &'l PrimBody,
    /// The specifier, or `None` for a variant body.
    pub(crate) specifier: Option<Specifier>,
    /// The type name a prim specification states.
    pub(crate) type_name: Option<&'l str>,
    /// The layer path of the specification.
    pub(crate) spec_path: String,
    /// The arc root that maps layer paths of this site to stage paths: a
    /// path under `from` maps to the same path under `to`.
    pub(crate) from: String,
    pub(crate) to: String,
    pub(crate) origin: Origin,
    /// The layer of the specification.
    pub(crate) layer: usize,
    /// The root layer of the layer stack that the site's arcs resolve in.
    pub(crate) stack: usize,
    /// Whether a path outside `from` names the same stage path. A path
    /// outside the root of a reference or payload names nothing.
    pub(crate) keeps_outside: bool,
    /// The node of the site in the composition of its prim: the sites of one
    /// node are the specifications of one path in the layers of one stack.
    node: usize,
}

impl Site<'_> {
    /// The stage path of a path that a property of this site names.
    pub(crate) fn map_path(&self, path: &str) -> Option<String> {
        let absolute = resolve_relative(&self.spec_path, path);
        match strip_path_prefix(&absolute, &self.from) {
            Some(rest) => Some(format!("{}{rest}", self.to)),
            None => self.keeps_outside.then_some(absolute),
        }
    }
}

/// A reference or payload to another layer (§8.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct External {
    pub(crate) asset: String,
    pub(crate) prim_path: Option<String>,
    pub(crate) payload: bool,
}

/// One composed prim.
#[derive(Debug, Clone)]
pub(crate) struct Prim<'l> {
    pub(crate) path: String,
    pub(crate) name: String,
    pub(crate) parent: Option<usize>,
    pub(crate) children: Vec<usize>,
    pub(crate) sites: Vec<Site<'l>>,
    pub(crate) external: Vec<External>,
    /// For an instance prim, the key its prototype shares with every other
    /// instance of the same arcs (§8.3).
    pub(crate) instance_key: Option<String>,
    /// For a descendant of an instance, the instance prim and the path
    /// relative to it.
    pub(crate) in_instance: Option<(usize, String)>,
}

/// Counts of composition features that the stage does not carry.
#[derive(Debug, Default, Clone)]
pub(crate) struct Tally {
    pub(crate) unselected_variants: usize,
    pub(crate) undefined_overs: BTreeSet<String>,
    /// Reference and payload targets that their layer stack, read in full,
    /// does not hold.
    pub(crate) missing_targets: BTreeSet<String>,
    /// Arc targets that the read specifications do not hold, where an
    /// unread sublayer, variant, or ancestor arc can hold them.
    pub(crate) unresolved_targets: BTreeSet<String>,
    /// The `class` prims and the prims with `active = false`, which the
    /// traversal leaves out with their descendants.
    pub(crate) excluded: BTreeSet<String>,
    pub(crate) cycles: BTreeSet<String>,
    pub(crate) instance_overrides: BTreeSet<String>,
    pub(crate) sublayers: Vec<String>,
}

/// A composed layer.
#[derive(Debug, Clone)]
pub(crate) struct Stage<'l> {
    pub(crate) prims: Vec<Prim<'l>>,
    pub(crate) roots: Vec<usize>,
    pub(crate) tally: Tally,
    by_path: BTreeMap<String, usize>,
    /// The composition opened every layer and resolved every arc and
    /// variant, so the prims are every prim of the stage.
    whole: bool,
}

impl<'l> Stage<'l> {
    /// The prim at stage path `path`.
    pub(crate) fn find(&self, path: &str) -> Option<&Prim<'l>> {
        self.by_path
            .get(path)
            .and_then(|index| self.prims.get(*index))
    }

    /// Whether the stage has no prim at `path`: the composition is whole,
    /// and the traversal left out no ancestor of `path`, nor `path` itself.
    pub(crate) fn holds_no_prim(&self, path: &str) -> bool {
        if !self.whole || self.find(path).is_some() {
            return false;
        }
        let tally = &self.tally;
        let mut current = path;
        loop {
            if tally.excluded.contains(current)
                || tally.undefined_overs.contains(current)
                || tally.instance_overrides.contains(current)
            {
                return false;
            }
            match current.rsplit_once('/') {
                Some((parent, _)) if !parent.is_empty() => current = parent,
                _ => return true,
            }
        }
    }

    /// The prim that holds the property at stage path `path`, and the
    /// property name.
    pub(crate) fn find_property<'p>(&self, path: &'p str) -> Option<(&Prim<'l>, &'p str)> {
        let (prim, property) = path.rsplit_once('.')?;
        Some((self.find(prim)?, property))
    }
}

/// The value of an attribute at the default time, or why it has none.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Resolved<'l> {
    /// The default value.
    Default(&'l crate::text::syntax::Value, &'l AttributeSpec),
    /// No default value; the first time sample's value.
    FirstSample(&'l crate::text::syntax::Value, &'l AttributeSpec),
    /// The attribute is authored and has no value.
    Blocked,
}

impl<'l> Prim<'l> {
    /// The strongest metadata item named `key`.
    pub(crate) fn metadata(&self, key: &str) -> Option<&'l MetaItem> {
        self.sites.iter().find_map(|site| {
            site.metadata
                .iter()
                .rev()
                .find(|item| item.key == key && item.list_op.is_none())
        })
    }

    /// The strongest boolean metadata value named `key`.
    pub(crate) fn metadata_bool(&self, key: &str) -> Option<bool> {
        match &self.metadata(key)?.value {
            MetaValue::Value(Value::Identifier(word)) => match word.to_ascii_lowercase().as_str() {
                "true" | "yes" => Some(true),
                "false" | "no" => Some(false),
                _ => None,
            },
            MetaValue::Value(Value::Number(number)) => Some(number.float != 0.0),
            _ => None,
        }
    }

    /// The strongest string metadata value named `key`.
    pub(crate) fn metadata_text(&self, key: &str) -> Option<&'l str> {
        match &self.metadata(key)?.value {
            MetaValue::Value(Value::String(text)) => Some(text),
            _ => None,
        }
    }

    /// The strongest `customData` string entry named `key`.
    pub(crate) fn custom_data_text(&self, key: &str) -> Option<&'l str> {
        self.sites.iter().find_map(|site| {
            site.metadata
                .iter()
                .rev()
                .filter(|item| item.key == "customData")
                .find_map(|item| match &item.value {
                    MetaValue::Dictionary(dictionary) => {
                        dictionary
                            .entries
                            .iter()
                            .find_map(|entry| match &entry.value {
                                crate::text::syntax::DictionaryValue::Typed {
                                    value: Value::String(text),
                                    ..
                                } if entry.key == key => Some(text.as_str()),
                                _ => None,
                            })
                    }
                    _ => None,
                })
        })
    }

    /// The applied API schemas.
    pub(crate) fn api_schemas(&self) -> BTreeSet<&'l str> {
        let statements = |site: &Site<'l>| {
            metadata_statements(site, "apiSchemas", |value| match value {
                MetaValue::Value(Value::List(values)) => values
                    .iter()
                    .filter_map(|value| match value {
                        Value::String(name) | Value::Identifier(name) => Some(name.as_str()),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            })
        };
        composed_list(&self.sites, statements, |name| *name)
            .into_iter()
            .collect()
    }

    /// The strongest authored type name.
    pub(crate) fn type_name(&self) -> Option<&'l str> {
        self.sites.iter().find_map(|site| site.type_name)
    }

    /// Every statement for attribute `name`, strong to weak, with its site.
    fn attribute_specs<'p>(
        &'p self,
        name: &'p str,
    ) -> impl Iterator<Item = (&'p Site<'l>, &'l AttributeSpec)> + 'p {
        self.sites.iter().flat_map(move |site| {
            site.body
                .properties
                .iter()
                .rev()
                .filter_map(move |property| match property {
                    PropertySpec::Attribute(attribute) if attribute.name == name => {
                        Some((site, attribute))
                    }
                    _ => None,
                })
        })
    }

    /// Whether any site states attribute `name`.
    pub(crate) fn has_attribute(&self, name: &str) -> bool {
        self.attribute_specs(name).next().is_some()
    }

    /// The value of attribute `name` at the default time (§6.2.1). A
    /// time-sampled attribute with no default value resolves to its first
    /// sample.
    pub(crate) fn resolve(&self, name: &str) -> Option<Resolved<'l>> {
        let mut first_sample = None;
        for (_, spec) in self.attribute_specs(name) {
            match &spec.field {
                AttributeField::Default(AttributeValue::Value(value)) => {
                    return Some(Resolved::Default(value, spec));
                }
                AttributeField::Default(AttributeValue::None | AttributeValue::AnimationBlock) => {
                    return first_sample.or(Some(Resolved::Blocked));
                }
                AttributeField::TimeSamples(samples) if first_sample.is_none() => {
                    first_sample = samples
                        .iter()
                        .filter(|sample| !sample.time.float.is_nan())
                        .min_by(|left, right| left.time.float.total_cmp(&right.time.float))
                        .and_then(|sample| match &sample.value {
                            AttributeValue::Value(value) => {
                                Some(Resolved::FirstSample(value, spec))
                            }
                            _ => None,
                        });
                }
                _ => {}
            }
        }
        first_sample
    }

    /// Whether attribute `name` has time samples or a spline.
    pub(crate) fn is_animated(&self, name: &str) -> bool {
        self.attribute_specs(name).any(|(_, spec)| {
            matches!(
                spec.field,
                AttributeField::TimeSamples(_) | AttributeField::Spline(_)
            )
        })
    }

    /// The strongest metadata item named `key` on attribute `name`.
    pub(crate) fn attribute_metadata(&self, name: &str, key: &str) -> Option<&'l MetaItem> {
        self.attribute_specs(name)
            .find_map(|(_, spec)| spec.metadata.iter().rev().find(|item| item.key == key))
    }

    /// The strongest string metadata value named `key` on attribute `name`.
    pub(crate) fn attribute_metadata_text(&self, name: &str, key: &str) -> Option<&'l str> {
        match &self.attribute_metadata(name, key)?.value {
            MetaValue::Value(Value::String(text)) => Some(text),
            _ => None,
        }
    }

    /// The connection targets of attribute `name`, as stage paths.
    pub(crate) fn connections(&self, name: &str) -> Vec<String> {
        self.composed_paths(Site::map_path, |property| match property {
            PropertySpec::Attribute(attribute) if attribute.name == name => {
                match &attribute.field {
                    AttributeField::Connect(PathList::None) => {
                        Some((attribute.list_op, Vec::new()))
                    }
                    AttributeField::Connect(PathList::Paths(paths)) => Some((
                        attribute.list_op,
                        paths.iter().map(String::as_str).collect(),
                    )),
                    _ => None,
                }
            }
            _ => None,
        })
    }

    /// The strongest string metadata value on relationship `name`.
    pub(crate) fn relationship_metadata_text(&self, name: &str, key: &str) -> Option<&'l str> {
        self.sites.iter().find_map(|site| {
            site.body.properties.iter().rev().find_map(|property| {
                let PropertySpec::Relationship(relationship) = property else {
                    return None;
                };
                if relationship.name != name {
                    return None;
                }
                relationship.metadata.iter().rev().find_map(|item| {
                    if item.key != key {
                        return None;
                    }
                    match &item.value {
                        MetaValue::Value(Value::String(text)) => Some(text.as_str()),
                        _ => None,
                    }
                })
            })
        })
    }

    /// The authored target paths, composed before mapping into the stage.
    pub(crate) fn authored_relationship_targets(&self, name: &str) -> Vec<String> {
        self.composed_relationship_targets(name, |_, path| Some(path.to_owned()))
    }

    /// The targets of relationship `name`, mapped into the stage.
    pub(crate) fn relationship_targets(&self, name: &str) -> Vec<String> {
        self.composed_relationship_targets(name, Site::map_path)
    }

    fn composed_relationship_targets(
        &self,
        name: &str,
        map: impl Fn(&Site<'l>, &str) -> Option<String>,
    ) -> Vec<String> {
        self.composed_paths(map, |property| match property {
            PropertySpec::Relationship(relationship) if relationship.name == name => {
                relationship_paths(relationship).map(|paths| (relationship.list_op, paths))
            }
            _ => None,
        })
    }

    /// The paths that the list operations of a property compose to.
    /// `statement` gives the operation and the paths that a property
    /// specification states.
    fn composed_paths(
        &self,
        map: impl Fn(&Site<'l>, &str) -> Option<String>,
        statement: impl Fn(&'l PropertySpec) -> Option<Statement<&'l str>>,
    ) -> Vec<String> {
        let statements = |site: &Site<'l>| {
            let body: &'l PrimBody = site.body;
            body.properties
                .iter()
                .filter_map(&statement)
                .map(|(op, paths)| {
                    let paths = paths.into_iter().filter_map(|path| map(site, path));
                    (op, paths.collect())
                })
                .collect()
        };
        composed_list(&self.sites, statements, String::as_str)
    }

    /// The layer of the strongest spec of attribute `name`.
    pub(crate) fn attribute_layer(&self, name: &str) -> Option<usize> {
        self.attribute_specs(name)
            .next()
            .map(|(site, _)| site.layer)
    }

    /// The declared value type of attribute `name` in its strongest spec.
    pub(crate) fn attribute_type(&self, name: &str) -> Option<&'l str> {
        self.attribute_specs(name)
            .next()
            .map(|(_, spec)| spec.type_name.as_str())
    }

    /// The names of the properties of this prim.
    pub(crate) fn property_names(&self) -> BTreeSet<&'l str> {
        self.sites
            .iter()
            .flat_map(|site| site.body.properties.iter().map(PropertySpec::name))
            .collect()
    }
}

/// The target paths that a relationship specification states, or `None` for
/// a bare declaration.
fn relationship_paths(relationship: &RelationshipSpec) -> Option<Vec<&str>> {
    match &relationship.field {
        RelationshipField::Declared => None,
        RelationshipField::Targets(PathList::None) => Some(Vec::new()),
        RelationshipField::Targets(PathList::Paths(paths)) => {
            Some(paths.iter().map(String::as_str).collect())
        }
        RelationshipField::DefaultTarget(path) | RelationshipField::BracketTarget(path) => {
            Some(vec![path.as_str()])
        }
    }
}

/// `path` resolved against the prim at `anchor` (§2.9).
pub(crate) fn resolve_relative(anchor: &str, path: &str) -> String {
    if path.starts_with('/') || path.is_empty() {
        return path.to_owned();
    }
    let mut parts: Vec<&str> = anchor.split('/').filter(|part| !part.is_empty()).collect();
    let mut rest = path;
    loop {
        if let Some(tail) = rest.strip_prefix("../") {
            parts.pop();
            rest = tail;
        } else if rest == ".." {
            parts.pop();
            rest = "";
        } else if rest == "." {
            rest = "";
        } else if let Some(tail) = rest.strip_prefix("./") {
            rest = tail;
        } else {
            break;
        }
    }
    under_prim(&parts, rest)
}

/// The path of `rest`, a relative remainder, under the prim of the elements
/// `parts`.
fn under_prim(parts: &[&str], rest: &str) -> String {
    let base = format!("/{}", parts.join("/"));
    if rest.is_empty() {
        base
    } else if rest.starts_with('.') {
        format!("{base}{rest}")
    } else if base == "/" {
        format!("/{rest}")
    } else {
        format!("{base}/{rest}")
    }
}

/// The part of `path` after the prim path `prefix`, when `path` names
/// `prefix` or a prim or property under it.
fn strip_path_prefix<'p>(path: &'p str, prefix: &str) -> Option<&'p str> {
    let rest = path.strip_prefix(prefix)?;
    (rest.is_empty() || rest.starts_with('/') || rest.starts_with('.')).then_some(rest)
}

/// One list-op statement: its operation, or `None` for an explicit list, and
/// its items.
type Statement<T> = (Option<ListOp>, Vec<T>);

/// The list that the statements of `sites`, strong to weak, compose to
/// (§4.2). `key` gives what two equal items share.
fn composed_list<'l, T, K: Ord + ?Sized>(
    sites: &[Site<'l>],
    statements: impl Fn(&Site<'l>) -> Vec<Statement<T>>,
    key: impl Fn(&T) -> &K,
) -> Vec<T> {
    let mut list = Vec::new();
    for site in sites.iter().rev() {
        apply_statements(&mut list, statements(site), &key);
    }
    list
}

/// Applies the statements of one specification to the weaker items `list`
/// (§4.2).
fn apply_statements<T, K: Ord + ?Sized>(
    list: &mut Vec<T>,
    mut statements: Vec<Statement<T>>,
    key: impl Fn(&T) -> &K,
) {
    if let Some(explicit) = statements.iter().rposition(|(op, _)| op.is_none()) {
        *list = statements.swap_remove(explicit).1;
        return;
    }
    statements.sort_by_key(|(op, _)| match op {
        None | Some(ListOp::Delete) => 0,
        Some(ListOp::Add) => 1,
        Some(ListOp::Prepend) => 2,
        Some(ListOp::Append) => 3,
        Some(ListOp::Reorder) => 4,
    });
    for (op, mut items) in statements {
        match op {
            Some(ListOp::Add) => {
                let held: BTreeSet<&K> = list.iter().map(&key).collect();
                items.retain(|item| !held.contains(key(item)));
                list.extend(items);
            }
            Some(ListOp::Reorder) => {
                *list = reorder(std::mem::take(list), items.iter().map(&key), &key);
            }
            None | Some(ListOp::Delete | ListOp::Prepend | ListOp::Append) => {
                let stated: BTreeSet<&K> = items.iter().map(&key).collect();
                list.retain(|item| !stated.contains(key(item)));
                match op {
                    Some(ListOp::Prepend) => drop(list.splice(0..0, items)),
                    Some(ListOp::Append) => list.extend(items),
                    _ => {}
                }
            }
        }
    }
}

/// The statements of metadata field `key` of `site`. `items` gives the items
/// of a value.
fn metadata_statements<'l, T>(
    site: &Site<'l>,
    key: &str,
    items: impl Fn(&'l MetaValue) -> Vec<T>,
) -> Vec<Statement<T>> {
    let metadata: &'l [MetaItem] = site.metadata;
    metadata
        .iter()
        .filter(|item| item.key == key)
        .map(|item| (item.list_op, items(&item.value)))
        .collect()
}

/// The layer paths of the classes that arc `key` of `node` targets.
fn class_paths(node: &[Site<'_>], key: &str) -> Vec<String> {
    let statements = |site: &Site<'_>| {
        metadata_statements(site, key, |value| match value {
            MetaValue::Paths(paths) => paths
                .iter()
                .map(|path| resolve_relative(&site.spec_path, path))
                .collect(),
            _ => Vec::new(),
        })
    };
    composed_list(node, statements, String::as_str)
}

/// The variant selections a site states.
fn selections(metadata: &[MetaItem]) -> Vec<(String, String)> {
    metadata
        .iter()
        .rev()
        .filter(|item| item.key == "variants")
        .flat_map(|item| match &item.value {
            MetaValue::Dictionary(dictionary) => dictionary
                .entries
                .iter()
                .filter_map(|entry| match &entry.value {
                    DictionaryValue::Typed {
                        value: Value::String(choice),
                        ..
                    } => Some((entry.key.clone(), choice.clone())),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        })
        .collect()
}

struct Composer<'c, 'a, 'l, 'p> {
    ctx: &'c DecodeContext<'a>,
    layers: &'l Layers<'p>,
    /// Every prim specification of each layer's namespace by path.
    specs: Vec<BTreeMap<String, &'l PrimSpec>>,
    /// The layer stack of each stack root.
    stacks: BTreeMap<usize, Vec<usize>>,
    prims: Vec<Prim<'l>>,
    tally: Tally,
}

/// The sites of one prim under one choice of its variants.
#[derive(Default)]
struct Expansion<'l> {
    /// The sites, in strength order.
    sites: Vec<Site<'l>>,
    /// The number of nodes that hold the sites.
    nodes: usize,
    /// The references and payloads to layers that did not open.
    external: Vec<External>,
    /// The variants that no selection chooses.
    unselected: usize,
    /// The arc targets already expanded, by layer stack, path, and whether the
    /// target keeps targets outside its root.
    visited: BTreeSet<(usize, String, bool)>,
}

/// The layer that a reference or payload names.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum ArcLayer {
    /// The layer stack of the reference itself.
    Own,
    Opened(usize),
    /// A layer that did not open, by its path from the input.
    Unopened(String),
}

/// What two statements of one reference or payload share.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct ReferenceKey {
    layer: ArcLayer,
    prim_path: Option<String>,
    /// The bits of the time offset and scale.
    retiming: [u64; 2],
}

/// The kind of a composition arc to a prim of a layer stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArcKind {
    /// An inherit or a specialize: a target with no prim adds no opinions.
    Class,
    /// A reference or a payload: the target is a prim (§8.2).
    Reference,
}

/// Whether prim specification `spec` holds a variant set or an arc, which
/// can add descendants that no specification of the layer holds.
fn composes_more(spec: &PrimSpec) -> bool {
    !spec.body.variant_sets.is_empty()
        || spec.metadata.iter().any(|item| {
            let arcs = match &item.value {
                MetaValue::References(items) | MetaValue::Payloads(items) => !items.is_empty(),
                MetaValue::Paths(paths) => {
                    matches!(item.key.as_str(), "inherits" | "specializes") && !paths.is_empty()
                }
                _ => false,
            };
            arcs && !matches!(item.list_op, Some(ListOp::Delete | ListOp::Reorder))
        })
}

/// A layer path in the namespace of a layer stack.
type StackPath = (usize, String);

/// The default prim that `layer` names.
fn default_prim(layer: &Layer) -> Option<String> {
    layer
        .metadata
        .iter()
        .rev()
        .find_map(|item| match &item.value {
            MetaValue::Value(Value::String(name)) if item.key == "defaultPrim" => {
                Some(if name.starts_with('/') {
                    name.clone()
                } else {
                    format!("/{name}")
                })
            }
            _ => None,
        })
}

/// Composes the root layer stack of `layers` into a stage.
pub(crate) fn compose<'l>(
    ctx: &DecodeContext<'_>,
    layers: &'l Layers<'_>,
) -> Result<Stage<'l>, CodecError> {
    let specs = layers
        .all
        .iter()
        .map(|loaded| {
            let mut specs = BTreeMap::new();
            for prim in &loaded.layer.prims {
                index_specs(prim, "", &mut specs);
            }
            specs
        })
        .collect();
    let mut composer = Composer {
        ctx,
        layers,
        specs,
        stacks: BTreeMap::new(),
        prims: Vec::new(),
        tally: Tally::default(),
    };
    let root_stack = composer.stack(0);
    for index in &root_stack {
        let Some(loaded) = layers.all.get(*index) else {
            continue;
        };
        for item in &loaded.layer.metadata {
            if let MetaValue::SubLayers(sublayers) = &item.value {
                composer.tally.sublayers.extend(
                    sublayers
                        .iter()
                        .filter(|sublayer| layers.resolve(*index, &sublayer.asset).is_none())
                        .map(|sublayer| sublayer.asset.clone()),
                );
            }
        }
    }
    let mut roots = Vec::new();
    let mut root_names: Vec<&str> = Vec::new();
    let mut root_sites: BTreeMap<&str, Vec<(usize, &'l PrimSpec)>> = BTreeMap::new();
    let mut root_order = None;
    for index in &root_stack {
        let Some(loaded) = layers.all.get(*index) else {
            continue;
        };
        for prim in &loaded.layer.prims {
            if !root_sites.contains_key(prim.name.as_str()) {
                root_names.push(&prim.name);
            }
            root_sites
                .entry(&prim.name)
                .or_default()
                .push((*index, prim));
        }
        if root_order.is_none() {
            root_order = loaded.layer.root_order.as_ref();
        }
    }
    if let Some(order) = root_order {
        root_names = reorder(root_names, order.iter().map(String::as_str), |name| *name);
    }
    for name in root_names {
        let path = format!("/{name}");
        let seeds: Vec<Site<'l>> = root_sites
            .get(name)
            .into_iter()
            .flatten()
            .map(|(layer, spec)| local_site(spec, &path, *layer))
            .collect();
        if let Some(index) = composer.prim(&path, name, None, &seeds, None)? {
            roots.push(index);
        }
    }
    let tally = composer.tally;
    let whole = layers.stacks_are_whole()
        && tally.missing_targets.is_empty()
        && tally.unresolved_targets.is_empty()
        && tally.unselected_variants == 0
        && tally.cycles.is_empty()
        && composer.prims.iter().all(|prim| prim.external.is_empty());
    let by_path = composer
        .prims
        .iter()
        .enumerate()
        .map(|(index, prim)| (prim.path.clone(), index))
        .collect();
    Ok(Stage {
        prims: composer.prims,
        roots,
        tally,
        by_path,
        whole,
    })
}

fn index_specs<'l>(spec: &'l PrimSpec, parent: &str, out: &mut BTreeMap<String, &'l PrimSpec>) {
    let path = format!("{parent}/{}", spec.name);
    for child in &spec.body.children {
        index_specs(child, &path, out);
    }
    out.entry(path).or_insert(spec);
}

fn local_site<'l>(spec: &'l PrimSpec, path: &str, layer: usize) -> Site<'l> {
    Site {
        metadata: &spec.metadata,
        body: &spec.body,
        specifier: Some(spec.specifier),
        type_name: spec.type_name.as_deref(),
        spec_path: path.to_owned(),
        from: path.to_owned(),
        to: path.to_owned(),
        origin: Origin::Local,
        layer,
        stack: 0,
        keeps_outside: true,
        node: 0,
    }
}

/// `list` in the order of a reorder statement (§4.2, §5.2). Each item that
/// `order` names moves with the items behind it that `order` does not name,
/// and the items before the first named one stay first. `key` gives the name
/// of an item.
fn reorder<'k, T, K: Ord + ?Sized + 'k>(
    list: Vec<T>,
    order: impl Iterator<Item = &'k K>,
    key: impl Fn(&T) -> &K,
) -> Vec<T> {
    let mut places = BTreeMap::new();
    for (name, place) in order.zip(1_usize..) {
        places.entry(name).or_insert(place);
    }
    let mut place = 0;
    let mut placed: Vec<(usize, T)> = list
        .into_iter()
        .map(|item| {
            place = places.get(key(&item)).copied().unwrap_or(place);
            (place, item)
        })
        .collect();
    placed.sort_by_key(|(place, _)| *place);
    placed.into_iter().map(|(_, item)| item).collect()
}

/// The nodes of the selected variants of `node`, one for each variant set, in
/// the order of the strongest statement of each set. Adds the number of the
/// other variants to `unselected`.
fn selected_variants<'l>(
    node: &[Site<'l>],
    chosen: &BTreeMap<String, String>,
    unselected: &mut usize,
) -> Vec<Vec<Site<'l>>> {
    let mut nodes: Vec<Vec<Site<'l>>> = Vec::new();
    let mut places: BTreeMap<&'l str, usize> = BTreeMap::new();
    for site in node {
        let body: &'l PrimBody = site.body;
        for set in &body.variant_sets {
            for variant in &set.variants {
                if Some(&variant.name) != chosen.get(&set.name) {
                    *unselected += 1;
                    continue;
                }
                let place = *places.entry(&set.name).or_insert(nodes.len());
                if place == nodes.len() {
                    nodes.push(Vec::new());
                }
                if let Some(sites) = nodes.get_mut(place) {
                    sites.push(Site {
                        metadata: &variant.metadata,
                        body: &variant.body,
                        specifier: None,
                        type_name: None,
                        ..site.clone()
                    });
                }
            }
        }
    }
    nodes
}

impl<'l> Composer<'_, '_, 'l, '_> {
    /// The layer stack whose root is layer `root`.
    fn stack(&mut self, root: usize) -> Vec<usize> {
        self.stacks
            .entry(root)
            .or_insert_with(|| self.layers.stack(root))
            .clone()
    }

    /// The references or payloads that field `key` of `node` states, each with
    /// its asset path.
    fn references(&self, node: &[Site<'l>], key: &str) -> Vec<(ReferenceKey, Option<&'l str>)> {
        let statements = |site: &Site<'l>| {
            metadata_statements(site, key, |value| match value {
                MetaValue::References(items) | MetaValue::Payloads(items) => items
                    .iter()
                    .map(|item| self.reference(site, item))
                    .collect(),
                _ => Vec::new(),
            })
        };
        composed_list(node, statements, |(key, _)| key)
    }

    fn reference(
        &self,
        site: &Site<'l>,
        reference: &'l Reference,
    ) -> (ReferenceKey, Option<&'l str>) {
        let asset = reference.asset.as_deref();
        let layer = match asset {
            None => ArcLayer::Own,
            Some(asset) => self.layers.resolve(site.layer, asset).map_or_else(
                || {
                    let path = self.layers.path_from_input(Some(site.layer), asset);
                    ArcLayer::Unopened(path.strip_prefix("./").unwrap_or(&path).to_owned())
                },
                ArcLayer::Opened,
            ),
        };
        let prim_path = reference.prim_path.as_deref().map(|path| match layer {
            ArcLayer::Own => resolve_relative(&site.spec_path, path),
            ArcLayer::Opened(_) | ArcLayer::Unopened(_) => path.to_owned(),
        });
        let bits = |number: &Option<Number>, unauthored: f64| {
            number
                .as_ref()
                .map_or(unauthored, |number| number.float)
                .to_bits()
        };
        let retiming = [bits(&reference.offset, 0.0), bits(&reference.scale, 1.0)];
        let key = ReferenceKey {
            layer,
            prim_path,
            retiming,
        };
        (key, asset)
    }

    /// Composes the prim at `path` from its seed sites and adds it, with its
    /// descendants, when it is in the traversal (§8.1).
    fn prim(
        &mut self,
        path: &str,
        name: &str,
        parent: Option<usize>,
        seeds: &[Site<'l>],
        in_instance: Option<(usize, String)>,
    ) -> Result<Option<usize>, CodecError> {
        let _depth = self.ctx.enter_nested("usd_compose_prim")?;
        let Expansion {
            sites, external, ..
        } = self.expand_all(path, seeds)?;
        let specifier = sites
            .iter()
            .filter_map(|site| site.specifier)
            .find(|specifier| *specifier != Specifier::Over);
        match specifier {
            None => {
                self.tally.undefined_overs.insert(path.to_owned());
                return Ok(None);
            }
            Some(Specifier::Class) => {
                self.tally.excluded.insert(path.to_owned());
                return Ok(None);
            }
            Some(_) => {}
        }
        let mut prim = Prim {
            path: path.to_owned(),
            name: name.to_owned(),
            parent,
            children: Vec::new(),
            sites,
            external,
            instance_key: None,
            in_instance,
        };
        if prim.metadata_bool("active") == Some(false) {
            self.tally.excluded.insert(path.to_owned());
            return Ok(None);
        }
        self.ctx.charge_entities(1, "usd_stage_prim")?;
        let instance = prim.metadata_bool("instanceable") == Some(true)
            && prim.in_instance.is_none()
            && (prim.sites.iter().any(|site| site.origin == Origin::Arc)
                || !prim.external.is_empty());
        if instance {
            prim.instance_key = Some(instance_key(&prim, self.layers));
        }
        let index = self.prims.len();
        let child_scope = if instance {
            Some((index, String::new()))
        } else {
            prim.in_instance.clone()
        };
        let children = self.child_seeds(&prim, instance);
        self.prims.push(prim);
        let mut child_indices = Vec::new();
        for (child_name, seeds) in children {
            let child_path = if path == "/" {
                format!("/{child_name}")
            } else {
                format!("{path}/{child_name}")
            };
            let scope = child_scope.as_ref().map(|(root, relative)| {
                let relative = if relative.is_empty() {
                    child_name.clone()
                } else {
                    format!("{relative}/{child_name}")
                };
                (*root, relative)
            });
            if let Some(child) = self.prim(&child_path, &child_name, Some(index), &seeds, scope)? {
                child_indices.push(child);
            }
        }
        if let Some(prim) = self.prims.get_mut(index) {
            prim.children = child_indices;
        }
        Ok(Some(index))
    }

    /// The child names and seed sites of a composed prim, in name order.
    fn child_seeds(&mut self, prim: &Prim<'l>, instance: bool) -> Vec<(String, Vec<Site<'l>>)> {
        let mut names: Vec<String> = Vec::new();
        let mut seeds: BTreeMap<String, Vec<Site<'l>>> = BTreeMap::new();
        let mut order: Option<&'l [String]> = None;
        for site in &prim.sites {
            if instance && site.origin == Origin::Local && site.specifier.is_some() {
                if !site.body.children.is_empty() {
                    self.tally.instance_overrides.insert(prim.path.clone());
                }
                continue;
            }
            if order.is_none() {
                order = site.body.child_orders.last().map(Vec::as_slice);
            }
            for child in &site.body.children {
                if !seeds.contains_key(&child.name) {
                    names.push(child.name.clone());
                }
                let spec_path = format!("{}/{}", site.spec_path, child.name);
                seeds.entry(child.name.clone()).or_default().push(Site {
                    metadata: &child.metadata,
                    body: &child.body,
                    specifier: Some(child.specifier),
                    type_name: child.type_name.as_deref(),
                    spec_path,
                    from: site.from.clone(),
                    to: site.to.clone(),
                    origin: if site.origin == Origin::Local && site.from == site.to {
                        Origin::Local
                    } else {
                        Origin::Arc
                    },
                    layer: site.layer,
                    stack: site.stack,
                    keeps_outside: site.keeps_outside,
                    node: site.node,
                });
            }
        }
        let names = match order {
            Some(order) => reorder(names, order.iter().map(String::as_str), String::as_str),
            None => names,
        };
        names
            .into_iter()
            .map(|name| {
                let sites = seeds.remove(&name).unwrap_or_default();
                (name, sites)
            })
            .collect()
    }

    /// Expands seed sites through their arcs, recomputing variant
    /// selections until they settle.
    fn expand_all(&mut self, path: &str, seeds: &[Site<'l>]) -> Result<Expansion<'l>, CodecError> {
        let mut chosen: BTreeMap<String, String> = BTreeMap::new();
        let mut expansion = Expansion::default();
        for _ in 0..SELECTION_PASSES {
            expansion = Expansion::default();
            for node in seeds.chunk_by(|left, right| left.node == right.node) {
                let mut stack = vec![(0, path.to_owned())];
                self.expand(node.to_vec(), path, &chosen, &mut stack, &mut expansion)?;
            }
            let mut next = BTreeMap::new();
            for site in &expansion.sites {
                for (set, choice) in selections(site.metadata) {
                    next.entry(set).or_insert(choice);
                }
            }
            if next == chosen {
                self.tally.unselected_variants += expansion.unselected;
                return Ok(expansion);
            }
            chosen = next;
        }
        Ok(expansion)
    }

    /// Appends the sites of `node`, the specifications of one path in the
    /// layers of one stack, and, in strength order, the sites that their arcs
    /// add (§8.1): inherits, selected variants, references, payloads, and
    /// specializes.
    fn expand(
        &mut self,
        node: Vec<Site<'l>>,
        stage_path: &str,
        chosen: &BTreeMap<String, String>,
        stack: &mut Vec<StackPath>,
        out: &mut Expansion<'l>,
    ) -> Result<(), CodecError> {
        let _depth = self.ctx.enter_nested("usd_compose_arc")?;
        let Some((layer_stack, keeps_outside)) =
            node.first().map(|site| (site.stack, site.keeps_outside))
        else {
            return Ok(());
        };
        let [inherits, specializes] =
            ["inherits", "specializes"].map(|key| class_paths(&node, key));
        let references = ["references", "payload"].map(|key| self.references(&node, key));
        let variants = selected_variants(&node, chosen, &mut out.unselected);
        let index = out.nodes;
        out.nodes += 1;
        out.sites.extend(node.into_iter().map(|site| Site {
            node: index,
            ..site
        }));
        for target in inherits {
            self.arc_site(
                (layer_stack, &target, keeps_outside, ArcKind::Class),
                stage_path,
                chosen,
                stack,
                out,
            )?;
        }
        for variant in variants {
            self.expand(variant, stage_path, chosen, stack, out)?;
        }
        for (payload, references) in [false, true].into_iter().zip(references) {
            for (reference, asset) in references {
                let (target_stack, target) = match reference.layer {
                    ArcLayer::Own => (layer_stack, reference.prim_path),
                    ArcLayer::Opened(root) => {
                        let target = reference.prim_path.or_else(|| {
                            let loaded = self.layers.all.get(root)?;
                            default_prim(&loaded.layer)
                        });
                        (root, target)
                    }
                    ArcLayer::Unopened(_) => {
                        let arc = External {
                            asset: asset.unwrap_or_default().to_owned(),
                            prim_path: reference.prim_path,
                            payload,
                        };
                        if !out.external.contains(&arc) {
                            out.external.push(arc);
                        }
                        continue;
                    }
                };
                let Some(target) = target.filter(|target| !target.is_empty()) else {
                    if let Some(asset) = asset {
                        self.tally.missing_targets.insert(format!("@{asset}@"));
                    }
                    continue;
                };
                self.arc_site(
                    (target_stack, &target, false, ArcKind::Reference),
                    stage_path,
                    chosen,
                    stack,
                    out,
                )?;
            }
        }
        for target in specializes {
            self.arc_site(
                (layer_stack, &target, keeps_outside, ArcKind::Class),
                stage_path,
                chosen,
                stack,
                out,
            )?;
        }
        Ok(())
    }

    /// Expands the prim specifications at layer path `target` of a layer
    /// stack as arc sites of the stage prim at `stage_path`. A target that a
    /// stronger arc reached adds no opinion.
    fn arc_site(
        &mut self,
        (target_stack, target, keeps_outside, arc): (usize, &str, bool, ArcKind),
        stage_path: &str,
        chosen: &BTreeMap<String, String>,
        stack: &mut Vec<StackPath>,
        out: &mut Expansion<'l>,
    ) -> Result<(), CodecError> {
        let target = match target.split_once(['.', '{']) {
            Some((prim, _)) => prim,
            None => target,
        };
        if stack
            .iter()
            .any(|(visited_stack, visited)| *visited_stack == target_stack && visited == target)
        {
            self.tally.cycles.insert(stage_path.to_owned());
            return Ok(());
        }
        let specs: Vec<(usize, &'l PrimSpec)> = self
            .stack(target_stack)
            .into_iter()
            .filter_map(|layer| {
                let spec = self.specs.get(layer)?.get(target).copied()?;
                Some((layer, spec))
            })
            .collect();
        if specs.is_empty() {
            if !self.holds_no_spec(target_stack, target) {
                self.tally.unresolved_targets.insert(target.to_owned());
            } else if arc == ArcKind::Reference {
                self.tally.missing_targets.insert(target.to_owned());
            }
            return Ok(());
        }
        if !out
            .visited
            .insert((target_stack, target.to_owned(), keeps_outside))
        {
            return Ok(());
        }
        stack.push((target_stack, target.to_owned()));
        let node = specs
            .into_iter()
            .map(|(layer, spec)| Site {
                metadata: &spec.metadata,
                body: &spec.body,
                specifier: Some(spec.specifier),
                type_name: spec.type_name.as_deref(),
                spec_path: target.to_owned(),
                from: target.to_owned(),
                to: stage_path.to_owned(),
                origin: Origin::Arc,
                layer,
                stack: target_stack,
                keeps_outside,
                node: 0,
            })
            .collect();
        let expanded = self.expand(node, stage_path, chosen, stack, out);
        stack.pop();
        expanded
    }

    /// Whether layer stack `target_stack` has no prim at `target`, where its
    /// specifications hold none: every sublayer of the stack opened, and no
    /// ancestor specification of `target` holds a variant set or an arc
    /// that can add it.
    fn holds_no_spec(&mut self, target_stack: usize, target: &str) -> bool {
        if !self.layers.stack_is_whole(target_stack) {
            return false;
        }
        let stack = self.stack(target_stack);
        let mut ancestor = target;
        while let Some((parent, _)) = ancestor.rsplit_once('/') {
            if parent.is_empty() {
                break;
            }
            ancestor = parent;
            let extended = stack.iter().any(|layer| {
                self.specs
                    .get(*layer)
                    .and_then(|specs| specs.get(ancestor))
                    .is_some_and(|spec| composes_more(spec))
            });
            if extended {
                return false;
            }
        }
        true
    }
}

/// The prototype key of an instance prim: its arcs and variant selections
/// (§8.3).
fn instance_key(prim: &Prim<'_>, layers: &Layers<'_>) -> String {
    let mut parts = Vec::new();
    for site in prim.sites.iter().filter(|site| site.origin == Origin::Arc) {
        if site.specifier.is_some() {
            match layers
                .all
                .get(site.stack)
                .and_then(|loaded| loaded.id.as_deref())
            {
                Some(id) => parts.push(format!("site @{id}@{}", site.spec_path)),
                None => parts.push(format!("site {}", site.spec_path)),
            }
        }
    }
    for arc in &prim.external {
        parts.push(format!(
            "{} @{}@{}",
            if arc.payload { "payload" } else { "reference" },
            arc.asset,
            arc.prim_path.as_deref().unwrap_or("")
        ));
    }
    let mut chosen: Vec<(String, String)> = prim
        .sites
        .iter()
        .flat_map(|site| selections(site.metadata))
        .collect();
    chosen.sort();
    chosen.dedup_by(|left, right| left.0 == right.0);
    for (set, choice) in chosen {
        parts.push(format!("variant {set}={choice}"));
    }
    parts.join(";")
}

#[cfg(test)]
mod tests;
