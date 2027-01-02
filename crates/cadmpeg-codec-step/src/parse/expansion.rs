// SPDX-License-Identifier: Apache-2.0
//! The values that anchors and instances name: a resource that names an
//! anchor, and an occurrence that the REFERENCE section binds to one.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::graph;
use cadmpeg_core::text::is_guid_hyphenated;
use cadmpeg_core::CodecError;

use super::records::RecordTable;
use super::{try_clone_value, AnchorEntry, ParseError, ReferenceEntry, ReferenceName, Value};

// resource-cap: MAX_EXPANDED_NODES = 4
const MAX_EXPANDED_NODES: usize = 1_000_000;
// resource-cap: MAX_DISCARDED_EXPANDED_NODES = 4
const MAX_DISCARDED_EXPANDED_NODES: usize = 16 * MAX_EXPANDED_NODES;
// resource-cap: MAX_EXPANDED_PAYLOAD_PER_INPUT_BYTE = 4
const MAX_EXPANDED_PAYLOAD_PER_INPUT_BYTE: u64 = 16;
pub(super) const EXPANDED_PAYLOAD_BASE: u64 = 16 * 1024 * 1024;

pub(super) fn payload_limit(input_len: usize) -> Option<u64> {
    MAX_EXPANDED_PAYLOAD_PER_INPUT_BYTE
        .checked_mul(u64_from_index(input_len))?
        .checked_add(EXPANDED_PAYLOAD_BASE)
}

/// A limit or an omitted anchor that stops an expansion. The message is what
/// a loss reports. `omitted_anchor` is the anchor the value named, when that
/// is why the expansion stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ExpansionBound {
    message: String,
    omitted_anchor: Option<String>,
}

impl ExpansionBound {
    fn plain(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            omitted_anchor: None,
        }
    }

    fn naming_omitted_anchor(subject: std::fmt::Arguments<'_>, anchor: &str) -> Self {
        Self {
            message: format!("{subject} names anchor <{anchor}>, which is omitted"),
            omitted_anchor: Some(anchor.to_owned()),
        }
    }

    pub(super) fn omitted_anchor(&self) -> Option<&str> {
        self.omitted_anchor.as_deref()
    }
}

impl std::ops::Deref for ExpansionBound {
    type Target = str;

    fn deref(&self) -> &str {
        &self.message
    }
}

impl PartialEq<str> for ExpansionBound {
    fn eq(&self, other: &str) -> bool {
        self.message == other
    }
}

impl std::fmt::Display for ExpansionBound {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

#[derive(Debug)]
pub(super) enum ResolveError {
    Bounded(ExpansionBound),
    Resource(CodecError),
}

impl ResolveError {
    fn into_parse_error(self, offset: usize) -> ParseError {
        match self {
            Self::Bounded(bound) => ParseError::Syntax {
                offset,
                message: bound.message,
            },
            Self::Resource(error) => ParseError::Resource(error),
        }
    }
}

impl From<CodecError> for ResolveError {
    fn from(error: CodecError) -> Self {
        Self::Resource(error)
    }
}

#[derive(Default)]
pub(super) struct BoundedExpansions {
    pub(super) anchors: BTreeMap<String, ExpansionBound>,
    pub(super) records: BTreeMap<u64, ExpansionBound>,
}

#[derive(Debug)]
pub(super) struct PayloadAllowance {
    limit: u64,
    pub(super) remaining: u64,
}

#[derive(Default)]
struct ExpansionBounds {
    node_limit_at: Option<usize>,
    other_at: Option<(usize, ExpansionBound)>,
}

pub(super) struct ExpansionLimits<N> {
    label: &'static str,
    pub(super) remaining_nodes: usize,
    pub(super) discard_allowance: Option<usize>,
    item_nodes: usize,
    pub(super) payload: PayloadAllowance,
    bounds: BTreeMap<N, ExpansionBounds>,
}

impl<N: Ord> ExpansionLimits<N> {
    fn new(label: &'static str, payload_limit: u64) -> Self {
        Self {
            label,
            remaining_nodes: MAX_EXPANDED_NODES,
            discard_allowance: Some(MAX_DISCARDED_EXPANDED_NODES),
            item_nodes: 0,
            payload: PayloadAllowance {
                limit: payload_limit,
                remaining: payload_limit,
            },
            bounds: BTreeMap::new(),
        }
    }

