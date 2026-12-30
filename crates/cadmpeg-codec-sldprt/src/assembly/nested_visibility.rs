// SPDX-License-Identifier: Apache-2.0
//! The visibility that an assembly gives to components inside its
//! sub-assemblies (`docs/formats/sldprt.md` §11.11).
//!
//! The component tree states the visibility that a component has in its own
//! assembly document. The configuration manager states the choice that the
//! decoded assembly makes for a component further down.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::nested_override::NestedOverride;
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};

use crate::framed_string::read_framed_string;
use crate::loss::SldprtLossCode;

use super::AssemblyProjection;

/// Marker that opens a framed string.
const STRING_MARKER: [u8; 3] = [0xff, 0xfe, 0xff];
/// Marker that opens a class declaration, and one that ends a reference.
const NEW_CLASS: [u8; 2] = [0xff, 0xff];
const FOUR_SET: [u8; 4] = [0xff; 4];
/// The bit of an object tag that marks a reference to a declared class.
const CLASS_REFERENCE_BIT: u16 = 0x8000;
/// The shortest and the longest class name.
const CLASS_NAME: std::ops::RangeInclusive<usize> = 4..=61;
/// The most components on one path.
// resource-cap: MAX_PATH = 2
const MAX_PATH: u32 = 64;
/// The bytes of a feature between its two document names and its first string.
const FEATURE_STAMP: usize = 7;

const CONFIGURATION: &[u8] = b"moConfiguration_c";
const STATE: &[u8] = b"moConfig_c";
const STATE_OWNER: &[u8] = b"moConfigObject_c";
const LIST: &[u8] = b"moExtFeatureList_c";
const FEATURE: &[u8] = b"moExtFeature_c";
const FEATURE_OBJECT: &[u8] = b"moExtObject_c";
const NAME: &[u8] = b"moCStringHandle_c";
const CONTEXT: &[u8] = b"moContextChainComponent_c";
const CHAIN: &[u8] = b"moReferenceChain_c";
const SCHEMA: &[u8] = b"moSwiftSchemaRef_c";

/// One object of the section: where its fields start, and its class.
#[derive(Clone, Copy)]
struct Object<'a> {
    body: usize,
    class: &'a [u8],
}

/// The objects of a serialized section, by the index that a reference states
/// and by their offset. A class declaration takes an index, and so does each
/// object.
struct Archive<'a> {
    bytes: &'a [u8],
    objects: BTreeMap<u32, Object<'a>>,
    starts: BTreeMap<usize, u32>,
}

/// The names of the declared classes, by index.
type Classes<'a> = BTreeMap<u32, &'a [u8]>;

/// The choice for one component.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Choice {
    /// The names of the two documents that the first component's record states.
    documents: [String; 2],
    /// The instance names, from the outermost component.
    path: Vec<String>,
    visible: bool,
}

/// What the configuration manager states about components inside
/// sub-assemblies.
#[derive(Debug, Default)]
pub(super) struct NestedVisibility {
    choices: Vec<Choice>,
    /// How many records state a nested component hidden, and how many state it
    /// shown, in a section that is not read whole.
    unread: (usize, usize),
}

fn word(bytes: &[u8], at: usize) -> Option<u16> {
    View::u16_le_at(bytes, at)
}

fn starts_with(bytes: &[u8], at: usize, mark: &[u8]) -> bool {
    bytes.get(at..).is_some_and(|rest| rest.starts_with(mark))
}

/// The class that a declaration at `at` names, and the offset after it.
fn declaration(bytes: &[u8], at: usize) -> Option<(&[u8], usize)> {
    if !starts_with(bytes, at, &NEW_CLASS) {
        return None;
    }
    let length = usize::from(word(bytes, at.checked_add(4)?)?);
    let start = at.checked_add(6)?;
    let end = start.checked_add(length)?;
    let name = bytes.get(start..end)?;
    let valid = CLASS_NAME.contains(&length)
        && !name.first()?.is_ascii_digit()
        && name
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_');
    valid.then_some((name, end))
}

