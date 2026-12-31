// SPDX-License-Identifier: Apache-2.0
//! The display states of a `ThirdPtyStore/VisualStates` stream and the colour
//! that each component of the part has in them (`docs/formats/sldprt.md` §8).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;

use super::reader::{bad, Ptr, Reader, Res, Stop, WalkedEntity, V};
use super::rules::feature::{isclass, objat};
use super::rules::with_flag;
use crate::layout::{
    visual_component_body_end, visual_component_entries_lead, visual_component_face_end,
    visual_states_lead,
};

const KEY_CLASS: &str = "visStateKeyData_c";
const COLOUR_ATTRIBUTE: &str = "visStateVisualPropertiesAttribute_c";
const STATE_ATTRIBUTE: &str = "visStateVisualStateAttribute_c";
/// The class of the objects that hold a colour.
pub(crate) const COLOUR_CLASS: &str = "moVisualProperties_c";
const COMPONENTS: &[&str] = &[
    "moCompHolder_c",
    "moCompFeature_c",
    "moCompSolidBody_c",
    "moCompSurfaceBody_c",
    "moCompFace_c",
];

/// The map index of the first class that a stream without an earlier one declares.
const FIRST_INDEX: u32 = 1;
/// The first `swVersion` whose display states have two words after the name.
const STATE_TWO_WORDS_SINCE: u32 = 6_000;
/// The first `swVersion` whose display states have three words after the name.
const STATE_THREE_WORDS_SINCE: u32 = 8_000;
/// The attributes that a component has in one display state: its colour and its visibility.
const ATTRIBUTES: u32 = visual_component_entries_lead::ATTRIBUTES_VALUE;
/// The u32 `0` that ends the list of components.
const COMPONENTS_END: usize = 4;

/// One display state of the part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DisplayState {
    pub(crate) key: u32,
    pub(crate) name: String,
}

/// The display states that a stream lists.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct DisplayStates {
    /// The identifier of each configuration and the key of the state that it shows.
    pub(crate) shown: Vec<(u32, u32)>,
    pub(crate) states: Vec<DisplayState>,
}

/// The name of the appearance that a cosmetic thread has.
const THREAD_APPEARANCE: &str = "Thread";

/// A colour that a component stores for a display state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StateColour {
    /// The packed `0x00BBGGRR` colour.
    pub(crate) packed: u32,
    /// Where the `moVisualProperties_c` object of the colour stands.
    pub(crate) at: usize,
    /// Where the packed colour stands.
    pub(crate) colour_at: usize,
    /// The path of the texture image that the colour is the base of.
    pub(crate) image: Option<Arc<str>>,
    /// Whether the colour is the one of the appearance that a cosmetic thread has.
    pub(crate) of_thread: bool,
}

/// A component of the part and its colour in one display state.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ColouredComponent {
    pub(crate) class: String,
    /// Where the object of the component stands.
    pub(crate) at: usize,
    /// Where the body of the object starts.
    pub(crate) body: usize,
    pub(crate) names: ComponentName,
    /// `None` where the component states no colour of its own.
    pub(crate) colour: Option<StateColour>,
    pub(crate) stated: Stated,
}

/// For which display states a component states its colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stated {
    /// For the state that the configuration shows, or for no state at all.
    Shown,
    /// Only for other states, and the same one for each.
    Others,
    /// The colour is not known, for this reason.
    Unclear(&'static str),
}

/// The components of a stream in its order, and the offset where the reading stops before the
/// end of the list.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Components {
    pub(crate) read: Vec<ColouredComponent>,
    pub(crate) stopped_at: Option<usize>,
}

/// What a component names.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ComponentName {
    Part,
    Feature {
        source: u32,
        timestamp: u32,
    },
    /// A body or a face. `None` where the walk reads no identity.
    Entity(Option<WalkedEntity>),
}

/// The reader of one `ThirdPtyStore/VisualStates` stream after its list of display states.
pub(crate) struct DisplayStateStream<'b> {
    r: Reader<'b>,
    pub(crate) states: DisplayStates,
}

