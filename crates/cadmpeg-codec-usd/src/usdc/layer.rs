// SPDX-License-Identifier: Apache-2.0
//! The spec tree of a USDC layer as the parsed form of a text layer
//! (spec §9.8).
//!
//! Each spec maps to the statement the text encoding states for it, so
//! composition and the model read both encodings through one tree.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use super::join_path;
use super::sections::{
    malformed, PathNode, Structure, ATTRIBUTE, FIELD_RUN_END, PRIM, PSEUDO_ROOT, RELATIONSHIP,
    VARIANT, VARIANT_SET,
};
use super::value::{real, Datum, Item, ListOpValue, Unpacker};
use crate::text::grammar::DOCUMENTATION_KEY;
use crate::text::syntax::{
    AttributeField, AttributeSpec, AttributeValue, Dictionary, DictionaryEntry, DictionaryValue,
    Layer, ListOp, MetaItem, MetaValue, Number, PathList, PrimBody, PrimSpec, PropertySpec,
    Reference, RelationshipField, RelationshipSpec, Specifier, SubLayer, TimeSample, Value,
    Variability, Variant, VariantSet,
};

fn number(float: f64) -> Number {
    let integer = (float.is_finite() && float.fract() == 0.0)
        .then(|| cadmpeg_core::convert::truncate_f64_to_i64(float))
        .flatten()
        .map(i128::from);
    Number { float, integer }
}

fn path_strings(
    ctx: &DecodeContext<'_>,
    structure: &Structure<'_>,
) -> Result<Vec<Option<String>>, CodecError> {
    let nodes = &structure.paths;
    let mut out: Vec<Option<String>> = ctx.alloc_filled(nodes.len(), None, "usdc_path_text")?;
    for start in 0..nodes.len() {
        let mut pending = Vec::new();
        let mut current = Some(start);
        while let Some(index) = current {
            if out[index].is_some() {
                break;
            }
            let Some(node) = &nodes[index] else {
                break;
            };
            pending.push(index);
            if pending.len() > nodes.len() {
                return Err(malformed("the path parents form a cycle"));
            }
            current = node.parent;
        }
        while let Some(index) = pending.pop() {
            let Some(PathNode {
                parent,
                element,
                property,
            }) = &nodes[index]
            else {
                continue;
            };
            let text = match parent {
                None => "/".to_owned(),
                Some(parent) => {
                    let Some(parent) = &out[*parent] else {
                        continue;
                    };
                    let element = structure
                        .tokens
                        .get(*element)
                        .ok_or_else(|| malformed("a path element names no token"))?;
                    join_path(parent, element, *property)
                }
            };
            ctx.retain_bytes(
                cadmpeg_core::decode::u64_from_index(text.len()),
                "usdc_path_text",
            )?;
            out[index] = Some(text);
        }
    }
    Ok(out)
}

struct Node {
    spec_type: u32,
    element: String,
    fields: Vec<(String, Datum)>,
    children: Vec<usize>,
}

impl Node {
    fn take(&mut self, name: &str) -> Option<Datum> {
        let index = self.fields.iter().position(|(key, _)| key == name)?;
        Some(self.fields.remove(index).1)
    }
}

struct Builder<'s, 'a> {
    ctx: &'s DecodeContext<'a>,
    nodes: Vec<Option<Node>>,
    unread: &'s mut BTreeSet<&'static str>,
}

fn text(datum: Datum) -> Option<String> {
    match datum {
        Datum::Value {
            value: Value::String(text) | Value::Asset(text),
            ..
        } => Some(text),
        _ => None,
    }
}

fn names(datum: Datum) -> Option<Vec<String>> {
    match datum {
        Datum::Tokens(names) | Datum::Strings(names) => Some(names),
        _ => None,
    }
}

fn flag(datum: Datum) -> Option<bool> {
    match datum {
        Datum::Value {
            value: Value::Identifier(word),
            ..
        } => Some(word == "true"),
        _ => None,
    }
}

fn varying(datum: &Datum) -> Option<bool> {
    match datum {
        Datum::Variability(0) => Some(true),
        Datum::Variability(1) => Some(false),
        _ => None,
    }
}

