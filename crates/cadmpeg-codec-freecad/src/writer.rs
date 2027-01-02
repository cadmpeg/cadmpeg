// SPDX-License-Identifier: Apache-2.0
//! Retained-document serialization: the ZIP repack and the `Document.xml`
//! patch. [`target`] writes an unedited document as its source file.
//!
//! What to write is decided in [`target`], which is the one resolution gate this
//! codec has. This module carries out what that gate settled. An edit the patch
//! cannot hold stays as the source stores it, and a retained record the archive
//! cannot hold is left out; the report names each (§3.4, Paths item 4).

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod brep;
mod design;
mod parametric;
mod raw_member;
mod reached;
mod synthesis;
pub(crate) mod target;
mod topology;

pub use brep::plan_brep_file;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{Seek, Write};

use cadmpeg_core::decode::tree::XmlDocument;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, View};
use cadmpeg_core::xml::{push_xml, XmlPlace};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{ListedExportLoss, NativeDispositions};
use cadmpeg_ir::native::NativeNamespace;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::schema::EntityKind;
use serde::de::DeserializeOwned;

use crate::native::{
    ArchiveSpan, ArchiveSpanRole, EntryEncoding, EntryFacts, ExtensionRecord, ObjectRecord,
    PropertyBody, PropertyRecord, ValueRecord,
};
use crate::persistence::{Graph, Vocabulary};
use parametric::edits::ParameterEdits;
use target::Resolution;

trait WriteSeek: Write + Seek {}
impl<T: Write + Seek> WriteSeek for T {}

fn write(
    ctx: &DecodeContext<'_>,
    output: &mut Vec<u8>,
    resolution: &Resolution<'_>,
    edits: Option<&ParameterEdits<'_>>,
) -> Result<WriteOutcome, CodecError> {
    write_seekable(ctx, &mut std::io::Cursor::new(output), resolution, edits)
}

const UNREADABLE_ENTRY: &str = "whose archive entry record does not read";
const DUPLICATE_ENTRY: &str = "whose archive entry name an earlier entry record takes";
const UNREAD_PAYLOAD: &str = "whose ZIP member has no archive entry record";
const UNHELD_PAYLOAD: &str =
    "that are properties the patch writes with the file name value emptied, because the archive \
     does not hold the payload entry the value names";
const DROPPED_PROPERTY: &str =
    "that name payload entries the archive does not hold, and that the patch can write neither \
     without those names nor as stored";
const UNREADABLE_SPAN: &str =
    "whose physical ledger span does not read; the archive member order it states is not kept";

#[derive(Debug, Default, Clone)]
struct Omissions(BTreeMap<&'static str, Vec<String>>);

impl Omissions {
    fn push(&mut self, reason: &'static str, id: impl Into<String>) {
        self.0.entry(reason).or_default().push(id.into());
    }

    fn declare(&self, native: &mut NativeDispositions) {
        for (reason, ids) in &self.0 {
            native.drop_records("fcstd", reason, ids);
        }
    }
}

/// Pass on a resource refusal (§2.5); any other failure is the caller's to
/// degrade.
fn recover(error: CodecError) -> Result<(), CodecError> {
    match error {
        CodecError::ResourceLimit(_) => Err(error),
        _ => Ok(()),
    }
}

fn read_arena_each<'a, T: DeserializeOwned>(
    ctx: &DecodeContext<'_>,
    namespace: &'a NativeNamespace,
    arena: &str,
) -> Result<Vec<(&'a str, Option<T>)>, CodecError> {
    let ids = namespace
        .arenas()
        .get(arena)
        .into_iter()
        .flatten()
        .map(cadmpeg_ir::native::NativeRecord::id);
    let mut read = Vec::new();
    for (id, record) in ids.zip(namespace.arena_iter_as_for_decode::<T>(ctx, arena)) {
        match record {
            Ok(record) => read.push((id, Some(record))),
            Err(error) => {
                recover(error.into())?;
                read.push((id, None));
            }
        }
    }
    Ok(read)
}

fn read_arena<T: DeserializeOwned + Send>(
    ctx: &DecodeContext<'_>,
    namespace: &NativeNamespace,
    arena: &str,
) -> Result<(Vec<T>, Vec<String>), CodecError> {
    let scratch = DecodeArena::new();
    if let Ok(read) = ctx.try_transaction(&scratch, |ctx| {
        namespace.arena_as_for_decode_par(ctx, arena)
    }) {
        return Ok((read, Vec::new()));
    }
    Ok(partition_readable(read_arena_each::<T>(
        ctx, namespace, arena,
    )?))
}

/// The records of an arena that read, and the identities of those that do not.
fn partition_readable<T>(
    records: impl IntoIterator<Item = (impl ToString, Option<T>)>,
) -> (Vec<T>, Vec<String>) {
    let mut read = Vec::new();
    let mut unreadable = Vec::new();
    for (id, record) in records {
        match record {
            Some(record) => read.push(record),
            None => unreadable.push(id.to_string()),
        }
    }
    (read, unreadable)
}

