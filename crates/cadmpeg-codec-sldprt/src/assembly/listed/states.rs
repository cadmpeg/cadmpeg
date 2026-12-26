// SPDX-License-Identifier: Apache-2.0
//! The component states of the configuration manager `Contents/CMgr`.

use std::collections::BTreeMap;

use cadmpeg_core::bytes::find;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;

use super::text::{tag, text, Tag};
use crate::carchive::word::CLASS_TAG_BIT;
use crate::framed_string::MARKER;
use crate::layout::managed_component_assembly_tail as assembly_tail;
use crate::layout::managed_component_display_tail as display_tail;
use crate::layout::managed_component_display_tail_bare as bare_display_tail;
use crate::layout::managed_component_display_tail_short as short_display_tail;
use crate::layout::managed_component_feature_tail as feature_tail;
use crate::layout::managed_component_state as stored_state;

/// The class of the state object. Its first object follows the declaration,
/// each other one a class number.
const STATE_CLASS: &[u8] = b"moConfig_c";
const COMPONENT_CLASS: &str = "moContextChainComponent_c";
const CHAIN_CLASS: &str = "moReferenceChain_c";
const FEATURES_CLASS: &str = "moExtFeatureList_c";
const FEATURE_CLASS: &str = "moExtFeature_c";
const STRING_CLASS: &str = "moCStringHandle_c";
/// The `swVersion` from which each length of the bytes between the display
/// state name and the component object holds. The last one is known for that
/// version only.
const WIDE_STATE_VERSION: u32 = 6000;
const SHORT_STATE_VERSION: u32 = 4400;
const BARE_STATE_VERSION: u32 = 4100;

/// The visibility words of a shown and of a hidden component.
const SHOWN: [u32; 2] = [2, 1];
const HIDDEN: [u32; 2] = [1, 0];
/// The resolution words: a component that is suppressed, one that is
/// suppressed although its first word says resolved, and a lightweight and a
/// resolved one.
const SUPPRESSED: [[u32; 2]; 2] = [[0, 0], [2, 1]];
const RESOLVED: [[u32; 2]; 2] = [[1, 0], [2, 0]];

/// Each part is `None` where its words have no established reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct State {
    pub(super) visible: Option<bool>,
    pub(super) suppressed: Option<bool>,
}

impl State {
    fn agreed(self, other: Self) -> Self {
        Self {
            visible: self.visible.filter(|_| self.visible == other.visible),
            suppressed: self
                .suppressed
                .filter(|_| self.suppressed == other.suppressed),
        }
    }
}

/// The states by the identifier and the name of the component's entry.
pub(super) type States = BTreeMap<(u32, String), State>;

/// Reads the state objects. A state object of a component of a
/// sub-assembly is not one of them.
pub(super) fn read(
    ctx: &DecodeContext<'_>,
    manager: &[u8],
    version: u32,
) -> Result<States, CodecError> {
    let mut states = States::new();
    let mut at = 0;
    while let Some(marker) = manager.get(at..).and_then(|rest| find(rest, &MARKER)) {
        let display = at + marker;
        at = display + 1;
        let Some(state) = state_before(manager, display) else {
            continue;
        };
        let Some(component) = component(ctx, manager, display, version)? else {
            continue;
        };
        ctx.charge_entities(1, "read SolidWorks component state")?;
        states
            .entry(component)
            .and_modify(|kept| *kept = kept.agreed(state))
            .or_insert(state);
    }
    ctx.charge_entities(
        u64_from_index(states.len()),
        "keep SolidWorks component states",
    )?;
    Ok(states)
}