fn specifier(datum: &Datum) -> Option<Specifier> {
    match datum {
        Datum::Specifier(0) => Some(Specifier::Def),
        Datum::Specifier(1) => Some(Specifier::Over),
        Datum::Specifier(2) => Some(Specifier::Class),
        _ => None,
    }
}

fn path_lists(datum: Datum) -> Option<Vec<(Option<ListOp>, PathList)>> {
    let Datum::ListOp(list) = datum else {
        return None;
    };
    let lists = list.parts.into_iter().map(|(list_op, items)| {
        let paths: Vec<String> = every(items, item_path)?;
        let list = if paths.is_empty() {
            PathList::None
        } else {
            PathList::Paths(paths)
        };
        Some((list_op, list))
    });
    lists.collect()
}

/// What `take` gives for each item, or `None` when one item has another kind.
fn every<T>(items: Vec<Item>, take: fn(Item) -> Option<T>) -> Option<Vec<T>> {
    items.into_iter().map(take).collect()
}

fn item_value(item: Item) -> Option<Value> {
    match item {
        Item::Value(value) => Some(value),
        Item::Path(path) => Some(Value::Path(path)),
        Item::Reference(_) => None,
    }
}

fn item_path(item: Item) -> Option<String> {
    match item {
        Item::Path(path) => Some(path),
        _ => None,
    }
}

fn item_string(item: Item) -> Option<String> {
    match item {
        Item::Value(Value::String(text)) => Some(text),
        _ => None,
    }
}

fn item_reference(item: Item) -> Option<Reference> {
    match item {
        Item::Reference(reference) => Some(reference),
        _ => None,
    }
}

fn list_items<T>(
    key: &str,
    list: ListOpValue<Item>,
    take: fn(Item) -> Option<T>,
    value: impl Fn(Vec<T>) -> MetaValue,
) -> Option<Vec<MetaItem>> {
    let items = list.parts.into_iter().map(|(list_op, items)| {
        Some(MetaItem {
            list_op,
            key: key.to_owned(),
            value: value(every(items, take)?),
        })
    });
    items.collect()
}

fn item(key: &str, value: MetaValue) -> Vec<MetaItem> {
    vec![MetaItem {
        list_op: None,
        key: key.to_owned(),
        value,
    }]
}

fn pairs(dictionary: Dictionary) -> Option<Vec<(String, String)>> {
    let entries = dictionary.entries.into_iter();
    let pairs = entries.map(|entry| match entry.value {
        DictionaryValue::Typed {
            value: Value::String(text),
            ..
        } => Some((entry.key, text)),
        _ => None,
    });
    pairs.collect()
}

