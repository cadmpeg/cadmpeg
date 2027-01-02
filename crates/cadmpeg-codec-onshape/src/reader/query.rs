// SPDX-License-Identifier: Apache-2.0
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_container::compression::inflate_exact_into;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, ExpandSpec};
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::{hex_number, is_lower_hex_digit};
use cadmpeg_core::CodecError;

use base64::Engine;
use serde_json::{Map, Value};

use super::refusal::{Reading, Refusal};

mod script;

const BYTES: usize = 1024 * 1024;
const CACHE_BYTES: usize = 4 * BYTES;
// resource-cap: MAX_PARTS = 2
const MAX_PARTS: usize = 16;
fn refused() -> Refusal {
    Refusal::form("the compressed query encoding is not supported yet")
}

pub(super) fn is_expression(string: &str) -> bool {
    string.contains("qCompressed(") || script::is_script(string)
}

pub(super) fn is_plain_dummy(query: &Value) -> bool {
    query
        .get("queryString")
        .and_then(Value::as_str)
        .is_some_and(script::is_script)
        && resolved(query)
            .is_ok_and(|query| query.get("queryType").and_then(Value::as_str) == Some("DUMMY"))
}

pub(super) fn needs_deterministic_ids(query: &Value) -> bool {
    let has_expression = query.get("queryString").is_some_and(|value| {
        !value.is_null() && value.as_str().is_none_or(|text| !text.trim().is_empty())
    });
    has_expression
        && match query.get("deterministicIds") {
            None | Some(Value::Null) => true,
            Some(Value::Array(ids)) => ids.is_empty(),
            _ => false,
        }
}

pub(super) fn has_unresolved_ids(parameter: &Value) -> bool {
    super::rows(parameter, "queries").is_ok_and(|rows| rows.iter().any(needs_deterministic_ids))
}

pub(super) fn resolved_leaves(source: &Value) -> Reading<Vec<Value>> {
    let mut pending = vec![source.clone()];
    let mut leaves = Vec::new();
    while let Some(node) = pending.pop() {
        let expanded = match node.get("queryString").and_then(Value::as_str) {
            Some(text) if text.contains("qCompressed(") => Some(resolved(&node)?),
            Some(text) if script::is_script(text) => resolved(&node).ok(),
            _ => None,
        };
        let mut query = if let Some(inner) = expanded {
            let inner_obj = inner
                .as_object()
                .ok_or("dependency query is not an object")?;
            let mut merged = node.clone();
            for (key, value) in inner_obj {
                if merged.get(key).is_some_and(|outer| outer != value) {
                    return Err("feature dependency query fields contradict each other".into());
                }
                merged[key] = value.clone();
            }
            merged
        } else {
            node
        };
        if query.get("queryType").and_then(Value::as_str) == Some("UNION") {
            let children = super::rows(&query, "subqueries")?.to_vec();
            if children.is_empty() {
                return Err("the query union is empty".into());
            }
            let inherited: Vec<(String, Value)> = query
                .as_object()
                .ok_or("dependency query is not an object")?
                .iter()
                .filter(|(key, _)| {
                    !matches!(
                        key.as_str(),
                        "btType"
                            | "nodeId"
                            | "queryString"
                            | "deterministicIds"
                            | "queryType"
                            | "subqueries"
                    )
                })
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            for mut child in children.into_iter().rev() {
                let child_obj = child
                    .as_object_mut()
                    .ok_or("dependency query is not an object")?;
                for (key, value) in &inherited {
                    if child_obj.get(key).is_some_and(|existing| existing != value) {
                        return Err("feature dependency query fields contradict each other".into());
                    }
                    child_obj
                        .entry(key.clone())
                        .or_insert_with(|| value.clone());
                }
                pending.push(child);
            }
        } else {
            if let Some(obj) = query.as_object_mut() {
                obj.remove("subqueries");
            }
            leaves.push(query);
        }
        if pending
            .len()
            .checked_add(leaves.len())
            .ok_or("the query union exceeds the row limit")?
            > crate::archive::ROWS
        {
            return Err("the query union exceeds the row limit".into());
        }
    }
    Ok(leaves)
}

/// The argument of a stored `qCompressed` call.
enum Compressed {
    Literal(String),
    /// A zlib member that states its expanded size.
    Member {
        size: u64,
        bytes: Vec<u8>,
    },
}