/// The framed string at `at` and the offset after it, or `None` where there is
/// none that is valid.
fn text(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    at: usize,
) -> Result<Option<(String, usize)>, CodecError> {
    let mut view = View::over_retained(bytes);
    if view.seek(at).is_none() {
        return Ok(None);
    }
    match read_framed_string(ctx, &mut view) {
        Ok(Some(text)) => Ok(Some((text.value, view.position()))),
        Err(error @ CodecError::ResourceLimit(_)) => Err(error),
        Ok(None) | Err(_) => Ok(None),
    }
}

impl<'a> Archive<'a> {
    /// Find the objects of `bytes`.
    ///
    /// The fields of most classes are not read, so an object is found by its
    /// tag, and by what its class starts with where that is known.
    fn read(ctx: &DecodeContext<'_>, bytes: &'a [u8]) -> Result<Self, CodecError> {
        let mut archive = Self {
            bytes,
            objects: BTreeMap::new(),
            starts: BTreeMap::new(),
        };
        let mut classes = Classes::new();
        let mut last = 0_u32;
        let mut at = 0;
        while at < bytes.len() {
            if starts_with(bytes, at, &STRING_MARKER) {
                if let Some((_, end)) = text(ctx, bytes, at)? {
                    at = end;
                    continue;
                }
            }
            let found = if let Some((class, body)) = declaration(bytes, at) {
                last = last.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("SolidWorks configuration manager class count overflows")
                })?;
                classes.insert(last, class);
                Some((class, body))
            } else {
                let body = at.checked_add(2);
                word(bytes, at)
                    .filter(|tag| tag & CLASS_REFERENCE_BIT != 0)
                    .and_then(|tag| classes.get(&u32::from(tag & !CLASS_REFERENCE_BIT)))
                    .zip(body)
                    .filter(|(class, body)| opens(bytes, *body, class, &classes))
                    .map(|(class, body)| (*class, body))
            };
            let Some((class, body)) = found else {
                let Some(next) = at.checked_add(1) else {
                    break;
                };
                at = next;
                continue;
            };
            ctx.charge_entities(1, "find SolidWorks configuration manager object")?;
            last = last.checked_add(1).ok_or_else(|| {
                CodecError::malformed("SolidWorks configuration manager object count overflows")
            })?;
            archive.objects.insert(last, Object { body, class });
            archive.starts.insert(at, last);
            at = body;
        }
        Ok(archive)
    }

    /// Whether a tag can state every index.
    fn is_short(&self) -> bool {
        self.objects
            .last_key_value()
            .is_none_or(|(last, _)| *last < u32::from(CLASS_REFERENCE_BIT - 1))
    }

    /// The object of `class` that `at` states, in place or by its index, and
    /// the offset after a reference. The offset is `None` for an object in
    /// place: its fields follow.
    fn object(&self, at: usize, class: &[u8]) -> Option<(Object<'a>, Option<usize>)> {
        let here = self
            .starts
            .get(&at)
            .and_then(|index| self.objects.get(index))
            .filter(|object| object.class == class);
        if let Some(object) = here {
            return Some((*object, None));
        }
        let object = self.objects.get(&u32::from(word(self.bytes, at)?))?;
        (object.class == class)
            .then(|| at.checked_add(2).map(|next| (*object, Some(next))))
            .flatten()
    }

    /// The name that `at` states, and the offset after it.
    fn name(
        &self,
        ctx: &DecodeContext<'_>,
        at: usize,
    ) -> Result<Option<(String, usize)>, CodecError> {
        let Some((object, after)) = self.object(at, NAME) else {
            return Ok(None);
        };
        let name = text(ctx, self.bytes, object.body)?;
        Ok(name.map(|(name, end)| (name, after.unwrap_or(end))))
    }

    /// The component that `at` states: its documents, its instance name, and
    /// the offset after it.
    fn feature(
        &self,
        ctx: &DecodeContext<'_>,
        at: usize,
    ) -> Result<Option<([String; 2], String, usize)>, CodecError> {
        let Some((object, after)) = self.object(at, FEATURE) else {
            return Ok(None);
        };
        let Some((path, at)) = self.name(ctx, object.body)? else {
            return Ok(None);
        };
        let Some((title, at)) = self.name(ctx, at)? else {
            return Ok(None);
        };
        // The number of strings here grows with the version of the format.
        let Some(mut at) = at.checked_add(FEATURE_STAMP) else {
            return Ok(None);
        };
        let mut strings = 0_usize;
        while let Some((_, end)) = text(ctx, self.bytes, at)? {
            let Some(next_strings) = strings.checked_add(1) else {
                return Ok(None);
            };
            strings = next_strings;
            at = end;
        }
        if self.bytes.get(at) == Some(&0) {
            if let Some(next_at) = at.checked_add(1) {
                if let Some((_, end)) = text(ctx, self.bytes, next_at)? {
                    at = end;
                }
            }
        }
        if strings == 0 || !starts_with(self.bytes, at, &FOUR_SET) {
            return Ok(None);
        }
        // A zero byte and the u32 number of the component.
        let Some(name_at) = at.checked_add(9) else {
            return Ok(None);
        };
        let Some((name, at)) = self.name(ctx, name_at)? else {
            return Ok(None);
        };
        let mut end = None;
        for gap in [10, 12] {
            if let Some(gap_at) = at.checked_add(gap) {
                if let Some((_, after)) = text(ctx, self.bytes, gap_at)? {
                    end = Some(after);
                    break;
                }
            }
        }
        let Some(end) = end.filter(|end| starts_with(self.bytes, *end, &FOUR_SET)) else {
            return Ok(None);
        };
        let Some(fallback_after) = end.checked_add(8_usize) else {
            return Ok(None);
        };
        Ok(Some(([path, title], name, after.unwrap_or(fallback_after))))
    }
}

