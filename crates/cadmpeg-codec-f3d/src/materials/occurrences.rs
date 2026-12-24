// SPDX-License-Identifier: Apache-2.0
//! Appearances that a design sets on component occurrences.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::{index_from_u32, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{AppearanceBinding, AppearancePrecedence, AppearanceTarget};
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::ids::{AppearanceId, BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use super::appearance_index::{AppearanceIndex, Selection};
use crate::bytes::{lp_utf16_bounded, take_reference, Reference};
use crate::design::decode::components::is_root_instance;
use crate::loss::F3dLossCode;
use crate::records::body_ownership::COMPONENT_GUID;
use crate::records::feature::assembly_features::OCCURRENCE_PLACEMENT_TYPE_GUID;
use crate::records::presentation::{
    lp_visual_token, APPEARANCE_LIBRARY_ID, PHYSICAL_MATERIAL_LIBRARY_ID,
};
use crate::records::references::DesignVisualToken;

/// The type of a record that sets an appearance on a component or occurrence.
pub(super) const TYPE_GUID: &str = "10506394-5BEB-4090-9B33-CF4AC5EBF26D";
/// The type version whose record grammar is settled.
const TYPE_VERSION: u32 = 2;
/// The largest number of body instances that take an occurrence appearance.
// resource-cap: MAX_BOUND_INSTANCES = 4
pub(crate) const MAX_BOUND_INSTANCES: usize = 1 << 20;
/// The type version of an occurrence record that a record names.
const OCCURRENCE_TYPE_VERSION: u32 = 2;
/// Bytes of the indexed header.
const RECORD_INDEX_END: usize = 11;
/// Bytes of the indexed header and the eight zero bytes after it.
const HEADER_LEN: usize = 19;

/// The occurrences that one record names, by their record index.
#[derive(Debug, Clone, PartialEq, Eq)]
enum NamedOccurrences {
    /// The path, outermost first.
    Path(Vec<u32>),
    /// The members of the path, in no path order.
    Members(Vec<u32>),
    /// None: the record sets its appearance on the root component.
    Root,
}

/// An appearance set on the last occurrence of a path.
#[derive(Debug, Clone, PartialEq, Eq)]
struct OccurrenceAppearance {
    /// The native scope of the Design stream.
    stream: String,
    entity: u64,
    occurrences: NamedOccurrences,
    /// The members of the record are other occurrences than those of its
    /// path. That the path alone counts is assumed.
    path_assumed: bool,
    /// The record has another type version than [`TYPE_VERSION`].
    version_assumed: bool,
    /// `None` for an appearance of a library that the decoder does not read.
    visual: Option<DesignVisualToken>,
}

/// Whether a body has an appearance of its own. The greater one of two holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum OwnAppearance {
    /// No decoded appearance has the visual token, and the pair of a snapshot
    /// body map names the body. That the appearance of an occurrence holds is
    /// assumed.
    Undecoded,
    /// The physical-material library id follows the visual token of the body.
    /// That the appearance is that of the material is assumed.
    Unclear,
    /// Another library id follows it, or the record names another body. That
    /// the appearance is set on the body is assumed.
    Assumed,
    /// The appearance library id follows the visual token of the body.
    Set,
}

/// The appearances that [`bind`] did not state, and those that it stated
/// under an assumed reading.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Unstated {
    /// Records whose appearance some instance does not take for a cause other
    /// than a nearer appearance.
    pub(crate) native: usize,
    /// Bodies inside an occurrence with an appearance that keep their own
    /// [`OwnAppearance::Assumed`] one.
    pub(crate) bodies: usize,
    /// Bodies inside an occurrence with an appearance that take it, although
    /// their own one is [`OwnAppearance::Unclear`].
    pub(crate) unclear: usize,
    /// Bodies that take the appearance of an occurrence although their own one
    /// is [`OwnAppearance::Undecoded`].
    pub(crate) undecoded: usize,
    /// Bound records whose members are other occurrences than their path.
    pub(crate) paths: usize,
    /// Bound records of a type version without a settled grammar.
    pub(crate) versions: usize,
    /// Bodies directly in the root component that take the appearance set on
    /// it.
    pub(crate) root_bodies: usize,
    /// Bodies that show the appearance of an occurrence, or keep their own,
    /// in place of the one set on the root component.
    pub(crate) root_hidden: usize,
    /// Records that name the physical-material library.
    pub(crate) materials: usize,
    /// Bound records whose visual token several appearances have.
    pub(crate) tokens: usize,
    /// Records whose visual token several appearances that differ have.
    pub(crate) several: usize,
}

