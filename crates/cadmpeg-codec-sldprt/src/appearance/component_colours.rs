// SPDX-License-Identifier: Apache-2.0
//! The colours of a part whose appearance stream reads by its grammar (`sldprt.md` §8).
//!
//! The search of [`super::visual_states`] serves a stream that does not open, and the faces that
//! have no colour where a stream stops.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::ids::{BodyId, FaceId};
use cadmpeg_ir::topology::Color;

use super::visual_states::{
    self, bump_unresolved, faces_of_bodies, faces_of_others, feature_faces, lane_objects,
    named_configuration, FeatureFaces, Inputs, Plan,
};
use super::{merge, AppearanceDefinition, Choice, Layer};
use crate::brep::attrib::NativeIdentity;
use crate::brep::feature_source::FeatureSourceId;
use crate::carchive::display_states::{
    self, ColouredComponent, ComponentName, DisplayStates, StateColour, Stated,
};
use crate::carchive::reader::WalkedEntity;
use crate::container::{ContainerScan, Section};
use crate::design_read::configurations::Configuration;
use crate::layout::visual_component_named_bodies as named_bodies;
use crate::layout::visual_states_lead;
use crate::sole::{sole, sole_in, unanimous};
use crate::word::{class_tag_at, TAG_LEN};

/// The kind word of a body component.
const SOLID_KIND: u32 = 0;
const SURFACE_KIND: u32 = 4;
const SURFACE_CLASS: &str = "moCompSurfaceBody_c";
const FACE_CLASS: &str = "moCompFace_c";

/// A colour for a face, and where the component stands that has it.
struct Pick {
    component: usize,
    /// The losses of its own with which the colour of the component comes, the least first.
    losses: u8,
    choice: Choice,
}

/// The plan of the streams that read.
#[derive(Default)]
struct Draft {
    plan: Plan,
    picks: BTreeMap<FaceId, Pick>,
    /// The faces that a component of a cosmetic thread names and that do not store its colour,
    /// with that colour.
    threads: Vec<(FaceId, [u8; 4], super::AssumedFaceTarget)>,
}

impl Draft {
    fn choose<'f>(
        &mut self,
        faces: impl IntoIterator<Item = &'f FaceId>,
        layer: Layer,
        (section, component, assumed): (Section<'_>, &ColouredComponent, bool),
        definition: Option<&AppearanceDefinition>,
    ) {
        let image = component
            .colour
            .as_ref()
            .is_some_and(|row| row.image.is_some());
        // The stream has one loss where it does not state the display state.
        let others = component.stated == Stated::Others && !assumed;
        let losses = match (others, image) {
            (false, false) => 0,
            (false, true) => 1,
            (true, false) => 2,
            (true, true) => 3,
        };
        let choice = Choice {
            layer,
            ordinal: section.ordinal(),
            definition: definition.cloned(),
        };
        let pick = || Pick {
            component: component.at,
            losses,
            choice: choice.clone(),
        };
        for face in faces {
            let Some(earlier) = self.picks.get_mut(face) else {
                self.picks.insert(face.clone(), pick());
                continue;
            };
            if earlier.choice.merge(&choice) {
                earlier.component = component.at;
                earlier.losses = losses;
            } else if earlier.choice.layer == layer
                && earlier.choice.definition.is_some()
                && losses < earlier.losses
            {
                *earlier = pick();
            }
        }
    }

    /// Charges the assumptions and the texture images of the colours that faces have, and gives
    /// the plan with the colours that the search `found`.
    fn finish(
        mut self,
        streams: &[VisualStream<'_>],
        assumptions: Vec<Assumption>,
        geometry: &Topology,
        found: Found,
    ) -> Plan {
        found.fill(&mut self);
        let stored: BTreeMap<_, _> = geometry
            .faces
            .iter()
            .filter_map(|face| Some((&face.id, face.color?)))
            .collect();
        // The components whose colour a face takes, and those whose colour a face shows, also
        // where it stores that colour itself.
        let (mut taken, mut shown) = (BTreeSet::new(), BTreeSet::new());
        for (
            face,
            Pick {
                component, choice, ..
            },
        ) in &self.picks
        {
            let component = (choice.ordinal, *component);
            match (stored.get(face), &choice.definition) {
                (None, Some(_)) => {
                    taken.insert(component);
                    shown.insert(component);
                }
                (Some(stored), Some(row)) if stored.to_rgba8() == row.color.to_rgba8() => {
                    shown.insert(component);
                }
                _ => {}
            }
        }
        for Assumption { component, assumed } in assumptions {
            match assumed {
                _ if !taken.contains(&component) => {}
                Assumed::State(message) => self.plan.assumed_states.push(message),
                Assumed::Target(target) => self.plan.assumed.push(target),
            }
        }
        for (face, thread, mut target) in std::mem::take(&mut self.threads) {
            let stored = stored.get(&face).map(|colour| colour.to_rgba8());
            let choice = self.picks.get(&face).map(|pick| &pick.choice);
            let choice = choice.or_else(|| self.plan.faces.get(&face));
            let chosen = || Some(choice?.definition.as_ref()?.color.to_rgba8());
            if stored.is_none() && choice.is_some_and(|choice| choice.layer == Layer::Thread) {
                target.reason = super::NO_STORED_COLOUR;
                self.plan.assumed.push(target);
            } else if stored
                .or_else(chosen)
                .is_some_and(|colour| colour != thread)
            {
                self.plan.assumed.push(target);
            }
        }
        let mut images = BTreeSet::new();
        for stream in streams {
            let ordinal = stream.section.ordinal();
            let mut rows = stream.components.iter();
            if let (Some(reason), true) = (
                stream.assumed,
                rows.any(|row| taken.contains(&(ordinal, row.at))),
            ) {
                self.plan.assumed_states.push(assumed_stream(reason));
            }
            for row in &stream.components {
                let Some((colour, image)) = row
                    .colour
                    .as_ref()
                    .and_then(|colour| Some((colour, colour.image.as_ref()?)))
                else {
                    continue;
                };
                if shown.contains(&(ordinal, row.at)) && images.insert(image) {
                    let name = image.rsplit(['\\', '/']).next().unwrap_or(image);
                    self.plan.images.push(format!(
                        "texture image not transferred: the faces have the colour below it: \
                         image={name} source_offset={} packed_hex={:08x}",
                        colour.at, colour.packed
                    ));
                }
            }
        }
        let Self {
            mut plan, picks, ..
        } = self;
        // A face that stores a colour keeps it and its appearance.
        for (face, Pick { choice, .. }) in picks {
            if !stored.contains_key(&face) {
                bump_unresolved(&mut plan, usize::from(choice.definition.is_none()));
                plan.faces.insert(face, choice);
            }
        }
        plan
    }

    /// Charges the colours of a stream that does not read. A stream that does not declare the
    /// class of a colour has none.
    fn unread(&mut self, section: Section<'_>, (reason, at): (&'static str, usize)) {
        let class = display_states::COLOUR_CLASS.as_bytes();
        if memchr::memmem::find(section.payload(), class).is_none() {
            return;
        }
        let name = section.name().unwrap_or("ThirdPtyStore/VisualStates");
        self.stream_loss(name.to_owned(), reason, at);
    }