fn write_seekable(
    ctx: &DecodeContext<'_>,
    output: &mut dyn WriteSeek,
    resolution: &Resolution<'_>,
    edits: Option<&ParameterEdits<'_>>,
) -> Result<WriteOutcome, CodecError> {
    let namespace = resolution.namespace();
    let entries = resolution.entries();
    let mut omitted = resolution.omitted().clone();
    let (physical_ledger, unreadable_spans) =
        read_arena::<ArchiveSpan>(ctx, namespace, "physical_ledger")?;
    for id in unreadable_spans {
        omitted.push(UNREADABLE_SPAN, id);
    }
    let (objects, unreadable_objects) = read_arena::<ObjectRecord>(ctx, namespace, "objects")?;
    let (extensions, unreadable_extensions) =
        read_arena::<ExtensionRecord>(ctx, namespace, "extensions")?;
    let (mut properties, unreadable_properties) =
        read_arena::<PropertyRecord>(ctx, namespace, "properties")?;
    if let Some(edits) = edits {
        edits.apply(&mut properties);
    }
    let written = written_document(ctx, resolution, &objects, &extensions, &properties)?;
    for id in written.unheld {
        omitted.push(UNHELD_PAYLOAD, id);
    }
    for id in written.omitted_properties {
        omitted.push(DROPPED_PROPERTY, id);
    }
    let mut omitted_members = resolution.omitted_members().clone();
    omitted_members.extend(written.members);
    let entry_names = entries
        .iter()
        .map(super::native::EntryFacts::name)
        .collect::<HashSet<_>>();
    for span in &physical_ledger {
        if let ArchiveSpanRole::CompressedPayload(name) = &span.role {
            if name != "Document.xml"
                && !name.ends_with('/')
                && !entry_names.contains(name.as_str())
                && omitted_members.insert(name.clone())
            {
                omitted.push(UNREAD_PAYLOAD, span.id.clone());
            }
        }
    }
    let mut dropped = written.dropped;
    dropped.extend(unreadable_objects);
    dropped.extend(unreadable_extensions);
    dropped.extend(unreadable_properties);

    write_archive(ctx, output, &written.xml, entries, &physical_ledger)?;
    let mut losses = ListedExportLoss::EditDropped(EntityKind::DesignFeature)
        .note(
            "FCStd",
            "holds these records of the retained Document.xml as the source stores them, without \
         their edits",
            dropped.iter().cloned(),
        )
        .into_iter()
        .collect::<Vec<_>>();
    losses.extend(ListedExportLoss::EvaluationStale.note(
        "FCStd",
        "writes input edits of these objects, or removes payload entry names from them, beside \
         their stored shapes, and their schema-2 declarations hold no recompute mark",
        written.stale,
    ));
    for id in written.omitted_text {
        losses.push(
            crate::loss::FreecadLossCode::WriterRecordOmitted.note(format!(
                "FCStd export omits control characters in {id}: XML has no form for them"
            )),
        );
    }
    let notes = vec![
        format!(
            "semantic FCStd archive written for {} (SchemaVersion={} FileVersion={})",
            resolution.target(),
            resolution.schema_version(),
            resolution.document().file_version.as_str()
        ),
        "unsupported retained entries and unedited XML records were preserved".into(),
    ];
    Ok(WriteOutcome {
        census: census(resolution.ir()),
        losses,
        kept: dropped,
        omitted,
        notes,
    })
}

fn census(ir: &cadmpeg_ir::CadIr) -> cadmpeg_ir::report::export::EntityCensus {
    cadmpeg_ir::report::export::EntityCensus {
        counts: ir.census(),
        ..cadmpeg_ir::report::export::EntityCensus::new(
            cadmpeg_ir::report::export::CensusBasis::IrArenas,
        )
    }
}

/// Writes `xml` as `Document.xml` before the other archive entries.
fn write_archive(
    ctx: &DecodeContext<'_>,
    output: &mut dyn WriteSeek,
    xml: &str,
    entries: &[target::Retained],
    physical_ledger: &[ArchiveSpan],
) -> Result<(), CodecError> {
    let mut archive = zip::ZipWriter::new(output);
    let file_options = cadmpeg_container::member_options(zip::CompressionMethod::Deflated);
    let write =
        |archive: &mut zip::ZipWriter<_>, name: &str, data: &[u8]| -> Result<(), CodecError> {
            archive
                .start_file(name, file_options)
                .map_err(|error| std::io::Error::other(format!("cannot write {name}: {error}")))?;
            archive.write_all(data)?;
            Ok(())
        };
    write(&mut archive, "Document.xml", xml.as_bytes())?;
    for entry in entry_order(entries, physical_ledger) {
        let name = entry.name();
        let copied = entry.encoding() == EntryEncoding::Deflate
            && raw_member::copy(
                &mut archive,
                name,
                entry.data(),
                entry.crc32(),
                entry.byte_len(),
            )?;
        if !copied {
            write(&mut archive, name, &entry.expanded(ctx)?)?;
        }
    }
    archive
        .finish()
        .map_err(|error| std::io::Error::other(format!("cannot finish FCStd archive: {error}")))?;
    Ok(())
}

struct WriteOutcome {
    census: cadmpeg_ir::report::export::EntityCensus,
    losses: Vec<LossNote>,
    /// The records of the retained document whose edits the file does not hold.
    kept: BTreeSet<String>,
    omitted: Omissions,
    notes: Vec<String>,
}