    fn node_limit_bound(&self) -> ExpansionBound {
        ExpansionBound::plain(format!(
            "{} expansion exceeds {MAX_EXPANDED_NODES} value nodes",
            self.label
        ))
    }

    fn node_limit_error(&self) -> ResolveError {
        ResolveError::Bounded(self.node_limit_bound())
    }

    fn payload_bound(&self) -> ExpansionBound {
        ExpansionBound::plain(format!(
            "{} expansion exceeds {} payload bytes (MAX_EXPANDED_PAYLOAD_PER_INPUT_BYTE)",
            self.label, self.payload.limit
        ))
    }

    fn discard_limit_bound(&self) -> ExpansionBound {
        ExpansionBound::plain(format!(
            "{} expansions omitted at the node limit already copied {MAX_DISCARDED_EXPANDED_NODES} value nodes",
            self.label
        ))
    }

    fn count_item_nodes(&mut self, nodes: usize) -> Result<(), ResolveError> {
        self.item_nodes = self
            .item_nodes
            .checked_add(nodes)
            .ok_or_else(|| self.node_limit_error())?;
        Ok(())
    }

    fn take_nodes(&mut self, nodes: usize) -> Result<(), ResolveError> {
        self.remaining_nodes = self
            .remaining_nodes
            .checked_sub(nodes)
            .ok_or_else(|| self.node_limit_error())?;
        Ok(())
    }

    fn charge_payload(&mut self, octets: u64) -> Result<(), ResolveError> {
        self.payload.remaining = self
            .payload
            .remaining
            .checked_sub(octets)
            .ok_or_else(|| ResolveError::Bounded(self.payload_bound()))?;
        Ok(())
    }

    fn record_bound(&mut self, name: N, nodes: usize, bound: &ExpansionBound) {
        let node_limit = bound == &self.node_limit_bound();
        let met = self.bounds.entry(name).or_default();
        if node_limit {
            met.node_limit_at = Some(met.node_limit_at.map_or(nodes, |at| at.max(nodes)));
        } else if met.other_at.as_ref().is_none_or(|(at, _)| nodes < *at) {
            met.other_at = Some((nodes, bound.clone()));
        }
    }

    fn known_bound(&self, name: &N, nodes: usize) -> Option<ExpansionBound> {
        let met = self.bounds.get(name)?;
        if met.node_limit_at.is_some_and(|at| nodes <= at) {
            return Some(self.node_limit_bound());
        }
        met.other_at
            .as_ref()
            .filter(|(at, _)| *at <= nodes)
            .map(|(_, bound)| bound.clone())
    }
}

pub(super) enum Leaf<N> {
    Kept,
    Replaced,
    Expanded { name: N, used: Option<(usize, u64)> },
    Bounded(ExpansionBound),
}

pub(super) enum KnownOutcome {
    Unchanged,
    Fits,
    Bounded(ExpansionBound),
    Unknown,
}

pub(super) trait NameExpansion {
    type Name: Ord;

    fn limits(&self) -> &ExpansionLimits<Self::Name>;

    fn limits_mut(&mut self) -> &mut ExpansionLimits<Self::Name>;

    fn leaf(&self, value: &Value) -> Leaf<Self::Name>;

    /// `value`, the value of an item, with each name in it expanded.
    fn resolve_value(&mut self, value: &Value) -> Result<Value, ResolveError>;

    /// Resolves every value of one anchor or instance. A value that passes a
    /// limit leaves the item unresolved, returns the bound, and gives back
    /// the nodes that the item's earlier values used.
    fn resolve_item<'v>(
        &mut self,
        values: impl Iterator<Item = &'v mut Value>,
    ) -> Result<Option<ExpansionBound>, ResolveError> {
        let values = values.collect::<Vec<_>>();
        match self.known_outcome(&values) {
            KnownOutcome::Unchanged => return Ok(None),
            KnownOutcome::Bounded(bound) => return Ok(Some(bound)),
            KnownOutcome::Unknown if self.limits().discard_allowance.is_none() => {
                return Ok(Some(self.limits().discard_limit_bound()));
            }
            KnownOutcome::Fits | KnownOutcome::Unknown => {}
        }
        let remaining = self.limits().remaining_nodes;
        self.limits_mut().item_nodes = 0;
        for value in values {
            match self.resolve_value(value) {
                Ok(resolved) => *value = resolved,
                Err(ResolveError::Bounded(bound)) => {
                    let limits = self.limits_mut();
                    limits.remaining_nodes = remaining;
                    limits.discard_allowance = limits
                        .discard_allowance
                        .and_then(|allowance| allowance.checked_sub(limits.item_nodes));
                    return Ok(Some(bound));
                }
                Err(error) => return Err(error),
            }
        }
        Ok(None)
    }