    fn stray(&mut self, stream: &VisualStream<'_>) {
        if let Some((configuration, state)) = stream.stray {
            self.stream_loss(
                format!("{configuration}:{state}"),
                "a row of the list states a display state that the list does not have",
                visual_states_lead::LEN,
            );
        }
    }

    fn stream_loss(&mut self, identity: String, reason: &str, at: usize) {
        bump_unresolved(&mut self.plan, 1);
        self.plan
            .unresolved_details
            .push(super::UnresolvedAppearanceBinding {
                owner_class: "VisualStates".to_owned(),
                identity,
                appearance_index: 0,
                reason: reason.to_owned(),
                source_offset: at,
                packed_hex: None,
            });
    }
}

/// What the search of [`super::visual_states`] finds.
struct Found {
    /// In the streams that do not open.
    unopened: Plan,
    /// In the streams that stop.
    stopped: Plan,
    /// Where each of them stops, by the ordinal of the stream.
    stops: BTreeMap<usize, usize>,
}

impl Found {
    fn search(
        ctx: &DecodeContext<'_>,
        streams: &[VisualStream<'_>],
        inputs: Inputs<'_>,
    ) -> Result<Self, CodecError> {
        let search = |unread: fn(&Reading) -> bool| {
            let streams = streams.iter().filter(|stream| unread(&stream.reading));
            let sections: Vec<_> = streams.map(|stream| stream.section).collect();
            visual_states::search(ctx, &sections, inputs)
        };
        Ok(Self {
            unopened: search(|reading| matches!(reading, Reading::Unopened))?,
            stopped: search(|reading| matches!(reading, Reading::Stopped(_)))?,
            stops: streams
                .iter()
                .filter_map(|stream| match stream.reading {
                    Reading::Stopped(at) => Some((stream.section.ordinal(), at)),
                    Reading::Unopened | Reading::Whole => None,
                })
                .collect(),
        })
    }

    /// Gives the faces of `draft` the colours that it lacks. Where a stream stops, only a record
    /// after that place counts, because the components before it state their colours. A colour of
    /// the part or of a body gives way to one of a higher layer, and a withheld one to a colour
    /// that has at least its layer.
    ///
    /// A stream that stops has its loss, so only the colours that faces take from it count.
    fn fill(self, draft: &mut Draft) {
        let Self {
            unopened,
            stopped,
            stops,
        } = self;
        let plan = &mut draft.plan;
        bump_unresolved(plan, unopened.unresolved);
        plan.unresolved_details.extend(unopened.unresolved_details);
        plan.assumed.extend(unopened.assumed);
        plan.feature_sources.extend(unopened.feature_sources);
        plan.feature_sources.extend(stopped.feature_sources);
        let mut found = unopened.faces;
        for (face, choice) in stopped.faces {
            let stop = stops.get(&choice.ordinal);
            let after = |record: usize| stop.is_none_or(|stop| record >= *stop);
            if choice
                .definition
                .as_ref()
                .is_some_and(|row| after(row.record_offset))
            {
                merge(&mut found, face, choice);
            }
        }
        let mut records = BTreeSet::new();
        for (face, choice) in found {
            let record = choice.definition.as_ref().map(|row| row.record_offset);
            if let Some(Pick { choice: given, .. }) = draft.picks.get(&face) {
                let gives_way = if given.definition.is_some() {
                    given.layer <= Layer::Body && choice.layer > given.layer
                } else {
                    choice.layer >= given.layer
                };
                if record.is_none() || !gives_way {
                    continue;
                }
                draft.picks.remove(&face);
            }
            records.extend(record);
            plan.faces.insert(face, choice);
        }
        let taken = |target: &super::AssumedFaceTarget| records.contains(&target.source_offset);
        plan.assumed
            .extend(stopped.assumed.into_iter().filter(taken));
    }
}

fn assumed_stream(reason: &str) -> String {
    format!(
        "assumed display state: reason={reason}, so each component has the colour of the display \
         state that has the name of the configuration, of the only one, or the one colour that it \
         has in all of them"
    )
}

fn assumed_component(component: &ColouredComponent, identity: &str) -> String {
    format!(
        "assumed display state: owner_class={} identity={identity} source_offset={} reason=the \
         component has one colour in all its display states, and does not state the one that the \
         configuration shows",
        component.class, component.at
    )
}

/// An assumption that is a loss where a face takes the colour of its component.
struct Assumption {
    /// The ordinal of the stream and the place of the component.
    component: (usize, usize),
    assumed: Assumed,
}

enum Assumed {
    State(String),
    Target(super::AssumedFaceTarget),
}

fn stored_colours(geometry: &Topology) -> impl Iterator<Item = (&FaceId, [u8; 4])> {
    let faces = geometry.faces.iter();
    faces.filter_map(|face| Some((&face.id, face.color?.to_rgba8())))
}

/// The display state whose colours the part takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Taken {
    /// Without a key, each component has the colour that it has in every state.
    key: Option<u32>,
    /// Why the stream does not state that the active configuration shows it.
    assumed: Option<&'static str>,
}

