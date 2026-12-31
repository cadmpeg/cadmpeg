// SPDX-License-Identifier: Apache-2.0
//! The sides of a mate record (`docs/formats/sldprt.md` §11.3).
//!
//! A side is found by its side mark, which ends the two class tags of the
//! side. The reader does not count the class map of the list, so it resolves a
//! class reference only where the list leaves one choice.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use serde::Serialize;

use crate::declaration::{declaration_at, declarations};
use crate::layout::mate_side_mark as side_mark;
use crate::sole::sole;
use crate::word::{is_class_token, CLASS_TAG_BIT};

use super::{is_instance_text, name_tail, operand_head};
use super::{markers, string_at, Head, NEW_CLASS};

const CLASS_PREFIXES: [&str; 4] = ["mo", "dm", "gc", "sg"];
const FIRST_WRAPPER_OFFSET: u32 = 3;
const MARKER_LEN: usize = side_mark::TWO - side_mark::MARKER;
const MARKER_END: usize = side_mark::MARKER + MARKER_LEN;
const SURFACE_TEXT: &str = "SurfIdRep";

/// One side of a mate record.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(in crate::assembly) struct MateSide {
    /// The wrapper class name, where the reader can state it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::assembly) class: Option<String>,
    /// Whether the operand count includes the side. A side after the listed
    /// ones holds geometry of the assembly itself.
    pub(in crate::assembly) listed: bool,
    /// The component strings of the side, in stored order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(in crate::assembly) instances: Vec<String>,
    /// The `SurfIdRep` strings of the side.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(in crate::assembly) surfaces: Vec<String>,
    /// The reference feature names of the side.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(in crate::assembly) features: Vec<String>,
}

enum Tag {
    Declared { start: usize, name: String },
    Reference { start: usize, index: u16 },
}

impl Tag {
    fn start(&self) -> usize {
        match self {
            Self::Declared { start, .. } | Self::Reference { start, .. } => *start,
        }
    }
}

pub(super) struct SideReader {
    marker: [u8; 2],
    base: Option<u32>,
    declarations: BTreeMap<usize, (usize, String)>,
    wrappers: Vec<String>,
}

impl SideReader {
    pub(super) fn new(bytes: &[u8], base: Option<u32>, first: &Head) -> Option<Self> {
        let mut offset = first
            .name_end
            .checked_add(name_tail::LEN)?
            .checked_add(operand_head::LEN)?;
        for _ in 0..2 {
            offset = offset.checked_add(tag_length(bytes, offset)?)?;
        }
        let marker_end = offset.checked_add(MARKER_LEN)?;
        let marker = bytes.get(offset..marker_end)?.try_into().ok()?;
        Some(Self {
            marker,
            base,
            declarations: declared_classes(bytes),
            wrappers: Vec::new(),
        })
    }

