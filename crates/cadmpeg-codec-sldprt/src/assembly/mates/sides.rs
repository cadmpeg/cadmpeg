// SPDX-License-Identifier: Apache-2.0
//! The sides of a mate record (`docs/formats/sldprt.md` §11.3).
//!
//! A side is found by its side mark, which ends the two class tags of the
//! side. The reader does not count the class map of the list, so it resolves a
//! class reference only where the list leaves one choice.

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use serde::Serialize;

use crate::layout::mate_side_mark as side_mark;

use super::{is_class_reference, markers, string_at, Head, NEW_CLASS};
use super::{is_instance_text, name_tail, operand_head};

/// The shortest class name a side tag holds.
const MIN_CLASS_NAME: usize = 4;
/// The longest class name a side tag holds.
// resource-cap: MAX_SIDE_CLASS_NAME = 1
const MAX_SIDE_CLASS_NAME: usize = 63;
/// The prefixes of the class names that a list declares.
const CLASS_PREFIXES: [&[u8]; 4] = [b"mo", b"dm", b"gc", b"sg"];
/// The index offset from the class-map count of a list header to the
/// first wrapper class.
const FIRST_WRAPPER_OFFSET: u32 = 3;
/// The length of the marker of a side mark.
const MARKER_LEN: usize = side_mark::TWO - side_mark::MARKER;
/// The text that every surface reference of a face holds.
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

/// A class tag that ends at a given offset.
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

/// The state that resolves the wrapper classes of the sides of one list.
pub(super) struct SideReader {
    marker: [u8; 2],
    /// The class-map index the header states for the first class, or `None`
    /// for a compact header that leaves it unstated.
    base: Option<u32>,
    /// The declared classes by the offset where their tag ends.
    declarations: BTreeMap<usize, (usize, String)>,
    /// The wrapper classes the list declares, in order of appearance.
    wrappers: Vec<String>,
}

impl SideReader {
    /// The reader of a list, or `None` where the first mate does not hold the
    /// two class tags and the marker of its first side.
    pub(super) fn new(bytes: &[u8], base: Option<u32>, first: &Head) -> Option<Self> {
        let mut offset = first.name_end + name_tail::LEN + operand_head::LEN;
        for _ in 0..2 {
            offset += tag_length(bytes, offset)?;
        }
        let marker = bytes.get(offset..offset + MARKER_LEN)?.try_into().ok()?;
        Some(Self {
            marker,
            base,
            declarations: declarations(bytes),
            wrappers: Vec::new(),
        })
    }

    /// The sides of the record that follows the name ending at `name_end`
    /// and ends at `end`, in stored order. The first `listed` are listed.
    pub(super) fn read(
        &mut self,
        ctx: &DecodeContext<'_>,
        bytes: &[u8],
        name_end: usize,
        end: usize,
        listed: usize,
    ) -> Result<Vec<MateSide>, CodecError> {
        let mut found = Vec::new();
        let mut offset = name_end;
        while offset + side_mark::LEN <= end {
            if !self.is_mark(bytes, offset) {
                offset += 1;
                continue;
            }
            if let Some(side) = self.wrapper(bytes, offset) {
                found.push(side);
            }
            offset += side_mark::LEN;
        }
        let mut sides = Vec::with_capacity(found.len());
        for (index, (start, class)) in found.iter().enumerate() {
            let stop = found.get(index + 1).map_or(end, |(next, _)| *next);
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
        Ok(sides)
    }

    fn is_mark(&self, bytes: &[u8], offset: usize) -> bool {
        bytes
            .get(offset..offset + side_mark::LEN)
            .is_some_and(|mark| {
                mark[side_mark::MARKER..side_mark::MARKER + MARKER_LEN] == self.marker
                    && View::u16_le_at(mark, side_mark::TWO) == Some(side_mark::TWO_VALUE)
                    && mark[side_mark::ZERO..].iter().all(|byte| *byte == 0)
            })
    }

    /// The start of the wrapper tag of the side whose mark is at `mark`, and
    /// the wrapper class, or `None` where two class tags do not precede the
    /// mark.
    fn wrapper(&mut self, bytes: &[u8], mark: usize) -> Option<(usize, Option<String>)> {
        let inner = self.tag_ending_at(bytes, mark)?;
        let wrapper = self.tag_ending_at(bytes, inner.start())?;
        let start = wrapper.start();
        let class = match wrapper {
            Tag::Declared { name, .. } => {
                if !self.wrappers.contains(&name) {
                    self.wrappers.push(name.clone());
                }
                Some(name)
            }
            Tag::Reference { index, .. } => self.referenced(index),
        };
        Some((start, class))
    }

    fn referenced(&self, index: u16) -> Option<String> {
        let first = self.wrappers.first()?;
        let first_wrapper = self
            .base
            .and_then(|base| base.checked_add(FIRST_WRAPPER_OFFSET));
        if first_wrapper == Some(u32::from(index)) {
            return Some(first.clone());
        }
        match &self.wrappers[1..] {
            [only] => Some(only.clone()),
            _ => None,
        }
    }

    fn tag_ending_at(&self, bytes: &[u8], end: usize) -> Option<Tag> {
        if let Some((start, name)) = self.declarations.get(&end) {
            return Some(Tag::Declared {
                start: *start,
                name: name.clone(),
            });
        }
        let start = end.checked_sub(2)?;
        let tag = View::u16_le_at(bytes, start).filter(|tag| is_class_reference(*tag))?;
        Some(Tag::Reference {
            start,
            index: tag & !super::CLASS_REFERENCE,
        })
    }
}

/// The length of the class tag at `offset`.
fn tag_length(bytes: &[u8], offset: usize) -> Option<usize> {
    if bytes.get(offset..offset + NEW_CLASS.len())? == NEW_CLASS {
        Some(6 + usize::from(View::u16_le_at(bytes, offset + 4)?))
    } else {
        Some(2)
    }
}

/// Each class declaration of a list by the offset where its tag ends.
fn declarations(bytes: &[u8]) -> BTreeMap<usize, (usize, String)> {
    let mut found = BTreeMap::new();
    let Some(last) = bytes.len().checked_sub(NEW_CLASS.len() + 4) else {
        return found;
    };
    for window in 0..last {
        if bytes[window..window + NEW_CLASS.len()] != NEW_CLASS {
            continue;
        }
        let Some(length) = View::u16_le_at(bytes, window + 4).map(usize::from) else {
            continue;
        };
        if !(MIN_CLASS_NAME..=MAX_SIDE_CLASS_NAME).contains(&length) {
            continue;
        }
        let Some(name) = bytes.get(window + 6..window + 6 + length) else {
            continue;
        };
        if CLASS_PREFIXES.iter().any(|prefix| name.starts_with(prefix))
            && name
                .iter()
                .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
        {
            if let Ok(name) = std::str::from_utf8(name) {
                found.insert(window + 6 + length, (window, name.to_owned()));
            }
        }
    }
    found
}