/// The display state that the active configuration shows (`sldprt.md` §8). The only state of a
/// part is the one that it shows.
fn taken_state(states: &DisplayStates, configurations: &[Configuration]) -> Taken {
    match shown_state(states, configurations) {
        Ok(key) => Taken {
            key: Some(key),
            assumed: None,
        },
        Err(reason) => Taken {
            key: named_state(states, configurations)
                .or_else(|| sole(states.states.iter().map(|state| state.key))),
            assumed: Some(reason),
        },
    }
}

/// The one state that a configuration shows and whose name starts with the one of the active
/// configuration, which has no identifier. The name does not state who shows the state.
fn named_state(states: &DisplayStates, configurations: &[Configuration]) -> Option<u32> {
    let active = active_configuration(configurations)?;
    if active.properties.contains_key("id") {
        return None;
    }
    let shown: BTreeSet<u32> = states.shown.iter().map(|(_, key)| *key).collect();
    let named = states.states.iter().filter(|state| {
        shown.contains(&state.key)
            && named_configuration(configurations, &state.name)
                .is_some_and(|named| named.ordinal == active.ordinal)
    });
    sole(named.map(|state| state.key))
}

/// The key of the display state that the rows give for the active configuration.
fn shown_state(
    states: &DisplayStates,
    configurations: &[Configuration],
) -> Result<u32, &'static str> {
    let shown: BTreeSet<u32> = states.shown.iter().map(|(_, key)| *key).collect();
    let active = active_configuration(configurations);
    let key = if let Some(id) = active.and_then(|active| active.properties.get("id")) {
        let rows = states.shown.iter();
        let rows = rows.filter(|(row, _)| id.parse() == Ok(*row));
        unanimous(rows.map(|(_, key)| *key))
    } else if shown.len() == 1 {
        sole(shown)
    } else if active.is_none() {
        return Err("no single configuration is active");
    } else {
        None
    };
    key.filter(|key| states.states.iter().any(|state| state.key == *key))
        .ok_or("the active configuration shows no single display state")
}

fn active_configuration(configurations: &[Configuration]) -> Option<&Configuration> {
    sole_in(configurations, |row| row.active)
}

/// How far a stream reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reading {
    /// The stream does not start with a list of display states that reads.
    Unopened,
    /// The component at this offset does not read.
    Stopped(usize),
    Whole,
}

/// The coloured components of one `ThirdPtyStore/VisualStates` stream in the display state that
/// the active configuration shows.
struct VisualStream<'a> {
    section: Section<'a>,
    reading: Reading,
    components: Vec<ColouredComponent>,
    /// Why the display state is an assumption.
    assumed: Option<&'static str>,
    /// The configuration and the display state of a row whose state the list does not have.
    stray: Option<(u32, u32)>,
}

impl VisualStream<'_> {
    /// Why the stream gives no further component, and where.
    fn unread(&self) -> Option<(&'static str, usize)> {
        match self.reading {
            Reading::Unopened => Some(("the list of display states does not read", 0)),
            Reading::Stopped(at) => Some((STOPPED, at)),
            Reading::Whole => None,
        }
    }
}

/// The first row whose display state the list does not have. A row can state a configuration that
/// the part no longer has.
fn stray_row(states: &DisplayStates) -> Option<(u32, u32)> {
    let listed: BTreeSet<_> = states.states.iter().map(|state| state.key).collect();
    let mut rows = states.shown.iter();
    rows.find(|(_, key)| !listed.contains(key)).copied()
}

const STOPPED: &str = "the component at this offset does not read: the colours after it are \
                       missing, and a face can have the colour of its feature, its body or the \
                       part in place of its own";

fn read<'a>(
    ctx: &DecodeContext<'_>,
    scan: &'a ContainerScan<'_>,
    configurations: &[Configuration],
) -> Result<Vec<VisualStream<'a>>, CodecError> {
    visual_states::sections(scan)
        .map(|section| read_section(ctx, section, configurations))
        .collect()
}

fn read_section<'a>(
    ctx: &DecodeContext<'_>,
    section: Section<'a>,
    configurations: &[Configuration],
) -> Result<VisualStream<'a>, CodecError> {
    let Some(stream) = display_states::open(ctx, section.payload())? else {
        return Ok(VisualStream {
            section,
            reading: Reading::Unopened,
            components: Vec::new(),
            assumed: None,
            stray: None,
        });
    };
    let Taken { key, assumed } = taken_state(&stream.states, configurations);
    let stray = stray_row(&stream.states);
    let components = stream.components(key)?;
    Ok(VisualStream {
        section,
        reading: components
            .stopped_at
            .map_or(Reading::Whole, Reading::Stopped),
        components: components.read,
        assumed,
        stray,
    })
}

/// The colours of the features in the order of the stream, and whether the stream reads to its
/// end.
pub(super) fn feature_assignments(
    ctx: &DecodeContext<'_>,
    section: Section<'_>,
    configurations: &[Configuration],
) -> Result<(Vec<super::FeatureAppearanceAssignment>, bool), CodecError> {
    let stream = read_section(ctx, section, configurations)?;
    let mut assignments = Vec::new();
    for component in &stream.components {
        let ComponentName::Feature { source, timestamp } = component.names else {
            continue;
        };
        let Some(colour) = &component.colour else {
            continue;
        };
        let Ok(feature_source_id) = FeatureSourceId::try_from(source) else {
            continue;
        };
        assignments.push(super::FeatureAppearanceAssignment {
            feature_source_id,
            feature_timestamp: timestamp,
            packed_color: colour.packed,
            packed_hex: format!("{:08x}", colour.packed),
            color: super::packed_rgb(colour.packed),
            source_name: section.source_stream().clone(),
            record_offset: colour.at,
            assumed: match stream.assumed {
                Some(reason) => Some(assumed_stream(reason)),
                None => (component.stated == Stated::Others)
                    .then(|| assumed_component(component, &format!("{source}:{timestamp}"))),
            },
        });
    }
    Ok((assignments, stream.reading == Reading::Whole))
}

