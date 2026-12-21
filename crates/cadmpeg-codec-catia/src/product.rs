// SPDX-License-Identifier: Apache-2.0
//! Product structure: the root product and the instances it places.
//!
//! The pool is the largest `7C02` frame of `docs/formats/catia.md` §7.2 that
//! names the root product. When no such frame exists, the pool is the largest
//! frame that names instances. When that framed pool transfers no instance,
//! instances are read from a legacy identity run. Placement bytes are not read.

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{
    ExternalDocument, Occurrence, ProductDefinition, ProductDefinitionKind, Storage,
};

use crate::container::{ExternalReference, V5DocumentKind};
use crate::legacy_entity::{self, LegacyEntityRun};
use crate::loss::CatiaLossCode;
use crate::wire::tokens::compact_atom;

const VOCAB: [&str; 14] = [
    "ASMPRODUCT",
    "PRDREP",
    "PRDBAGREP",
    "_Component",
    "_PartNumber",
    "_RefProduct",
    "_InstanceName",
    "_Position",
    "CONNECTOR",
    "CONNECTION",
    "IsRoot",
    "_Version",
    "_Reps",
    "3DIC",
];

const CLASS_TOKENS: [&str; 14] = [
    "ASMPRODUCT",
    "PRDREP",
    "PRDBAGREP",
    "CONNECTOR",
    "CONNECTION",
    "CONNECTORSFAMILY",
    "ASMGEOMETRY",
    "PUBLISHING",
    "IsRoot",
    "ElecLogTerm",
    "ElecLogicalTermination",
    "ElecCavity",
    "AdaptativeSupport",
    "R15HEADER",
];

const CONSTRAINT_PREFIXES: [&str; 19] = [
    "coincidence",
    "coïncidence",
    "cx_coincidence",
    "surface contact",
    "contact surfacique",
    "cx_surface contact",
    "offset",
    "décalage",
    "fix",
    "fixe",
    "angle",
    "contact linéique",
    "line contact",
    "contact ponctuel",
    "point contact",
    "parallelism",
    "parallélisme",
    "perpendicularity",
    "perpendicularité",
];

const DOCUMENT_EXTENSIONS: [&str; 4] = [".catpart", ".catproduct", ".catshape", ".cgr"];

const IDENTITY_CLASS_NAMES: [&str; 16] = [
    "3DIC",
    "Shape 1",
    "Electrical",
    "plug",
    "ElecLogTerm",
    "ElecLogTermLight",
    "ElecBundleLink",
    "ElecNetworkCnx",
    "ElectricalDiscipline",
    "ElecBundleSegmentExtremity",
    "ElecWireCnx",
    "ElecWireExtremity",
    "ElecMatingCnx",
    "ElecAssCnx",
    "ElecBundleSegmentC",
    "ParameterSet",
];

const TEXT_FIELD_CODE: u16 = 0x1200;

/// Entry bytes the structure scan may walk per input byte.
// resource-cap: MAX_PRODUCT_WALK_BYTES_PER_INPUT_BYTE = 4
const MAX_PRODUCT_WALK_BYTES_PER_INPUT_BYTE: usize = 4;

/// Whether `kind` can carry a product structure pool.
pub(crate) fn admits(kind: V5DocumentKind) -> bool {
    kind == V5DocumentKind::CatProduct
}

