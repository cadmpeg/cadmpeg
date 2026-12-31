// SPDX-License-Identifier: Apache-2.0
//! The component states of the configuration manager `Contents/CMgr`.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::text::file_name;
use std::collections::BTreeMap;

use cadmpeg_core::bytes::find;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;

use super::text::{tag, text, Tag};
use crate::layout::managed_component_assembly_tail as assembly_tail;
use crate::layout::managed_component_display_tail as display_tail;
use crate::layout::managed_component_display_tail_bare as bare_display_tail;
use crate::layout::managed_component_display_tail_short as short_display_tail;
use crate::layout::managed_component_feature_tail as feature_tail;
use crate::layout::managed_component_state as stored_state;
use crate::word::CLASS_TAG_BIT;
use cadmpeg_core::mfc_string::MARKER;

/// The class of the state object. Its first object follows the declaration,
/// each other one a class number.
const STATE_CLASS: &[u8] = b"moConfig_c";
const COMPONENT_CLASS: &str = "moContextChainComponent_c";
const CHAIN_CLASS: &str = "moReferenceChain_c";
const FEATURES_CLASS: &str = "moExtFeatureList_c";
const FEATURE_CLASS: &str = "moExtFeature_c";
const STRING_CLASS: &str = "moCStringHandle_c";
const ASSEMBLY_EXTENSION: &str = ".sldasm";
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
    /// Whether the object names the assembly as the one of the component. It
    /// is `false` where the name is not read.
    pub(super) of_assembly: bool,
}

impl State {
    fn agreed(self, other: Self) -> Self {
        Self {
            visible: self.visible.filter(|_| self.visible == other.visible),
            suppressed: self
                .suppressed
                .filter(|_| self.suppressed == other.suppressed),
            of_assembly: self.of_assembly && other.of_assembly,
        }
    }
}

/// The states by the identifier and the name of the component's entry.
pub(super) type States = BTreeMap<(u32, String), State>;

/// Reads the state objects of the components of `assembly`. A state object of
/// a component of a sub-assembly or of another assembly is not one of them.
pub(super) fn read(
    ctx: &DecodeContext<'_>,
    manager: &[u8],
    assembly: &str,
    version: u32,
) -> Result<States, CodecError> {
    let mut states = States::new();
    let mut holder = Holder::new(assembly);
    let mut at = 0;
    while let Some(marker) = manager.get(at..).and_then(|rest| find(rest, &MARKER)) {
        let Some(display) = at.checked_add(marker) else {
            break;
        };
        let Some(next) = display.checked_add(1) else {
            break;
        };
        at = next;
        let Some(mut state) = state_before(manager, display) else {
            continue;
        };
        let Some(component) = component(ctx, manager, display, version)? else {
            continue;
        };
        holder.learn(&component.assembly);
        match holder.is_named(&component.assembly) {
            Some(false) => continue,
            named => state.of_assembly = named.is_some(),
        }
        ctx.charge_entities(1, "read SolidWorks component state")?;
        states
            .entry((component.id, component.name))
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
    let word = |offset: usize| {
        start
            .checked_add(offset)
            .and_then(|at| View::u32_le_at(manager, at))
    };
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
        of_assembly: false,
    })
}

/// The component that a state object belongs to.
struct Component<'a> {
    id: u32,
    name: String,
    /// The path and the title of the assembly that lists the component.
    assembly: [Handle<'a>; 2],
}

/// A string handle: its tag, and the string that it writes itself.
struct Handle<'a> {
    tag: Tag<'a>,
    string: Option<String>,
}

/// The assembly that is read, and its strings by their number.
struct Holder {
    name: String,
    strings: Option<[(u32, String); 2]>,
}

impl Holder {
    fn new(name: &str) -> Self {
        Self {
            name: folded(name),
            strings: None,
        }
    }

