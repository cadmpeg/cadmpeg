// SPDX-License-Identifier: Apache-2.0
//! Typed dimension slots named by annotation texts.

use cadmpeg_core::decode::insert_unique;
use std::collections::BTreeMap;

use cadmpeg_ir::ids::PmiId;
use cadmpeg_ir::pmi::{PmiAnnotation, PmiDefinition};

use super::elements::Element;

pub(super) const ATTRIBUTE_TEXT_LIMIT: usize = 79;

pub(super) struct DimensionSlots<'a> {
    slots: BTreeMap<(&'a str, u32), PmiId>,
}

impl<'a> DimensionSlots<'a> {
    pub(super) fn new(tables: &[(&'a str, Vec<Option<Element>>)], pmi: &[PmiAnnotation]) -> Self {
        let mut owners = BTreeMap::new();
        for (section, elements) in tables {
            for element in elements.iter().flatten() {
                if let (Some(8), Some(slot)) = (element.annotation_type, element.annotation) {
                    insert_unique(
                        &mut owners,
                        (*section, slot),
                        (element.owner_type, element.owner),
                    );
                }
            }
        }
        let dimensions = pmi
            .iter()
            .filter(|item| matches!(item.definition, PmiDefinition::Dimension(_)))
            .map(|item| (item.id.as_str(), &item.id))
            .collect::<BTreeMap<_, _>>();
        let slots = owners
            .into_iter()
            .filter_map(|(slot, owner)| {
                let (kind, id) = owner?;
                let key = super::pmi_record(format_args!("{kind}:{id}"));
                Some((slot, (*dimensions.get(key.as_str())?).clone()))
            })
            .collect();
        Self { slots }
    }

    pub(super) fn at<'s>(&'s self, section: &'s str, slot: u32) -> Option<&'s PmiId> {
        self.slots.get(&(section, slot))
    }
}

pub(super) fn dimension_references(text: &str, cut: bool) -> Vec<u32> {
    text.match_indices("&ad")
        .filter_map(|(start, _)| {
            let tail = text.get(start..)?.strip_prefix("&ad")?;
            let count = tail.bytes().take_while(u8::is_ascii_digit).count();
            let digits = tail.get(..count)?;
            let rest = tail.get(count..)?;
            let ended = rest
                .chars()
                .next()
                .map_or(!cut, |c| !c.is_alphanumeric() && c != '_');
            ended.then_some(())?;
            digits.parse().ok()
        })
        .collect()
}

#[cfg(test)]
mod tests;