/// The bodies that the unit component at the start of `bytes`, in a body component of `class`,
/// states: the body of the component and an earlier one.
fn body_identity(class: &str, bytes: &[u8]) -> Option<[u32; 2]> {
    // The fields stand where they do after a class tag in its short form.
    let (_, tag_end) = class_tag_at(bytes, named_bodies::CLASS_TOKEN)?;
    let bytes = bytes.get(tag_end.checked_sub(TAG_LEN)?..)?;
    let bytes = bytes.get(..named_bodies::LEN)?;
    let kind = View::u32_le_at(bytes, named_bodies::KIND)?;
    let class_kind = if class == SURFACE_CLASS {
        SURFACE_KIND
    } else {
        SOLID_KIND
    };
    let identity = View::u32_le_at(bytes, named_bodies::BODY)?;
    let earlier = View::u32_le_at(bytes, named_bodies::EARLIER_BODY)?;
    (bytes.get(named_bodies::ZERO_PADDING..named_bodies::KIND)
        == Some(&named_bodies::ZERO_PADDING_VALUE)
        && kind == class_kind
        && identity != 0)
        .then_some([identity, earlier])
}

/// The bodies of the active configuration by their identity, and the faces of each.
struct ScopeBodies<'a> {
    by_identity: BTreeMap<u32, BTreeSet<&'a BodyId>>,
    /// Whether each body has an identity.
    complete: bool,
    faces: BTreeMap<&'a BodyId, BTreeSet<FaceId>>,
}

impl<'a> ScopeBodies<'a> {
    fn new(inputs: &Inputs<'a>, bodies: &BTreeSet<BodyId>) -> Self {
        let mut by_identity = BTreeMap::<_, BTreeSet<_>>::new();
        let mut known = BTreeSet::new();
        for identity in inputs.bodies {
            let [value] = *identity.values.as_slice() else {
                continue;
            };
            if bodies.contains(&identity.target) {
                known.insert(&identity.target);
                by_identity
                    .entry(value)
                    .or_default()
                    .insert(&identity.target);
            }
        }
        let owners = inputs.geometry.body_owners();
        let mut faces = BTreeMap::<_, BTreeSet<_>>::new();
        for (face, body) in owners.of_faces(&inputs.geometry.faces) {
            if bodies.contains(body) {
                faces.entry(body).or_default().insert(face.clone());
            }
        }
        Self {
            by_identity,
            complete: known.len() == bodies.len(),
            faces,
        }
    }

    /// The faces of the body that a body component names. They are none where the component names
    /// a body that the configuration does not have, and `None` where its identity does not tell.
    fn named(&self, class: &str, bytes: &[u8]) -> Option<BTreeSet<FaceId>> {
        let [identity, earlier] = body_identity(class, bytes)?;
        match self.by_identity.get(&identity) {
            None => (self.complete && !self.by_identity.contains_key(&earlier)).then(BTreeSet::new),
            Some(bodies) => {
                let body = sole(bodies.iter())?;
                Some(self.faces.get(body).cloned().unwrap_or_default())
            }
        }
    }
}

fn component_definition(
    ctx: &DecodeContext<'_>,
    section: Section<'_>,
    component: &ColouredComponent,
    colour: &StateColour,
) -> Result<AppearanceDefinition, CodecError> {
    if component.names == ComponentName::Part {
        let named = super::definition_at(ctx, section, colour.colour_at, colour.at)?;
        if let Some(named) = named {
            return Ok(named);
        }
    }
    Ok(AppearanceDefinition {
        name: "SolidWorks scoped appearance".into(),
        color: super::packed_rgb(colour.packed),
        packed_hex: format!("{:08x}", colour.packed),
        source_name: section.source_stream().clone(),
        record_offset: colour.at,
    })
}

/// The faces of a scope by the producer and the timestamp of their identity lists.
struct ScopeFaces<'a> {
    by_producer: BTreeMap<(u32, u32), Vec<&'a NativeIdentity<FaceId>>>,
    /// The faces that have no identity and store no colour.
    open: BTreeSet<FaceId>,
    /// The faces that have no identity, by the colour that they store.
    unlisted: BTreeMap<[u8; 4], BTreeSet<FaceId>>,
    stored: BTreeMap<&'a FaceId, [u8; 4]>,
    /// The faces that store no colour.
    bare: BTreeSet<FaceId>,
}

impl<'a> ScopeFaces<'a> {
    fn new(inputs: &Inputs<'a>, scope: &BTreeSet<FaceId>) -> Self {
        let mut by_producer = BTreeMap::<_, Vec<_>>::new();
        let mut open = scope.clone();
        for identity in inputs.faces {
            let [_, producer, timestamp, _, ..] = *identity.values.as_slice() else {
                continue;
            };
            if scope.contains(&identity.target) {
                open.remove(&identity.target);
                by_producer
                    .entry((producer, timestamp))
                    .or_default()
                    .push(identity);
            }
        }
        let stored: BTreeMap<_, _> = stored_colours(inputs.geometry).collect();
        let mut unlisted = BTreeMap::<_, BTreeSet<_>>::new();
        for face in &open {
            if let Some(colour) = stored.get(face) {
                unlisted.entry(*colour).or_default().insert(face.clone());
            }
        }
        open.retain(|face| !stored.contains_key(face));
        let bare = scope.iter().filter(|face| !stored.contains_key(face));
        Self {
            by_producer,
            open,
            unlisted,
            bare: bare.cloned().collect(),
            stored,
        }
    }