/// The state whose words end at `end`, `None` where no state object ends
/// there.
fn state_before(manager: &[u8], end: usize) -> Option<State> {
    let start = end.checked_sub(stored_state::LEN)?;
    let class = View::u16_le_at(manager, start.checked_sub(size_of::<u16>())?)?;
    if class & CLASS_TAG_BIT == 0 && !manager.get(..start)?.ends_with(STATE_CLASS) {
        return None;
    }
    let word = |offset: usize| View::u32_le_at(manager, start + offset);
    let ends = word(stored_state::ZERO)? == stored_state::ZERO_VALUE
        && word(stored_state::SIX)? == stored_state::SIX_VALUE
        && word(stored_state::ONE)? == stored_state::ONE_VALUE
        && word(stored_state::END)? == stored_state::END_VALUE;
    if !ends {
        return None;
    }
    let visibility = [word(stored_state::VISIBILITY)?, word(stored_state::SHOWN)?];
    let resolution = [
        word(stored_state::RESOLUTION)?,
        word(stored_state::SUPPRESSED)?,
    ];
    Some(State {
        visible: match visibility {
            SHOWN => Some(true),
            HIDDEN => Some(false),
            _ => None,
        },
        suppressed: if SUPPRESSED.contains(&resolution) {
            Some(true)
        } else if RESOLVED.contains(&resolution) {
            Some(false)
        } else {
            None
        },
    })
}

/// The identifier and the name of the component of the assembly itself that the state object with
/// its display state name at `display` belongs to: the one feature of the
/// reference chain that follows.
fn component(
    ctx: &DecodeContext<'_>,
    manager: &[u8],
    display: usize,
    version: u32,
) -> Result<Option<(u32, String)>, CodecError> {
    let Some((_, end)) = text(ctx, manager, display)? else {
        return Ok(None);
    };
    let chain = end
        + match version {
            WIDE_STATE_VERSION.. => display_tail::COMPONENT,
            SHORT_STATE_VERSION..WIDE_STATE_VERSION => short_display_tail::COMPONENT,
            BARE_STATE_VERSION => bare_display_tail::COMPONENT,
            _ => return Ok(None),
        };
    let Some(features) = opened(manager, chain, COMPONENT_CLASS)
        .and_then(|component| opened(manager, component + size_of::<u16>(), CHAIN_CLASS))
        .and_then(|chain| opened(manager, chain + size_of::<u16>(), FEATURES_CLASS))
        .filter(|features| View::u32_le_at(manager, *features) == Some(1))
    else {
        return Ok(None);
    };
    let Some(feature) = opened(manager, features + size_of::<u32>(), FEATURE_CLASS) else {
        return Ok(None);
    };
    let mut at = feature;
    // The path and the title of the assembly.
    for _ in 0..2 {
        let Some((_, end)) = handle(ctx, manager, at)? else {
            return Ok(None);
        };
        at = end;
    }
    if View::u16_le_at(manager, at + assembly_tail::KIND) != Some(assembly_tail::KIND_VALUE) {
        return Ok(None);
    }
    let Some((_, end)) = text(ctx, manager, at + assembly_tail::LEN)? else {
        return Ok(None);
    };
    let Some(id) = View::u32_le_at(manager, end + feature_tail::SOURCE_ID) else {
        return Ok(None);
    };
    let name = handle(ctx, manager, end + feature_tail::LEN)?.and_then(|(name, _)| name);
    Ok(name.map(|name| (id, name)))
}

/// The body of the object of `class` that starts at `at`.
fn opened(manager: &[u8], at: usize, class: &str) -> Option<usize> {
    let (tag, body) = tag(manager, at)?;
    tag.opens(class).then_some(body)
}

/// The string of the handle at `at` and its end. A handle of another place has
/// no string here.
fn handle(
    ctx: &DecodeContext<'_>,
    manager: &[u8],
    at: usize,
) -> Result<Option<(Option<String>, usize)>, CodecError> {
    let Some((tag, body)) = tag(manager, at) else {
        return Ok(None);
    };
    if matches!(tag, Tag::Object(_)) {
        return Ok(Some((None, body)));
    }
    if !tag.opens(STRING_CLASS) {
        return Ok(None);
    }
    Ok(text(ctx, manager, body)?.map(|(string, end)| (Some(string), end)))
}