fn entry_order<'e, E: EntryFacts>(entries: &'e [E], physical_ledger: &[ArchiveSpan]) -> Vec<&'e E> {
    let mut offsets = HashMap::new();
    for span in physical_ledger {
        if let ArchiveSpanRole::LocalSignature(name) = &span.role {
            let start = span.span.start();
            offsets
                .entry(name.as_str())
                .and_modify(|offset: &mut u64| *offset = (*offset).min(start))
                .or_insert(start);
        }
    }
    let mut ordered = entries.iter().collect::<Vec<_>>();
    ordered.sort_by_key(|entry| {
        let offset = offsets.get(entry.name()).copied();
        (offset.is_none(), offset)
    });
    ordered
}

struct WrittenDocument {
    xml: String,
    dropped: BTreeSet<String>,
    stale: BTreeSet<String>,
    unheld: BTreeSet<String>,
    omitted_properties: Vec<String>,
    omitted_text: Vec<String>,
    members: HashSet<String>,
}

impl WrittenDocument {
    fn read_back_as(
        xml: String,
        graph: &Graph,
        declarations: (&[ObjectRecord], &[ExtensionRecord]),
        held: &HashSet<&str>,
        stale: BTreeSet<String>,
        unheld: Unheld,
        omitted_text: Vec<String>,
    ) -> Self {
        let (objects, extensions) = declarations;
        let none = BTreeSet::new();
        let mut dropped = differing_properties(&unheld.expected, graph, &none, &none, held);
        dropped.extend(declaration_edits(objects, extensions, graph));
        dropped.extend(absent_properties(&unheld.expected, graph));
        Self {
            xml,
            dropped,
            stale,
            unheld: unheld.emptied,
            omitted_properties: unheld.omitted,
            omitted_text,
            members: unheld.members,
        }
    }
}

struct Unheld {
    expected: Vec<PropertyRecord>,
    emptied: BTreeSet<String>,
    omitted: Vec<String>,
    members: HashSet<String>,
}

impl Unheld {
    fn split(
        written: &[PropertyRecord],
        originals: &[PropertyRecord],
        unheld: &BTreeSet<String>,
        (as_stored, left_out): (&BTreeSet<String>, &BTreeSet<String>),
        removed: &HashSet<String>,
    ) -> Self {
        let entries = |property: &PropertyRecord| {
            property
                .side_entries()
                .iter()
                .filter(|name| removed.contains(name.as_str()))
                .cloned()
                .collect::<Vec<_>>()
        };
        let mut split = Self {
            expected: Vec::new(),
            emptied: BTreeSet::new(),
            omitted: Vec::new(),
            members: HashSet::new(),
        };
        for (written, original) in written.iter().zip(originals) {
            let id = &original.id;
            if !unheld.contains(id) {
                split.expected.push(written.clone());
                continue;
            }
            let names = entries(original);
            if left_out.contains(id) {
                split.omitted.push(id.clone());
            } else if as_stored.contains(id) {
                let mut stored = original.clone();
                if let PropertyBody::Persisted { side_entries, .. } = &mut stored.body {
                    side_entries.retain(|name| !removed.contains(name));
                }
                split.expected.push(stored);
                continue;
            } else {
                split.emptied.insert(id.clone());
                split.expected.push(written.clone());
            }
            split.members.extend(names);
        }
        split
    }
}

/// Patch `Document.xml` with every property edit it can hold (§3.4, Paths
/// item 4).
///
/// A property whose edit has no serializer here, or whose written form does
/// not read back as its record states it, stays as the source stores it, and
/// the patch is made again without it. Where the patched document does not
/// read back, the archive holds the stored `Document.xml`
/// ([`stored_document`]). Object and extension declarations are never
/// patched; an edit of one is reported.
/// An input edit marks its object `Touched`, except in schema 2, which has no
/// recompute mark: there the object is reported stale. A property that names
/// an archive entry the output does not hold is written with an empty file
/// name, and its object is marked the same way. Where the patch cannot write
/// that property from its record, it writes the stored record with the
/// empty file name. One it cannot write either way is left out of the file,
/// and its object is marked (W1); where the patch cannot remove its element,
/// it is written as stored. The edits reported dropped are the records of
/// the document the written file does not state.
fn written_document(
    ctx: &DecodeContext<'_>,
    resolution: &Resolution<'_>,
    objects: &[ObjectRecord],
    extensions: &[ExtensionRecord],
    properties: &[PropertyRecord],
) -> Result<WrittenDocument, CodecError> {
    let source = resolution.document_xml();
    let held = std::iter::once("Document.xml")
        .chain(resolution.entries().iter().map(EntryFacts::name))
        .collect::<HashSet<_>>();
    let removed = properties
        .iter()
        .flat_map(PropertyRecord::side_entries)
        .filter(|name| !held.contains(name.as_str()))
        .cloned()
        .collect::<HashSet<_>>();
    let originals = properties;
    let (properties, unheld) = without_entries(originals, &removed);
    let properties = properties.as_slice();
    let stored = if unheld.is_empty() {
        None
    } else {
        read_back(ctx, source, resolution, false)?
    };
    let mut stored = match stored {
        Some(graph) => {
            let (stored, _) = without_entries(&graph.properties, &removed);
            stored
                .into_iter()
                .filter(|property| unheld.contains(&property.id))
                .map(|property| (property.id.clone(), property))
                .collect()
        }
        None => HashMap::new(),
    };
    let mut writable = properties.to_vec();
    let mut kept = BTreeSet::new();
    // Each property transitions at most twice (edited -> stored -> kept), plus one final check.
    let max_rounds = 2 * properties.len() + 1;
    for _ in 0..max_rounds {
        let before = (stored.len(), kept.len());
        let patch = patch_document(ctx, source, &writable, &kept)?;
        if fall_back(&mut writable, &mut stored, &mut kept, patch.unwritten) {
            continue;
        }
        let emptied = emptied_owners(&writable, &unheld, &kept);
        let (marked, stale) = marked_objects(resolution, objects, &patch.changed_inputs, &emptied);
        let Some(xml) = with_touches(ctx, resolution, patch.xml, &marked)? else {
            break;
        };
        let Some(graph) = read_back(ctx, &xml, resolution, true)? else {
            break;
        };
        let differing = differing_properties(&writable, &graph, &kept, &patch.edited, &held);
        if differing.is_empty() {
            let written = Written {
                xml,
                graph,
                marked,
                stale,
            };
            let named = unheld.intersection(&kept).cloned().collect();
            let (written, left_out) = without_unresolved(
                ctx,
                resolution,
                objects,
                (&writable, &named),
                (&patch.changed_inputs, &emptied),
                written,
                |graph| {
                    differing_properties(&writable, graph, &kept, &patch.edited, &held).is_empty()
                },
            )?;
            let unheld =
                Unheld::split(properties, originals, &unheld, (&kept, &left_out), &removed);
            let omitted_text = kept_omitted_text(patch.omitted_text, &left_out);
            return Ok(WrittenDocument::read_back_as(
                written.xml,
                &written.graph,
                (&written.marked, extensions),
                &held,
                written.stale,
                unheld,
                omitted_text,
            ));
        }
        fall_back(&mut writable, &mut stored, &mut kept, differing);
        if (stored.len(), kept.len()) == before {
            break;
        }
    }
    stored_document(
        ctx,
        resolution,
        (objects, extensions, properties, originals),
        &held,
        &removed,
    )
}