    /// Decides the item from earlier expansions of its top-level names,
    /// without copying.
    fn known_outcome(&self, values: &[&mut Value]) -> KnownOutcome {
        let limits = self.limits();
        let mut nodes_left = limits.remaining_nodes;
        let mut payload_left = limits.payload.remaining;
        let mut changes = false;
        let mut pending = values
            .iter()
            .rev()
            .map(|value| &**value)
            .collect::<Vec<_>>();
        while let Some(value) = pending.pop() {
            match value {
                Value::List(values) => {
                    pending.extend(values.iter().rev());
                    continue;
                }
                Value::Typed(_, value) => {
                    pending.push(value);
                    continue;
                }
                _ => {}
            }
            match self.leaf(value) {
                Leaf::Kept => {}
                Leaf::Replaced => changes = true,
                Leaf::Bounded(bound) => return KnownOutcome::Bounded(bound),
                Leaf::Expanded {
                    used: Some((nodes, octets)),
                    ..
                } => {
                    changes = true;
                    let Some(nodes) = nodes_left.checked_sub(nodes) else {
                        return KnownOutcome::Bounded(limits.node_limit_bound());
                    };
                    let Some(octets) = payload_left.checked_sub(octets) else {
                        return KnownOutcome::Bounded(limits.payload_bound());
                    };
                    nodes_left = nodes;
                    payload_left = octets;
                }
                Leaf::Expanded { name, used: None } => {
                    return limits
                        .known_bound(&name, nodes_left)
                        .map_or(KnownOutcome::Unknown, KnownOutcome::Bounded);
                }
            }
        }
        if changes {
            KnownOutcome::Fits
        } else {
            KnownOutcome::Unchanged
        }
    }
}

pub(super) fn expand_items(
    expansion: &mut impl NameExpansion,
    anchors: &mut [AnchorEntry],
    records: &mut RecordTable,
) -> Result<BoundedExpansions, ParseError> {
    let mut bounded = BoundedExpansions::default();
    for anchor in anchors {
        if let Some(bound) = expansion
            .resolve_item(anchor.values_mut())
            .map_err(|error| error.into_parse_error(0))?
        {
            bounded.anchors.insert(anchor.name.clone(), bound);
        }
    }
    for (id, record) in records.iter_mut() {
        let offset = record.span.start;
        if let Some(bound) = expansion
            .resolve_item(record.values_mut())
            .map_err(|error| error.into_parse_error(offset))?
        {
            bounded.records.insert(id, bound);
        }
    }
    Ok(bounded)
}

pub(super) fn anchor_values(
    anchors: &[AnchorEntry],
    budget: &DecodeContext<'_>,
) -> Result<BTreeMap<String, Value>, CodecError> {
    anchors
        .iter()
        .map(|anchor| Ok((anchor.name.clone(), try_clone_value(&anchor.value, budget)?)))
        .collect()
}

fn local_anchor(uri: &str, anchors: &BTreeMap<&str, usize>) -> Option<usize> {
    anchors.get(uri.strip_prefix('#')?).copied()
}