/// Start to read `bytes`. `None` where the stream does not open with a list of display states.
pub(crate) fn open<'b>(
    ctx: &'b DecodeContext<'b>,
    bytes: &'b [u8],
) -> Result<Option<DisplayStateStream<'b>>, CodecError> {
    let Some(version) = View::u32_le_at(bytes, visual_states_lead::VERSION) else {
        return Ok(None);
    };
    let mut r = Reader::new(
        ctx,
        bytes,
        visual_states_lead::LEN,
        HashMap::new(),
        FIRST_INDEX,
        Some(version),
    );
    // No part object precedes the components, so each writes a null reference to it.
    r.st.part.root = Some(0);
    let read = r.obj(Some(&[KEY_CLASS]));
    let Some(object) = refused(&r, read)? else {
        return Ok(None);
    };
    let states = object.value().and_then(display_states);
    Ok(states.map(|states| DisplayStateStream { r, states }))
}

impl DisplayStateStream<'_> {
    /// The components, each with its colour in the state `key`, or without a key with the colour
    /// that it has in every state.
    pub(crate) fn components(mut self, key: Option<u32>) -> Result<Components, CodecError> {
        let mut attributes = BTreeMap::new();
        let mut components = Components {
            read: Vec::new(),
            stopped_at: Some(self.r.p),
        };
        let read = self.r.u32();
        let Some(count) = refused(&self.r, read)? else {
            return Ok(components);
        };
        for following in (0..count).rev() {
            components.stopped_at = Some(self.r.p);
            let read = component(&mut self.r, key, &mut attributes, following == 0);
            let Some(component) = refused(&self.r, read)? else {
                return Ok(components);
            };
            components.read.push(component);
        }
        components.stopped_at = Some(self.r.p);
        let read = self
            .r
            .expect_zeros(COMPONENTS_END, "display-state component list end");
        if refused(&self.r, read)?.is_some() {
            components.stopped_at = None;
        }
        Ok(components)
    }
}

/// `None` where the grammar does not hold or objects nest too deep to read, and the error where
/// another limit stops the reading. A part without these colours is still a part.
fn refused<T>(r: &Reader<'_>, read: Res<T>) -> Result<Option<T>, CodecError> {
    match read {
        Err(Stop::Refused(limit)) => Err(limit.into()),
        read => Ok(read.ok().filter(|_| r.check_depth_stop().is_ok())),
    }
}

fn display_states(value: &V) -> Option<DisplayStates> {
    let word = |value: &V| u32::try_from(value.as_int()?).ok();
    let states = value.get("states").as_list()?.iter().map(|state| {
        Some(DisplayState {
            key: word(state.get("key"))?,
            name: state.get("name").as_str()?.to_owned(),
        })
    });
    let shown = value
        .get("shown")
        .as_list()?
        .iter()
        .map(|row| word(row.get("configuration")).zip(word(row.get("key"))));
    Some(DisplayStates {
        shown: shown.collect::<Option<_>>()?,
        states: states.collect::<Option<_>>()?,
    })
}

/// The body of a `visStateKeyData_c` object: two u32, a u32 count of rows, that
/// many rows of a configuration identifier, a state key and a u32, a u32 count of states, that
/// many states of a key, a name and one to three u32, and a u32.
pub(in crate::carchive) fn key_data(r: &mut Reader<'_>) -> Res<V> {
    r.u32()?;
    r.u32()?;
    let count = r.u32()?;
    let mut shown = r.list_storage(count, 12, "read SLDPRT configuration rows")?;
    for row in &mut shown {
        let configuration = r.u32()?;
        let key = r.u32()?;
        r.u32()?;
        *row = V::map([
            ("configuration", V::from(configuration)),
            ("key", V::from(key)),
        ]);
    }
    // The bytes after the name, and the least size of a state: a key, an empty name and these.
    let (tail, least) = match r.ver {
        Some(STATE_THREE_WORDS_SINCE..) => (12, 16),
        Some(STATE_TWO_WORDS_SINCE..) => (8, 12),
        _ => (4, 8),
    };
    let count = r.u32()?;
    let mut states = r.list_storage(count, least, "read SLDPRT display states")?;
    for state in &mut states {
        let key = r.u32()?;
        let name = r.cstring()?;
        r.skip(tail);
        *state = V::map([("key", V::from(key)), ("name", V::from(name))]);
    }
    r.u32()?;
    Ok(V::map([
        ("shown", V::List(shown)),
        ("states", V::List(states)),
    ]))
}