/// What a product document contributed to the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProductAdmission {
    /// `kind` is not a product document.
    NotProduct,
    /// A product document whose structure pool was not transferred.
    Unread,
    /// A root name, instances, or both were transferred.
    Transferred {
        /// At least one instance was emitted, so its placement is withheld.
        placed: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Instance {
    name: String,
    part_number: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Structure {
    root_name: Option<String>,
    instances: Vec<Instance>,
}

#[derive(Clone)]
enum Item {
    Text(String),
    Binary,
}

/// Decide the non-part and placement losses for `admission`.
pub(crate) fn record_losses(
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    admission: ProductAdmission,
    kind: V5DocumentKind,
) {
    match admission {
        ProductAdmission::Transferred { placed: true } => {
            losses.push(
                CatiaLossCode::AssemblyPlacementsNotTransferred
                    .note("the product states instance placements this decode does not transfer"),
            );
        }
        ProductAdmission::Transferred { placed: false } => {}
        ProductAdmission::NotProduct | ProductAdmission::Unread if kind.is_non_part() => {
            losses.push(CatiaLossCode::SourceNonPartDocumentKind.note(format!(
                "document kind is {}; the container is not a CATPart",
                kind.as_str()
            )));
        }
        ProductAdmission::NotProduct | ProductAdmission::Unread => {}
    }
}

/// Read a product pool without writing the model.
pub(crate) fn admission(kind: V5DocumentKind, data: &[u8]) -> ProductAdmission {
    if !admits(kind) {
        return ProductAdmission::NotProduct;
    }
    match read(data) {
        Some(structure) => ProductAdmission::Transferred {
            placed: !structure.instances.is_empty(),
        },
        None => ProductAdmission::Unread,
    }
}

/// Transfer `data`'s product pool into `ir` when `kind` admits one.
pub(crate) fn apply(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    kind: V5DocumentKind,
    data: &[u8],
    own_name: Option<&str>,
    references: &[ExternalReference],
) -> Result<ProductAdmission, CodecError> {
    if !admits(kind) {
        return Ok(ProductAdmission::NotProduct);
    }
    let Some(structure) = read(data) else {
        return Ok(ProductAdmission::Unread);
    };
    if !ir
        .model
        .product_definitions
        .iter()
        .any(ProductDefinition::is_root)
    {
        return Ok(ProductAdmission::Unread);
    }
    emit(ctx, ir, &structure, own_name, references)?;
    Ok(ProductAdmission::Transferred {
        placed: !structure.instances.is_empty(),
    })
}

/// Which entry marks a frame as the structure pool.
#[derive(Clone, Copy)]
enum PoolMarker {
    /// `ASMPRODUCT` names the root product.
    Assembly,
    /// `_InstanceName` names instances when the root marker is absent.
    Instance,
}

impl PoolMarker {
    fn token(self) -> &'static str {
        match self {
            PoolMarker::Assembly => "ASMPRODUCT",
            PoolMarker::Instance => "_InstanceName",
        }
    }
}

fn read(data: &[u8]) -> Option<Structure> {
    let framed = framed_read(data);
    if framed
        .as_ref()
        .is_some_and(|structure| !structure.instances.is_empty())
    {
        return framed;
    }
    if let Some(mut identity) = identity_read(data) {
        if identity.root_name.is_none() {
            identity.root_name = framed
                .as_ref()
                .and_then(|structure| structure.root_name.clone());
        }
        return Some(identity);
    }
    framed
}

fn framed_read(data: &[u8]) -> Option<Structure> {
    if let Some(items) = structure_items(data, PoolMarker::Assembly) {
        // This frame is the pool even when its pairing is empty. A second
        // frame is not read in its place.
        return paired(&items);
    }
    let items = structure_items(data, PoolMarker::Instance)?;
    let structure = paired(&items)?;
    (!structure.instances.is_empty()).then_some(structure)
}

fn identity_read(data: &[u8]) -> Option<Structure> {
    let mut best: Option<(usize, Vec<Instance>)> = None;
    for run in legacy_entity::parse_runs(data) {
        let (name_count, instances) = pair_identity_run(data, &run);
        if name_count == 0 || instances.is_empty() {
            continue;
        }
        if best
            .as_ref()
            .is_none_or(|(current, _)| name_count > *current)
        {
            best = Some((name_count, instances));
        }
    }
    best.map(|(_, instances)| Structure {
        root_name: None,
        instances,
    })
}

fn pair_identity_run(data: &[u8], run: &LegacyEntityRun) -> (usize, Vec<Instance>) {
    let identities: Vec<_> = run.identities().collect();
    let mut intervals = Vec::with_capacity(identities.len());
    let mut stored = Vec::new();
    let mut name_count = 0usize;
    for (index, identity) in identities.iter().enumerate() {
        let Some(start) = identity.offset.checked_add(6) else {
            return (0, Vec::new());
        };
        let end = identities
            .get(index + 1)
            .map_or(run.catalog_offset, |next| next.offset);
        if start > end || end > data.len() {
            return (0, Vec::new());
        }
        let refs = identity_reference_names(data, start, end);
        stored.extend(refs.iter().cloned());
        let names = identity_instance_names(data, start, end);
        let Some(next_count) = name_count.checked_add(names.len()) else {
            return (0, Vec::new());
        };
        name_count = next_count;
        intervals.push((refs, names));
    }
    let mut stem_part = BTreeMap::<String, String>::new();
    let mut instances = Vec::new();
    for (index, (_refs, names)) in intervals.iter().enumerate() {
        if names.is_empty() {
            continue;
        }
        let previous = index
            .checked_sub(1)
            .and_then(|prev| intervals.get(prev))
            .and_then(|(prev_refs, _)| prev_refs.last())
            .cloned();
        for name in names {
            let stem = instance_stem(name, dot_shape(name));
            let part = previous
                .clone()
                .or_else(|| stem_part.get(stem).cloned())
                .or_else(|| {
                    stored
                        .iter()
                        .find(|stored_name| stored_name.as_str() == stem)
                        .cloned()
                });
            let Some(part) = part else {
                continue;
            };
            stem_part.insert(stem.to_owned(), part.clone());
            push_instance(&mut instances, name, &part);
        }
    }
    (name_count, instances)
}

fn identity_instance_names(data: &[u8], start: usize, end: usize) -> Vec<String> {
    let mut names = Vec::new();
    let mut pos = start;
    while pos + 4 <= end {
        let Some(opener) = identity_text_opener(data, pos, end) else {
            pos += 1;
            continue;
        };
        if let Some(text) = identity_closed_text(data, pos + opener, end) {
            if (dot_shape(text) || colon_shape(text)) && !is_constraint(text) {
                names.push(text.to_owned());
            }
        }
        pos += opener;
    }
    names
}

fn identity_text_opener(data: &[u8], pos: usize, end: usize) -> Option<usize> {
    let lead = *data.get(pos)?;
    if lead == 0xe8
        && pos + 4 <= end
        && View::u16_le_at(data, pos + 1) == Some(TEXT_FIELD_CODE)
        && data.get(pos + 3) == Some(&0x01)
    {
        return Some(4);
    }
    if lead == 0xe9
        && pos + 5 <= end
        && View::u16_le_at(data, pos + 1) == Some(TEXT_FIELD_CODE)
        && data.get(pos + 4) == Some(&0x01)
    {
        return Some(5);
    }
    None
}

fn identity_closed_text(data: &[u8], payload: usize, end: usize) -> Option<&str> {
    let first = *data.get(payload)?;
    if first == 0 {
        let length = usize::try_from(View::u32_le_at(data, payload + 1)?).ok()?;
        let start = payload.checked_add(5)?;
        return identity_text_value(data, start, length, end);
    }
    let length = usize::from(first).checked_sub(1)?;
    identity_text_value(data, payload + 1, length, end)
}

fn identity_text_value(data: &[u8], start: usize, length: usize, end: usize) -> Option<&str> {
    let value_end = start.checked_add(length)?;
    if length == 0 || value_end >= end || data.get(value_end) != Some(&0xfe) {
        return None;
    }
    let raw = data.get(start..value_end)?;
    let text = std::str::from_utf8(raw).ok()?;
    text.chars()
        .all(|character| !character.is_control() || matches!(character, '\t' | '\n' | '\r'))
        .then_some(text)
}

fn identity_reference_names(data: &[u8], start: usize, end: usize) -> Vec<String> {
    let mut names = Vec::new();
    let mut pos = start;
    while pos + 3 <= end {
        if data.get(pos) != Some(&0xfe) || data.get(pos + 1) != Some(&0x00) {
            pos += 1;
            continue;
        }
        let length_at = pos + 2;
        let Some(&inclusive) = data.get(length_at) else {
            break;
        };
        if (2..=127).contains(&inclusive) {
            let text_len = usize::from(inclusive) - 1;
            if let Some(text) = identity_reference_text(data, length_at + 1, text_len, end) {
                names.push(text.to_owned());
            }
        }
        pos += 1;
    }
    names
}

fn identity_reference_text(data: &[u8], start: usize, length: usize, end: usize) -> Option<&str> {
    let value_end = start.checked_add(length)?;
    if length == 0 || value_end > end {
        return None;
    }
    if value_end < end {
        let after = *data.get(value_end)?;
        if after < 0x80 && !matches!(after, 0x00 | 0x01 | 0x04) {
            return None;
        }
    }
    let raw = data.get(start..value_end)?;
    let text = std::str::from_utf8(raw).ok()?;
    let text = stated_text(text)?;
    if is_token(text)
        || is_class(text)
        || is_constraint(text)
        || IDENTITY_CLASS_NAMES.contains(&text)
    {
        return None;
    }
    text.chars()
        .all(|character| !character.is_control() || matches!(character, '\t' | '\n' | '\r'))
        .then_some(text)
}

fn paired(items: &[Item]) -> Option<Structure> {
    let (root_name, instances) = pair(items);
    (root_name.is_some() || !instances.is_empty()).then_some(Structure {
        root_name,
        instances,
    })
}

fn structure_items(data: &[u8], marker: PoolMarker) -> Option<Vec<Item>> {
    let mut allowance = data
        .len()
        .checked_mul(MAX_PRODUCT_WALK_BYTES_PER_INPUT_BYTE)
        .unwrap_or(data.len());
    let mut enclosing_end = 0usize;
    let mut best: Option<(usize, Vec<Item>)> = None;
    for pos in memchr::memchr_iter(0x7c, data) {
        if pos < enclosing_end || allowance == 0 {
            continue;
        }
        if data.get(pos + 1) != Some(&0x02) {
            continue;
        }
        let Some(end) = frame_end(data, pos) else {
            continue;
        };
        let Some(items) = parse_frame(data, pos, end, &mut allowance) else {
            continue;
        };
        enclosing_end = end;
        if !is_structure_pool(&items, marker) {
            continue;
        }
        let count = items.len();
        if best.as_ref().is_none_or(|(len, _)| count > *len) {
            best = Some((count, items));
        }
    }
    best.map(|(_, items)| items)
}

fn frame_end(data: &[u8], pos: usize) -> Option<usize> {
    let total_len = usize::try_from(View::u32_le_at(data, pos.checked_add(2)?)?).ok()?;
    let end = pos.checked_add(total_len)?;
    (total_len >= 8 && end <= data.len()).then_some(end)
}

fn parse_frame(data: &[u8], pos: usize, end: usize, allowance: &mut usize) -> Option<Vec<Item>> {
    let (declared_count, mut at) = compact_atom(data, pos.checked_add(6)?)?;
    let entry_count = usize::try_from(declared_count.checked_sub(1)?).ok()?;
    if entry_count > end.checked_sub(at)? {
        return None;
    }
    let mut items = Vec::with_capacity(entry_count);
    for _ in 0..entry_count {
        let (value_len, header_len) = entry_header(data, at)?;
        let next = at
            .checked_add(header_len)?
            .checked_add(value_len)
            .filter(|next| *next <= end)?;
        let walked = next.checked_sub(at)?;
        if *allowance < walked {
            *allowance = 0;
            return None;
        }
        *allowance -= walked;
        let raw = data.get(at + header_len..next)?;
        items.push(decode_entry(raw));
        at = next;
    }
    (at == end).then_some(items)
}

fn entry_header(data: &[u8], at: usize) -> Option<(usize, usize)> {
    match *data.get(at)? {
        0 => Some((usize::try_from(View::u32_le_at(data, at + 1)?).ok()?, 5)),
        len => Some((usize::from(len).checked_sub(1)?, 1)),
    }
}

fn decode_entry(raw: &[u8]) -> Item {
    if raw
        .iter()
        .all(|byte| *byte == b'\n' || (0x20..0x7f).contains(byte) || *byte >= 0x80)
    {
        if let Ok(text) = std::str::from_utf8(raw) {
            return Item::Text(text.to_owned());
        }
    }
    Item::Binary
}

fn is_structure_pool(items: &[Item], marker: PoolMarker) -> bool {
    // The structure records follow the source-schema catalog prefix in the
    // same frame. A part file's catalog is not read: only a product document
    // reaches this gate. A frame with neither marker is a catalog of other
    // names and is not a structure pool.
    let vocab = items
        .iter()
        .filter(|item| item_text(item).is_some_and(|text| VOCAB.contains(&text)))
        .count();
    vocab >= 2
        && items
            .iter()
            .any(|item| item_text(item) == Some(marker.token()))
}

fn pair(items: &[Item]) -> (Option<String>, Vec<Instance>) {
    let mut consumed = vec![false; items.len()];
    let mut instances = Vec::new();
    for index in 0..items.len() {
        if !is_marker(items, index) {
            continue;
        }
        if index >= 2 && item_text(&items[index - 2]) == Some("_DescriptionInst") {
            let part_number = description_part_number(items, index);
            let name = description_name(items, index);
            let follower_named = item_text(&items[index - 1])
                .is_some_and(|entry| !colon_shape(entry) && !dot_shape(entry))
                && items.get(index + 1).and_then(stated_name).is_some();
            if let Some(name) = name.filter(|name| !is_constraint(name)) {
                push_instance(&mut instances, name, part_number);
            }
            consumed[index - 1] = true;
            if follower_named {
                consumed[index + 1] = true;
            }
        } else if index > 0 && index + 1 < items.len() {
            let (prev, next) = (&items[index - 1], &items[index + 1]);
            if let (Some(part_number), Some(name)) = (item_text(prev), item_text(next)) {
                if !is_token(part_number)
                    && !is_token(name)
                    && !is_class(part_number)
                    && !part_number.is_empty()
                    && !name.is_empty()
                {
                    if !is_constraint(name) {
                        push_instance(&mut instances, name, part_number);
                    }
                    consumed[index - 1] = true;
                    consumed[index + 1] = true;
                }
            }
        }
    }
    for index in 0..items.len() {
        if consumed[index] {
            continue;
        }
        let Some(name) = item_text(&items[index]) else {
            continue;
        };
        let dotted = dot_shape(name);
        let colon = colon_shape(name);
        if (!dotted && !colon) || is_constraint(name) {
            continue;
        }
        if index > 0 && item_text(&items[index - 1]) == Some("ASMPRODUCT") {
            continue;
        }
        let stem = instance_stem(name, dotted);
        let part_number = index
            .checked_sub(1)
            .and_then(|prev| item_text(&items[prev]))
            .filter(|prev| !is_token(prev) && !is_class(prev) && *prev == stem)
            .unwrap_or(stem);
        push_instance(&mut instances, name, part_number);
        if colon {
            if let Some(next) = items.get(index + 1).and_then(item_text) {
                if underscore_shape(next) {
                    consumed[index + 1] = true;
                }
            }
        }
    }
    let root_name = items.windows(2).find_map(|pair| {
        if item_text(&pair[0]) == Some("ASMPRODUCT") {
            stated_name(&pair[1]).map(str::to_owned)
        } else {
            None
        }
    });
    (root_name, instances)
}

fn is_marker(items: &[Item], index: usize) -> bool {
    item_text(&items[index]) == Some("_InstanceName")
        || (item_text(&items[index]) == Some("")
            && items
                .get(index + 1)
                .and_then(item_text)
                .is_some_and(dot_shape))
}

fn description_part_number(items: &[Item], index: usize) -> &str {
    if let Some(part_number) = index.checked_sub(3).and_then(|at| items.get(at)) {
        if let Some(part_number) = stated_name(part_number) {
            return part_number;
        }
    }
    let previous = item_text(&items[index - 1]).unwrap_or("");
    previous.split_once(':').map_or(previous, |(stem, _)| stem)
}

fn description_name(items: &[Item], index: usize) -> Option<&str> {
    let previous = item_text(&items[index - 1])?;
    if colon_shape(previous) || dot_shape(previous) {
        return Some(previous);
    }
    items
        .get(index + 1)
        .and_then(stated_name)
        .or(Some(previous))
}

fn push_instance(instances: &mut Vec<Instance>, name: &str, part_number: &str) {
    let Some(name) = stated_text(name) else {
        return;
    };
    let part_number = stated_text(part_number).unwrap_or(name).to_owned();
    instances.push(Instance {
        name: name.to_owned(),
        part_number,
    });
}

fn emit(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    structure: &Structure,
    own_name: Option<&str>,
    references: &[ExternalReference],
) -> Result<(), CodecError> {
    let mut prototypes = BTreeMap::<String, ProductDefinitionId>::new();
    let mut occurrence_ids = Vec::with_capacity(structure.instances.len());
    for (index, instance) in structure.instances.iter().enumerate() {
        let prototype = match prototypes.get(&stem(&instance.part_number)) {
            Some(id) => id.clone(),
            None => {
                ctx.charge_entities(1, "catia product document")?;
                let ordinal = u32::try_from(prototypes.len())
                    .map_err(|_| CodecError::malformed("product document ordinal overflow"))?;
                let id = ProductDefinitionId::compose(
                    &cadmpeg_ir::identity_namespace!("catia", "product", "document"),
                    ordinal,
                );
                let mut definition = ProductDefinition::new(
                    id.clone(),
                    Storage::External(linked_document(&instance.part_number, own_name, references)),
                );
                definition.part_number = NonBlankString::new(instance.part_number.clone())
                    .map(|value| value.as_str().to_owned());
                definition.kind = linked_kind(&instance.part_number, own_name, references);
                prototypes.insert(stem(&instance.part_number), id.clone());
                ir.model.product_definitions.push(definition);
                id
            }
        };
        ctx.charge_entities(1, "catia product occurrence")?;
        let ordinal = u32::try_from(index)
            .map_err(|_| CodecError::malformed("product occurrence ordinal overflow"))?;
        let id = OccurrenceId::compose(
            &cadmpeg_ir::identity_namespace!("catia", "product", "occurrence"),
            ordinal,
        );
        let mut occurrence = Occurrence::new(id.clone(), prototype, None);
        occurrence.name = Some(instance.name.clone());
        ir.model.occurrences.push(occurrence);
        occurrence_ids.push(id);
    }
    let Some(root) = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.is_root())
    else {
        return Ok(());
    };
    root.kind = Some(ProductDefinitionKind::Assembly);
    if structure.root_name.is_some() {
        root.source_name.clone_from(&structure.root_name);
    }
    if let Some(own) = own_name {
        if let Storage::File { document, .. } = &mut root.storage {
            document.path = NonBlankString::new(own);
        }
    }
    root.occurrences.extend(occurrence_ids);
    Ok(())
}