/// The metadata items of field `key`, or `None` when the value has no
/// reading for the field.
fn metadata(key: &str, datum: Datum) -> Option<Vec<MetaItem>> {
    let list = |values: Vec<Value>| MetaValue::Value(Value::List(values));
    let string = |text: String| MetaValue::Value(Value::String(text));
    Some(match (key, datum) {
        (_, Datum::Block) => item(key, MetaValue::None),
        ("documentation", datum) => item("doc", string(text(datum)?)),
        ("comment", datum) => item(DOCUMENTATION_KEY, string(text(datum)?)),
        ("references", Datum::ListOp(list)) => {
            list_items(key, list, item_reference, MetaValue::References)?
        }
        ("payload", Datum::ListOp(list)) => {
            list_items(key, list, item_reference, MetaValue::Payloads)?
        }
        ("payload", Datum::Payload(payload)) => item(key, MetaValue::Payloads(vec![payload])),
        ("inherits" | "specializes", Datum::ListOp(list)) => {
            list_items(key, list, item_path, MetaValue::Paths)?
        }
        ("variantSetNames", Datum::ListOp(list)) => {
            list_items("variantSets", list, item_string, MetaValue::Names)?
        }
        ("variantSelection", Datum::Selections(selections)) => item(
            "variants",
            MetaValue::Dictionary(Dictionary {
                entries: selections
                    .into_iter()
                    .map(|(set, variant)| DictionaryEntry {
                        key: set,
                        value: DictionaryValue::Typed {
                            type_name: "string".to_owned(),
                            array: false,
                            value: Value::String(variant),
                        },
                    })
                    .collect(),
            }),
        ),
        ("relocates" | "layerRelocates", Datum::Relocates(pairs)) => {
            item("relocates", MetaValue::Relocates(pairs))
        }
        ("prefixSubstitutions" | "suffixSubstitutions", Datum::Dictionary(dictionary)) => {
            item(key, MetaValue::StringMap(pairs(dictionary)?))
        }
        ("permission", Datum::Permission(permission)) => item(
            key,
            MetaValue::Identifier(Some(
                if permission == 0 { "public" } else { "private" }.to_owned(),
            )),
        ),
        ("symmetryFunction" | "displayUnit", datum) => item(
            key,
            MetaValue::Identifier(Some(text(datum)?).filter(|name| !name.is_empty())),
        ),
        (
            "references"
            | "payload"
            | "inherits"
            | "specializes"
            | "variantSetNames"
            | "variantSelection"
            | "relocates"
            | "layerRelocates"
            | "prefixSubstitutions"
            | "suffixSubstitutions"
            | "permission",
            _,
        ) => return None,
        (_, Datum::Value { value, .. }) => item(key, MetaValue::Value(value)),
        (_, Datum::Dictionary(dictionary)) => item(key, MetaValue::Dictionary(dictionary)),
        (_, Datum::ListOp(list_op)) => list_items(key, list_op, item_value, list)?,
        (_, Datum::Paths(paths)) => item(key, list(paths.into_iter().map(Value::Path).collect())),
        (_, Datum::Tokens(texts) | Datum::Strings(texts)) => {
            item(key, list(texts.into_iter().map(Value::String).collect()))
        }
        (_, Datum::Doubles(values)) => {
            let numbers = values.into_iter().map(|value| Value::Number(number(value)));
            item(key, list(numbers.collect()))
        }
        (_, Datum::Selections(pairs)) => item(key, MetaValue::StringMap(pairs)),
        (_, Datum::Relocates(pairs)) => item(key, MetaValue::Relocates(pairs)),
        (
            _,
            Datum::LayerOffsets(_)
            | Datum::Specifier(_)
            | Datum::Permission(_)
            | Datum::Variability(_)
            | Datum::TimeSamples(_)
            | Datum::Payload(_)
            | Datum::AnimationBlock
            | Datum::Unread(_),
        ) => return None,
    })
}

impl Builder<'_, '_> {
    /// What `read` gives for field `name` of `node`. A value that it does not
    /// take is reported as not read.
    fn field<T>(
        &mut self,
        node: &mut Node,
        name: &'static str,
        read: impl FnOnce(Datum) -> Option<T>,
    ) -> Option<T> {
        self.read(node.take(name)?, name, read)
    }

    fn read<T>(
        &mut self,
        datum: Datum,
        name: &'static str,
        read: impl FnOnce(Datum) -> Option<T>,
    ) -> Option<T> {
        let what = match &datum {
            Datum::Unread(what) => *what,
            _ => name,
        };
        let value = read(datum);
        if value.is_none() {
            self.unread.insert(what);
        }
        value
    }

    fn take(&mut self, index: usize) -> Result<Node, CodecError> {
        self.nodes
            .get_mut(index)
            .and_then(Option::take)
            .ok_or_else(|| malformed("a spec is reached twice"))
    }

    fn ordered(&self, node: &Node, accept: impl Fn(&Node) -> bool, order: &[String]) -> Vec<usize> {
        let mut ranks = std::collections::HashMap::with_capacity(order.len());
        for (rank, name) in order.iter().enumerate() {
            ranks.entry(name.as_str()).or_insert(rank);
        }
        let mut children: Vec<(usize, usize)> = node
            .children
            .iter()
            .filter_map(|child| {
                let spec = self.nodes.get(*child)?.as_ref()?;
                accept(spec).then(|| {
                    let rank = ranks
                        .get(variant_name(&spec.element))
                        .copied()
                        .unwrap_or(order.len());
                    (rank, *child)
                })
            })
            .collect();
        children.sort_by_key(|(rank, _)| *rank);
        children.into_iter().map(|(_, child)| child).collect()
    }