fn kept_omitted_text(omitted_text: Vec<String>, left_out: &BTreeSet<String>) -> Vec<String> {
    omitted_text
        .into_iter()
        .filter(|id| !left_out.contains(id))
        .collect()
}

struct Written {
    xml: String,
    graph: Graph,
    marked: Vec<ObjectRecord>,
    stale: BTreeSet<String>,
}

fn without_unresolved<'p>(
    ctx: &DecodeContext<'_>,
    resolution: &Resolution<'_>,
    objects: &[ObjectRecord],
    (properties, named): (&'p [PropertyRecord], &BTreeSet<String>),
    (changed_inputs, emptied): (&HashSet<String>, &HashSet<&'p str>),
    written: Written,
    holds: impl Fn(&Graph) -> bool,
) -> Result<(Written, BTreeSet<String>), CodecError> {
    let Some((xml, left_out)) =
        without_properties(ctx, &written.xml, resolution, objects, properties, named)?
    else {
        return Ok((written, BTreeSet::new()));
    };
    let mut owners = emptied.clone();
    owners.extend(
        properties
            .iter()
            .filter(|property| left_out.contains(&property.id))
            .map(|property| property.owner.as_str()),
    );
    let (marked, stale) = marked_objects(resolution, objects, changed_inputs, &owners);
    let Some(xml) = with_touches(ctx, resolution, xml, &marked)? else {
        return Ok((written, BTreeSet::new()));
    };
    let Some(graph) = read_back(ctx, &xml, resolution, true)? else {
        return Ok((written, BTreeSet::new()));
    };
    let reads_out = !graph
        .properties
        .iter()
        .any(|property| left_out.contains(&property.id));
    if !reads_out || !holds(&graph) {
        return Ok((written, BTreeSet::new()));
    }
    Ok((
        Written {
            xml,
            graph,
            marked,
            stale,
        },
        left_out,
    ))
}

fn without_properties(
    ctx: &DecodeContext<'_>,
    xml: &str,
    resolution: &Resolution<'_>,
    objects: &[ObjectRecord],
    properties: &[PropertyRecord],
    named: &BTreeSet<String>,
) -> Result<Option<(String, BTreeSet<String>)>, CodecError> {
    if named.is_empty() {
        return Ok(None);
    }
    let parsed = match parse_retained(ctx, xml, "FreeCAD property containers") {
        Ok(parsed) => parsed,
        Err(error) => return recover(error).map(|()| None),
    };
    let targets = properties
        .iter()
        .filter(|property| named.contains(&property.id))
        .map(|property| ((property.owner.as_str(), property.name.as_str()), property))
        .collect::<HashMap<_, _>>();
    let owners = objects
        .iter()
        .map(|object| (object.name().as_str(), object.id().as_str()))
        .collect::<HashMap<_, _>>();
    let document = crate::native::native_id("document", "0");
    let (_, data_tag, element_tag) = resolution.vocabulary().tags();
    let root = parsed.root_element();
    let containers = root
        .children()
        .filter(|node| node.has_tag_name("Properties"))
        .map(|node| (document.as_str(), node))
        .chain(
            root.children()
                .filter(|node| node.has_tag_name(data_tag))
                .flat_map(|data| data.children())
                .filter(|node| node.has_tag_name(element_tag))
                .filter_map(|node| {
                    let owner = owners.get(node.attribute("name")?)?;
                    Some(
                        node.children()
                            .filter(|child| child.has_tag_name("Properties"))
                            .map(move |container| (*owner, container)),
                    )
                })
                .flatten(),
        );
    let mut edits = Vec::new();
    let mut removed = BTreeSet::new();
    for (owner, container) in containers {
        for (tag, field) in [("Property", "Count"), ("_Property", "TransientCount")] {
            let elements = container
                .children()
                .filter(|node| node.has_tag_name(tag))
                .filter_map(|node| {
                    let property = targets.get(&(owner, node.attribute("name")?))?;
                    let range = parsed.source_range(node.range());
                    (xml.get(range.clone()) == Some(property.xml.text()))
                        .then_some((range, &property.id))
                })
                .collect::<Vec<_>>();
            let Some(count) = container.attribute_node(field) else {
                continue;
            };
            let Some(lowered) = count
                .value()
                .parse::<usize>()
                .ok()
                .and_then(|declared| declared.checked_sub(elements.len()))
            else {
                continue;
            };
            if elements.is_empty() {
                continue;
            }
            edits.push((
                parsed.source_range(count.range_value()),
                lowered.to_string(),
            ));
            for (range, id) in elements {
                edits.push((range, String::new()));
                removed.insert(id.clone());
            }
        }
    }
    if removed.is_empty() {
        return Ok(None);
    }
    let output = splice_text(xml, edits).map_err(|_| {
        CodecError::malformed("overlapping or invalid property removal range in FCStd XML")
    })?;
    Ok(Some((output, removed)))
}

fn fall_back(
    writable: &mut [PropertyRecord],
    stored: &mut HashMap<String, PropertyRecord>,
    kept: &mut BTreeSet<String>,
    failed: BTreeSet<String>,
) -> bool {
    let mut substituted = false;
    for property in writable.iter_mut() {
        if failed.contains(&property.id) {
            if let Some(record) = stored.get(&property.id) {
                *property = record.clone();
            }
        }
    }
    for id in failed {
        match stored.remove(&id) {
            Some(_) => {
                substituted = true;
            }
            None => {
                kept.insert(id);
            }
        }
    }
    substituted
}

fn stored_document(
    ctx: &DecodeContext<'_>,
    resolution: &Resolution<'_>,
    expected: (
        &[ObjectRecord],
        &[ExtensionRecord],
        &[PropertyRecord],
        &[PropertyRecord],
    ),
    held: &HashSet<&str>,
    removed: &HashSet<String>,
) -> Result<WrittenDocument, CodecError> {
    let (objects, extensions, properties, originals) = expected;
    let source = resolution.document_xml();
    if let Some(stored) = read_back(ctx, source, resolution, false)? {
        let (stored_properties, unheld) = without_entries(&stored.properties, removed);
        let kept = stored_properties
            .iter()
            .filter(|property| !unheld.contains(&property.id))
            .map(|property| property.id.clone())
            .collect();
        let patch = patch_document(ctx, source, &stored_properties, &kept)?;
        let emptied = emptied_owners(&stored_properties, &unheld, &patch.unwritten);
        let (stored_marked, _) =
            marked_objects(resolution, &stored.objects, &HashSet::new(), &emptied);
        if let Some(xml) = with_touches(ctx, resolution, patch.xml, &stored_marked)? {
            if let Some(graph) = read_back(ctx, &xml, resolution, true)? {
                let (marked, stale) =
                    marked_objects(resolution, objects, &HashSet::new(), &emptied);
                let unheld = Unheld::split(
                    properties,
                    originals,
                    &unheld,
                    (&patch.unwritten, &BTreeSet::new()),
                    removed,
                );
                return Ok(WrittenDocument::read_back_as(
                    xml,
                    &graph,
                    (&marked, extensions),
                    held,
                    stale,
                    unheld,
                    patch.omitted_text,
                ));
            }
        }
    }
    Ok(WrittenDocument {
        xml: source.to_owned(),
        dropped: BTreeSet::from([resolution.document().id.clone()]),
        stale: BTreeSet::new(),
        unheld: BTreeSet::new(),
        omitted_properties: Vec::new(),
        omitted_text: Vec::new(),
        members: HashSet::new(),
    })
}

fn emptied_owners<'p>(
    properties: &'p [PropertyRecord],
    unheld: &BTreeSet<String>,
    kept: &BTreeSet<String>,
) -> HashSet<&'p str> {
    properties
        .iter()
        .filter(|property| unheld.contains(&property.id) && !kept.contains(&property.id))
        .map(|property| property.owner.as_str())
        .collect()
}