/// Whether the bytes after a tag can be the start of an object of `class`.
fn opens(bytes: &[u8], at: usize, class: &[u8], classes: &Classes<'_>) -> bool {
    match class {
        NAME | SCHEMA => starts_with(bytes, at, &STRING_MARKER),
        STATE => matches!(View::u32_le_at(bytes, at), Some(1 | 2)),
        LIST => View::u32_le_at(bytes, at).is_some_and(|count| count != 0 && count < MAX_PATH),
        CONTEXT | CHAIN => starts_with(bytes, at, &[0, 0]),
        FEATURE | FEATURE_OBJECT => word(bytes, at).is_some_and(|word| word != 0),
        STATE_OWNER => word(bytes, at)
            .filter(|tag| tag & CLASS_REFERENCE_BIT != 0)
            .and_then(|tag| classes.get(&u32::from(tag & !CLASS_REFERENCE_BIT)))
            .is_some_and(|class| *class == STATE),
        _ => true,
    }
}

/// What the objects before a list state about it.
#[derive(Clone, Copy)]
enum Before {
    /// The state of a component. Its list comes next, inside the objects of a
    /// reference chain.
    State(u32),
    /// The owner of a state, without a state that is read.
    Owner,
    /// Another object. A list after it belongs to a reference to a face or an
    /// edge, for example of a mate or of a flexible part.
    Other,
}

impl Before {
    fn then(self, object: Object<'_>, payload: &[u8]) -> Self {
        match object.class {
            STATE => View::u32_le_at(payload, object.body).map_or(Self::Owner, Self::State),
            STATE_OWNER => Self::Owner,
            CONTEXT | CHAIN => self,
            _ => Self::Other,
        }
    }
}