impl Unstated {
    pub(crate) fn losses(&self) -> Vec<LossNote> {
        let mut losses = Vec::new();
        if self.bodies != 0 {
            losses.push(F3dLossCode::OccurrenceAppearanceAssumed.note(format!(
                "{} body or bodies inside an occurrence with an appearance keep their own; that their records state an appearance set on the body is assumed (DR-4246).",
                self.bodies
            )));
        }
        if self.unclear != 0 {
            losses.push(F3dLossCode::OccurrenceAppearanceAssumed.note(format!(
                "{} body or bodies take the appearance of an occurrence in place of one of the physical-material library; that this is the appearance of their material, and none is set on them, is assumed (DR-4246).",
                self.unclear
            )));
        }
        if self.undecoded != 0 {
            losses.push(F3dLossCode::OccurrenceAppearanceAssumed.note(format!(
                "{} body or bodies of a snapshot body map take the appearance of an occurrence in place of their own, which no decoded appearance gives; that the occurrence appearance holds is assumed (DR-4351).",
                self.undecoded
            )));
        }
        if self.paths != 0 {
            losses.push(F3dLossCode::OccurrenceAppearanceAssumed.note(format!(
                "{} appearance(s) are bound to the occurrence path of a record that also lists other occurrences; that the path alone counts is assumed (DR-4246).",
                self.paths
            )));
        }
        if self.versions != 0 {
            losses.push(F3dLossCode::OccurrenceAppearanceAssumed.note(format!(
                "{} appearance(s) are bound from a record of a type version other than {TYPE_VERSION}; that it has the members of that version is assumed (DR-4246).",
                self.versions
            )));
        }
        if self.root_bodies != 0 {
            losses.push(F3dLossCode::OccurrenceAppearanceAssumed.note(format!(
                "{} body or bodies directly in the root component take the appearance set on that component; that it applies to them as it does to the bodies of its occurrences is assumed (DR-4246).",
                self.root_bodies
            )));
        }
        if self.root_hidden != 0 {
            losses.push(F3dLossCode::OccurrenceAppearanceAssumed.note(format!(
                "{} body or bodies show an appearance set on an occurrence or on the body in place of the one set on the root component; that the nearer one holds is assumed (DR-4246).",
                self.root_hidden
            )));
        }
        if self.materials != 0 {
            losses.push(F3dLossCode::OccurrenceAppearanceAssumed.note(format!(
                "{} record(s) of a component or an occurrence name the appearance of a material; that they set no appearance is assumed (DR-4246).",
                self.materials
            )));
        }
        if self.tokens != 0 {
            losses.push(F3dLossCode::VisualTokenAssumed.note(format!(
                "{} appearance(s) set on a component or an occurrence have a visual token that several decoded appearances have, and are the one with the letter case of the token, or the first of several that show the same; that the design means it is assumed (DR-4246A).",
                self.tokens
            )));
        }
        if self.several != 0 {
            losses.push(F3dLossCode::OccurrenceAppearanceNative.note(format!(
                "{} appearance(s) set on a component or an occurrence are not stated, because several decoded appearances that differ have the visual token (DR-4246A); the records remain in the source image.",
                self.several
            )));
        }
        if self.native != 0 {
            losses.push(F3dLossCode::OccurrenceAppearanceNative.note(format!(
                "{} appearance(s) set on a component or an occurrence are not stated, in whole or for some of the bodies inside; the records remain in the source image.",
                self.native
            )));
        }
        losses
    }
}

/// The occurrence appearances of a document.
#[derive(Debug, Clone, Default)]
pub(crate) struct OccurrenceAppearances {
    set: Vec<OccurrenceAppearance>,
    /// Records that set an appearance the decoder does not read.
    unread: usize,
    /// Records that name the physical-material library.
    materials: usize,
    /// Bodies that have, or can have, an appearance of their own.
    own: BTreeMap<BodyId, OwnAppearance>,
}