    /// Takes the numbers of the first path and title that are written. The path
    /// declares the string class and the title gives its number, so the path
    /// and the title have the two numbers after it.
    fn learn(&mut self, assembly: &[Handle<'_>; 2]) {
        if self.strings.is_some() {
            return;
        }
        let [path, title] = assembly;
        if let (Tag::Declaration(_), Some(path), Tag::Class(class), Some(title)) =
            (path.tag, &path.string, title.tag, &title.string)
        {
            self.strings = class
                .checked_add(1)
                .zip(class.checked_add(2))
                .map(|(first, second)| [(first, path.clone()), (second, title.clone())]);
        }
    }

    /// Whether the path and the title are ones of the assembly. `None` when
    /// neither is read.
    fn is_named(&self, assembly: &[Handle<'_>; 2]) -> Option<bool> {
        if self.name.is_empty() {
            return None;
        }
        assembly
            .iter()
            .filter_map(|handle| match (&handle.string, handle.tag) {
                (Some(string), _) => Some(string.as_str()),
                (None, Tag::Object(number)) => self
                    .strings
                    .iter()
                    .flatten()
                    .find(|(own, _)| *own == number)
                    .map(|(_, string)| string.as_str()),
                (None, _) => None,
            })
            .filter(|string| !string.trim().is_empty())
            .map(|string| self.is_name(string))
            .reduce(|first, second| first && second)
    }

    /// Whether the last part of `string` is the name of the assembly, with or
    /// without the file extension.
    fn is_name(&self, string: &str) -> bool {
        let file = folded(file_name(string));
        file == self.name
            || file
                .strip_suffix(ASSEMBLY_EXTENSION)
                .is_some_and(|stem| stem.trim() == self.name)
    }
}

fn folded(name: &str) -> String {
    name.trim().to_lowercase()
}

/// The component of the assembly itself that the state object with its display
/// state name at `display` belongs to: the one feature of the reference chain
/// that follows.
fn component<'a>(
    ctx: &DecodeContext<'_>,
    manager: &'a [u8],
    display: usize,
    version: u32,
) -> Result<Option<Component<'a>>, CodecError> {
    let Some((_, end)) = text(ctx, manager, display)? else {
        return Ok(None);
    };
    let gap = match version {
        WIDE_STATE_VERSION.. => display_tail::COMPONENT,
        SHORT_STATE_VERSION..WIDE_STATE_VERSION => short_display_tail::COMPONENT,
        BARE_STATE_VERSION => bare_display_tail::COMPONENT,
        _ => return Ok(None),
    };
    let Some(chain) = end.checked_add(gap) else {
        return Ok(None);
    };
    let Some(features) = opened(manager, chain, COMPONENT_CLASS)
        .and_then(|component| {
            component
                .checked_add(size_of::<u16>())
                .and_then(|at| opened(manager, at, CHAIN_CLASS))
        })
        .and_then(|chain| {
            chain
                .checked_add(size_of::<u16>())
                .and_then(|at| opened(manager, at, FEATURES_CLASS))
        })
        .filter(|features| View::u32_le_at(manager, *features) == Some(1))
    else {
        return Ok(None);
    };
    let Some(feature) = features
        .checked_add(size_of::<u32>())
        .and_then(|at| opened(manager, at, FEATURE_CLASS))
    else {
        return Ok(None);
    };
    let Some((path, at)) = handle(ctx, manager, feature)? else {
        return Ok(None);
    };
    let Some((title, at)) = handle(ctx, manager, at)? else {
        return Ok(None);
    };
    if at
        .checked_add(assembly_tail::KIND)
        .and_then(|offset| View::u16_le_at(manager, offset))
        != Some(assembly_tail::KIND_VALUE)
    {
        return Ok(None);
    }
    let Some(text_at) = at.checked_add(assembly_tail::LEN) else {
        return Ok(None);
    };
    let Some((_, end)) = text(ctx, manager, text_at)? else {
        return Ok(None);
    };
    let Some(id) = end
        .checked_add(feature_tail::SOURCE_ID)
        .and_then(|offset| View::u32_le_at(manager, offset))
    else {
        return Ok(None);
    };
    let Some(name_at) = end.checked_add(feature_tail::LEN) else {
        return Ok(None);
    };
    let name = handle(ctx, manager, name_at)?.and_then(|(name, _)| name.string);
    Ok(name.map(|name| Component {
        id,
        name,
        assembly: [path, title],
    }))
}

/// The body of the object of `class` that starts at `at`.
fn opened(manager: &[u8], at: usize, class: &str) -> Option<usize> {
    let (tag, body) = tag(manager, at)?;
    tag.opens(class).then_some(body)
}

/// The string of the handle at `at` and its end. A handle of another place has
/// no string here.
fn handle<'a>(
    ctx: &DecodeContext<'_>,
    manager: &'a [u8],
    at: usize,
) -> Result<Option<(Handle<'a>, usize)>, CodecError> {
    let Some((tag, body)) = tag(manager, at) else {
        return Ok(None);
    };
    if matches!(tag, Tag::Object(_)) {
        return Ok(Some((Handle { tag, string: None }, body)));
    }
    if !tag.opens(STRING_CLASS) {
        return Ok(None);
    }
    Ok(text(ctx, manager, body)?.map(|(string, end)| {
        let string = Some(string);
        (Handle { tag, string }, end)
    }))
}