/// Sets each circular reference between anchor values to `$`, as ISO
/// 10303-21:2016 clause 10.2 requires. A reference is circular when the
/// anchor that it names leads back to the anchor that holds it. Returns one
/// `(offset, message)` diagnostic per cycle set.
pub(super) fn null_circular_anchor_references(anchors: &mut [AnchorEntry]) -> Vec<(usize, String)> {
    fn targets(value: &Value, anchors: &BTreeMap<&str, usize>, found: &mut Vec<usize>) {
        match value {
            Value::Resource(uri) => found.extend(local_anchor(uri, anchors)),
            Value::List(values) => {
                for value in values {
                    targets(value, anchors, found);
                }
            }
            Value::Typed(_, value) => targets(value, anchors, found),
            _ => {}
        }
    }
    fn null(value: &mut Value, circular: &impl Fn(&str) -> bool) -> bool {
        match value {
            Value::Resource(uri) if circular(uri) => {
                *value = Value::Omitted;
                true
            }
            Value::List(values) => {
                let mut changed = false;
                for value in values {
                    changed |= null(value, circular);
                }
                changed
            }
            Value::Typed(_, value) => null(value, circular),
            _ => false,
        }
    }
    let names = anchors
        .iter()
        .map(|anchor| anchor.name.clone())
        .collect::<Vec<_>>();
    let indices = names
        .iter()
        .enumerate()
        .map(|(index, name)| (name.as_str(), index))
        .collect::<BTreeMap<_, _>>();
    let cycles = graph::cycles(anchors.len(), |index| {
        let mut found = Vec::new();
        if let Some(anchor) = anchors.get(index) {
            targets(&anchor.value, &indices, &mut found);
        }
        found
    });
    let mut diagnostics = Vec::new();
    for set in cycles.sets {
        let mut nulled = false;
        for &index in &set {
            if let Some(anchor) = anchors.get_mut(index) {
                nulled |= null(&mut anchor.value, &|uri| {
                    local_anchor(uri, &indices)
                        .is_some_and(|target| set.binary_search(&target).is_ok())
                });
            }
        }
        if nulled {
            let Some(&first) = set.first() else {
                continue;
            };
            let members = set
                .iter()
                .filter_map(|&index| names.get(index).map(|name| format!("<{name}>")))
                .collect::<Vec<_>>()
                .join(", ");
            if let Some(first_anchor) = anchors.get(first) {
                diagnostics.push((
                    first_anchor.span.start,
                    format!("circular anchor reference ({members}); set to $"),
                ));
            }
        }
    }
    diagnostics
}

fn resolve_compound(
    value: &Value,
    mut step: impl FnMut(&Value) -> Result<Value, ResolveError>,
) -> Result<Option<Value>, ResolveError> {
    match value {
        Value::List(values) => {
            let mut resolved = Vec::new();
            for child in values {
                resolved.push(step(child)?);
            }
            Ok(Some(Value::List(resolved.into())))
        }
        Value::Typed(name, nested) => {
            Ok(Some(Value::Typed(name.to_owned(), Box::new(step(nested)?))))
        }
        _ => Ok(None),
    }
}

fn node_payload(value: &Value) -> u64 {
    let octets = match value {
        Value::ConstantEntity(text)
        | Value::ExpressValueConstant(text)
        | Value::Enumeration(text)
        | Value::Resource(text) => text.len(),
        Value::Typed(name, _) => name.len(),
        Value::String(bytes) => bytes.len(),
        Value::Binary(binary) => binary.data().len(),
        Value::Reference(_)
        | Value::ExternalReference(_)
        | Value::Integer(_)
        | Value::Real(_)
        | Value::UninterpretedLiteral(_)
        | Value::Omitted
        | Value::Derived
        | Value::List(_) => 0,
    };
    u64_from_index(octets)
}

pub(super) struct AnchorResolver<'a, 'ctx, 'arena> {
    anchors: &'a BTreeMap<String, Value>,
    omitted_anchors: &'a BTreeMap<String, usize>,
    memo: BTreeMap<&'a str, (Value, usize, u64)>,
    pub(super) limits: ExpansionLimits<&'a str>,
    budget: &'ctx DecodeContext<'arena>,
}

impl<'a, 'ctx, 'arena> AnchorResolver<'a, 'ctx, 'arena> {
    pub(super) fn new(
        anchors: &'a BTreeMap<String, Value>,
        omitted_anchors: &'a BTreeMap<String, usize>,
        payload_limit: u64,
        budget: &'ctx DecodeContext<'arena>,
    ) -> Self {
        Self {
            anchors,
            omitted_anchors,
            memo: BTreeMap::new(),
            limits: ExpansionLimits::new("anchor", payload_limit),
            budget,
        }
    }