    fn made_by(&self, producer: u32, timestamp: u32) -> &[&'a NativeIdentity<FaceId>] {
        self.by_producer
            .get(&(producer, timestamp))
            .map_or(&[], Vec::as_slice)
    }

    fn stores(&self, face: &FaceId, colour: Color) -> bool {
        self.stored.get(face) == Some(&colour.to_rgba8())
    }
}

/// The words of an identity object's own-word run, longest first, at least one word. A run that
/// compares no word names a face on the producer and the timestamp alone, which the component does
/// not state (`sldprt.md` §8).
fn own_word_runs(own: &[u8]) -> impl Iterator<Item = &[u8]> {
    (1..=own.len() / 4)
        .rev()
        .filter_map(|words| own.get(..words.checked_mul(4_usize)?))
}

/// Whether a `FACE_ID_2001` list carries the own words `own` after its first four words, whatever
/// class it states. A list that carries further path fields still carries the own words before
/// them (`sldprt.md` §8).
fn carries_words(values: &[u32], own: &[u8]) -> bool {
    let path = values.get(4..).unwrap_or_default();
    let own = own.chunks_exact(4);
    !path.is_empty()
        && path.len() >= own.len()
        && own
            .zip(path)
            .all(|(word, value)| View::u32_le_at(word, 0) == Some(*value))
}

/// The faces that a feature component can name.
#[derive(Clone)]
enum FeatureScope {
    /// The part does not have the feature.
    Absent,
    /// The feature does not tell its faces.
    Unread,
    Read(Rc<FeatureFaces>),
}

/// What a face component names.
#[derive(Debug, PartialEq)]
enum FaceScope {
    /// These faces store the colour of the component, and keep it.
    Confirmed(BTreeSet<FaceId>),
    /// The one face with the identity, which stores no colour.
    Assumed(FaceId, String),
    /// The one face with the identity, which stores another colour.
    Differs(FaceId, String),
    /// A face that the scope does not have.
    Settled,
    /// One of these faces without an identity, which store the colour of the component. Another
    /// face has neither an identity nor a colour.
    Unlisted(BTreeSet<FaceId>, String),
    /// A face that the scope does not have, or a face without an identity that stores another
    /// colour. Each face of the scope has an identity or stores a colour.
    Nameless(String),
    /// The identity, why it does not resolve, and the faces that it can name.
    Unresolved(String, &'static str, Possible),
}

/// The faces that an unresolved face component can name.
#[derive(Debug, PartialEq)]
enum Possible {
    /// Each face with an identity and each open face.
    Every,
    /// These faces and each open face.
    Open(BTreeSet<FaceId>),
    /// These faces.
    Named(BTreeSet<FaceId>),
}

/// The faces of a scope that the identity of a face component names.
struct NamedFaces<'a> {
    identity: String,
    faces: BTreeSet<FaceId>,
    /// Where the identity names no face: the faces that state its producer and its timestamp, and
    /// no word of its own that differs.
    made: Vec<&'a NativeIdentity<FaceId>>,
    /// Whether the class of the identity has a face list.
    listed: bool,
}

fn targets<'i>(
    identities: impl IntoIterator<Item = &'i &'i NativeIdentity<FaceId>>,
) -> BTreeSet<FaceId> {
    let targets = identities.into_iter();
    targets.map(|identity| identity.target.clone()).collect()
}

/// The faces without a colour whose list differs from the one of a face component only in the
/// class.
fn of_another_class(entity: Option<&WalkedEntity>, faces: &ScopeFaces<'_>) -> BTreeSet<FaceId> {
    let Some(WalkedEntity::Face(list)) = entity else {
        return BTreeSet::new();
    };
    let [_, words @ ..] = list.as_slice() else {
        return BTreeSet::new();
    };
    let [producer, timestamp, ..] = *words else {
        return BTreeSet::new();
    };
    let made = faces.made_by(producer, timestamp).iter();
    targets(made.filter(|identity| {
        let own = identity.values.get(1..).unwrap_or_default();
        faces.bare.contains(&identity.target) && own.starts_with(words)
    }))
}

/// `None` where the component carries no face identity.
fn named_faces<'a>(
    entity: Option<&WalkedEntity>,
    faces: &ScopeFaces<'a>,
) -> Option<NamedFaces<'a>> {
    let (producer, timestamp, named, listed) = match entity {
        Some(WalkedEntity::Face(list)) if list.len() >= 4 => {
            let made = faces.made_by(list[1], list[2]).iter();
            let named = made.filter(|identity| identity.values.starts_with(list));
            (list[1], list[2], targets(named), true)
        }
        Some(WalkedEntity::Identity(hop)) => {
            let made = faces.made_by(hop.fid, hop.ts);
            let named = own_word_runs(&hop.own).find_map(|run| {
                let named = made.iter();
                let named = named.filter(|identity| carries_words(&identity.values, run));
                Some(targets(named)).filter(|named| named.len() == 1)
            });
            (hop.fid, hop.ts, named.unwrap_or_default(), false)
        }
        _ => return None,
    };
    let mut made = Vec::new();
    if named.is_empty() {
        made = faces.made_by(producer, timestamp).to_vec();
        if let Some(WalkedEntity::Face(list)) = entity {
            made.retain(|identity| list.starts_with(&identity.values));
        }
    }
    Some(NamedFaces {
        identity: format!("{producer}:{timestamp}"),
        faces: named,
        made,
        listed,
    })
}

