// SPDX-License-Identifier: Apache-2.0
//! Loss accounting for entity anchor names.

use std::collections::BTreeMap;

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::SourceProvenance;

use crate::loss::StepLossCode;
use crate::parse::{Exchange, Value};

struct Names<'a> {
    count: usize,
    first_offset: usize,
    first_names: Vec<&'a str>,
}

fn collect(exchange: &Exchange) -> BTreeMap<String, Names<'_>> {
    let mut kinds = BTreeMap::<String, Names<'_>>::new();
    for anchor in exchange.anchors() {
        let Value::Reference(id) = anchor.value else {
            continue;
        };
        let Some(record) = exchange.records().get(id) else {
            continue;
        };
        let kind = record
            .partials
            .iter()
            .map(|partial| partial.name.as_str())
            .collect::<Vec<_>>()
            .join("+");
        let names = kinds.entry(kind).or_insert_with(|| Names {
            count: 0,
            first_offset: record.span.start,
            first_names: Vec::new(),
        });
        names.count += 1;
        if names.first_names.len() < 5 {
            names.first_names.push(&anchor.name);
        }
    }
    kinds
}

pub(super) fn losses(exchange: &Exchange) -> Vec<LossNote> {
    collect(exchange)
        .into_iter()
        .map(|(kind, names)| {
            StepLossCode::AnchorNameNotTransferred
                .note(format!(
                    "{} anchor name(s) on {kind} entities not transferred to CADIR: {}{}",
                    names.count,
                    names.first_names.join(", "),
                    if names.count > names.first_names.len() {
                        ", ..."
                    } else {
                        ""
                    },
                ))
                .with_count(u64_from_index(names.count))
                .with_provenance(
                    SourceProvenance::root(
                        crate::dialect::registry_ids::FORMAT,
                        u64_from_index(names.first_offset),
                    )
                    .with_tag(kind),
                )
        })
        .collect()
}

#[cfg(test)]
mod tests;