pub(in crate::carchive) fn holder(r: &mut Reader<'_>) -> Res<V> {
    r.obj(Some(super::rules::feature::UCS)).map(V::from)
}

/// The body of a colour attribute: u32 `1` and a packed `0x00BBGGRR` colour or a null pointer.
pub(in crate::carchive) fn colour_attribute(r: &mut Reader<'_>) -> Res<V> {
    r.expect_bytes(&1_u32.to_le_bytes(), "display-state colour lead")?;
    match r.ptr(Some(&[COLOUR_CLASS]))? {
        Ptr::Null => Ok(V::None),
        Ptr::Ref { .. } => Err(bad("display-state colour shared below its attribute")),
        Ptr::Obj { value, .. } => {
            let colour = value.get("colour").as_int();
            if colour.is_none_or(|colour| colour >> 24 != 0) {
                return Err(bad("display-state colour"));
            }
            Ok(value)
        }
    }
}

/// The body of a visibility attribute: five u32.
pub(in crate::carchive) fn state_attribute(r: &mut Reader<'_>) -> Res<V> {
    for _ in 0..5 {
        r.u32()?;
    }
    Ok(V::None)
}

type Attributes = BTreeMap<usize, Option<StateColour>>;
/// The colour that a component states, `None` for none, or why it is not known.
type Colour = Result<Option<StateColour>, &'static str>;

/// Adds the next `colour` to the one that a component states for the same purpose.
fn state(stated: &mut Option<Colour>, colour: Colour, differs: &'static str) {
    let packed = |colour: &Colour| {
        let colour = colour.as_ref().map_err(|reason| *reason)?;
        Ok::<_, &str>(colour.as_ref().map(|colour| colour.packed))
    };
    match stated {
        None => *stated = Some(colour),
        Some(earlier) if packed(earlier) != packed(&colour) => *stated = Some(Err(differs)),
        Some(_) => {}
    }
}

/// The most zero bytes between the reference of a face component and its table of entries: the four
/// that end a reference in some files, and the end of the component.
const FACE_TABLE_LEAD: usize = 4 + visual_component_face_end::LEN;

/// How many zero bytes stand before the table of entries of a face component, if one follows.
///
/// A table opens with the count of its entries, and its first entry has the attribute count. A
/// table without an entry is zero as well, thus what follows it shows where it is: the object of
/// the next component, or the u32 `0` that ends the list after the `last` component. After the last
/// one more than one place can fit. Each of them gives no entry and the end of the list. An object
/// after the zero bytes is a component that the stated number of components leaves out.
fn face_table_lead(r: &Reader<'_>, last: bool) -> Option<usize> {
    let behind_zeros = |at: usize, follows: &dyn Fn(usize) -> bool| {
        (0..=FACE_TABLE_LEAD)
            .step_by(visual_component_face_end::LEN)
            .find(|&zeros| r.zeros(at, zeros) && at.checked_add(zeros).is_some_and(follows))
    };
    let list_ends =
        |at: usize| r.zeros(at, COMPONENTS_END) && behind_zeros(at, &|at| objat(r, at)).is_none();
    let table_at = |at: usize| {
        let field = |offset: usize| at.checked_add(offset);
        match r.pu32(at) {
            Ok(0) => field(visual_component_entries_lead::STATE_KEY).is_some_and(|next| {
                if last {
                    list_ends(next)
                } else {
                    objat(r, next)
                }
            }),
            Ok(_) => field(visual_component_entries_lead::ATTRIBUTES)
                .is_some_and(|at| r.pu32(at) == Ok(ATTRIBUTES)),
            Err(_) => false,
        }
    };
    behind_zeros(r.p, &table_at)
}