impl NestedVisibility {
    /// Read the configuration manager sections `payloads`, which all differ.
    ///
    /// Only one section can be the one that applies. Where there are more, no
    /// choice is kept.
    pub(super) fn read(ctx: &DecodeContext<'_>, payloads: &[&[u8]]) -> Result<Self, CodecError> {
        if let [payload] = payloads {
            return Self::read_section(ctx, payload);
        }
        let mut unread = (0, 0);
        for payload in payloads {
            let section = Self::read_section(ctx, payload)?;
            let nested = |visible| {
                let choices = section.choices.iter();
                choices
                    .filter(|choice| choice.path.len() > 1 && choice.visible == visible)
                    .count()
            };
            unread.0 = unread
                .0
                .max(section.unread.0.checked_add(nested(false)).ok_or_else(|| {
                    CodecError::malformed("SolidWorks unread nested visibility count overflows")
                })?);
            unread.1 = unread
                .1
                .max(section.unread.1.checked_add(nested(true)).ok_or_else(|| {
                    CodecError::malformed("SolidWorks unread nested visibility count overflows")
                })?);
        }
        Ok(Self {
            choices: Vec::new(),
            unread,
        })
    }

    /// Read the configuration manager section `payload`.
    ///
    /// One reference that does not lead to an object of its class means that
    /// the indices are not certain, and a wrong index could name another
    /// component. Then no choice is kept.
    fn read_section(ctx: &DecodeContext<'_>, payload: &[u8]) -> Result<Self, CodecError> {
        let archive = Archive::read(ctx, payload)?;
        let configurations = archive
            .objects
            .values()
            .filter(|object| object.class == CONFIGURATION)
            .count();
        let mut whole = configurations == 1 && archive.is_short();
        let mut nested = (0_usize, 0_usize);
        let mut choices = Vec::new();
        let mut before = Before::Other;
        for object in archive.objects.values() {
            let from = before;
            before = from.then(*object, payload);
            if object.class != LIST {
                continue;
            }
            let Some(count) = View::u32_le_at(payload, object.body) else {
                whole = false;
                continue;
            };
            // A list of one component states nothing below the root model, so a
            // reference to a root component needs no state.
            if count == 1 && matches!(from, Before::Other) {
                continue;
            }
            let visible = matches!(from, Before::State(2));
            if count > 1 {
                let side = if visible {
                    &mut nested.1
                } else {
                    &mut nested.0
                };
                *side = side.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("SolidWorks nested visibility list count overflows")
                })?;
            }
            whole &= matches!(from, Before::State(1 | 2));
            let Some(mut at) = object.body.checked_add(4) else {
                whole = false;
                continue;
            };
            let mut path = Vec::new();
            let mut documents = None;
            for _ in 0..count.min(MAX_PATH) {
                let Some((from, name, end)) = archive.feature(ctx, at)? else {
                    whole = false;
                    break;
                };
                documents.get_or_insert(from);
                path.push(name);
                at = end;
            }
            if let Some(documents) = documents {
                choices.push(Choice {
                    documents,
                    path,
                    visible,
                });
            }
        }
        Ok(if whole {
            Self {
                choices,
                unread: (0, 0),
            }
        } else {
            Self {
                choices: Vec::new(),
                unread: nested,
            }
        })
    }

    /// State the choices as overrides on the occurrences of the root
    /// definition, and report the ones that are not placed.
    pub(super) fn apply(self, projection: &mut AssemblyProjection) {
        let mut hidden = self.unread.0;
        // A choice to show a component matters where its own document hides it.
        if self.unread.1 != 0
            && projection
                .occurrences
                .iter()
                .any(|occurrence| occurrence.visible == Some(false))
        {
            if let Some(next) = hidden.checked_add(self.unread.1) {
                hidden = next;
            }
        }
        // A component's own document can also have records here. Their paths
        // start in that document and not in the root.
        let mut groups = BTreeMap::<&[String; 2], Vec<&Choice>>::new();
        for choice in &self.choices {
            groups.entry(&choice.documents).or_default().push(choice);
        }
        let instances = Instances::of(projection);
        let mut stated = Vec::new();
        let mut roots = 0_usize;
        for group in groups.into_values() {
            let nested = group.iter().filter(|choice| choice.path.len() > 1).count();
            if nested == 0 {
                continue;
            }
            let placed = group
                .iter()
                .map(|choice| (*choice, instances.resolve(&choice.path)))
                .collect::<Vec<_>>();
            if placed.iter().all(|(_, steps)| steps.is_none()) {
                continue;
            }
            if let Some(next) = roots.checked_add(1) {
                roots = next;
            }
            for (choice, steps) in placed {
                match steps {
                    Some(steps) if steps.len() > 1 => stated.push((steps, choice.visible)),
                    None if choice.path.len() > 1 => {
                        if let Some(next) = hidden.checked_add(1) {
                            hidden = next;
                        }
                    }
                    _ => {}
                }
            }
        }
        if roots > 1 {
            if let Some(next) = hidden.checked_add(stated.len()) {
                hidden = next;
            }
            stated.clear();
        }
        let mut seen = BTreeMap::<Vec<usize>, BTreeSet<bool>>::new();
        for (steps, visible) in stated {
            seen.entry(steps).or_default().insert(visible);
        }
        for (steps, visible) in seen {
            let (Some(visible), [first, _, ..]) = (sole(&visible), steps.as_slice()) else {
                if let Some(next) = hidden.checked_add(1) {
                    hidden = next;
                }
                continue;
            };
            let Some(own) = steps
                .last()
                .and_then(|last| projection.occurrences.get(*last))
                .map(|occurrence| occurrence.visible.unwrap_or(true))
            else {
                continue;
            };
            if own == visible {
                continue;
            }
            let path = OccurrencePath(
                steps
                    .iter()
                    .skip(1)
                    .filter_map(|step| projection.occurrences.get(*step))
                    .map(|occurrence| PathStep::new(StepRef::Occurrence(occurrence.id.clone())))
                    .collect(),
            );
            if let Some(outer) = projection.occurrences.get_mut(*first) {
                outer.overrides.push(NestedOverride {
                    visible: Some(visible),
                    ..NestedOverride::new(path)
                });
            }
        }
        if hidden != 0 {
            projection
                .losses
                .push(
                    SldprtLossCode::AssemblyNestedVisibilityNotTransferred.note(format!(
                        "The assembly hides or shows {hidden} component(s) inside its \
                     sub-assemblies by records that are not resolved. Each of them keeps the \
                     visibility that its own assembly document states."
                    )),
                );
        }
    }
}