impl OccurrenceAppearances {
    pub(super) fn extend(&mut self, other: Self) {
        self.set.extend(other.set);
        self.unread += other.unread;
        self.materials += other.materials;
        for (body, origin) in other.own {
            self.insert_own(body, origin);
        }
    }

    /// Record whether `body` has an appearance of its own.
    pub(super) fn insert_own(&mut self, body: BodyId, origin: OwnAppearance) {
        let held = self.own.entry(body).or_insert(origin);
        *held = origin.max(*held);
    }

    /// Let the own appearance of a body that `undecoded` admits yield to that of
    /// an occurrence.
    pub(super) fn yield_undecoded(&mut self, undecoded: impl Fn(&BodyId) -> bool) {
        for (body, origin) in &mut self.own {
            if undecoded(body) {
                *origin = OwnAppearance::Undecoded;
            }
        }
    }
}

/// What one record states.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Statement {
    Set {
        occurrences: NamedOccurrences,
        path_assumed: bool,
        visual: Option<DesignVisualToken>,
    },
    /// The component or occurrence shows the appearance of the material.
    Material,
}

/// Read the occurrence-appearance records of one Design `BulkStream`.
pub(super) fn read_stream(
    stream_name: &str,
    bytes: &[u8],
    metadata: &crate::metastream::MetaStream,
) -> Result<OccurrenceAppearances, CodecError> {
    let mut out = OccurrenceAppearances::default();
    let versions = metadata
        .types
        .iter()
        .filter(|row| row.type_guid.as_str().eq_ignore_ascii_case(TYPE_GUID))
        .flat_map(|row| {
            row.entities
                .values()
                .map(|entity| (*entity, row.version))
                .collect::<Vec<_>>()
        })
        .collect::<HashMap<u64, u32>>();
    if versions.is_empty() {
        return Ok(out);
    }
    let records_of = |guid: &str, version: Option<u32>| {
        metadata
            .types
            .iter()
            .filter(|row| row.type_guid.as_str().eq_ignore_ascii_case(guid))
            .filter(|row| version.is_none_or(|version| row.version == version))
            .flat_map(|row| row.entities.values().copied())
            .collect::<HashSet<u64>>()
    };
    let mut occurrences = records_of(
        OCCURRENCE_PLACEMENT_TYPE_GUID,
        Some(OCCURRENCE_TYPE_VERSION),
    );
    let frames = crate::metastream::primary_record_frames(metadata, bytes.len())?;
    let root_instances = frames
        .iter()
        .filter(|frame| {
            occurrences.contains(&frame.entity_id)
                && is_root_instance(&bytes[frame.start..frame.end])
        })
        .map(|frame| frame.entity_id)
        .collect::<HashSet<_>>();
    occurrences.retain(|entity| !root_instances.contains(entity));
    let named = NamedRecords {
        occurrences,
        root_instances,
        components: records_of(COMPONENT_GUID, None),
    };
    let stream = crate::ids::native_scope(stream_name);
    for frame in frames {
        let Some(version) = versions.get(&frame.entity_id) else {
            continue;
        };
        match read_record(&bytes[frame.start..frame.end], &named) {
            Some(Statement::Set {
                occurrences,
                path_assumed,
                visual,
            }) => out.set.push(OccurrenceAppearance {
                stream: stream.clone(),
                entity: frame.entity_id,
                occurrences,
                path_assumed,
                version_assumed: *version != TYPE_VERSION,
                visual,
            }),
            Some(Statement::Material) => out.materials += 1,
            None => out.unread += 1,
        }
    }
    Ok(out)
}

fn u32_at(record: &[u8], at: &mut usize) -> Option<u32> {
    let value = View::u32_le_at(record, *at)?;
    *at += 4;
    Some(value)
}

fn local_target(record: &[u8], at: &mut usize) -> Option<u64> {
    match take_reference(record, at)? {
        Reference::Local { target, .. } => Some(target),
        _ => None,
    }
}

/// An LP-UTF16 string of at least `least` code units.
fn text(record: &[u8], at: &mut usize, least: usize) -> Option<String> {
    let (value, end) = lp_utf16_bounded(record, *at, least..=256)?;
    *at = end;
    Some(value)
}