/// `objects` with `Touched` set on each object an input edit or an emptied
/// file name changes, or, in schema 2, which has no recompute mark, the
/// objects reported stale.
fn marked_objects(
    resolution: &Resolution<'_>,
    objects: &[ObjectRecord],
    changed_inputs: &HashSet<String>,
    emptied: &HashSet<&str>,
) -> (Vec<ObjectRecord>, BTreeSet<String>) {
    let schema_two = resolution.vocabulary() == Vocabulary::Features;
    let mut marked = objects.to_vec();
    let mut stale = BTreeSet::new();
    for object in &mut marked {
        if !changed_inputs.contains(object.id()) && !emptied.contains(object.id().as_str()) {
            continue;
        }
        if schema_two {
            stale.insert(object.id().clone());
        } else {
            object
                .attributes
                .insert("Touched".to_owned(), "1".to_owned());
        }
    }
    (marked, stale)
}

fn with_touches(
    ctx: &DecodeContext<'_>,
    resolution: &Resolution<'_>,
    xml: String,
    marked: &[ObjectRecord],
) -> Result<Option<String>, CodecError> {
    if resolution.vocabulary() == Vocabulary::Features {
        Ok(Some(xml))
    } else {
        patch_object_touches(ctx, &xml, marked)
    }
}