/// The only value, or `None` where there are two.
fn sole(values: &BTreeSet<bool>) -> Option<bool> {
    (values.len() == 1)
        .then(|| values.first().copied())
        .flatten()
}

/// The placed instances of each definition by name.
struct Instances<'a> {
    root: Option<&'a str>,
    /// The index of the occurrence, or `None` where two have the name.
    named: BTreeMap<(&'a str, &'a str), Option<usize>>,
    /// The definition that each occurrence places, by index.
    prototypes: Vec<&'a str>,
}

impl<'a> Instances<'a> {
    fn of(projection: &'a AssemblyProjection) -> Self {
        let mut owners = BTreeMap::new();
        for definition in &projection.definitions {
            for occurrence in &definition.occurrences {
                owners.insert(occurrence.as_str(), definition.id.as_str());
            }
        }
        let mut named = BTreeMap::new();
        for (index, occurrence) in projection.occurrences.iter().enumerate() {
            if let (Some(owner), Some(name)) =
                (owners.get(occurrence.id.as_str()), &occurrence.name)
            {
                named
                    .entry((*owner, name.as_str()))
                    .and_modify(|index| *index = None)
                    .or_insert(Some(index));
            }
        }
        Self {
            root: projection
                .definitions
                .iter()
                .find(|definition| definition.is_root())
                .map(|definition| definition.id.as_str()),
            named,
            prototypes: projection
                .occurrences
                .iter()
                .map(|occurrence| occurrence.prototype.as_str())
                .collect(),
        }
    }

    /// The occurrences that `path` leads to from the root definition, by
    /// index, or `None` where a name is missing or not unique.
    fn resolve(&self, path: &'a [String]) -> Option<Vec<usize>> {
        let mut definition = self.root?;
        let mut steps = Vec::new();
        for name in path {
            let index = (*self.named.get(&(definition, name.as_str()))?)?;
            steps.push(index);
            definition = self.prototypes.get(index)?;
        }
        Some(steps)
    }
}