    /// The bound of a value that names an omitted anchor.
    fn omitted(&self, value: &Value) -> Option<ExpansionBound> {
        let Value::Resource(uri) = value else {
            return None;
        };
        let name = uri.strip_prefix('#')?;
        self.omitted_anchors
            .contains_key(name)
            .then(|| ExpansionBound::naming_omitted_anchor(format_args!("a value"), name))
    }

    fn named(&self, value: &Value) -> Option<(&'a str, &'a Value)> {
        let Value::Resource(uri) = value else {
            return None;
        };
        let (name, source) = self.anchors.get_key_value(uri.strip_prefix('#')?)?;
        Some((name.as_str(), source))
    }

    fn resolve(
        &mut self,
        value: &Value,
        in_anchor: bool,
        nodes_left: usize,
    ) -> Result<(Value, usize, usize), ResolveError> {
        let _nested = self.budget.enter_nested("step_anchor_reference")?;
        self.limits.count_item_nodes(1)?;
        if let Some(bound) = self.omitted(value) {
            return Err(ResolveError::Bounded(bound));
        }
        if let Some((name, source)) = self.named(value) {
            if let Some((value, nodes, octets)) = self.memo.get(name) {
                if *nodes > nodes_left {
                    return Err(self.limits.node_limit_error());
                }
                self.limits.charge_payload(*octets)?;
                let (value, nodes) = (try_clone_value(value, self.budget)?, *nodes);
                self.limits.count_item_nodes(nodes)?;
                return Ok((value, nodes, nodes));
            }
            let expanded = self.expand(name, source, nodes_left);
            if !in_anchor {
                if let Err(ResolveError::Bounded(bound)) = &expanded {
                    self.limits.record_bound(name, nodes_left, bound);
                }
            }
            return expanded;
        }
        if in_anchor {
            self.limits.charge_payload(node_payload(value))?;
        }
        let (mut nodes, mut expanded_nodes) = (1usize, 0usize);
        let label = self.limits.label;
        let node_err = || {
            ResolveError::Bounded(ExpansionBound::plain(format!(
                "{label} expansion exceeds {MAX_EXPANDED_NODES} value nodes"
            )))
        };
        let resolved = resolve_compound(value, |child| {
            let remaining = nodes_left
                .checked_sub(expanded_nodes)
                .ok_or_else(node_err)?;
            let (child, child_nodes, child_expanded) = self.resolve(child, in_anchor, remaining)?;
            nodes = nodes.checked_add(child_nodes).ok_or_else(node_err)?;
            expanded_nodes = expanded_nodes
                .checked_add(child_expanded)
                .ok_or_else(node_err)?;
            Ok(child)
        })?;
        let resolved = match resolved {
            Some(value) => value,
            None => try_clone_value(value, self.budget)?,
        };
        Ok((resolved, nodes, expanded_nodes))
    }

    fn expand(
        &mut self,
        name: &'a str,
        source: &Value,
        nodes_left: usize,
    ) -> Result<(Value, usize, usize), ResolveError> {
        let counted = value_node_count(source, MAX_EXPANDED_NODES, self.budget);
        self.limits
            .count_item_nodes(counted.as_ref().map_or(MAX_EXPANDED_NODES, |nodes| *nodes))?;
        counted?;
        let payload_before = self.limits.payload.remaining;
        let (value, nodes, _) = self.resolve(source, true, nodes_left)?;
        if nodes > nodes_left {
            return Err(self.limits.node_limit_error());
        }
        let octets = payload_before
            .checked_sub(self.limits.payload.remaining)
            .ok_or_else(|| {
                ResolveError::Resource(CodecError::malformed(
                    "STEP expanded payload counter increased during resolve",
                ))
            })?;
        let memo = try_clone_value(&value, self.budget)?;
        self.memo.insert(name, (memo, nodes, octets));
        Ok((value, nodes, nodes))
    }
}

impl<'a> NameExpansion for AnchorResolver<'a, '_, '_> {
    type Name = &'a str;