fn compressed(source: &str) -> Reading<Compressed> {
    if source.len() > BYTES {
        return Err("the compressed query exceeds the size limit".into());
    }
    let source = source
        .trim()
        .strip_prefix("query=")
        .unwrap_or(source.trim());
    let args = source
        .strip_prefix("qCompressed(")
        .and_then(|s| s.trim_end_matches(';').strip_suffix(')'))
        .ok_or_else(refused)?;
    let (version, args) = args.split_once(',').ok_or_else(refused)?;
    let (literal, binding) = args.rsplit_once(',').ok_or_else(refused)?;
    if version.trim() != "1.0" || binding.trim() != "id" {
        return Err(refused());
    }
    let literal: String = serde_json::from_str(literal.trim()).map_err(|_| refused())?;
    let Some(member) = literal.strip_prefix('&') else {
        return Ok(Compressed::Literal(literal));
    };
    let (size, data) = member.split_once('$').ok_or_else(refused)?;
    let size = hex_number(size.as_bytes()).ok_or_else(refused)?;
    if size > u64_from_index(BYTES) {
        return Err("the compressed query exceeds the size limit".into());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|_| refused())?;
    Ok(Compressed::Member { size, bytes })
}

/// Charges `ctx` for the expansion of each compressed query in `record`. The
/// reader of a query reports data that does not expand.
pub(super) fn admit(ctx: &DecodeContext<'_>, record: &Value) -> Result<(), CodecError> {
    match record {
        Value::Array(items) => items.iter().try_for_each(|item| admit(ctx, item)),
        Value::Object(fields) => {
            if let Some(Ok(Compressed::Member { bytes, .. })) = fields
                .get("queryString")
                .and_then(Value::as_str)
                .map(compressed)
            {
                let mut writer = ctx.begin_expand(ExpandSpec::Unknown)?;
                let mut charged = Ok(());
                let expanded = inflate_exact_into(&bytes, true, u64_from_index(BYTES), |chunk| {
                    if charged.is_ok() {
                        charged = writer.write(chunk);
                    }
                });
                drop(expanded);
                charged?;
            }
            fields.values().try_for_each(|field| admit(ctx, field))
        }
        _ => Ok(()),
    }
}

pub(crate) fn resolved(query: &Value) -> Reading<Value> {
    let source = super::text(query, "queryString")?;
    if source.len() <= BYTES && script::is_script(source) {
        return script::resolved(source);
    }
    let expanded = match compressed(source)? {
        Compressed::Literal(literal) => literal,
        Compressed::Member { size, bytes } => {
            let mut expanded = Vec::new();
            inflate_exact_into(&bytes, true, u64_from_index(BYTES), |chunk| {
                expanded.extend_from_slice(chunk);
            })
            .map_err(|_| refused())?;
            if u64_from_index(expanded.len()) != size {
                return Err("the compressed query length does not match its data".into());
            }
            String::from_utf8(expanded).map_err(|_| refused())?
        }
    };
    let mut reader = Reader {
        rest: expanded.strip_prefix('%').ok_or_else(refused)?,
        strings: Vec::new(),
        values: Vec::new(),
        cached: 0,
        nodes: 0,
    };
    let Expanded { value, .. } = reader.value(0)?;
    if !reader.rest.is_empty() {
        return Err(refused());
    }
    Ok(value)
}

#[derive(Clone)]
struct Expanded {
    value: Value,
    bytes: usize,
    height: usize,
}

struct Reader<'a> {
    rest: &'a str,
    strings: Vec<String>,
    values: Vec<Expanded>,
    cached: usize,
    nodes: usize,
}