    fn body(&mut self, node: &mut Node) -> Result<PrimBody, CodecError> {
        let ctx = self.ctx;
        let _depth = ctx.enter_nested("usdc_prim_nesting")?;
        let [child_names, property_names, set_names] =
            ["primChildren", "properties", "variantSetChildren"]
                .map(|name| self.field(node, name, names).unwrap_or_default());
        let mut body = PrimBody::default();
        body.child_orders
            .extend(self.field(node, "primOrder", names));
        body.property_orders
            .extend(self.field(node, "propertyOrder", names));
        for child in self.ordered(node, |spec| spec.spec_type == PRIM, &child_names) {
            let child = self.take(child)?;
            body.children.push(self.prim(child)?);
        }
        let properties = self.ordered(
            node,
            |spec| matches!(spec.spec_type, ATTRIBUTE | RELATIONSHIP),
            &property_names,
        );
        for child in properties {
            let child = self.take(child)?;
            if child.spec_type == ATTRIBUTE {
                self.attribute(child, &mut body.properties);
            } else {
                self.relationship(child, &mut body.properties);
            }
        }
        for set in self.ordered(node, |spec| spec.spec_type == VARIANT_SET, &set_names) {
            let mut set = self.take(set)?;
            let set_name = variant_name(&set.element).to_owned();
            let variant_names = self
                .field(&mut set, "variantChildren", names)
                .unwrap_or_default();
            let in_set = |spec: &Node| {
                spec.spec_type == VARIANT && variant_set_name(&spec.element) == set_name
            };
            let mut variants = Vec::new();
            for variant in self.ordered(node, in_set, &variant_names) {
                let mut variant = self.take(variant)?;
                let body = self.body(&mut variant)?;
                let name = variant_name(&variant.element).to_owned();
                variants.push(Variant {
                    name,
                    metadata: self.remaining_metadata(&mut variant),
                    body,
                });
            }
            body.variant_sets.push(VariantSet {
                name: set_name,
                variants,
            });
        }
        Ok(body)
    }

    fn remaining_metadata(&mut self, node: &mut Node) -> Vec<MetaItem> {
        let mut out = Vec::new();
        for (key, datum) in std::mem::take(&mut node.fields) {
            let items = self.read(datum, "metadata value", |datum| metadata(&key, datum));
            out.extend(items.into_iter().flatten());
        }
        out
    }

    fn prim(&mut self, mut node: Node) -> Result<PrimSpec, CodecError> {
        let specifier = self
            .field(&mut node, "specifier", |datum| specifier(&datum))
            .unwrap_or(Specifier::Over);
        let type_name = self
            .field(&mut node, "typeName", text)
            .filter(|name| !name.is_empty());
        let body = self.body(&mut node)?;
        Ok(PrimSpec {
            specifier,
            type_name,
            name: node.element.clone(),
            metadata: self.remaining_metadata(&mut node),
            body,
            offset: 0,
        })
    }