/// The external document an instance's part number names.
///
/// The file's own save-time name is never the path. A stem is a document
/// identity, not a path.
fn linked_document(
    part_number: &str,
    own_name: Option<&str>,
    references: &[ExternalReference],
) -> ExternalDocument {
    let own = own_name.map(stem);
    let wanted = stem(part_number);
    let mut path = None;
    for reference in references {
        let target = stem(&reference.target);
        if target == wanted && own.as_ref() != Some(&target) {
            path = Some(reference.target.clone());
            break;
        }
    }
    if path.is_none() {
        let filename = known_filename(part_number);
        let filename_stem = filename.map(stem);
        if filename.is_some() && own != filename_stem {
            path = filename.map(str::to_owned);
        }
    }
    ExternalDocument {
        path: path.and_then(NonBlankString::new),
        document_id: NonBlankString::new(part_number),
        ..ExternalDocument::default()
    }
}

fn linked_kind(
    part_number: &str,
    own_name: Option<&str>,
    references: &[ExternalReference],
) -> Option<ProductDefinitionKind> {
    linked_document(part_number, own_name, references)
        .path
        .as_ref()
        .and_then(|path| definition_kind(path.as_str()))
}

fn definition_kind(filename: &str) -> Option<ProductDefinitionKind> {
    let lower = filename.to_ascii_lowercase();
    if lower.ends_with(".catpart") {
        Some(ProductDefinitionKind::Part)
    } else if lower.ends_with(".catproduct") {
        Some(ProductDefinitionKind::Assembly)
    } else {
        None
    }
}