/// The records of a stream that an occurrence-appearance record can name.
struct NamedRecords {
    occurrences: HashSet<u64>,
    /// The instance records of the root component.
    root_instances: HashSet<u64>,
    components: HashSet<u64>,
}

/// Read one record. `named` are the records of its stream.
fn read_record(record: &[u8], named: &NamedRecords) -> Option<Statement> {
    let mut at = HEADER_LEN;
    if record.get(RECORD_INDEX_END..at)? != [0; HEADER_LEN - RECORD_INDEX_END]
        || record.get(at) != Some(&1)
    {
        return None;
    }
    at += 1;
    let mut members = Vec::new();
    let mut components = Vec::new();
    for _ in 0..u32_at(record, &mut at)? {
        let target = local_target(record, &mut at)?;
        u32_at(record, &mut at)?;
        if named.occurrences.contains(&target) {
            members.push(u32::try_from(target).ok()?);
        } else if named.components.contains(&target) {
            components.push(target);
        } else if !named.root_instances.contains(&target) {
            return None;
        }
    }
    // Two zero bytes and an RGBA colour.
    if record.get(at..at + 2)? != [0; 2] {
        return None;
    }
    at += 2 + 4 * size_of::<f32>();
    local_target(record, &mut at)?;
    at += 1;
    let (visual, end) = lp_visual_token(record, at)?;
    at = end;
    let visual = DesignVisualToken::try_from(visual).ok()?;
    let visual = match text(record, &mut at, 1)?.as_str() {
        APPEARANCE_LIBRARY_ID => Some(visual),
        PHYSICAL_MATERIAL_LIBRARY_ID => return Some(Statement::Material),
        _ => None,
    };
    // The display name and the preset.
    text(record, &mut at, 0)?;
    text(record, &mut at, 0)?;
    for expected in [0.0_f32, 1.0] {
        if record.get(at..at + 4)? != expected.to_le_bytes() {
            return None;
        }
        at += 4;
    }

    let mut path = Vec::new();
    for _ in 0..u32_at(record, &mut at)? {
        path.push(u32::try_from(local_target(record, &mut at)?).ok()?);
    }
    let path_assumed = !path.is_empty() && ascending(&path) != ascending(&members);
    let occurrences = match (path.is_empty(), record.get(at)?) {
        (false, 1 | 2) => NamedOccurrences::Path(path),
        // Occurrence numbers stand for the references of the path.
        (true, 3) => {
            at += 1;
            let count = index_from_u32(u32_at(record, &mut at)?);
            if count == 0 || count != members.len() {
                return None;
            }
            NamedOccurrences::Members(members)
        }
        // The next reference is that to the root component.
        (true, 1) if members.is_empty() => {
            if components != [local_target(record, &mut at)?] {
                return None;
            }
            NamedOccurrences::Root
        }
        _ => return None,
    };
    Some(Statement::Set {
        occurrences,
        path_assumed,
        visual,
    })
}

