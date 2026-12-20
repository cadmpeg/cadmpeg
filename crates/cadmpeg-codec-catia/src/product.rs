// SPDX-License-Identifier: Apache-2.0
//! Framed product structure: the root product and its instances.
//!
//! The pool is the largest `7C02` frame of `docs/formats/catia.md` §7.2.
//! A position matrix is read from the one position object whose class-tail link
//! occurs in exactly one instance suffix. The occurrence does not receive it.

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{
    ExternalDocument, Occurrence, ProductDefinition, ProductDefinitionKind, Storage,
};
use cadmpeg_ir::transform::Transform;

use crate::container::{ExternalReference, V5DocumentKind};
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
        /// An instance was transferred and its placement was not emitted.
        placed: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
struct Instance {
    name: String,
    part_number: String,
    /// Bound rigid position. Present in tests; the occurrence does not receive it.
    #[cfg(test)]
    transform: Option<Transform>,
}

#[derive(Debug, Clone, PartialEq)]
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
            placed: placements_withheld(&structure),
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
        placed: placements_withheld(&structure),
    })
}

fn placements_withheld(structure: &Structure) -> bool {
    !structure.instances.is_empty()
}

fn read(data: &[u8]) -> Option<Structure> {
    let items = structure_items(data)?;
    let (root_name, mut instances) = pair(&items);
    if root_name.is_none() && instances.is_empty() {
        return None;
    }
    attach_placements(data, &items, &mut instances);
    Some(Structure {
        root_name,
        instances,
    })
}

