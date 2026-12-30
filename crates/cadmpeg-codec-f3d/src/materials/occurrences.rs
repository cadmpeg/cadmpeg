// SPDX-License-Identifier: Apache-2.0
//! Appearances that a design sets on component occurrences.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::{index_from_u32, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::design::configuration::AppearancePrecedence;
use cadmpeg_ir::design::selection::OccurrencePath;
use cadmpeg_ir::ids::{AppearanceId, BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use super::appearance_index::{AppearanceIndex, Selection};
use crate::design::decode::components::is_root_instance;
use crate::loss::named_records::NamedRecords;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::bytes::{lp_utf16_bounded, take_reference, Reference};
use cadmpeg_f3d_native::records::body_ownership::COMPONENT_GUID;
use cadmpeg_f3d_native::records::feature::assembly_features::OCCURRENCE_PLACEMENT_TYPE_GUID;
use cadmpeg_f3d_native::records::presentation::{
    lp_visual_token, APPEARANCE_LIBRARY_ID, PHYSICAL_MATERIAL_LIBRARY_ID,
};
use cadmpeg_f3d_native::records::references::DesignVisualToken;

pub(super) const TYPE_GUID: &str = "10506394-5BEB-4090-9B33-CF4AC5EBF26D";
const TYPE_VERSION: u32 = 2;
const RGBA_F32_BYTES: usize = 4 * size_of::<f32>();
// resource-cap: MAX_BOUND_INSTANCES = 4
pub(crate) const MAX_BOUND_INSTANCES: usize = 1 << 20;
const OCCURRENCE_TYPE_VERSION: u32 = 2;
const RECORD_INDEX_END: usize = 11;
const HEADER_LEN: usize = 19;

#[derive(Debug, Clone, PartialEq, Eq)]
enum NamedOccurrences {
    Path(Vec<u32>),
    Members(Vec<u32>),
    Root,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct OccurrenceAppearance {
    stream: String,
    entity: u64,
    occurrences: NamedOccurrences,
    path_assumed: bool,
    version_assumed: bool,
    visual: Option<DesignVisualToken>,
}

impl OccurrenceAppearance {
    fn name(&self) -> String {
        record_name(&self.stream, self.entity)
    }
}

fn record_name(stream: &str, entity: u64) -> String {
    format!("{stream} record {entity}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum OwnAppearance {
    /// No decoded appearance has the visual token, and the pair of a snapshot
    /// body map names the body.
    Undecoded,
    Unclear,
    Assumed,
    Set,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Unstated {
    pub(crate) native: NamedRecords,
    pub(crate) bodies: NamedRecords,
    pub(crate) unclear: NamedRecords,
    pub(crate) undecoded: NamedRecords,
    pub(crate) paths: NamedRecords,
    pub(crate) versions: NamedRecords,
    pub(crate) root_bodies: NamedRecords,
    pub(crate) root_hidden: NamedRecords,
    pub(crate) materials: NamedRecords,
    pub(crate) tokens: NamedRecords,
    pub(crate) several: NamedRecords,
}

impl Unstated {
    pub(crate) fn losses(&self) -> Vec<LossNote> {
        let mut losses = Vec::new();
        if !self.bodies.is_empty() {
            losses.push(F3dLossCode::OccurrenceAppearanceAssumed.note_records(
                &self.bodies,
                "body or bodies inside an occurrence with an appearance keep their own; that their records state an appearance set on the body is assumed (DR-4246).",
            ));
        }
        if !self.unclear.is_empty() {
            losses.push(F3dLossCode::OccurrenceAppearanceAssumed.note_records(
                &self.unclear,
                "body or bodies take the appearance of an occurrence in place of one of the physical-material library; that this is the appearance of their material, and none is set on them, is assumed (DR-4246).",
            ));
        }
        if !self.undecoded.is_empty() {
            losses.push(F3dLossCode::OccurrenceAppearanceAssumed.note_records(
                &self.undecoded,
                "body or bodies of a snapshot body map take the appearance of an occurrence in place of their own, which no decoded appearance gives; that the occurrence appearance holds is assumed (DR-4351).",
            ));
        }
        if !self.paths.is_empty() {
            losses.push(F3dLossCode::OccurrenceAppearanceAssumed.note_records(
                &self.paths,
                "appearance(s) are bound to the occurrence path of a record that also lists other occurrences; that the path alone counts is assumed (DR-4246).",
            ));
        }
        if !self.versions.is_empty() {
            losses.push(F3dLossCode::OccurrenceAppearanceAssumed.note_records(
                &self.versions,
                &format!("appearance(s) are bound from a record of a type version other than {TYPE_VERSION}; that it has the members of that version is assumed (DR-4246)."),
            ));
        }
        if !self.root_bodies.is_empty() {
            losses.push(F3dLossCode::OccurrenceAppearanceAssumed.note_records(
                &self.root_bodies,
                "body or bodies directly in the root component take the appearance set on that component; that it applies to them as it does to the bodies of its occurrences is assumed (DR-4246).",
            ));
        }
        if !self.root_hidden.is_empty() {
            losses.push(F3dLossCode::OccurrenceAppearanceAssumed.note_records(
                &self.root_hidden,
                "body or bodies show an appearance set on an occurrence or on the body in place of the one set on the root component; that the nearer one holds is assumed (DR-4246).",
            ));
        }
        if !self.materials.is_empty() {
            losses.push(F3dLossCode::OccurrenceAppearanceAssumed.note_records(
                &self.materials,
                "record(s) of a component or an occurrence name the appearance of a material; that they set no appearance is assumed (DR-4246).",
            ));
        }
        if !self.tokens.is_empty() {
            losses.push(F3dLossCode::VisualTokenAssumed.note_records(
                &self.tokens,
                "appearance(s) set on a component or an occurrence have a visual token that several decoded appearances have, and are the one with the letter case of the token, or the first of several that show the same; that the design means it is assumed (DR-4246A).",
            ));
        }
        if !self.several.is_empty() {
            losses.push(F3dLossCode::OccurrenceAppearanceNative.note_records(
                &self.several,
                "appearance(s) set on a component or an occurrence are not stated, because several decoded appearances that differ have the visual token (DR-4246A); the records remain in the source image.",
            ));
        }
        if !self.native.is_empty() {
            losses.push(F3dLossCode::OccurrenceAppearanceNative.note_records(
                &self.native,
                "appearance(s) set on a component or an occurrence are not stated, in whole or for some of the bodies inside; the records remain in the source image.",
            ));
        }
        losses
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct OccurrenceAppearances {
    set: Vec<OccurrenceAppearance>,
    unread: Vec<String>,
    materials: Vec<String>,
    own: BTreeMap<BodyId, OwnAppearance>,
}

impl OccurrenceAppearances {
    pub(super) fn extend(&mut self, other: Self) {
        self.set.extend(other.set);
        self.unread.extend(other.unread);
        self.materials.extend(other.materials);
        for (body, origin) in other.own {
            self.insert_own(body, origin);
        }
    }

    pub(super) fn insert_own(&mut self, body: BodyId, origin: OwnAppearance) {
        let held = self.own.entry(body).or_insert(origin);
        *held = origin.max(*held);
    }

    #[cfg(test)]
    pub(super) fn yields(&self, body: &BodyId) -> bool {
        self.own.get(body) == Some(&OwnAppearance::Undecoded)
    }

    /// Let the own appearance of each body that `undecoded` admits yield to that
    /// of an occurrence.
    pub(super) fn yield_undecoded(&mut self, undecoded: impl Fn(&BodyId) -> bool) {
        for (body, origin) in &mut self.own {
            if undecoded(body) {
                *origin = OwnAppearance::Undecoded;
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Statement {
    Set {
        occurrences: NamedOccurrences,
        path_assumed: bool,
        visual: Option<DesignVisualToken>,
    },
    Material,
}

pub(super) fn read_stream(
    stream_name: &str,
    bytes: &[u8],
    metadata: &crate::metastream::MetaStream,
) -> Result<OccurrenceAppearances, CodecError> {
    let mut out = OccurrenceAppearances::default();
    let versions = metadata.typed_versions(TYPE_GUID);
    if versions.is_empty() {
        return Ok(out);
    }
    let records_of = |guid: &str, version: Option<u32>| {
        metadata
            .types
            .iter()
            .filter(|row| row.is_type(guid))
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
    let named = StreamRecords {
        occurrences,
        root_instances,
        components: records_of(COMPONENT_GUID, None),
    };
    let stream = cadmpeg_f3d_native::ids::native_scope(stream_name);
    for frame in frames {
        let Some(version) = versions.get(&frame.entity_id) else {
            continue;
        };
        let Some(version) = version else {
            out.unread.push(record_name(&stream, frame.entity_id));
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
            Some(Statement::Material) => out.materials.push(record_name(&stream, frame.entity_id)),
            None => out.unread.push(record_name(&stream, frame.entity_id)),
        }
    }
    Ok(out)
}

fn u32_at(record: &[u8], at: &mut usize) -> Option<u32> {
    let value = View::u32_le_at(record, *at)?;
    *at = at.checked_add(4)?;
    Some(value)
}

fn local_target(record: &[u8], at: &mut usize) -> Option<u64> {
    match take_reference(record, at)? {
        Reference::Local { target, .. } => Some(target),
        _ => None,
    }
}

fn text(record: &[u8], at: &mut usize, least: usize) -> Option<String> {
    let (value, end) = lp_utf16_bounded(record, *at, least..=256)?;
    *at = end;
    Some(value)
}

struct StreamRecords {
    occurrences: HashSet<u64>,
    root_instances: HashSet<u64>,
    components: HashSet<u64>,
}

fn read_record(record: &[u8], named: &StreamRecords) -> Option<Statement> {
    let mut at = HEADER_LEN;
    if record.get(RECORD_INDEX_END..at)? != [0; HEADER_LEN - RECORD_INDEX_END]
        || record.get(at) != Some(&1)
    {
        return None;
    }
    at = at.checked_add(1)?;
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
    let zeros_end = at.checked_add(2)?;
    if record.get(at..zeros_end)? != [0; 2] {
        return None;
    }
    at = zeros_end.checked_add(RGBA_F32_BYTES)?;
    local_target(record, &mut at)?;
    at = at.checked_add(1)?;
    let (visual, end) = lp_visual_token(record, at)?;
    at = end;
    let visual = DesignVisualToken::try_from(visual).ok()?;
    let visual = match text(record, &mut at, 1)?.as_str() {
        APPEARANCE_LIBRARY_ID => Some(visual),
        PHYSICAL_MATERIAL_LIBRARY_ID => return Some(Statement::Material),
        _ => None,
    };
    text(record, &mut at, 0)?;
    text(record, &mut at, 0)?;
    for expected in [0.0_f32, 1.0] {
        let next = at.checked_add(4)?;
        if record.get(at..next)? != expected.to_le_bytes() {
            return None;
        }
        at = next;
    }

    let mut path = Vec::new();
    for _ in 0..u32_at(record, &mut at)? {
        path.push(u32::try_from(local_target(record, &mut at)?).ok()?);
    }
    let path_assumed = !path.is_empty() && ascending(&path) != ascending(&members);
    let occurrences = match (path.is_empty(), record.get(at)?) {
        (false, 1 | 2) => NamedOccurrences::Path(path),
        (true, 3) => {
            at = at.checked_add(1)?;
            let count = index_from_u32(u32_at(record, &mut at)?);
            if count == 0 || count != members.len() {
                return None;
            }
            NamedOccurrences::Members(members)
        }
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

#[derive(Default)]
struct Named<'a> {
    paths: HashMap<(&'a str, Vec<u32>), usize>,
    members: HashMap<(&'a str, Vec<u32>), usize>,
}

impl<'a> Named<'a> {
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

    fn roots(&self) -> Vec<usize> {
        let paths = self.paths.iter();
        paths
            .filter_map(|((_, path), record)| path.is_empty().then_some(*record))
            .collect()
    }

    fn root_stream(&self, carriers: &HashMap<&str, (&'a str, u32)>) -> Option<&'a str> {
        let mut roots = self.paths.keys().filter(|(_, path)| path.is_empty());
        let (stream, _) = roots.next()?;
        (roots.next().is_none() && carriers.values().all(|(of, _)| of == stream)).then_some(*stream)
    }
}

struct Placed<'a> {
    path: Vec<&'a Occurrence>,
    bodies: &'a [BodyId],
    external: bool,
}

fn ascending(members: &[u32]) -> Vec<u32> {
    let mut members = members.to_vec();
    members.sort_unstable();
    members
}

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

pub(crate) fn bind(
    ir: &mut CadIr,
    parents: &BTreeMap<OccurrenceId, OccurrenceId>,
    carriers: &HashMap<&str, (&str, u32)>,
    appearances: &OccurrenceAppearances,
    placeholders: &BTreeSet<AppearanceId>,
    limit: usize,
) -> Unstated {
    if appearances.set.is_empty() {
        return Unstated {
            native: appearances.unread.iter().map(String::as_str).collect(),
            materials: appearances.materials.iter().map(String::as_str).collect(),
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
    let decoded_bodies = ir
        .model
        .appearance_bindings
        .iter()
        .filter(|binding| !placeholders.contains(&binding.appearance))
        .filter_map(|binding| match &binding.target.entity {
            AppearanceTarget::Body(body) => Some(body),
            _ => None,
        })
        .collect::<HashSet<_>>();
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
            let count = instances.entry(body).or_default();
            if let Some(next) = count.checked_add(1) {
                *count = next;
            }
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
        let records = keys
            .iter()
            .take_while(|(of, _)| *of == stream)
            .map(|(_, record)| *record)
            .collect::<Vec<_>>();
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
            if !bodies.is_empty() {
                partial.insert(nearest);
            }
            continue;
        }
        let Some(appearance) = &assets[nearest] else {
            continue;
        };
        let has_look = !placeholders.contains(appearance);
        for body in *bodies {
            match appearances.own.get(body) {
                Some(OwnAppearance::Set) => continue,
                Some(OwnAppearance::Assumed) => {
                    assumed.insert(body);
                    continue;
                }
                Some(OwnAppearance::Unclear | OwnAppearance::Undecoded) | None => {}
            }
            if !has_look && decoded_bodies.contains(body) {
                continue;
            }
            if bound == limit {
                partial.insert(nearest);
                continue;
            }
            if let Some(next) = bound.checked_add(1) {
                bound = next;
            }
            match appearances.own.get(body).filter(|_| has_look) {
                Some(OwnAppearance::Undecoded) => {
                    undecoded.insert(body);
                }
                Some(_) => {
                    unclear.insert(body);
                }
                None => {}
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
    let mut native = appearances
        .unread
        .iter()
        .map(String::as_str)
        .collect::<NamedRecords>();
    for record in (0..appearances.set.len())
        .filter(|record| !repeats.contains(record) && !several.contains(record))
        .filter(|record| {
            assets[*record]
                .as_ref()
                .is_none_or(|appearance| placeholders.contains(appearance))
                || !populated.contains(record)
                || partial.contains(record)
        })
    {
        native.push(&appearances.set[record].name());
    }

    let body_ids = |bodies: BTreeSet<&BodyId>| {
        bodies
            .into_iter()
            .map(BodyId::as_str)
            .collect::<NamedRecords>()
    };
    let [kept, unclear, undecoded, root_bodies, root_hidden] =
        [assumed, unclear, undecoded, root_bodies, root_hidden].map(body_ids);
    let record_names = |records: &BTreeSet<usize>| {
        let mut names = NamedRecords::default();
        for record in records {
            names.push(&appearances.set[*record].name());
        }
        names
    };

    let base_colors = ir
        .model
        .appearances
        .iter()
        .map(|appearance| (appearance.id.clone(), appearance.base_color))
        .collect::<HashMap<_, _>>();
    let colored = ir
        .geometry
        .bodies
        .iter()
        .filter(|body| body.color.is_some())
        .map(|body| body.id.clone())
        .collect::<HashSet<_>>();
    let mut hidden = BTreeSet::new();
    let mut stated_records = BTreeSet::new();
    let mut whole_bodies = HashSet::new();
    let mut bindings = Vec::new();
    for (body, shown) in by_body {
        let [(_, _, first), rest @ ..] = shown.as_slice() else {
            continue;
        };
        let uniform = instances.get(body) == Some(&shown.len())
            && rest.iter().all(|(_, _, appearance)| appearance == first);
        if uniform {
            whole_bodies.insert(body.clone());
        }
        if uniform {
            stated_records.extend(shown.iter().map(|(_, record, _)| *record));
        }
        let stated = if uniform { 1 } else { shown.len() };
        for (path, record, appearance) in shown.into_iter().take(stated) {
            let set = &appearances.set[record];
            let path = if uniform { Vec::new() } else { path };
            // On an instance, the binding would hide the colour of the body.
            if !path.is_empty() && placeholders.contains(&appearance) && colored.contains(body) {
                hidden.insert(record);
                continue;
            }
            stated_records.insert(record);
            let id = cadmpeg_f3d_native::ids::occurrence_appearance_binding_id(
                &set.stream,
                set.entity,
                body,
                &path,
            );
            bindings.push(AppearanceBinding {
                precedence: (!path.is_empty()).then_some(AppearancePrecedence::Nearest),
                ..AppearanceBinding::new(
                    id,
                    InstanceTarget {
                        entity: AppearanceTarget::Body(body.clone()),
                        path: (!path.is_empty()).then(|| occurrence_path(&path)),
                        state: None,
                    },
                    appearance,
                )
            });
        }
    }

    for records in [&mut paths, &mut versions] {
        records.retain(|record| !hidden.contains(record) || stated_records.contains(record));
    }

    let mut replaced = HashMap::<BodyId, AppearanceBinding>::new();
    ir.model.appearance_bindings.retain(|binding| {
        let AppearanceTarget::Body(body) = &binding.target.entity else {
            return true;
        };
        if binding.target.path.is_some() || !whole_bodies.contains(body) {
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
        let material = replaced
            .get(&body.id)
            .and_then(|binding| base_colors.get(&binding.appearance).copied().flatten());
        if material.is_some() && body.color == material {
            body.color = None;
        }
    }
    ir.model.appearance_bindings.extend(bindings);
    Unstated {
        native,
        bodies: kept,
        unclear,
        undecoded,
        paths: record_names(&paths),
        versions: record_names(&versions),
        root_bodies,
        root_hidden,
        materials: appearances.materials.iter().map(String::as_str).collect(),
        tokens: record_names(&tokens),
        several: record_names(&several),
    }
}

fn occurrence_path(path: &[&OccurrenceId]) -> OccurrencePath {
    path.iter()
        .map(|occurrence| (*occurrence).clone())
        .collect()
}

#[cfg(test)]
mod tests;