impl Reader<'_> {
    fn charge(&mut self, bytes: usize) -> Reading<()> {
        self.cached = self.cached.checked_add(bytes).ok_or_else(refused)?;
        if self.cached > CACHE_BYTES {
            return Err("the compressed query exceeds the reference limit".into());
        }
        Ok(())
    }

    fn integer(&mut self) -> Reading<i64> {
        let end = self
            .rest
            .char_indices()
            .take_while(|(i, c)| {
                u8::try_from(*c).is_ok_and(is_lower_hex_digit) || (*i == 0 && *c == '-')
            })
            .last()
            .and_then(|(i, _)| i.checked_add(1))
            .ok_or_else(refused)?;
        let (number, rest) = self.rest.split_at(end);
        self.rest = rest;
        i64::from_str_radix(number, 16).map_err(|_| refused())
    }

    fn count(&mut self) -> Reading<usize> {
        let count = usize::try_from(self.integer()?).map_err(|_| refused())?;
        if count > crate::archive::ROWS {
            return Err("the compressed query exceeds the row limit".into());
        }
        Ok(count)
    }

    fn intern(&mut self, string: String) -> Reading<String> {
        if self.strings.len() >= crate::archive::ROWS {
            return Err("the compressed query exceeds the reference limit".into());
        }
        self.charge(string.len())?;
        self.strings.push(string.clone());
        Ok(string)
    }

    fn fragment(&mut self, size: i64) -> Reading<String> {
        if size < 0 {
            let index = size
                .checked_neg()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or_else(refused)?;
            return self.strings.get(index).cloned().ok_or_else(refused);
        }
        let size = usize::try_from(size).map_err(|_| refused())?;
        let string = self.rest.get(..size).ok_or_else(refused)?.to_owned();
        self.rest = self.rest.get(size..).ok_or_else(refused)?;
        self.intern(string)
    }

    fn string(&mut self) -> Reading<String> {
        let mut sizes = vec![self.integer()?];
        while let Some(rest) = self.rest.strip_prefix('.') {
            if sizes.len() >= MAX_PARTS {
                return Err(Refusal::form(
                    "a compressed query string joins more fragments than the limit",
                ));
            }
            self.rest = rest;
            sizes.push(self.integer()?);
        }
        self.rest = self.rest.strip_prefix('$').ok_or_else(refused)?;
        let mut parts = sizes.into_iter();
        let mut string = self.fragment(parts.next().ok_or_else(refused)?)?;
        let mut joined = false;
        for size in parts {
            joined = true;
            string.push('.');
            string.push_str(&self.fragment(size)?);
        }
        if joined {
            string = self.intern(string)?;
        }
        Ok(string)
    }

    fn value(&mut self, depth: usize) -> Reading<Expanded> {
        self.nodes = self.nodes.checked_add(1).ok_or_else(refused)?;
        if depth > 64 || self.nodes > crate::archive::ROWS {
            return Err("the compressed query exceeds the nesting or row limit".into());
        }
        let next_depth = depth.checked_add(1).ok_or_else(refused)?;
        let tag = self.rest.chars().next().ok_or_else(refused)?;
        self.rest = self.rest.get(1..).ok_or_else(refused)?;
        if matches!(tag, 'B' | 'C') {
            let class = if tag == 'B' {
                self.string()?
            } else {
                let index = self.count()?;
                self.strings.get(index).cloned().ok_or_else(refused)?
            };
            if !matches!(class.as_str(), "Query" | "QueryType" | "EntityType" | "Id") {
                return Err(Refusal::form(
                    "this compressed query value type is not supported yet",
                ));
            }
            return self.value(next_depth);
        }
        let mut size: usize = 2;
        let mut height: usize = 0;
        let value = match tag {
            'S' => Value::String(self.string()?),
            'T' => Value::Bool(true),
            'F' => Value::Bool(false),
            'R' => {
                let index = self.count()?;
                let size = self.values.get(index).ok_or_else(refused)?.bytes;
                self.charge(size)?;
                return self.values.get(index).cloned().ok_or_else(refused);
            }
            'D' => Value::from(self.integer()?),
            'A' => {
                let count = self.count()?;
                let mut array = Vec::new();
                for _ in 0..count {
                    let child = self.value(next_depth)?;
                    size = size
                        .checked_add(child.bytes)
                        .and_then(|n| n.checked_add(usize::from(!array.is_empty())))
                        .ok_or_else(refused)?;
                    height = height.max(child.height.checked_add(1).ok_or_else(refused)?);
                    array.push(child.value);
                }
                Value::Array(array)
            }
            'M' => {
                let count = self.count()?;
                let mut map = Map::new();
                for _ in 0..count {
                    let Expanded {
                        value: Value::String(key),
                        bytes: key_bytes,
                        ..
                    } = self.value(next_depth)?
                    else {
                        return Err(refused());
                    };
                    let child = self.value(next_depth)?;
                    size = size
                        .checked_add(key_bytes)
                        .and_then(|n| n.checked_add(1))
                        .and_then(|n| n.checked_add(child.bytes))
                        .and_then(|n| n.checked_add(usize::from(!map.is_empty())))
                        .ok_or_else(refused)?;
                    height = height.max(child.height.checked_add(1).ok_or_else(refused)?);
                    if map.insert(key, child.value).is_some() {
                        return Err("the compressed query repeats a field".into());
                    }
                }
                Value::Object(map)
            }
            _ => return Err(refused()),
        };
        if height > 64 {
            return Err("the compressed query exceeds the nesting limit".into());
        }
        if !matches!(tag, 'A' | 'M') {
            size = json::to_vec(&value).map_err(|_| refused())?.len();
        }
        self.charge(size)?;
        let expanded = Expanded {
            value,
            bytes: size,
            height,
        };
        // A Boolean is written in place each time: the encoding gives it no back-reference
        // index, so it does not take a slot of the value table.
        if !matches!(tag, 'T' | 'F') {
            self.values.push(expanded.clone());
        }
        Ok(expanded)
    }
}

#[cfg(test)]
mod tests;