fn structure_items(data: &[u8]) -> Option<Vec<Item>> {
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
        if !is_structure_pool(&items) {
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

fn is_structure_pool(items: &[Item]) -> bool {
    // The structure records follow the source-schema catalog prefix in the
    // same frame. A part file's catalog is not read: only a product document
    // reaches this gate.
    let vocab = items
        .iter()
        .filter(|item| item_text(item).is_some_and(|text| VOCAB.contains(&text)))
        .count();
    vocab >= 2
        && items
            .iter()
            .any(|item| item_text(item) == Some("ASMPRODUCT"))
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
        #[cfg(test)]
        transform: None,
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

/// Copy a proven position matrix onto the one occurrence that names its instance.
fn attach_placements(data: &[u8], items: &[Item], instances: &mut [Instance]) {
    if instances.is_empty() {
        return;
    }
    let Some(name_ord) = items
        .iter()
        .position(|item| item_text(item) == Some("_InstanceName"))
    else {
        return;
    };
    let Some(position_ord) = items
        .iter()
        .position(|item| item_text(item) == Some("_Position"))
    else {
        return;
    };
    let mut owners: Vec<(String, Vec<u32>)> = Vec::new();
    let mut positions: Vec<(u32, Transform)> = Vec::new();
    let mut at = 0;
    while at + 6 < data.len() {
        let Some(frame) = product_frame(data, at) else {
            at += 1;
            continue;
        };
        if let Some(name) = instance_name(frame.value, items, name_ord) {
            if instances.iter().any(|instance| instance.name == name) {
                owners.push((name, wide_refs(frame.suffix)));
            }
        }
        if let Some(link) = position_link(frame.suffix) {
            if let Some(transform) = position_transform(frame.value, position_ord) {
                positions.push((link, transform));
            }
        }
        at = frame.end;
    }
    let mut placed: BTreeMap<String, Option<Transform>> = BTreeMap::new();
    let mut links: BTreeMap<u32, Vec<Transform>> = BTreeMap::new();
    for (link, transform) in positions {
        links.entry(link).or_default().push(transform);
    }
    for (link, transforms) in links {
        let [transform] = transforms.as_slice() else {
            continue;
        };
        let mut names = Vec::new();
        for (name, refs) in &owners {
            if refs.contains(&link) {
                names.push(name.clone());
            }
        }
        let [name] = names.as_slice() else {
            continue;
        };
        placed
            .entry(name.clone())
            .and_modify(|slot| *slot = None)
            .or_insert(Some(*transform));
    }
    let unique: Vec<usize> = instances
        .iter()
        .enumerate()
        .filter(|(_, instance)| {
            instances
                .iter()
                .filter(|other| other.name == instance.name)
                .count()
                == 1
        })
        .map(|(index, _)| index)
        .collect();
    for index in unique {
        if let Some(Some(transform)) = placed.get(&instances[index].name) {
            #[cfg(test)]
            {
                instances[index].transform = Some(*transform);
            }
            #[cfg(not(test))]
            {
                // discarded-value: the bound matrix is not an occurrence placement; its orientation is not identified
                let _ = transform;
            }
        }
    }
}

struct ProductFrame<'a> {
    end: usize,
    suffix: &'a [u8],
    value: &'a [u8],
}

/// One length-closed nested `7C05` record. The suffix is empty when it has no `EA` identity.
fn product_frame(data: &[u8], pos: usize) -> Option<ProductFrame<'_>> {
    if data.get(pos..pos + 2) != Some(&[0x7c, 0x05]) {
        return None;
    }
    let total = usize::try_from(View::u32_le_at(data, pos + 2)?).ok()?;
    let end = pos.checked_add(total)?;
    if total < 19 || end > data.len() || data.get(pos + 6).is_some_and(|lead| *lead > 0x02) {
        return None;
    }
    if data.get(pos + 7..pos + 9) != Some(&[0x7c, 0x06]) {
        return None;
    }
    let definition_len = usize::try_from(View::u32_le_at(data, pos + 9)?).ok()?;
    let definition_end = pos.checked_add(7)?.checked_add(definition_len)?;
    if definition_len < 11 || definition_end > end {
        return None;
    }
    if data.get(definition_end..definition_end + 2) != Some(&[0x7c, 0x07]) {
        return None;
    }
    let value_len = usize::try_from(View::u32_le_at(data, definition_end + 2)?).ok()?;
    let value_end = definition_end.checked_add(value_len)?;
    if value_len < 6 || value_end > end {
        return None;
    }
    let definition = data.get(pos + 13..definition_end)?;
    let value = data.get(definition_end + 6..value_end)?;
    Some(ProductFrame {
        end,
        suffix: definition_suffix(definition).unwrap_or(&[]),
        value,
    })
}

fn definition_suffix(definition: &[u8]) -> Option<&[u8]> {
    let mut at = 0;
    while at < definition.len() {
        match definition[at] {
            0xfe if definition.get(at + 1) == Some(&0xf6) && at + 18 <= definition.len() => {
                at += 18;
            }
            0x32 if at + 5 <= definition.len() => at += 5,
            0xea if at + 5 <= definition.len() => {
                let id = View::u32_le_at(definition, at + 1)?;
                if id != 0 {
                    return Some(&definition[at + 5..]);
                }
                at += 1;
            }
            _ => at += 1,
        }
    }
    None
}

/// Wide references in a definition suffix. An `FE F6` field is eighteen bytes.
fn wide_refs(suffix: &[u8]) -> Vec<u32> {
    let mut refs = Vec::new();
    let mut at = 0;
    while at < suffix.len() {
        if suffix[at] == 0xfe && suffix.get(at + 1) == Some(&0xf6) && at + 18 <= suffix.len() {
            at += 18;
            continue;
        }
        if suffix[at] == 0x80 && at + 5 <= suffix.len() {
            if let Some(link) = View::u32_le_at(suffix, at + 1) {
                refs.push(link);
            }
            at += 5;
            continue;
        }
        at += 1;
    }
    refs
}

/// Class tail of a position object: `80 <link> 02 FD 83` or `<prefix> 80 <link> 03 83`.
fn position_link(suffix: &[u8]) -> Option<u32> {
    let n = suffix.len();
    if n >= 8
        && suffix[n - 1] == 0x83
        && suffix[n - 8] == 0x80
        && suffix[n - 3] == 0x02
        && suffix[n - 2] == 0xfd
    {
        return View::u32_le_at(suffix, n - 7);
    }
    if n >= 8 && suffix[n - 1] == 0x83 && suffix[n - 7] == 0x80 && suffix[n - 2] == 0x03 {
        return View::u32_le_at(suffix, n - 6);
    }
    None
}

fn instance_name(value: &[u8], items: &[Item], name_ord: usize) -> Option<String> {
    for (ordinal, raw) in attribute_chunks(value) {
        if ordinal != name_ord {
            continue;
        }
        let Some(at) = raw.windows(2).position(|mark| mark == [0xe8, 0xc0]) else {
            continue;
        };
        if raw.get(at + 3) != Some(&0x37) || at + 4 >= raw.len() {
            continue;
        }
        if at + 5 < raw.len() && raw[at + 5] != 0xfe {
            continue;
        }
        let Some(selector) = raw.get(at + 4).copied() else {
            continue;
        };
        if selector < 0x34 {
            continue;
        }
        let Some(text) = items.get(usize::from(selector - 0x34)).and_then(item_text) else {
            continue;
        };
        if let Some(name) = stated_text(text) {
            if !is_token(name) && !is_class(name) && !is_constraint(name) {
                return Some(name.to_owned());
            }
        }
    }
    None
}

fn position_transform(value: &[u8], position_ord: usize) -> Option<Transform> {
    for (ordinal, raw) in attribute_chunks(value) {
        if ordinal != position_ord {
            continue;
        }
        let Some(at) = raw.windows(2).position(|mark| mark == [0x8d, 0x81]) else {
            continue;
        };
        let Some((coefficients, next)) = read_coefficients(raw, at + 2) else {
            continue;
        };
        if next != raw.len() {
            continue;
        }
        if let Some(transform) = rigid_transform(&coefficients) {
            return Some(transform);
        }
    }
    None
}

fn attribute_chunks(value: &[u8]) -> Vec<(usize, &[u8])> {
    let mut chunks = Vec::new();
    let mut at = 0;
    while at < value.len() {
        if value[at] == 0xfe {
            at += 1;
            continue;
        }
        let Some((ordinal, next)) = attribute_id(value, at) else {
            break;
        };
        let mut cursor = next;
        while cursor < value.len() {
            if value[cursor] == 0xe6 && cursor + 9 <= value.len() {
                cursor += 9;
                continue;
            }
            if value[cursor] == 0xfe {
                chunks.push((ordinal, &value[next..cursor]));
                at = cursor + 1;
                break;
            }
            cursor += 1;
        }
        if cursor >= value.len() {
            chunks.push((ordinal, &value[next..]));
            break;
        }
    }
    chunks
}

fn attribute_id(value: &[u8], at: usize) -> Option<(usize, usize)> {
    if value.get(at) == Some(&0x32) && at + 5 <= value.len() {
        let ordinal = usize::try_from(View::u32_le_at(value, at + 1)?).ok()?;
        return Some((ordinal, at + 5));
    }
    let byte = *value.get(at)?;
    if byte < 0x34 {
        return None;
    }
    Some((usize::from(byte - 0x34), at + 1))
}

fn read_coefficients(data: &[u8], mut at: usize) -> Option<([f64; 12], usize)> {
    let mut coefficients = [0.0; 12];
    for coefficient in &mut coefficients {
        match *data.get(at)? {
            0xe8 => {
                *coefficient = 0.0;
                at += 1;
            }
            0xe7 => {
                *coefficient = 1.0;
                at += 1;
            }
            0xe9 => {
                *coefficient = -1.0;
                at += 1;
            }
            0xe6 => {
                let value = View::f64_le_at(data, at + 1)?;
                if !value.is_finite() {
                    return None;
                }
                *coefficient = value;
                at += 9;
            }
            _ => return None,
        }
    }
    Some((coefficients, at))
}

fn rigid_transform(coefficients: &[f64; 12]) -> Option<Transform> {
    let transform = Transform::affine([
        [
            coefficients[0],
            coefficients[1],
            coefficients[2],
            coefficients[9],
        ],
        [
            coefficients[3],
            coefficients[4],
            coefficients[5],
            coefficients[10],
        ],
        [
            coefficients[6],
            coefficients[7],
            coefficients[8],
            coefficients[11],
        ],
    ])?;
    transform.is_proper_rigid().then_some(transform)
}

#[cfg(test)]
mod tests;