fn appearance_face(
    entity: Option<&WalkedEntity>,
    faces: &ScopeFaces<'_>,
    colour: Color,
) -> FaceScope {
    let Some(NamedFaces {
        identity,
        faces: named,
        made,
        listed,
    }) = named_faces(entity, faces)
    else {
        return FaceScope::Unresolved(
            String::new(),
            "the component carries no face identity",
            Possible::Every,
        );
    };
    let stores = |face: &&FaceId| faces.stores(face, colour);
    if named.is_empty() {
        let made = targets(&made);
        if listed {
            let confirmed: BTreeSet<_> = made.iter().filter(stores).cloned().collect();
            if faces.bare.is_empty() && !confirmed.is_empty() {
                return FaceScope::Confirmed(confirmed);
            }
            if made.is_empty() {
                if let Some(unlisted) = faces.unlisted.get(&colour.to_rgba8()) {
                    return if faces.open.is_empty() {
                        FaceScope::Confirmed(unlisted.clone())
                    } else {
                        FaceScope::Unlisted(unlisted.clone(), identity)
                    };
                }
                if faces.open.is_empty() {
                    let other = of_another_class(entity, faces);
                    return if !other.is_empty() {
                        FaceScope::Unresolved(
                            identity,
                            "a current face has the identity of the component in another class",
                            Possible::Named(other),
                        )
                    } else if faces.unlisted.is_empty() {
                        FaceScope::Settled
                    } else {
                        FaceScope::Nameless(identity)
                    };
                }
            }
        }
        return FaceScope::Unresolved(
            identity,
            "no current face has the identity of the component",
            Possible::Open(made),
        );
    }
    let confirmed: BTreeSet<_> = named.iter().filter(stores).cloned().collect();
    if !confirmed.is_empty() {
        let bare: BTreeSet<_> = named.intersection(&faces.bare).cloned().collect();
        return if bare.is_empty() {
            FaceScope::Confirmed(confirmed)
        } else {
            FaceScope::Unresolved(
                identity,
                "the identity of the component names several current faces",
                Possible::Named(bare),
            )
        };
    }
    match sole(named.iter()) {
        Some(face) if faces.bare.contains(face) => FaceScope::Assumed(face.clone(), identity),
        Some(face) => FaceScope::Differs(face.clone(), identity),
        None => FaceScope::Unresolved(
            identity,
            "the identity of the component names several current faces",
            Possible::Named(named),
        ),
    }
}

/// What a component of a stream names, for a loss.
fn component_identity(component: &ColouredComponent, faces: &ScopeFaces<'_>) -> String {
    match &component.names {
        ComponentName::Part => "part".to_owned(),
        ComponentName::Feature { source, timestamp } => format!("{source}:{timestamp}"),
        ComponentName::Entity(entity) if component.class == FACE_CLASS => {
            named_faces(entity.as_ref(), faces).map_or_else(String::new, |named| named.identity)
        }
        ComponentName::Entity(_) => "body".to_owned(),
    }
}

/// Whether a component names, or can name, a face of the scope that `lacks` a colour. `feature`
/// gives the faces of the feature that it names.
fn names_a_face(
    component: &ColouredComponent,
    payload: &[u8],
    (faces, bodies): (&ScopeFaces<'_>, &ScopeBodies<'_>),
    feature: impl FnOnce() -> FeatureScope,
    lacks: impl Fn(&FaceId) -> bool,
) -> bool {
    let any = |set: &BTreeSet<FaceId>| set.iter().any(&lacks);
    match &component.names {
        ComponentName::Part => any(&faces.bare),
        &ComponentName::Feature { source, timestamp } => {
            let made = faces.made_by(source, timestamp);
            made.iter().any(|identity| lacks(&identity.target))
                || match feature() {
                    FeatureScope::Absent => false,
                    FeatureScope::Read(feature) => {
                        any(&feature.uncertain) || made.is_empty() && any(&faces.open)
                    }
                    FeatureScope::Unread if made.is_empty() => any(&faces.bare),
                    FeatureScope::Unread => any(&faces.open),
                }
        }
        ComponentName::Entity(entity) if component.class == FACE_CLASS => {
            match named_faces(entity.as_ref(), faces) {
                None => any(&faces.bare),
                Some(named) if named.faces.is_empty() => {
                    any(&targets(&named.made))
                        || any(&faces.open)
                        || any(&of_another_class(entity.as_ref(), faces))
                }
                Some(named) => any(&named.faces),
            }
        }
        ComponentName::Entity(_) => {
            let bytes = payload.get(component.body..);
            let named = bytes.and_then(|bytes| bodies.named(&component.class, bytes));
            any(named.as_ref().unwrap_or(&faces.bare))
        }
    }
}

/// The plan of a document without a solid: no face takes a colour, and each stream that does not
/// read is unresolved. The colours of an assembly do not read.
pub(crate) fn unread(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    configurations: &[Configuration],
    part: bool,
) -> Result<Plan, CodecError> {
    let mut draft = Draft::default();
    if !part {
        let assembly = "the colours of the components of an assembly do not read";
        for section in visual_states::sections(scan) {
            draft.unread(section, (assembly, 0));
        }
        return Ok(draft.plan);
    }
    for stream in read(ctx, scan, configurations)? {
        draft.stray(&stream);
        if let Some(reason) = stream.unread() {
            draft.unread(stream.section, reason);
        }
    }
    Ok(draft.plan)
}

/// The plan of a part: the colours of the streams as far as they read, and for the faces without
/// one those that the search finds in the other streams.
pub(super) fn resolve(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    inputs: Inputs<'_>,
) -> Result<Plan, CodecError> {
    let streams = read(ctx, scan, &inputs.read.configurations)?;
    let found = Found::search(ctx, &streams, inputs)?;
    draw(ctx, &streams, inputs, found)
}