    pub(super) fn read(
        &mut self,
        ctx: &DecodeContext<'_>,
        bytes: &[u8],
        name_end: usize,
        end: usize,
        listed: usize,
    ) -> Result<(Vec<MateSide>, Vec<usize>), CodecError> {
        let mut found = Vec::new();
        let mut offset = name_end;
        while offset
            .checked_add(side_mark::LEN)
            .is_some_and(|mark_end| mark_end <= end)
        {
            if !self.is_mark(bytes, offset) {
                let Some(next) = offset.checked_add(1) else {
                    break;
                };
                offset = next;
                continue;
            }
            if let Some(side) = self.wrapper(bytes, offset) {
                found.push(side);
            }
            let Some(next) = offset.checked_add(side_mark::LEN) else {
                break;
            };
            offset = next;
        }
        let mut sides = Vec::with_capacity(found.len());
        let mut assumed = Vec::new();
        for (index, (start, class, class_assumed)) in found.iter().enumerate() {
            if *class_assumed {
                let side_number = index.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("SolidWorks mate side number overflows")
                })?;
                assumed.push(side_number);
            }
            let stop = index
                .checked_add(1)
                .and_then(|next| found.get(next))
                .map_or(end, |(next, _, _)| *next);
            let mut side = MateSide {
                class: class.clone(),
                listed: index < listed,
                instances: Vec::new(),
                surfaces: Vec::new(),
                features: Vec::new(),
            };
            for marker in markers(bytes, *start, stop) {
                ctx.charge_entities(1, "read SolidWorks mate side text")?;
                let Some((text, _)) = string_at(ctx, bytes, marker)? else {
                    continue;
                };
                if text.contains(SURFACE_TEXT) {
                    side.surfaces.push(text.trim().to_owned());
                } else if is_instance_text(&text) {
                    side.instances.push(text);
                } else if let Some((feature, rest)) = text.split_once('@') {
                    if rest.matches('@').count() == 1 {
                        side.features.push(feature.to_owned());
                    }
                }
            }
            sides.push(side);
        }
        Ok((sides, assumed))
    }

    fn is_mark(&self, bytes: &[u8], offset: usize) -> bool {
        offset
            .checked_add(side_mark::LEN)
            .and_then(|mark_end| bytes.get(offset..mark_end))
            .is_some_and(|mark| {
                mark[side_mark::MARKER..MARKER_END] == self.marker
                    && View::u16_le_at(mark, side_mark::TWO) == Some(side_mark::TWO_VALUE)
                    && mark[side_mark::ZERO..].iter().all(|byte| *byte == 0)
            })
    }

    fn wrapper(&mut self, bytes: &[u8], mark: usize) -> Option<(usize, Option<String>, bool)> {
        let inner = self.tag_ending_at(bytes, mark)?;
        let wrapper = self.tag_ending_at(bytes, inner.start())?;
        let start = wrapper.start();
        let (class, assumed) = match wrapper {
            Tag::Declared { name, .. } => {
                if !self.wrappers.contains(&name) {
                    self.wrappers.push(name.clone());
                }
                (Some(name), false)
            }
            Tag::Reference { index, .. } => match self.referenced(index) {
                Some((name, assumed)) => (Some(name), assumed),
                None => (None, false),
            },
        };
        Some((start, class, assumed))
    }

    fn referenced(&self, index: u16) -> Option<(String, bool)> {
        let first = self.wrappers.first()?;
        let first_wrapper = self
            .base
            .and_then(|base| base.checked_add(FIRST_WRAPPER_OFFSET))?;
        let index = u32::from(index);
        if index == first_wrapper {
            return Some((first.clone(), false));
        }
        (index > first_wrapper)
            .then(|| sole(&self.wrappers[1..]).cloned())
            .flatten()
            .map(|name| (name, true))
    }

    fn tag_ending_at(&self, bytes: &[u8], end: usize) -> Option<Tag> {
        if let Some((start, name)) = self.declarations.get(&end) {
            return Some(Tag::Declared {
                start: *start,
                name: name.clone(),
            });
        }
        let start = end.checked_sub(2)?;
        let tag = View::u16_le_at(bytes, start).filter(|tag| is_class_token(*tag))?;
        Some(Tag::Reference {
            start,
            index: tag & !CLASS_TAG_BIT,
        })
    }
}

fn tag_length(bytes: &[u8], offset: usize) -> Option<usize> {
    let tag_end = offset.checked_add(NEW_CLASS.len())?;
    if bytes.get(offset..tag_end)? == NEW_CLASS {
        declaration_at(bytes, offset)?.body()?.checked_sub(offset)
    } else {
        Some(2)
    }
}

fn declared_classes(bytes: &[u8]) -> BTreeMap<usize, (usize, String)> {
    declarations(bytes)
        .filter(|declaration| {
            CLASS_PREFIXES
                .iter()
                .any(|prefix| declaration.name.starts_with(prefix))
        })
        .filter_map(|declaration| {
            let name = declaration.name.to_owned();
            Some((declaration.body()?, (declaration.offset, name)))
        })
        .collect()
}
