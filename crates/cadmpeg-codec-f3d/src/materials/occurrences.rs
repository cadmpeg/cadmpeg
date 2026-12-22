// SPDX-License-Identifier: Apache-2.0
//! Appearances that a design sets on component occurrences.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::{index_from_u32, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{AppearanceBinding, AppearancePrecedence, AppearanceTarget};
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::ids::{AppearanceId, BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::CadIr;

use super::AppearanceIndex;
use crate::bytes::{lp_utf16_bounded, take_reference, Reference};
use crate::records::feature::assembly_features::OCCURRENCE_PLACEMENT_TYPE_GUID;
use crate::records::presentation::{APPEARANCE_LIBRARY_ID, PHYSICAL_MATERIAL_LIBRARY_ID};
use crate::records::references::DesignVisualToken;

/// The type of a record that sets an appearance on a component or occurrence.
pub(super) const TYPE_GUID: &str = "10506394-5BEB-4090-9B33-CF4AC5EBF26D";
/// The type version whose record grammar is settled.
const TYPE_VERSION: u32 = 2;
/// Bytes of the indexed header of the record.
const HEADER_LEN: usize = 19;

/// The occurrences that one record names, by their record index.
#[derive(Debug, Clone, PartialEq, Eq)]
enum NamedOccurrences {
    /// The path, outermost first.
    Path(Vec<u32>),
    /// The members of the path, in no path order.
    Members(Vec<u32>),
}

/// An appearance set on the last occurrence of a path.
#[derive(Debug, Clone, PartialEq, Eq)]
struct OccurrenceAppearance {
    /// The native scope of the Design stream.
    stream: String,
    entity: u64,
    occurrences: NamedOccurrences,
    visual: DesignVisualToken,
}

/// The occurrence appearances of a document.
#[derive(Debug, Clone, Default)]
pub(crate) struct OccurrenceAppearances {
    set: Vec<OccurrenceAppearance>,
    /// Records that set an appearance the decoder does not read.
    unread: usize,
    /// Bodies with an appearance of their own.
    pub(super) own: BTreeSet<BodyId>,
}

impl OccurrenceAppearances {
    pub(super) fn extend(&mut self, other: Self) {
        self.set.extend(other.set);
        self.unread += other.unread;
        self.own.extend(other.own);
    }
}

/// What one record states.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Statement {
    Set(NamedOccurrences, DesignVisualToken),
    /// The occurrence shows the appearance of the material.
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
    let placements = metadata
        .types
        .iter()
        .filter(|row| {
            row.type_guid
                .as_str()
                .eq_ignore_ascii_case(OCCURRENCE_PLACEMENT_TYPE_GUID)
        })
        .flat_map(|row| row.entities.values().copied())
        .collect::<HashSet<u64>>();
    let stream = crate::ids::native_scope(stream_name);
    for frame in crate::metastream::primary_record_frames(metadata, bytes.len())? {
        let Some(version) = versions.get(&frame.entity_id) else {
            continue;
        };
        let statement = (*version == TYPE_VERSION)
            .then(|| read_record(&bytes[frame.start..frame.end], &placements))
            .flatten();
        match statement {
            Some(Statement::Set(occurrences, visual)) => out.set.push(OccurrenceAppearance {
                stream: stream.clone(),
                entity: frame.entity_id,
                occurrences,
                visual,
            }),
            Some(Statement::Material) => {}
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

/// Read one version-2 record. `placements` are the occurrence records of the
/// stream.
fn read_record(record: &[u8], placements: &HashSet<u64>) -> Option<Statement> {
    let mut at = HEADER_LEN;
    if record.get(at) != Some(&1) {
        return None;
    }
    at += 1;
    let mut members = Vec::new();
    for _ in 0..u32_at(record, &mut at)? {
        let target = local_target(record, &mut at)?;
        u32_at(record, &mut at)?;
        if placements.contains(&target) {
            members.push(u32::try_from(target).ok()?);
        }
    }
    // Two zero bytes and an RGBA colour.
    if record.get(at..at + 2)? != [0; 2] {
        return None;
    }
    at += 2 + 4 * size_of::<f32>();
    local_target(record, &mut at)?;
    at += 1;
    let visual = DesignVisualToken::try_from(text(record, &mut at, 1)?).ok()?;
    match text(record, &mut at, 1)?.as_str() {
        APPEARANCE_LIBRARY_ID => {}
        PHYSICAL_MATERIAL_LIBRARY_ID => return Some(Statement::Material),
        _ => return None,
    }
    // The display name, the preset, f32 `0`, and f32 `1`.
    text(record, &mut at, 0)?;
    text(record, &mut at, 0)?;
    at += 2 * size_of::<f32>();

    let mut path = Vec::new();
    for _ in 0..u32_at(record, &mut at)? {
        path.push(u32::try_from(local_target(record, &mut at)?).ok()?);
    }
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
        _ => return None,
    };
    Some(Statement::Set(occurrences, visual))
}

/// The product structure of a document, by identity.
struct Structure<'a> {
    definitions: HashMap<&'a ProductDefinitionId, &'a ProductDefinition>,
    occurrences: HashMap<&'a OccurrenceId, &'a Occurrence>,
    owners: HashMap<&'a OccurrenceId, &'a ProductDefinitionId>,
    placed: HashMap<&'a ProductDefinitionId, Vec<&'a OccurrenceId>>,
}

impl<'a> Structure<'a> {
    fn new(definitions: &'a [ProductDefinition], occurrences: &'a [Occurrence]) -> Self {
        let mut placed = HashMap::<_, Vec<_>>::new();
        for occurrence in occurrences {
            placed
                .entry(&occurrence.prototype)
                .or_default()
                .push(&occurrence.id);
        }
        Self {
            definitions: definitions
                .iter()
                .map(|definition| (&definition.id, definition))
                .collect(),
            occurrences: occurrences
                .iter()
                .map(|occurrence| (&occurrence.id, occurrence))
                .collect(),
            owners: definitions
                .iter()
                .flat_map(|definition| {
                    definition
                        .occurrences
                        .iter()
                        .map(move |occurrence| (occurrence, &definition.id))
                })
                .collect(),
            placed,
        }
    }

    /// The definition that `occurrence` places.
    fn prototype(&self, occurrence: &OccurrenceId) -> Option<&'a ProductDefinition> {
        let occurrence = self.occurrences.get(occurrence)?;
        self.definitions.get(&occurrence.prototype).copied()
    }

    /// The number of instances of `definition` in the document. `counts`
    /// holds the definitions already counted.
    fn instances(
        &self,
        ctx: &DecodeContext<'_>,
        definition: &'a ProductDefinitionId,
        counts: &mut HashMap<&'a ProductDefinitionId, usize>,
    ) -> Result<usize, CodecError> {
        if let Some(count) = counts.get(definition) {
            return Ok(*count);
        }
        let _depth = ctx.enter_nested("count F3D component instances")?;
        counts.insert(definition, 0);
        let mut count = 0_usize;
        let placed = self.placed.get(definition).map_or(&[][..], Vec::as_slice);
        for occurrence in placed {
            count = count.saturating_add(match self.owners.get(occurrence) {
                Some(&owner) => self.instances(ctx, owner, counts)?,
                None => 1,
            });
        }
        if placed.is_empty() {
            count = 1;
        }
        counts.insert(definition, count);
        Ok(count)
    }

    /// Whether each occurrence of `path` sits in the component that the one
    /// before it places.
    fn is_path(&self, path: &[&'a OccurrenceId]) -> bool {
        path.windows(2).all(|pair| {
            self.prototype(pair[0])
                .is_some_and(|definition| definition.occurrences.contains(pair[1]))
        })
    }

    /// The path that `members` form, outermost first, where they form one.
    fn ordered(&self, mut members: Vec<&'a OccurrenceId>) -> Option<Vec<&'a OccurrenceId>> {
        let mut path = Vec::<&OccurrenceId>::new();
        while !members.is_empty() {
            // The next step is the one member that no other member contains.
            let contained = |member: &OccurrenceId| {
                let owner = self.owners.get(member).copied();
                members.iter().any(|other| {
                    self.prototype(other)
                        .is_some_and(|definition| Some(&definition.id) == owner)
                })
            };
            let outer = (0..members.len())
                .filter(|position| !contained(members[*position]))
                .collect::<Vec<_>>();
            let [position] = outer.as_slice() else {
                return None;
            };
            path.push(members.remove(*position));
        }
        self.is_path(&path).then_some(path)
    }
}

/// The appearance that one body instance shows.
struct Shown {
    /// Length of the occurrence path of the record.
    depth: usize,
    record: usize,
    appearance: AppearanceId,
}

/// Bind each occurrence appearance to the body instances that show it: those
/// inside the occurrence whose body has no appearance of its own, and whose
/// path holds no nearer occurrence with an appearance. Where every instance of
/// a body shows one appearance, the body takes one binding without a path.
/// `carriers` gives the stream and record index of each native occurrence
/// record.
///
/// Returns the number of records whose appearance some instance does not take
/// for a cause other than a nearer appearance.
pub(crate) fn bind(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    carriers: &HashMap<&str, (&str, u32)>,
    appearances: &OccurrenceAppearances,
) -> Result<usize, CodecError> {
    let mut native = appearances.unread;
    if appearances.set.is_empty() {
        return Ok(native);
    }
    let structure = Structure::new(&ir.model.product_definitions, &ir.model.occurrences);
    let mut by_record = HashMap::<(&str, u32), Vec<&OccurrenceId>>::new();
    for occurrence in &ir.model.occurrences {
        let carrier = occurrence
            .native_ref
            .as_ref()
            .and_then(|native| carriers.get(native.as_str()));
        if let Some(carrier) = carrier {
            by_record.entry(*carrier).or_default().push(&occurrence.id);
        }
    }
    let index = AppearanceIndex::new(&ir.model.appearances);
    let mut counts = HashMap::new();
    let mut shown = BTreeMap::<(&BodyId, Vec<&OccurrenceId>), Shown>::new();
    for (record, set) in appearances.set.iter().enumerate() {
        let (NamedOccurrences::Path(named) | NamedOccurrences::Members(named)) = &set.occurrences;
        let resolved = named
            .iter()
            .map(|record| {
                match by_record
                    .get(&(set.stream.as_str(), *record))
                    .map(Vec::as_slice)
                {
                    Some([occurrence]) => Some(*occurrence),
                    _ => None,
                }
            })
            .collect::<Option<Vec<_>>>();
        let path = resolved.and_then(|path| match &set.occurrences {
            NamedOccurrences::Path(_) => structure.is_path(&path).then_some(path),
            NamedOccurrences::Members(_) => structure.ordered(path),
        });
        let appearance = index.visual_token(&ir.model.appearances, &set.visual, None)?;
        let (Some(path), Some(appearance)) = (path, appearance) else {
            native += 1;
            continue;
        };
        // The path starts in a definition with one instance, the root.
        let from_root = match path
            .first()
            .and_then(|occurrence| structure.owners.get(occurrence))
        {
            Some(&owner) => structure.instances(ctx, owner, &mut counts)? == 1,
            None => false,
        };
        if !from_root {
            native += 1;
            continue;
        }
        let depth = path.len();
        let mut whole = true;
        let mut stated = false;
        let mut open = vec![path];
        while let Some(path) = open.pop() {
            ctx.charge_entities(1, "place F3D occurrence appearances")?;
            let Some(definition) = path.last().and_then(|last| structure.prototype(last)) else {
                whole = false;
                continue;
            };
            // The bodies of an external component are in another document.
            whole &= !matches!(definition.storage, Storage::External(_));
            for body in &definition.bodies {
                stated = true;
                if appearances.own.contains(body) {
                    continue;
                }
                ctx.charge_entities(1, "place F3D occurrence appearances")?;
                let entry = shown.entry((body, path.clone()));
                let held = entry.or_insert_with(|| Shown {
                    depth,
                    record,
                    appearance: appearance.id.clone(),
                });
                // Two records with one path contradict each other.
                whole &= held.depth != depth || held.appearance == appearance.id;
                if held.depth < depth {
                    *held = Shown {
                        depth,
                        record,
                        appearance: appearance.id.clone(),
                    };
                }
            }
            if path.len() > ir.model.occurrences.len() {
                whole = false;
                continue;
            }
            for occurrence in &definition.occurrences {
                let mut inner = path.clone();
                inner.push(occurrence);
                open.push(inner);
            }
        }
        native += usize::from(!whole || !stated);
    }

    let mut by_body = BTreeMap::<&BodyId, Vec<(Vec<&OccurrenceId>, Shown)>>::new();
    for ((body, path), shown) in shown {
        by_body.entry(body).or_default().push((path, shown));
    }
    let base_colors = ir
        .model
        .appearances
        .iter()
        .map(|appearance| (appearance.id.clone(), appearance.base_color))
        .collect::<HashMap<_, _>>();
    let mut whole_bodies = BTreeMap::new();
    let mut bindings = Vec::new();
    for (body, instances) in by_body {
        let definition = instances
            .first()
            .and_then(|(path, _)| path.last())
            .and_then(|last| structure.prototype(last));
        let total = match definition {
            Some(definition) => structure.instances(ctx, &definition.id, &mut counts)?,
            None => 0,
        };
        let [(_, first), rest @ ..] = instances.as_slice() else {
            continue;
        };
        let uniform = instances.len() == total
            && rest
                .iter()
                .all(|(_, shown)| shown.appearance == first.appearance);
        if uniform {
            whole_bodies.insert(body.clone(), first.appearance.clone());
        }
        for (path, shown) in instances {
            let set = &appearances.set[shown.record];
            let path = (!uniform).then_some(path);
            bindings.push(AppearanceBinding {
                id: crate::ids::occurrence_appearance_binding_id(
                    &set.stream,
                    set.entity,
                    body,
                    path.as_deref().unwrap_or_default(),
                ),
                target: InstanceTarget {
                    entity: AppearanceTarget::Body(body.clone()),
                    path: path.as_ref().map(|path| occurrence_path(path)),
                    state: None,
                },
                appearance: shown.appearance,
                precedence: path.is_some().then_some(AppearancePrecedence::Nearest),
                source_entity_id: None,
                visible: None,
                channels: BTreeMap::new(),
                native_ref: None,
            });
            if uniform {
                break;
            }
        }
    }

    // A body that shows one appearance in every instance states it in place
    // of the appearance of its material.
    let mut replaced = HashMap::new();
    ir.model.appearance_bindings.retain(|binding| {
        let AppearanceTarget::Body(body) = &binding.target.entity else {
            return true;
        };
        if binding.target.path.is_some() || !whole_bodies.contains_key(body) {
            return true;
        }
        replaced.insert(body.clone(), binding.appearance.clone());
        false
    });
    for body in &mut ir.geometry.bodies {
        let Some(appearance) = whole_bodies.get(&body.id) else {
            continue;
        };
        let material = replaced
            .get(&body.id)
            .and_then(|appearance| base_colors.get(appearance).copied().flatten());
        if body.color == material {
            body.color = base_colors.get(appearance).copied().flatten();
        }
    }
    ir.model.appearance_bindings.extend(bindings);
    Ok(native)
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