fn draw(
    ctx: &DecodeContext<'_>,
    streams: &[VisualStream<'_>],
    inputs: Inputs<'_>,
    found: Found,
) -> Result<Plan, CodecError> {
    let mut draft = Draft::default();
    let mut assumptions = Vec::new();
    if found.unopened.unresolved == 0 {
        for stream in streams {
            if let (Reading::Unopened, Some(reason)) = (stream.reading, stream.unread()) {
                draft.unread(stream.section, reason);
            }
        }
    }
    let features = inputs.histories.iter();
    let features = features.flat_map(|history| &history.features);
    let known: BTreeSet<_> = features
        .filter_map(crate::records::Feature::source_value)
        .collect();
    let mut feature_cache = BTreeMap::<(u32, Option<u32>), FeatureScope>::new();
    let lanes = lane_objects(&inputs);
    // A feature that `made` no face is read once for all its timestamps. A part without a history
    // that reads can have any feature.
    let mut feature_of = |source, timestamp, made: bool| {
        if !made && !known.is_empty() && !known.contains(&source) {
            return FeatureScope::Absent;
        }
        let faces = || {
            let faces = if made {
                feature_faces(&inputs, &lanes, source, timestamp)
            } else {
                faces_of_others(&inputs, &lanes, source)
            };
            faces.map_or(FeatureScope::Unread, |faces| {
                FeatureScope::Read(faces.into())
            })
        };
        let cached = feature_cache.entry((source, made.then_some(timestamp)));
        cached.or_insert_with(faces).clone()
    };
    for stream in streams {
        // The search gives the colours and the losses of a stream that does not open.
        if stream.reading == Reading::Unopened {
            continue;
        }
        let VisualStream {
            section,
            components,
            assumed,
            ..
        } = stream;
        let (section, bytes) = (*section, section.payload());
        draft.stray(stream);
        let bodies = active_configuration(&inputs.read.configurations)
            .and_then(|configuration| configuration.bodies.as_deref());
        let no_bodies = ("the active configuration states no bodies", 0);
        if let Some(reason) = stream.unread().or(bodies.is_none().then_some(no_bodies)) {
            draft.unread(section, reason);
        }
        let Some(bodies) = bodies else {
            continue;
        };
        let bodies = bodies.iter().cloned().collect::<BTreeSet<_>>();
        let scope = faces_of_bodies(inputs.geometry, &bodies);
        let faces = ScopeFaces::new(&inputs, &scope);
        let bodies = ScopeBodies::new(&inputs, &bodies);
        // A withheld colour stays withheld at its layer, so each set of faces is withheld once.
        let mut scope_withheld = BTreeSet::new();
        let (mut open_withheld, mut every_withheld) = (false, false);
        let (mut nameless, mut open_of_features) = (false, false);
        for component in components {
            let Some(colour) = &component.colour else {
                continue;
            };
            let definition = component_definition(ctx, section, component, colour)?;
            let place = (section, component, assumed.is_some());
            let mut assume_taken = |assumed| {
                assumptions.push(Assumption {
                    component: (section.ordinal(), component.at),
                    assumed,
                });
            };
            if component.stated == Stated::Others && assumed.is_none() {
                let identity = component_identity(component, &faces);
                assume_taken(Assumed::State(assumed_component(component, &identity)));
            }
            let owner = |identity: String, reason: &str| super::UnresolvedAppearanceBinding {
                owner_class: component.class.clone(),
                identity,
                appearance_index: 0,
                reason: reason.to_owned(),
                source_offset: colour.at,
                packed_hex: Some(definition.packed_hex.clone()),
            };
            let (layer, named) = match &component.names {
                ComponentName::Part => (Layer::Part, Some(Cow::Borrowed(&scope))),
                ComponentName::Entity(entity) if component.class == FACE_CLASS => {
                    let mut assume = |identity, reason| {
                        draft.plan.assumed.push(super::AssumedFaceTarget {
                            owner_class: component.class.clone(),
                            identity,
                            reason,
                            source_offset: colour.at,
                            packed_hex: definition.packed_hex.clone(),
                        });
                    };
                    let thread = |face: &FaceId, identity: String| {
                        let target = super::AssumedFaceTarget {
                            owner_class: component.class.clone(),
                            identity,
                            reason: "the component has the appearance of a cosmetic thread, and \
                                     the face keeps another colour",
                            source_offset: colour.at,
                            packed_hex: definition.packed_hex.clone(),
                        };
                        (face.clone(), definition.color.to_rgba8(), target)
                    };
                    match appearance_face(entity.as_ref(), &faces, definition.color) {
                        // The colour of a thread is the last one that a face takes.
                        FaceScope::Assumed(face, identity) if colour.of_thread => {
                            draft.threads.push(thread(&face, identity));
                            draft.choose([&face], Layer::Thread, place, Some(&definition));
                        }
                        FaceScope::Differs(face, identity) if colour.of_thread => {
                            draft.threads.push(thread(&face, identity));
                        }
                        FaceScope::Differs(face, identity) => {
                            bump_unresolved(&mut draft.plan, 1);
                            draft.plan.unresolved_details.push(owner(
                                identity,
                                "the appearance colour differs from the colour stored on the \
                                 face it names",
                            ));
                            draft.choose([&face], Layer::Face, place, None);
                        }
                        FaceScope::Assumed(face, identity) => {
                            assume(identity, super::NO_STORED_COLOUR);
                            draft.choose([&face], Layer::Face, place, Some(&definition));
                        }
                        FaceScope::Confirmed(confirmed) => {
                            draft.choose(&confirmed, Layer::Face, place, Some(&definition));
                        }
                        FaceScope::Settled => {}
                        FaceScope::Unlisted(confirmed, identity) => {
                            assume(identity, "a face without an identity stores the colour");
                            draft.choose(&confirmed, Layer::Face, place, Some(&definition));
                        }
                        FaceScope::Nameless(identity) => {
                            // One loss stands for each such component of the stream.
                            if !std::mem::replace(&mut nameless, true) {
                                bump_unresolved(&mut draft.plan, 1);
                                draft.plan.unresolved_details.push(owner(
                                    identity,
                                    "faces without an identity store other colours than \
                                     components that no face identity matches",
                                ));
                            }
                        }
                        FaceScope::Unresolved(identity, reason, possible) => {
                            bump_unresolved(&mut draft.plan, 1);
                            draft.plan.unresolved_details.push(owner(identity, reason));
                            if colour.of_thread {
                                continue;
                            }
                            let (named, open) = match possible {
                                Possible::Named(named) => (named, false),
                                Possible::Open(named) => (named, true),
                                Possible::Every => {
                                    if !std::mem::replace(&mut every_withheld, true) {
                                        let listed = faces.by_producer.values().flatten();
                                        let listed = listed.map(|identity| &identity.target);
                                        draft.choose(listed, Layer::Face, place, None);
                                    }
                                    (BTreeSet::new(), true)
                                }
                            };
                            draft.choose(&named, Layer::Face, place, None);
                            if open && !std::mem::replace(&mut open_withheld, true) {
                                draft.choose(&faces.open, Layer::Face, place, None);
                            }
                        }
                    }
                    continue;
                }
                ComponentName::Entity(_) => {
                    let bytes = bytes.get(component.body..);
                    let named = bytes.and_then(|bytes| bodies.named(&component.class, bytes));
                    let settled = faces.bare.is_empty().then_some(Cow::Borrowed(&scope));
                    (Layer::Body, named.map(Cow::Owned).or(settled))
                }
                &ComponentName::Feature { source, timestamp } => {
                    let made = faces.made_by(source, timestamp);
                    let feature = feature_of(source, timestamp, !made.is_empty());
                    let mut settle = || {
                        if let Ok(source) = FeatureSourceId::try_from(source) {
                            draft.plan.settled_sources.insert(source);
                        }
                    };
                    let uncertain: BTreeSet<&FaceId> = match &feature {
                        FeatureScope::Read(feature) => {
                            faces.bare.intersection(&feature.uncertain).collect()
                        }
                        FeatureScope::Absent | FeatureScope::Unread => BTreeSet::new(),
                    };
                    let identity = || format!("{source}:{timestamp}");
                    let others = "feature faces contain uncertain members outside the resolved set";
                    if made.is_empty() {
                        let reason = match feature {
                            FeatureScope::Absent => None,
                            _ if !faces.open.is_empty() => {
                                Some("a face without an identity can be one of the feature")
                            }
                            FeatureScope::Unread => (!faces.bare.is_empty()).then_some(
                                "the feature made no current face, and no single object states \
                                 the faces that it changes",
                            ),
                            FeatureScope::Read(_) => (!uncertain.is_empty()).then_some(others),
                        };
                        let Some(reason) = reason else {
                            settle();
                            continue;
                        };
                        bump_unresolved(&mut draft.plan, 1);
                        draft
                            .plan
                            .unresolved_details
                            .push(owner(identity(), reason));
                        draft.choose(uncertain, Layer::Feature, place, None);
                        if !std::mem::replace(&mut open_of_features, true) {
                            draft.choose(&faces.open, Layer::Feature, place, None);
                        }
                        continue;
                    }
                    if let FeatureScope::Read(feature) = &feature {
                        if !uncertain.is_empty() {
                            bump_unresolved(&mut draft.plan, 1);
                            draft
                                .plan
                                .unresolved_details
                                .push(owner(identity(), others));
                            draft.choose(uncertain, Layer::Feature, place, None);
                        }
                        if let Ok(source) = FeatureSourceId::try_from(source) {
                            draft.plan.feature_sources.insert(source);
                        }
                        let own: BTreeSet<_> = feature.resolved.intersection(&scope).collect();
                        let bare = own
                            .iter()
                            .filter(|face| faces.bare.contains(**face))
                            .count();
                        if (1..own.len()).contains(&bare) {
                            assume_taken(Assumed::Target(super::AssumedFaceTarget {
                                owner_class: component.class.clone(),
                                identity: identity(),
                                reason: "a face of the feature stores no colour, and another does",
                                source_offset: colour.at,
                                packed_hex: definition.packed_hex.clone(),
                            }));
                        }
                        let resolved = feature.resolved.intersection(&scope);
                        draft.choose(resolved, Layer::Feature, place, Some(&definition));
                        continue;
                    }
                    // No single feature object states which faces the feature changes. A face that
                    // stores a colour keeps it.
                    let stored = made
                        .iter()
                        .all(|identity| faces.stored.contains_key(&identity.target));
                    let settled = stored && faces.open.is_empty();
                    if settled {
                        settle();
                    }
                    let settled = settled.then(|| Cow::Owned(targets(made)));
                    (Layer::Feature, settled)
                }
            };
            if let Some(named) = named {
                draft.choose(named.intersection(&scope), layer, place, Some(&definition));
            } else {
                bump_unresolved(&mut draft.plan, 1);
                draft.plan.unresolved_details.push(owner(
                    component_identity(component, &faces),
                    "appearance target does not resolve to in-scope faces",
                ));
                if scope_withheld.insert(layer) {
                    draft.choose(&scope, layer, place, None);
                }
            }
        }
        // A colour that is not known is missing where a face has none of its own and none of a
        // component with a higher layer.
        for component in components {
            let Stated::Unclear(reason) = component.stated else {
                continue;
            };
            let layer = match &component.names {
                ComponentName::Part => Layer::Part,
                ComponentName::Feature { .. } => Layer::Feature,
                ComponentName::Entity(_) if component.class == FACE_CLASS => Layer::Face,
                ComponentName::Entity(_) => Layer::Body,
            };
            let lacks = |face: &FaceId| {
                let choice = draft.picks.get(face).map(|pick| &pick.choice);
                faces.bare.contains(face) && choice.is_none_or(|choice| choice.layer <= layer)
            };
            let feature = || match component.names {
                ComponentName::Feature { source, timestamp } => {
                    let made = !faces.made_by(source, timestamp).is_empty();
                    feature_of(source, timestamp, made)
                }
                _ => FeatureScope::Absent,
            };
            let scope = (&faces, &bodies);
            if names_a_face(component, bytes, scope, feature, lacks) {
                bump_unresolved(&mut draft.plan, 1);
                draft
                    .plan
                    .unresolved_details
                    .push(super::UnresolvedAppearanceBinding {
                        owner_class: component.class.clone(),
                        identity: component_identity(component, &faces),
                        appearance_index: 0,
                        reason: reason.to_owned(),
                        source_offset: component.at,
                        packed_hex: None,
                    });
            }
        }
    }
    Ok(draft.finish(streams, assumptions, inputs.geometry, found))
}

#[cfg(test)]
mod tests;