fn without_entries(
    properties: &[PropertyRecord],
    removed: &HashSet<String>,
) -> (Vec<PropertyRecord>, BTreeSet<String>) {
    let mut unheld = BTreeSet::new();
    let properties = properties
        .iter()
        .cloned()
        .map(|mut property| {
            let type_name = property.type_name.clone();
            if let PropertyBody::Persisted {
                values,
                side_entries,
                ..
            } = &mut property.body
            {
                if side_entries.iter().any(|name| removed.contains(name)) {
                    for value in values {
                        for (key, name) in &mut value.attributes {
                            if crate::persistence::names_side_entry(&type_name, key)
                                && removed.contains(name)
                            {
                                name.clear();
                            }
                        }
                    }
                    side_entries.retain(|name| !removed.contains(name));
                    unheld.insert(property.id.clone());
                }
            }
            property
        })
        .collect();
    (properties, unheld)
}

fn read_back(
    ctx: &DecodeContext<'_>,
    xml: &str,
    resolution: &Resolution<'_>,
    resolve: bool,
) -> Result<Option<Graph>, CodecError> {
    let written = |ctx: &DecodeContext<'_>, _: View<'_>| {
        let admitted = ctx.parse_xml(xml, DOCUMENT_XML)?;
        let mut graph = crate::persistence::parse_document(&admitted, resolution.vocabulary())?;
        if !resolve {
            return Ok(graph);
        }
        let held = std::iter::once("Document.xml")
            .chain(resolution.entries().iter().map(EntryFacts::name))
            .collect::<HashSet<_>>();
        crate::persistence::resolve_side_entries(
            ctx,
            &mut graph.properties,
            &|name| held.contains(name),
            &std::collections::BTreeSet::new(),
            &mut graph.losses,
        )?;
        Ok(graph)
    };
    let graph = cadmpeg_ir::codec::write::kept_source::read_back(
        xml.as_bytes(),
        ctx.policy().limits,
        written,
    );
    match graph {
        Ok(graph) => Ok(Some(graph)),
        Err(error) => recover(error).map(|()| None),
    }
}

fn differing_properties(
    expected: &[PropertyRecord],
    written: &Graph,
    kept: &BTreeSet<String>,
    edited: &BTreeSet<String>,
    held: &HashSet<&str>,
) -> BTreeSet<String> {
    let expected = cadmpeg_core::decode::unique_index(
        expected
            .iter()
            .filter(|property| !kept.contains(&property.id))
            .map(|property| (property.id.as_str(), property)),
    );
    let written = cadmpeg_core::decode::unique_index(
        written
            .properties
            .iter()
            .map(|property| (property.id.as_str(), property)),
    );
    let holds = |id: &str, property: &PropertyRecord| {
        let Some(Some(candidate)) = written.get(id) else {
            return false;
        };
        same_property_semantics(property, candidate)
            && (!edited.contains(id)
                || candidate
                    .side_entries()
                    .iter()
                    .all(|entry| held.contains(entry.as_str())))
    };
    expected
        .into_iter()
        .filter(|(id, property)| !property.is_some_and(|property| holds(id, property)))
        .map(|(id, _)| id.to_owned())
        .collect()
}

fn absent_properties(expected: &[PropertyRecord], written: &Graph) -> Vec<String> {
    let expected = expected
        .iter()
        .map(|property| property.id.as_str())
        .collect::<HashSet<_>>();
    written
        .properties
        .iter()
        .filter(|property| !expected.contains(property.id.as_str()))
        .map(|property| property.id.clone())
        .collect()
}

fn declaration_edits(
    expected_objects: &[ObjectRecord],
    expected_extensions: &[ExtensionRecord],
    written: &Graph,
) -> BTreeSet<String> {
    let mut edits = BTreeSet::new();
    let objects = written
        .objects
        .iter()
        .map(|object| (object.id(), object))
        .collect::<HashMap<_, _>>();
    for expected in expected_objects {
        let holds = objects.get(expected.id()).is_some_and(|written| {
            expected.name() == written.name()
                && expected.type_name == written.type_name
                && expected.persistent_id == written.persistent_id
                && expected.view_type == written.view_type
                && expected.attributes == written.attributes
                && expected.dependencies == written.dependencies
                && expected.dependency_allow_partial == written.dependency_allow_partial
                && expected.order == written.order
        });
        if !holds {
            edits.insert(expected.id().clone());
        }
    }
    let expected_ids = expected_objects
        .iter()
        .map(ObjectRecord::id)
        .collect::<HashSet<_>>();
    edits.extend(
        written
            .objects
            .iter()
            .filter(|object| !expected_ids.contains(object.id()))
            .map(|object| object.id().clone()),
    );
    let extensions = written
        .extensions
        .iter()
        .map(|extension| (extension.id.as_str(), extension))
        .collect::<HashMap<_, _>>();
    for expected in expected_extensions {
        if extensions.get(expected.id.as_str()) != Some(&expected) {
            edits.insert(expected.id.clone());
        }
    }
    let expected_ids = expected_extensions
        .iter()
        .map(|extension| extension.id.as_str())
        .collect::<HashSet<_>>();
    edits.extend(
        written
            .extensions
            .iter()
            .filter(|extension| !expected_ids.contains(extension.id.as_str()))
            .map(|extension| extension.id.clone()),
    );
    edits
}