    fn limits(&self) -> &ExpansionLimits<&'a str> {
        &self.limits
    }

    fn limits_mut(&mut self) -> &mut ExpansionLimits<&'a str> {
        &mut self.limits
    }

    fn leaf(&self, value: &Value) -> Leaf<&'a str> {
        if let Some(bound) = self.omitted(value) {
            return Leaf::Bounded(bound);
        }
        match self.named(value) {
            Some((name, _)) => Leaf::Expanded {
                name,
                used: self
                    .memo
                    .get(name)
                    .map(|(_, nodes, octets)| (*nodes, *octets)),
            },
            None => Leaf::Kept,
        }
    }

    fn resolve_value(&mut self, value: &Value) -> Result<Value, ResolveError> {
        let (value, _, expanded_nodes) = self.resolve(value, false, self.limits.remaining_nodes)?;
        self.limits.take_nodes(expanded_nodes)?;
        Ok(value)
    }
}

pub(super) struct ReferenceResolver<'a, 'ctx, 'arena> {
    bindings: BTreeMap<ReferenceName, &'a str>,
    anchors: &'a BTreeMap<String, Value>,
    omitted_anchors: &'a BTreeMap<String, usize>,
    stack: Vec<ReferenceName>,
    used: BTreeMap<ReferenceName, (usize, u64)>,
    pub(super) unresolved: BTreeMap<ReferenceName, String>,
    pub(super) limits: ExpansionLimits<ReferenceName>,
    budget: &'ctx DecodeContext<'arena>,
}

impl<'a, 'ctx, 'arena> ReferenceResolver<'a, 'ctx, 'arena> {
    pub(super) fn new(
        references: &'a [ReferenceEntry],
        anchors: &'a BTreeMap<String, Value>,
        omitted_anchors: &'a BTreeMap<String, usize>,
        payload_limit: u64,
        budget: &'ctx DecodeContext<'arena>,
    ) -> Self {
        Self {
            bindings: references
                .iter()
                .map(|reference| (reference.name, reference.uri.as_str()))
                .collect(),
            anchors,
            omitted_anchors,
            stack: Vec::new(),
            used: BTreeMap::new(),
            unresolved: BTreeMap::new(),
            limits: ExpansionLimits::new("external reference", payload_limit),
            budget,
        }
    }

    fn note_unresolved(
        &mut self,
        key: ReferenceName,
        reason: String,
    ) -> Result<Value, ResolveError> {
        self.unresolved.entry(key).or_insert(reason);
        self.clone_leaf(&Value::Omitted)
    }

    fn clone_leaf(&mut self, value: &Value) -> Result<Value, ResolveError> {
        self.consume_materialized_node(value)?;
        Ok(try_clone_value(value, self.budget)?)
    }

    fn resolve_occurrence(
        &mut self,
        key: ReferenceName,
        original: &Value,
    ) -> Result<Value, ResolveError> {
        let Some(uri) = self.bindings.get(&key).copied() else {
            return self.clone_leaf(original);
        };
        let Some((path, fragment)) = uri.split_once('#') else {
            return self.clone_leaf(&Value::Omitted);
        };
        if !path.is_empty() {
            return self.clone_leaf(original);
        }
        if self.stack.contains(&key) {
            return self.note_unresolved(key, format!("circular reference through <{fragment}>"));
        }
        if self.omitted_anchors.contains_key(fragment) {
            return Err(ResolveError::Bounded(
                ExpansionBound::naming_omitted_anchor(format_args!("REFERENCE {key}"), fragment),
            ));
        }
        let Some(anchor) = self.anchors.get(fragment) else {
            return if is_guid_hyphenated(fragment) {
                self.clone_leaf(original)
            } else {
                self.note_unresolved(key, format!("missing local anchor <{fragment}>"))
            };
        };
        let top_level = self.stack.is_empty();
        let remaining = self.limits.remaining_nodes;
        let payload_before = self.limits.payload.remaining;
        self.stack.push(key);
        let resolved = self.resolve_value(anchor);
        self.stack.pop();
        if top_level {
            match &resolved {
                Ok(_) => {
                    if let (Some(nodes), Some(octets)) = (
                        remaining.checked_sub(self.limits.remaining_nodes),
                        payload_before.checked_sub(self.limits.payload.remaining),
                    ) {
                        self.used.insert(key, (nodes, octets));
                    }
                }
                Err(ResolveError::Bounded(bound)) => {
                    self.limits.record_bound(key, remaining, bound);
                }
                Err(ResolveError::Resource(_)) => {}
            }
        }
        let resolved = resolved?;
        if let Value::Resource(uri) = &resolved {
            return if uri.contains('#') {
                self.clone_leaf(original)
            } else {
                self.note_unresolved(
                    key,
                    format!("anchor <{fragment}> resolved to a URI without a fragment"),
                )
            };
        }
        if !reference_target_matches(key, &resolved) {
            return self.note_unresolved(
                key,
                format!("anchor <{fragment}> target kind does not match {key}"),
            );
        }
        Ok(resolved)
    }