    fn attribute(&mut self, mut node: Node, out: &mut Vec<PropertySpec>) {
        let declared = self.field(&mut node, "typeName", text).unwrap_or_default();
        let (type_name, array) = match declared.strip_suffix("[]") {
            Some(base) => (base.to_owned(), true),
            None => (declared, false),
        };
        let custom = self.field(&mut node, "custom", flag).unwrap_or(false);
        let variability = match self.field(&mut node, "variability", |datum| varying(&datum)) {
            Some(false) => Variability::Uniform,
            _ => Variability::Varying,
        };
        let default = node
            .take("default")
            .and_then(|datum| self.attribute_value(datum));
        let samples = self
            .field(&mut node, "timeSamples", |datum| match datum {
                Datum::TimeSamples(samples) => Some(samples),
                _ => None,
            })
            .map(|samples| {
                let read = |(time, datum)| {
                    Some(TimeSample {
                        time: number(time),
                        value: self.attribute_value(datum)?,
                    })
                };
                samples.into_iter().filter_map(read).collect::<Vec<_>>()
            });
        let connections = self
            .field(&mut node, "connectionPaths", path_lists)
            .unwrap_or_default();
        if node.take("spline").is_some() {
            self.unread.insert("spline");
        }
        node.take("connectionChildren");
        let metadata = self.remaining_metadata(&mut node);
        let spec = |list_op, field, metadata| {
            PropertySpec::Attribute(AttributeSpec {
                list_op,
                custom,
                variability,
                type_name: type_name.clone(),
                array,
                name: node.element.clone(),
                field,
                metadata,
                offset: 0,
            })
        };
        let primary = match default {
            Some(value) => Some(AttributeField::Default(value)),
            None if !metadata.is_empty() || (samples.is_none() && connections.is_empty()) => {
                Some(AttributeField::Declared)
            }
            None => None,
        };
        let mut metadata = Some(metadata);
        if let Some(field) = primary {
            out.push(spec(None, field, metadata.take().unwrap_or_default()));
        }
        if let Some(samples) = samples {
            out.push(spec(
                None,
                AttributeField::TimeSamples(samples),
                metadata.take().unwrap_or_default(),
            ));
        }
        for (list_op, list) in connections {
            out.push(spec(
                list_op,
                AttributeField::Connect(list),
                metadata.take().unwrap_or_default(),
            ));
        }
    }

    fn attribute_value(&mut self, datum: Datum) -> Option<AttributeValue> {
        let list = |values: Vec<Value>| AttributeValue::Value(Value::List(values));
        self.read(datum, "attribute value", |datum| match datum {
            Datum::Value { value, .. } => Some(AttributeValue::Value(value)),
            Datum::Block => Some(AttributeValue::None),
            Datum::AnimationBlock => Some(AttributeValue::AnimationBlock),
            Datum::Tokens(texts) | Datum::Strings(texts) => {
                Some(list(texts.into_iter().map(Value::String).collect()))
            }
            Datum::Doubles(values) => Some(list(values.into_iter().map(real).collect())),
            _ => None,
        })
    }

    fn relationship(&mut self, mut node: Node, out: &mut Vec<PropertySpec>) {
        let custom = self.field(&mut node, "custom", flag).unwrap_or(false);
        let varying = self
            .field(&mut node, "variability", |datum| varying(&datum))
            .unwrap_or(false);
        let targets = self
            .field(&mut node, "targetPaths", path_lists)
            .unwrap_or_default();
        node.take("targetChildren");
        let mut metadata = Some(self.remaining_metadata(&mut node));
        let spec = |list_op, field, metadata| {
            PropertySpec::Relationship(RelationshipSpec {
                list_op,
                custom,
                varying,
                name: node.element.clone(),
                field,
                metadata,
                offset: 0,
            })
        };
        if targets.is_empty() {
            out.push(spec(
                None,
                RelationshipField::Declared,
                metadata.take().unwrap_or_default(),
            ));
        }
        for (list_op, list) in targets {
            out.push(spec(
                list_op,
                RelationshipField::Targets(list),
                metadata.take().unwrap_or_default(),
            ));
        }
    }

    fn layer(&mut self, mut root: Node) -> Result<Layer, CodecError> {
        let [root_names, sublayers] = ["primChildren", "subLayers"]
            .map(|name| self.field(&mut root, name, names).unwrap_or_default());
        let root_order = self.field(&mut root, "primOrder", names);
        let offsets = self
            .field(&mut root, "subLayerOffsets", |datum| match datum {
                Datum::LayerOffsets(offsets) => Some(offsets),
                _ => None,
            })
            .unwrap_or_default();
        let mut metadata = Vec::new();
        if !sublayers.is_empty() {
            let layers = sublayers
                .into_iter()
                .enumerate()
                .map(|(index, asset)| {
                    let (offset, scale) = offsets.get(index).copied().unwrap_or((0.0, 1.0));
                    SubLayer {
                        asset,
                        offset: (offset != 0.0).then(|| number(offset)),
                        scale: (scale != 1.0).then(|| number(scale)),
                    }
                })
                .collect();
            metadata.push(MetaItem {
                list_op: None,
                key: "subLayers".to_owned(),
                value: MetaValue::SubLayers(layers),
            });
        }
        metadata.extend(self.remaining_metadata(&mut root));
        let mut prims = Vec::new();
        for child in self.ordered(&root, |spec| spec.spec_type == PRIM, &root_names) {
            let child = self.take(child)?;
            prims.push(self.prim(child)?);
        }
        Ok(Layer {
            metadata,
            prims,
            root_order,
            cut: false,
        })
    }
}