fn component(
    r: &mut Reader<'_>,
    key: Option<u32>,
    attributes: &mut Attributes,
    last: bool,
) -> Res<ColouredComponent> {
    let at = r.p;
    // The zero bytes after the reference of a face can be those of a table without an entry.
    let unpadded = isclass(r, at, &["moCompFace_c"])?;
    let object = with_flag(
        r,
        |st| st.reference.unpadded_face,
        |st, unpadded| st.reference.unpadded_face = unpadded,
        unpadded,
        |r| r.obj(Some(COMPONENTS)),
    )?;
    let body = r
        .body_of(at)
        .ok_or_else(|| bad("display-state component without a body"))?;
    let (Some(class), Some(value)) = (object.class(), object.value()) else {
        return Err(bad("display-state component"));
    };
    let word = |name: &str| u32::try_from(value.get(name).as_int()?).ok();
    let names = match class {
        "moCompHolder_c" => ComponentName::Part,
        "moCompFeature_c" => match word("fid").zip(word("ts")) {
            Some((source, timestamp)) => ComponentName::Feature { source, timestamp },
            None => return Err(bad("display-state feature")),
        },
        _ => ComponentName::Entity(r.component(at)),
    };
    let class = class.to_owned();
    if class == "moCompFace_c" {
        let lead = face_table_lead(r, last);
        r.skip(lead.ok_or_else(|| bad("display-state face without a table"))?);
    }
    if matches!(class.as_str(), "moCompSolidBody_c" | "moCompSurfaceBody_c") {
        let count = r.u32()?;
        let identifiers = r.list_storage(count, 4, "read SLDPRT body identifiers")?;
        for _ in identifiers {
            r.u32()?;
        }
        r.skip(visual_component_body_end::LEN);
    }
    let count = r.u32()?;
    let (mut shown, mut others) = (None, None);
    for _ in 0..count {
        let state_key = r.u32()?;
        r.expect_bytes(&ATTRIBUTES.to_le_bytes(), "display-state attribute count")?;
        let colour = colour(r, attributes)?;
        r.ptr(Some(&[STATE_ATTRIBUTE]))?;
        if Some(state_key) == key {
            let differs = "the component states two colours for the display state";
            state(&mut shown, colour, differs);
        } else {
            let differs = "the component states different colours, and none for the display state \
                           that the configuration shows";
            state(&mut others, colour, differs);
        }
    }
    let (colour, stated) = match (shown, others) {
        (Some(Ok(colour)), _) => (colour, Stated::Shown),
        (None, Some(Ok(colour))) => (colour, Stated::Others),
        (Some(Err(reason)), _) | (None, Some(Err(reason))) => (None, Stated::Unclear(reason)),
        (None, None) => (None, Stated::Shown),
    };
    Ok(ColouredComponent {
        class,
        at,
        body,
        names,
        colour,
        stated,
    })
}

/// The colour that the next colour attribute states: one in place, or an earlier one by its index.
fn colour(r: &mut Reader<'_>, attributes: &mut Attributes) -> Res<Colour> {
    let at = r.p;
    match r.ptr(Some(&[COLOUR_ATTRIBUTE]))? {
        Ptr::Null => Ok(Ok(None)),
        Ptr::Ref { index, .. } => Ok(r
            .object_at(index)
            .and_then(|at| attributes.get(&at).cloned())
            .ok_or("the component refers to an object that is no colour attribute")),
        Ptr::Obj { value, .. } => {
            let packed = value.get("colour").as_int();
            let packed = packed.and_then(|packed| u32::try_from(packed).ok());
            let colour_object = r.body_of(at).and_then(|body| body.checked_add(4));
            let colour_body = colour_object.and_then(|object| r.body_of(object));
            let stated =
                packed
                    .zip(colour_object.zip(colour_body))
                    .map(|(packed, (at, colour_at))| StateColour {
                        packed,
                        at,
                        colour_at,
                        image: value.get("image").as_str().map(Arc::from),
                        of_thread: value.get("name").as_str() == Some(THREAD_APPEARANCE),
                    });
            attributes.insert(at, stated.clone());
            Ok(Ok(stated))
        }
    }
}

#[cfg(test)]
mod tests;