/// The occurrence appearances by the path they name.
#[derive(Default)]
struct Named<'a> {
    paths: HashMap<(&'a str, Vec<u32>), usize>,
    /// The members of each path in ascending order.
    members: HashMap<(&'a str, Vec<u32>), usize>,
}

impl<'a> Named<'a> {
    /// The first record of `set` for each path, and the later records that
    /// repeat its appearance. `assets` are the appearances of `set`.
    fn new(
        set: &'a [OccurrenceAppearance],
        assets: &[Option<AppearanceId>],
    ) -> (Self, BTreeSet<usize>) {
        let mut named = Self::default();
        let mut repeats = BTreeSet::new();
        for (record, appearance) in set.iter().enumerate() {
            let (map, path) = match &appearance.occurrences {
                NamedOccurrences::Path(path) => (&mut named.paths, path.clone()),
                NamedOccurrences::Members(members) => (&mut named.members, ascending(members)),
                NamedOccurrences::Root => (&mut named.paths, Vec::new()),
            };
            let first = *map
                .entry((appearance.stream.as_str(), path))
                .or_insert(record);
            let repeats_first = set[first]
                .visual
                .as_ref()
                .zip(appearance.visual.as_ref())
                .is_some_and(|(first, visual)| first.matches(visual))
                && assets[first] == assets[record];
            if first != record && repeats_first {
                repeats.insert(record);
            }
        }
        (named, repeats)
    }

    fn at(&self, stream: &'a str, path: &[u32]) -> Option<usize> {
        self.paths
            .get(&(stream, path.to_vec()))
            .or_else(|| self.members.get(&(stream, ascending(path))))
            .copied()
    }

    /// The records that name the root component.
    fn roots(&self) -> Vec<usize> {
        let paths = self.paths.iter();
        paths
            .filter_map(|((_, path), record)| path.is_empty().then_some(*record))
            .collect()
    }

    /// The Design stream of the records that name the root component, when
    /// there is one and the occurrences are records of it.
    fn root_stream(&self, carriers: &HashMap<&str, (&'a str, u32)>) -> Option<&'a str> {
        let mut roots = self.paths.keys().filter(|(_, path)| path.is_empty());
        let (stream, _) = roots.next()?;
        (roots.next().is_none() && carriers.values().all(|(of, _)| of == stream)).then_some(*stream)
    }
}

/// The bodies of one component instance.
struct Placed<'a> {
    /// The occurrences from the root component to the instance, outermost
    /// first.
    path: Vec<&'a Occurrence>,
    bodies: &'a [BodyId],
    /// The component is one of another document.
    external: bool,
}

fn ascending(members: &[u32]) -> Vec<u32> {
    let mut members = members.to_vec();
    members.sort_unstable();
    members
}

/// The instance that `occurrence` is in the expanded tree: the occurrences
/// from the root component to it, outermost first.
fn instance<'a>(
    occurrence: &'a Occurrence,
    by_id: &HashMap<&OccurrenceId, &'a Occurrence>,
    parents: &BTreeMap<OccurrenceId, OccurrenceId>,
) -> Vec<&'a Occurrence> {
    let mut path = Vec::new();
    let mut next = Some(occurrence);
    while let Some(current) = next {
        if !crate::tree::is_root_component_occurrence(current) {
            path.push(current);
        }
        next = (path.len() <= by_id.len())
            .then(|| parents.get(&current.id))
            .flatten()
            .and_then(|parent| by_id.get(parent).copied());
    }
    path.reverse();
    path
}