fn variant_set_name(element: &str) -> &str {
    element
        .strip_prefix('{')
        .and_then(|rest| rest.split_once('='))
        .map_or(element, |(set, _)| set)
}

fn variant_name(element: &str) -> &str {
    let Some(inner) = element
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
    else {
        return element;
    };
    match inner.split_once('=') {
        Some((set, "")) => set,
        Some((_, variant)) => variant,
        None => inner,
    }
}

pub(super) fn build(
    ctx: &DecodeContext<'_>,
    structure: &Structure<'_>,
) -> Result<(Layer, BTreeSet<&'static str>), CodecError> {
    let paths = path_strings(ctx, structure)?;
    let mut unpacker = Unpacker::new(ctx, structure, &paths);
    let mut by_path: Vec<Option<usize>> = ctx.alloc_filled(paths.len(), None, "usdc_specs")?;
    let mut nodes = Vec::new();
    let mut root = None;
    for spec in &structure.specs {
        let slot = by_path
            .get_mut(spec.path)
            .ok_or_else(|| malformed("a spec names no path"))?;
        if slot.is_some() {
            return Err(malformed("two specs name one path"));
        }
        *slot = Some(nodes.len());
        if spec.kind == PSEUDO_ROOT {
            root = Some(nodes.len());
        }
        let mut fields = Vec::new();
        for field in structure.field_sets.iter().skip(spec.field_set) {
            if *field == FIELD_RUN_END {
                break;
            }
            let field = usize::try_from(*field)
                .ok()
                .and_then(|field| structure.fields.get(field))
                .ok_or_else(|| malformed("a field set names no field"))?;
            let name = unpacker.token(cadmpeg_core::decode::u64_from_index(field.token))?;
            let datum = unpacker.unpack(field.rep)?;
            fields.push((name, datum));
        }
        let element = match &structure.paths.get(spec.path).and_then(Option::as_ref) {
            Some(PathNode {
                parent: Some(_),
                element,
                ..
            }) => structure.tokens.get(*element).cloned().unwrap_or_default(),
            _ => String::new(),
        };
        nodes.push(Some(Node {
            spec_type: spec.kind,
            element,
            fields,
            children: Vec::new(),
        }));
    }
    for (index, spec) in structure.specs.iter().enumerate() {
        let parent = structure
            .paths
            .get(spec.path)
            .and_then(Option::as_ref)
            .and_then(|node| node.parent)
            .and_then(|parent| by_path.get(parent).copied().flatten());
        if let Some(parent) = parent {
            if let Some(Some(node)) = nodes.get_mut(parent) {
                node.children.push(index);
            }
        }
    }
    let mut unread = std::mem::take(&mut unpacker.unread);
    let mut builder = Builder {
        ctx,
        nodes,
        unread: &mut unread,
    };
    let layer = match root {
        Some(root) => {
            let root = builder.take(root)?;
            builder.layer(root)?
        }
        None => Layer::default(),
    };
    // A connection or target spec repeats a path of its property's list.
    let stated = |node: &Node| {
        matches!(
            node.spec_type,
            ATTRIBUTE | PRIM | PSEUDO_ROOT | RELATIONSHIP | VARIANT | VARIANT_SET
        )
    };
    if builder.nodes.iter().flatten().any(stated) {
        unread.insert("specs outside the layer tree");
    }
    Ok((layer, unread))
}

#[cfg(test)]
mod tests;