    fn consume_materialized_node(&mut self, value: &Value) -> Result<(), ResolveError> {
        if !self.stack.is_empty() {
            self.limits.take_nodes(1)?;
            self.limits.charge_payload(node_payload(value))?;
        }
        Ok(())
    }
}

impl NameExpansion for ReferenceResolver<'_, '_, '_> {
    type Name = ReferenceName;

    fn limits(&self) -> &ExpansionLimits<ReferenceName> {
        &self.limits
    }

    fn limits_mut(&mut self) -> &mut ExpansionLimits<ReferenceName> {
        &mut self.limits
    }

    fn leaf(&self, value: &Value) -> Leaf<ReferenceName> {
        let name = match value {
            Value::Reference(id) => ReferenceName::Entity(*id),
            Value::ExternalReference(id) => ReferenceName::Value(*id),
            _ => return Leaf::Kept,
        };
        let Some(uri) = self.bindings.get(&name) else {
            return Leaf::Kept;
        };
        let Some(("", fragment)) = uri.split_once('#') else {
            return Leaf::Replaced;
        };
        if self.omitted_anchors.contains_key(fragment) {
            return Leaf::Bounded(ExpansionBound::naming_omitted_anchor(
                format_args!("REFERENCE {name}"),
                fragment,
            ));
        }
        if !self.anchors.contains_key(fragment) {
            return Leaf::Replaced;
        }
        Leaf::Expanded {
            name,
            used: self.used.get(&name).copied(),
        }
    }

    fn resolve_value(&mut self, value: &Value) -> Result<Value, ResolveError> {
        let _nested = self.budget.enter_nested("step_reference_expansion")?;
        self.limits.count_item_nodes(1)?;
        match value {
            Value::Reference(id) => self.resolve_occurrence(ReferenceName::Entity(*id), value),
            Value::ExternalReference(id) => {
                self.resolve_occurrence(ReferenceName::Value(*id), value)
            }
            _ => {
                self.consume_materialized_node(value)?;
                if let Value::List(values) = value {
                    if !self.stack.is_empty() && values.len() > self.limits.remaining_nodes {
                        return Err(self.limits.node_limit_error());
                    }
                }
                match resolve_compound(value, |child| self.resolve_value(child))? {
                    Some(value) => Ok(value),
                    None => Ok(try_clone_value(value, self.budget)?),
                }
            }
        }
    }
}

fn reference_target_matches(name: ReferenceName, value: &Value) -> bool {
    match name {
        ReferenceName::Entity(_) => matches!(value, Value::Reference(_) | Value::ConstantEntity(_)),
        ReferenceName::Value(_) => !matches!(
            value,
            Value::Reference(_) | Value::ConstantEntity(_) | Value::Resource(_)
        ),
    }
}

pub(super) fn value_node_count(
    value: &Value,
    limit: usize,
    budget: &DecodeContext<'_>,
) -> Result<usize, ResolveError> {
    fn visit(
        value: &Value,
        remaining: &mut usize,
        limit: usize,
        budget: &DecodeContext<'_>,
    ) -> Result<(), ResolveError> {
        let _depth_guard = budget.enter_nested("step_value_node_count")?;
        *remaining = remaining.checked_sub(1).ok_or_else(|| {
            ResolveError::Bounded(ExpansionBound::plain(format!(
                "anchor value exceeds {limit} value nodes"
            )))
        })?;
        match value {
            Value::List(values) => {
                for child in values {
                    visit(child, remaining, limit, budget)?;
                }
            }
            Value::Typed(_, child) => visit(child, remaining, limit, budget)?,
            _ => {}
        }
        Ok(())
    }

    let mut remaining = limit;
    visit(value, &mut remaining, limit, budget)?;
    limit.checked_sub(remaining).ok_or_else(|| {
        ResolveError::Resource(CodecError::malformed(
            "STEP value node counter increased during count",
        ))
    })
}