/// Bind each occurrence appearance to the body instances that show it: those
/// inside the occurrence whose body has no appearance of its own, and whose
/// path holds no nearer occurrence with an appearance, read or not. Where every
/// instance of a body shows one appearance, the body takes one binding without
/// a path.
///
/// The occurrences of `ir` are the expanded instances, whose `parents` name
/// the instance each one sits in. `carriers` gives the stream and the record
/// index of each native occurrence record.
///
/// An appearance of the root component counts as set above every occurrence. It
/// reaches the instances whose occurrences are records of its stream. A design without occurrences has every body in its root component. At most
/// `limit` body instances take an appearance.
///
/// Such a binding keeps the source entity and the change channels of the
/// material binding it replaces, which identify the body.
pub(crate) fn bind(
    ir: &mut CadIr,
    parents: &BTreeMap<OccurrenceId, OccurrenceId>,
    carriers: &HashMap<&str, (&str, u32)>,
    appearances: &OccurrenceAppearances,
    limit: usize,
) -> Unstated {
    if appearances.set.is_empty() {
        return Unstated {
            native: appearances.unread,
            materials: appearances.materials,
            ..Unstated::default()
        };
    }
    let index = AppearanceIndex::new(&ir.model.appearances);
    let selected = appearances
        .set
        .iter()
        .map(|set| {
            set.visual.as_ref().map_or(Selection::Absent, |visual| {
                index.token(&ir.model.appearances, visual)
            })
        })
        .collect::<Vec<_>>();
    let assets = selected
        .iter()
        .map(|selection| selection.appearance().map(|shown| shown.id.clone()))
        .collect::<Vec<Option<AppearanceId>>>();
    let records_with = |wanted: fn(&Selection<'_>) -> bool| {
        (0..selected.len())
            .filter(|record| wanted(&selected[*record]))
            .collect::<BTreeSet<_>>()
    };
    let one_of_several = records_with(|selection| matches!(selection, Selection::Assumed(_)));
    let mut several = records_with(|selection| matches!(selection, Selection::Several));
    let (named, repeats) = Named::new(&appearances.set, &assets);
    several.retain(|record| !repeats.contains(record));
    let by_id = ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| (&occurrence.id, occurrence))
        .collect::<HashMap<_, _>>();
    let definitions = ir
        .model
        .product_definitions
        .iter()
        .map(|definition| (&definition.id, definition))
        .collect::<HashMap<&ProductDefinitionId, &ProductDefinition>>();

    let bodies = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect::<Vec<_>>();
    let mut placed = ir
        .model
        .occurrences
        .iter()
        .filter_map(|occurrence| {
            let definition = definitions.get(&occurrence.prototype)?;
            Some(Placed {
                path: instance(occurrence, &by_id, parents),
                bodies: &definition.bodies,
                external: matches!(definition.storage, Storage::External(_)),
            })
        })
        .collect::<Vec<_>>();
    if ir.model.occurrences.is_empty() {
        placed.push(Placed {
            path: Vec::new(),
            bodies: &bodies,
            external: false,
        });
    }
    let root_stream = named.root_stream(carriers);

    // The records whose occurrence holds a body, and those that some instance
    // inside does not take: a component of another document, one below an
    // occurrence without a native record, or one that no stream joins to the
    // root component.
    let mut populated = BTreeSet::new();
    let mut partial = BTreeSet::new();
    let mut assumed = BTreeSet::new();
    let mut unclear = BTreeSet::new();
    let mut undecoded = BTreeSet::new();
    let mut paths = BTreeSet::new();
    let mut versions = BTreeSet::new();
    let mut tokens = BTreeSet::new();
    let mut root_bodies = BTreeSet::new();
    let mut root_hidden = BTreeSet::new();
    let mut bound = 0_usize;
    let mut instances = HashMap::<&BodyId, usize>::new();
    let mut by_body = BTreeMap::<&BodyId, Vec<(Vec<&OccurrenceId>, usize, AppearanceId)>>::new();
    for Placed {
        path,
        bodies,
        external,
    } in &placed
    {
        for body in *bodies {
            *instances.entry(body).or_default() += 1;
        }
        let keys = path
            .iter()
            .map_while(|occurrence| {
                let native = occurrence.native_ref.as_ref()?;
                carriers.get(native.as_str()).copied()
            })
            .collect::<Vec<_>>();
        let Some(stream) = keys.first().map(|(stream, _)| *stream).or(root_stream) else {
            if !bodies.is_empty() {
                partial.extend(named.roots());
            }
            continue;
        };
        // A record names occurrences of its own stream.
        let records = keys
            .iter()
            .take_while(|(of, _)| *of == stream)
            .map(|(_, record)| *record)
            .collect::<Vec<_>>();
        // The records at or above the instance, nearest first. The empty path
        // is that of the root component.
        let above = (0..=records.len())
            .rev()
            .filter_map(|length| named.at(stream, &records[..length]))
            .collect::<Vec<_>>();
        let root = named.at(stream, &[]);
        if !bodies.is_empty() {
            populated.extend(above.iter().copied());
            if root.is_none() {
                partial.extend(named.roots());
            }
        }
        let Some(&nearest) = above.first() else {
            continue;
        };
        if root.is_some() {
            root_hidden.extend(bodies.iter().filter(|body| {
                let own = appearances.own.get(*body);
                root != Some(nearest)
                    || matches!(own, Some(OwnAppearance::Set | OwnAppearance::Assumed))
            }));
        }
        if *external {
            partial.insert(nearest);
        }
        if keys.len() != path.len() {
            // A nearer record can name the occurrence without a native record.
            if !bodies.is_empty() {
                partial.insert(nearest);
            }
            continue;
        }
        let Some(appearance) = &assets[nearest] else {
            continue;
        };
        for body in *bodies {
            match appearances.own.get(body) {
                Some(OwnAppearance::Set) => continue,
                Some(OwnAppearance::Assumed) => {
                    assumed.insert(body);
                    continue;
                }
                Some(OwnAppearance::Unclear | OwnAppearance::Undecoded) | None => {}
            }
            if bound == limit {
                partial.insert(nearest);
                continue;
            }
            bound += 1;
            match appearances.own.get(body) {
                Some(OwnAppearance::Unclear) => {
                    unclear.insert(body);
                }
                Some(OwnAppearance::Undecoded) => {
                    undecoded.insert(body);
                }
                _ => {}
            }
            if appearances.set[nearest].path_assumed {
                paths.insert(nearest);
            }
            if appearances.set[nearest].version_assumed {
                versions.insert(nearest);
            }
            if one_of_several.contains(&nearest) {
                tokens.insert(nearest);
            }
            if path.is_empty() {
                root_bodies.insert(body);
            }
            by_body.entry(body).or_default().push((
                path.iter().map(|occurrence| &occurrence.id).collect(),
                nearest,
                appearance.clone(),
            ));
        }
    }
    let unbound = (0..appearances.set.len())
        .filter(|record| !repeats.contains(record) && !several.contains(record))
        .filter(|record| {
            assets[*record].is_none() || !populated.contains(record) || partial.contains(record)
        })
        .count();

    let kept = assumed.len();
    let unclear = unclear.len();
    let undecoded = undecoded.len();
    let root_bodies = root_bodies.len();
    let root_hidden = root_hidden.len();

    let base_colors = ir
        .model
        .appearances
        .iter()
        .map(|appearance| (appearance.id.clone(), appearance.base_color))
        .collect::<HashMap<_, _>>();
    let mut whole_bodies = BTreeMap::new();
    let mut bindings = Vec::new();
    for (body, shown) in by_body {
        let [(_, _, first), rest @ ..] = shown.as_slice() else {
            continue;
        };
        let uniform = instances.get(body) == Some(&shown.len())
            && rest.iter().all(|(_, _, appearance)| appearance == first);
        if uniform {
            whole_bodies.insert(body.clone(), first.clone());
        }
        let stated = if uniform { 1 } else { shown.len() };
        for (path, record, appearance) in shown.into_iter().take(stated) {
            let set = &appearances.set[record];
            let path = if uniform { Vec::new() } else { path };
            let id =
                crate::ids::occurrence_appearance_binding_id(&set.stream, set.entity, body, &path);
            bindings.push(AppearanceBinding {
                id,
                target: InstanceTarget {
                    entity: AppearanceTarget::Body(body.clone()),
                    path: (!path.is_empty()).then(|| occurrence_path(&path)),
                    state: None,
                },
                appearance,
                precedence: (!path.is_empty()).then_some(AppearancePrecedence::Nearest),
                source_entity_id: None,
                visible: None,
                channels: BTreeMap::new(),
                native_ref: None,
            });
        }
    }

    // A body that shows one appearance in every instance states it in place
    // of the appearance of its material.
    let mut replaced = HashMap::<BodyId, AppearanceBinding>::new();
    ir.model.appearance_bindings.retain(|binding| {
        let AppearanceTarget::Body(body) = &binding.target.entity else {
            return true;
        };
        if binding.target.path.is_some() || !whole_bodies.contains_key(body) {
            return true;
        }
        replaced
            .entry(body.clone())
            .or_insert_with(|| binding.clone());
        false
    });
    for binding in &mut bindings {
        let AppearanceTarget::Body(body) = &binding.target.entity else {
            continue;
        };
        if let Some(material) = replaced.get(body) {
            binding
                .source_entity_id
                .clone_from(&material.source_entity_id);
            binding.channels.clone_from(&material.channels);
        }
    }
    for body in &mut ir.geometry.bodies {
        let Some(appearance) = whole_bodies.get(&body.id) else {
            continue;
        };
        let material = replaced
            .get(&body.id)
            .and_then(|binding| base_colors.get(&binding.appearance).copied().flatten());
        if body.color == material {
            body.color = base_colors.get(appearance).copied().flatten();
        }
    }
    ir.model.appearance_bindings.extend(bindings);
    Unstated {
        native: appearances.unread + unbound,
        bodies: kept,
        unclear,
        undecoded,
        paths: paths.len(),
        versions: versions.len(),
        root_bodies,
        root_hidden,
        materials: appearances.materials,
        tokens: tokens.len(),
        several: several.len(),
    }
}

fn occurrence_path(path: &[&OccurrenceId]) -> OccurrencePath {
    OccurrencePath(
        path.iter()
            .map(|occurrence| PathStep {
                occurrence: StepRef::Occurrence((*occurrence).clone()),
                configuration: None,
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests;