fn same_property_semantics(left: &PropertyRecord, right: &PropertyRecord) -> bool {
    if left.owner != right.owner
        || left.name != right.name
        || left.type_name != right.type_name
        || left.family != right.family
        || left.status != right.status
        || left.order != right.order
        || left.is_transient() != right.is_transient()
    {
        return false;
    }
    match (&left.body, &right.body) {
        (PropertyBody::Transient, PropertyBody::Transient) => true,
        (PropertyBody::Unreadable(left), PropertyBody::Unreadable(right)) => left == right,
        (
            PropertyBody::Persisted {
                values: left_values,
                links: left_links,
                side_entries: left_side_entries,
                dynamic: left_dynamic,
            },
            PropertyBody::Persisted {
                values: right_values,
                links: right_links,
                side_entries: right_side_entries,
                dynamic: right_dynamic,
            },
        ) => {
            left_values.len() == right_values.len()
                && left_values.iter().zip(right_values).all(|(left, right)| {
                    left.tag == right.tag
                        && left.order == right.order
                        && left.attributes == right.attributes
                        && left.text == right.text
                })
                && left_links == right_links
                && left_side_entries == right_side_entries
                && left_dynamic == right_dynamic
        }
        _ => false,
    }
}

fn patch_object_touches(
    ctx: &DecodeContext<'_>,
    source: &str,
    objects: &[ObjectRecord],
) -> Result<Option<String>, CodecError> {
    let xml = match parse_retained(ctx, source, "FreeCAD object declarations") {
        Ok(xml) => xml,
        Err(error) => return recover(error).map(|()| None),
    };
    let by_name = objects
        .iter()
        .map(|object| (object.name().as_str(), object))
        .collect::<HashMap<_, _>>();
    let mut edits = Vec::new();
    for section in xml
        .root_element()
        .children()
        .filter(|node| node.has_tag_name("Objects") || node.has_tag_name("Features"))
    {
        for node in section.children().filter(roxmltree::Node::is_element) {
            let Some(object) = node.attribute("name").and_then(|name| by_name.get(name)) else {
                continue;
            };
            if !object.is_touched()
                || node
                    .attribute("Touched")
                    .and_then(crate::native::parse_int_flag)
                    == Some(true)
            {
                continue;
            }
            if let Some(attribute) = node.attribute_node("Touched") {
                edits.push((xml.source_range(attribute.range_value()), "1".to_owned()));
            } else {
                let insert =
                    xml.source_range(node.range()).start + 1 + node.tag_name().name().len();
                edits.push((insert..insert, " Touched=\"1\"".to_owned()));
            }
        }
    }
    let output = splice_text(source, edits).map_err(|_| {
        CodecError::malformed("overlapping or invalid Touched attribute edit in FCStd XML")
    })?;
    Ok(Some(output))
}

struct PatchedProperties {
    xml: String,
    changed_inputs: HashSet<String>,
    edited: BTreeSet<String>,
    unwritten: BTreeSet<String>,
    omitted_text: Vec<String>,
}

fn patch_document(
    ctx: &DecodeContext<'_>,
    source: &str,
    properties: &[PropertyRecord],
    kept: &BTreeSet<String>,
) -> Result<PatchedProperties, CodecError> {
    let mut patched = PatchedProperties {
        xml: String::new(),
        changed_inputs: HashSet::new(),
        edited: BTreeSet::new(),
        unwritten: BTreeSet::new(),
        omitted_text: Vec::new(),
    };
    let mut edits = Vec::new();
    for property in properties
        .iter()
        .filter(|property| !kept.contains(&property.id))
    {
        let Some((start, end)) = retained_span(source, property) else {
            patched.unwritten.insert(property.id.clone());
            continue;
        };
        let (serialized, dropped_text) = match serialize_property(ctx, property) {
            Ok(serialized) => serialized,
            Err(error) => {
                recover(error)?;
                patched.unwritten.insert(property.id.clone());
                continue;
            }
        };
        if dropped_text {
            patched.omitted_text.push(property.id.clone());
        }
        if serialized != property.xml.text() {
            patched.edited.insert(property.id.clone());
            if crate::mutation::requires_recompute(property) {
                patched.changed_inputs.insert(property.owner.clone());
            }
        }
        edits.push((start..end, serialized));
    }
    patched.xml = splice_text(source, edits)
        .map_err(|_| CodecError::malformed("overlapping or invalid property edit in FCStd XML"))?;
    Ok(patched)
}

fn splice_text(
    source: &str,
    edits: impl IntoIterator<Item = (std::ops::Range<usize>, String)>,
) -> Result<String, cadmpeg_core::bytes::SpliceError> {
    let mut splices = edits
        .into_iter()
        .map(|(range, replacement)| cadmpeg_core::bytes::Splice {
            range,
            with: std::borrow::Cow::Owned(replacement.into_bytes()),
        })
        .collect::<Vec<_>>();
    cadmpeg_core::bytes::splice_str(source, &mut splices)
}

fn retained_span(source: &str, property: &PropertyRecord) -> Option<(usize, usize)> {
    let start = usize::try_from(property.xml.start()).ok()?;
    let end = usize::try_from(property.xml.end()).ok()?;
    (source.get(start..end) == Some(property.xml.text())).then_some((start, end))
}