fn item_text(item: &Item) -> Option<&str> {
    match item {
        Item::Text(text) => Some(text),
        Item::Binary => None,
    }
}

fn stated_name(item: &Item) -> Option<&str> {
    let text = item_text(item)?;
    stated_text(text).filter(|text| !is_token(text) && !is_class(text))
}

fn stated_text(text: &str) -> Option<&str> {
    text.chars()
        .any(|character| !character.is_whitespace())
        .then_some(text)
}

fn is_token(text: &str) -> bool {
    text.starts_with('_')
}

fn is_class(text: &str) -> bool {
    CLASS_TOKENS.contains(&text)
}

fn is_constraint(name: &str) -> bool {
    if !dot_shape(name) {
        return false;
    }
    let prefix = name
        .split_once('.')
        .map_or(name, |(prefix, _)| prefix)
        .trim()
        .to_lowercase();
    CONSTRAINT_PREFIXES
        .iter()
        .any(|constraint| prefix.starts_with(constraint))
}

fn dot_shape(text: &str) -> bool {
    numbered_shape(text, '.')
}

fn colon_shape(text: &str) -> bool {
    numbered_shape(text, ':')
}

fn underscore_shape(text: &str) -> bool {
    numbered_shape(text, '_')
}

fn numbered_shape(text: &str, separator: char) -> bool {
    let Some((stem, suffix)) = text.rsplit_once(separator) else {
        return false;
    };
    !stem.is_empty()
        && (1..=4).contains(&suffix.len())
        && suffix.bytes().all(|byte| byte.is_ascii_digit())
}

fn instance_stem(name: &str, dotted: bool) -> &str {
    let separator = if dotted { '.' } else { ':' };
    name.rsplit_once(separator).map_or(name, |(stem, _)| stem)
}

fn stem(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let lower = base.to_lowercase();
    DOCUMENT_EXTENSIONS
        .iter()
        .find_map(|extension| lower.strip_suffix(extension))
        .unwrap_or(&lower)
        .to_owned()
}

fn known_filename(name: &str) -> Option<&str> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let lower = base.to_ascii_lowercase();
    DOCUMENT_EXTENSIONS
        .iter()
        .any(|extension| lower.ends_with(extension))
        .then_some(name)
}

#[cfg(test)]
mod tests;
