// SPDX-License-Identifier: Apache-2.0
//! `Part` fillets and chamfers whose edges differ in size, as their `Edges`
//! property stores them.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::PositiveLength;

use super::dressup::part_edges;
use super::operand::{Links, ReadEdges};
use super::PropertyRecord;
use crate::native::property;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadEdgeSizes {
    pub(super) sets: Vec<ReadSizedEdges>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ReadSizedEdges {
    pub(super) edges: ReadEdges,
    pub(super) sizes: [PositiveLength; 2],
    pub(super) against: Option<Vec<bool>>,
}

pub(super) fn stores_rows(kind: &str, properties: &[&PropertyRecord]) -> bool {
    matches!(kind, "Part::Fillet" | "Part::Chamfer")
        && property(properties, "Edges").is_some_and(|edges| !edges.side_entries().is_empty())
}

pub(super) fn read(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
    entries: &HashMap<&str, &[u8]>,
    links: &Links<'_>,
) -> Result<Option<ReadEdgeSizes>, CodecError> {
    let is_fillet = match kind {
        "Part::Fillet" => true,
        "Part::Chamfer" => false,
        _ => return Ok(None),
    };
    let (edges, values) = required!(part_edges(ctx, properties, entries, links)?);
    let ReadEdges::Named {
        base,
        numbers: Some((rows, _)),
        ..
    } = edges
    else {
        return Ok(None);
    };
    let mut seen = HashSet::new();
    let mut set_of = HashMap::<[u64; 2], usize>::new();
    let mut sets = Vec::<([PositiveLength; 2], Vec<i32>)>::new();
    for value in &values {
        if value.index <= 0 || !seen.insert(value.index) {
            return Ok(None);
        }
        let [first, second] = value.values.map(PositiveLength::new);
        let sizes = [required!(first), required!(second)];
        let key = sizes.map(|size| size.get().to_bits());
        let varies = is_fillet && sizes[0] != sizes[1];
        match set_of.get(&key) {
            Some(&set) if !varies => sets[set].1.push(value.index),
            _ => {
                set_of.insert(key, sets.len());
                sets.push((sizes, vec![value.index]));
            }
        }
    }
    if sets.is_empty() {
        return Ok(None);
    }
    Ok(Some(ReadEdgeSizes {
        sets: sets
            .into_iter()
            .map(|(sizes, numbers)| ReadSizedEdges {
                edges: ReadEdges::Named {
                    base: base.clone(),
                    numbers: Some((rows.clone(), numbers)),
                    resolved: Vec::new(),
                },
                sizes,
                against: None,
            })
            .collect(),
    }))
}