const DOCUMENT_XML: &str = "FreeCAD document XML tree";
const RETAINED_PROPERTY: &str = "FreeCAD retained property XML";
const RETAINED_VALUE: &str = "FreeCAD retained property value XML";

fn parse_retained<'input>(
    ctx: &DecodeContext<'_>,
    text: &'input str,
    operation: &'static str,
) -> Result<XmlDocument<'input>, CodecError> {
    ctx.parse_input_xml(text, operation)
        .map_err(|error| match error {
            CodecError::Malformed(error) => {
                CodecError::malformed(format_args!("invalid {operation}: {error}"))
            }
            error => error,
        })
}

fn serialize_property(
    ctx: &DecodeContext<'_>,
    property: &PropertyRecord,
) -> Result<(String, bool), CodecError> {
    let wrapped = format!("<Root>{}</Root>", property.xml.text());
    let parsed = parse_retained(ctx, &wrapped, RETAINED_PROPERTY)?;
    validate_property_wrapper(parsed.tree(), property)?;
    if matches!(property.body, PropertyBody::Unreadable(_)) {
        return Ok((property.xml.text().to_owned(), false));
    }

    let source_ranges = parsed
        .root_element()
        .first_element_child()
        .into_iter()
        .flat_map(|property| {
            property
                .descendants()
                .filter(move |node| node.is_element() && *node != property)
        })
        .map(|node| (node.range().start - 6, node.range().end - 6))
        .collect::<Vec<_>>();
    if source_ranges.len() != property.values().len() {
        return Err(CodecError::malformed(format_args!(
            "property {} value provenance count changed",
            property.id
        )));
    }
    let mut edits = Vec::new();
    let mut dropped = false;
    for (value, (start, end)) in property.values().iter().zip(source_ranges) {
        let (serialized, value_dropped) = serialize_value(ctx, value)?;
        dropped |= value_dropped;
        if serialized == value.raw_xml {
            continue;
        }
        if property.xml.text()[start..end] != value.raw_xml {
            return Err(CodecError::malformed(format_args!(
                "property {} retained value {} disagrees with provenance",
                property.id, value.order
            )));
        }
        edits.push((start..end, serialized));
    }
    let replacement = splice_text(property.xml.text(), edits).map_err(|error| match error {
        cadmpeg_core::bytes::SpliceError::Overlap => CodecError::NotImplemented(format!(
            "overlapping edits in nested FCStd property {}",
            property.id
        )),
        _ => CodecError::malformed(format_args!(
            "invalid value edit range in FCStd property {}",
            property.id
        )),
    })?;
    Ok((replacement, dropped))
}

fn validate_property_wrapper(
    parsed: &roxmltree::Document<'_>,
    property: &PropertyRecord,
) -> Result<(), CodecError> {
    let element = parsed
        .root_element()
        .first_element_child()
        .ok_or_else(|| CodecError::Malformed("retained property has no element".into()))?;
    let expected_tag = if property.is_transient() {
        "_Property"
    } else {
        "Property"
    };
    let status = element
        .attribute("status")
        .map(str::parse::<u64>)
        .transpose()
        .map_err(|_| CodecError::Malformed("retained property has invalid status".into()))?;
    if element.tag_name().name() != expected_tag
        || element.attribute("name") != Some(property.name.as_str())
        || element.attribute("type") != Some(property.type_name.as_str())
        || status != property.status
    {
        return Err(CodecError::NotImplemented(format!(
            "editing FCStd property declaration {} requires a typed serializer",
            property.id
        )));
    }
    Ok(())
}

fn serialize_value(
    ctx: &DecodeContext<'_>,
    value: &ValueRecord,
) -> Result<(String, bool), CodecError> {
    let wrapped = format!("<Root>{}</Root>", value.raw_xml);
    let parsed = parse_retained(ctx, &wrapped, RETAINED_VALUE)?;
    let original = parsed
        .root_element()
        .first_element_child()
        .ok_or_else(|| CodecError::Malformed("retained property value has no element".into()))?;
    let original_attributes = original
        .attributes()
        .map(|attribute| (attribute.name().to_owned(), attribute.value().to_owned()))
        .collect::<std::collections::BTreeMap<_, _>>();
    let original_text = original
        .children()
        .find_map(|node| node.text())
        .map(str::to_owned);
    if original.tag_name().name() == value.tag
        && original_attributes == value.attributes
        && original_text == value.text
    {
        return Ok((value.raw_xml.clone(), false));
    }
    if original.children().any(|node| node.is_element()) {
        return Err(CodecError::NotImplemented(format!(
            "editing nested FCStd value element {} requires a typed serializer",
            value.tag
        )));
    }
    let mut serialized = String::new();
    let mut dropped = false;
    serialized.push('<');
    serialized.push_str(&value.tag);
    for (name, content) in &value.attributes {
        serialized.push(' ');
        serialized.push_str(name);
        serialized.push_str("=\"");
        dropped |= push_xml(&mut serialized, content, XmlPlace::Attribute);
        serialized.push('"');
    }
    match &value.text {
        Some(text) => {
            serialized.push('>');
            dropped |= push_xml(&mut serialized, text, XmlPlace::Content);
            serialized.push_str("</");
            serialized.push_str(&value.tag);
            serialized.push('>');
        }
        None => serialized.push_str("/>"),
    }
    Ok((serialized, dropped))
}

#[cfg(test)]
pub(crate) mod tests;
