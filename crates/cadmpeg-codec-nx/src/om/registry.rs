// SPDX-License-Identifier: Apache-2.0
//! NX OM registry-token framing.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{FieldDefinition, TypeDefinition};
use cadmpeg_core::CodecError;
use std::num::{NonZeroU32, NonZeroUsize};

const FIELD_START_PROBE_LIMIT: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RegistryTokenForm {
    Direct,
    Compact,
    /// `90`, `a0..af`, or `f1` followed by a big-endian `u16`, with a
    /// one-based decoded value.
    Wide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RegistryToken(RegistryValue);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RegistryValue {
    Direct(u8),
    Compact(u16),
    Wide(u32),
}

impl RegistryToken {
    pub(crate) fn value(self) -> u32 {
        match self.0 {
            RegistryValue::Direct(value) => u32::from(value),
            RegistryValue::Compact(value) => u32::from(value),
            RegistryValue::Wide(value) => value,
        }
    }

    fn form(self) -> RegistryTokenForm {
        match self.0 {
            RegistryValue::Direct(_) => RegistryTokenForm::Direct,
            RegistryValue::Compact(_) => RegistryTokenForm::Compact,
            RegistryValue::Wide(_) => RegistryTokenForm::Wide,
        }
    }

    pub(crate) fn width(self) -> usize {
        match self.form() {
            RegistryTokenForm::Direct => 1,
            RegistryTokenForm::Compact => 2,
            RegistryTokenForm::Wide => 3,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ClassRegistryLayout {
    pub(crate) storage_code: RegistryToken,
    pub(crate) base_class: Option<NonZeroU32>,
    pub(crate) schema_fingerprint: [u8; 8],
    pub(crate) reference: NonZeroU32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FieldRegistryLayout {
    pub(crate) storage_code: RegistryToken,
    pub(crate) owner_class: NonZeroU32,
}

pub(super) struct TypeRegistry<'a> {
    pub(super) definitions: Vec<TypeDefinition<'a>>,
    pub(super) field_start: usize,
    pub(super) field_owner_count: Option<NonZeroUsize>,
}

#[derive(Debug, Clone, Copy)]
struct RegistryDeclaration<'a> {
    offset: usize,
    name: &'a str,
}

impl RegistryDeclaration<'_> {
    fn name_end(self) -> Option<usize> {
        self.offset.checked_add(1)?.checked_add(self.name.len())
    }
}

pub(crate) fn registry_token_at(tail: &[u8], offset: usize) -> Option<RegistryToken> {
    let prefix = *tail.get(offset)?;
    let width = super::state_index::index_token_width(prefix)?;
    let value = match width {
        1 => RegistryValue::Direct(prefix),
        2 => {
            let next = u16::from(*tail.get(offset.checked_add(1)?)?);
            let base = (u16::from(prefix & 0x0f) << 8) | next;
            RegistryValue::Compact(base.checked_add(1)?)
        }
        3 => {
            let high = u32::from(*tail.get(offset.checked_add(1)?)?);
            let low = u32::from(*tail.get(offset.checked_add(2)?)?);
            RegistryValue::Wide(
                ((u32::from(prefix & 0x0f) << 16) | (high << 8) | low).checked_add(1)?,
            )
        }
        _ => return None,
    };
    Some(RegistryToken(value))
}

pub(crate) fn class_registry_layout(tail: &[u8]) -> Option<ClassRegistryLayout> {
    let (layout, end) = class_registry_layout_at(tail, 0, tail.len())?;
    (end == tail.len()).then_some(layout)
}

pub(crate) fn field_registry_layout(tail: &[u8]) -> Option<FieldRegistryLayout> {
    field_registry_layout_at(tail).map(|(layout, _)| layout)
}

fn field_registry_layout_at(tail: &[u8]) -> Option<(FieldRegistryLayout, usize)> {
    let storage_code = registry_token_at(tail, 0)?;
    let owner = registry_token_at(tail, storage_code.width())?;
    let end = storage_code.width().checked_add(owner.width())?;
    Some((
        FieldRegistryLayout {
            storage_code,
            owner_class: NonZeroU32::new(owner.value())?,
        },
        end,
    ))
}

fn registry_declaration_at<'a>(
    bytes: &'a [u8],
    at: usize,
    end: usize,
    prefix: &[u8],
) -> Option<RegistryDeclaration<'a>> {
    let declared = usize::from(*bytes.get(at)?);
    let name_len = declared.checked_sub(1)?;
    if name_len == 0 {
        return None;
    }
    let name_start = at.checked_add(1)?;
    let name_end = name_start.checked_add(name_len)?;
    let raw = bytes.get(name_start..name_end)?;
    if name_end >= end
        || !raw.starts_with(prefix)
        || !raw.iter().all(|byte| (0x20..0x7f).contains(byte))
    {
        return None;
    }
    Some(RegistryDeclaration {
        offset: at,
        name: std::str::from_utf8(raw).ok()?,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReferenceDeclaration<'a> {
    pub(crate) offset: usize,
    pub(crate) name: &'a str,
    pub(crate) code: u8,
}

pub(crate) fn reference_declarations(preclass: &[u8]) -> Option<Vec<ReferenceDeclaration<'_>>> {
    let mut end = preclass.len().checked_sub(1)?;
    if preclass.get(end) != Some(&0x01) {
        return None;
    }

    let mut declarations = Vec::new();
    loop {
        let span = end.min(256);
        let start = end.checked_sub(span)?;
        let mut candidate = None;
        for at in start..end {
            let Some(declaration) = registry_declaration_at(preclass, at, end, b"UGS::") else {
                continue;
            };
            let Some(name_end) = declaration.name_end() else {
                continue;
            };
            if name_end.checked_add(1) != Some(end) {
                continue;
            }
            if candidate.replace((declaration, name_end)).is_some() {
                return None;
            }
        }
        let Some((declaration, name_end)) = candidate else {
            break;
        };
        declarations.push(ReferenceDeclaration {
            offset: declaration.offset,
            name: declaration.name,
            code: *preclass.get(name_end)?,
        });
        end = declaration.offset;
    }
    if declarations.is_empty() {
        return None;
    }
    declarations.reverse();

    Some(declarations)
}

fn class_registry_layout_at(
    bytes: &[u8],
    at: usize,
    end: usize,
) -> Option<(ClassRegistryLayout, usize)> {
    let storage_code = registry_token_at(bytes.get(at..end)?, 0)?;
    let base_at = at.checked_add(storage_code.width())?;
    let base = registry_token_at(bytes.get(base_at..end)?, 0)?;
    let fingerprint_at = base_at.checked_add(base.width())?;
    let fingerprint_end = fingerprint_at.checked_add(8)?;
    let fingerprint = bytes
        .get(fingerprint_at..fingerprint_end)?
        .try_into()
        .ok()?;
    let reference_at = fingerprint_end;
    let reference = registry_token_at(bytes.get(reference_at..end)?, 0)?;
    let tail_end = reference_at.checked_add(reference.width())?;
    Some((
        ClassRegistryLayout {
            storage_code,
            base_class: NonZeroU32::new(base.value()),
            schema_fingerprint: fingerprint,
            reference: NonZeroU32::new(reference.value())?,
        },
        tail_end,
    ))
}

fn complete_type_registry_at(bytes: &[u8], first: usize, end: usize) -> Option<TypeRegistry<'_>> {
    let mut at = first;
    loop {
        let declaration = registry_declaration_at(bytes, at, end, b"UGS::")?;
        at = declaration.name_end()?.checked_add(1)?;
        match bytes.get(at) {
            Some(0x01) => {
                at = at.checked_add(1)?;
                break;
            }
            Some(_) if registry_declaration_at(bytes, at, end, b"UGS::").is_some() => {}
            _ => return None,
        }
    }

    let mut definitions = Vec::new();
    loop {
        if let Some(field_start) = field_registry_start(bytes, at, end) {
            return Some(TypeRegistry {
                field_owner_count: NonZeroUsize::new(definitions.len()),
                definitions,
                field_start,
            });
        }
        let declaration = registry_declaration_at(bytes, at, end, b"UGS::")?;
        let name_end = declaration.name_end()?;
        let (_, tail_end) = class_registry_layout_at(bytes, name_end, end)?;
        let registry_tail = bytes.get(name_end..tail_end)?;
        definitions.push(TypeDefinition {
            offset: declaration.offset,
            name: declaration.name,
            registry_tail,
        });
        at = tail_end;
        if field_registry_start(bytes, at, end).is_none()
            && registry_declaration_at(bytes, at, end, b"UGS::").is_none()
        {
            return None;
        }
    }
}

fn field_registry_start(bytes: &[u8], at: usize, end: usize) -> Option<usize> {
    if bytes.get(at) == Some(&0x02) {
        return at.checked_add(1);
    }
    if registry_declaration_at(bytes, at, end, b"UGS::").is_some() {
        return None;
    }
    (0..=1).find_map(|gap| {
        let candidate = at.checked_add(gap)?;
        if registry_declaration_at(bytes, candidate, end, b"UGS::").is_some() {
            return None;
        }
        let probe_end = candidate.checked_add(FIELD_START_PROBE_LIMIT)?.min(end);
        for probe in candidate..probe_end {
            if registry_declaration_at(bytes, probe, end, b"UGS::").is_some() {
                return None;
            }
            if registry_declaration_at(bytes, probe, end, b"m_").is_some() {
                return Some(probe);
            }
        }
        None
    })
}

pub(super) fn type_registry(bytes: &[u8], start: usize, end: usize) -> TypeRegistry<'_> {
    for at in start..end {
        if registry_declaration_at(bytes, at, end, b"UGS::").is_some() {
            if let Some(registry) = complete_type_registry_at(bytes, at, end) {
                return registry;
            }
        }
    }

    let definitions = legacy_type_definitions(bytes, start, end);
    let field_start = definitions.last().map_or(start, |definition| {
        definition
            .offset
            .checked_add(definition.name.len())
            .and_then(|pos| pos.checked_add(2))
            .unwrap_or(end)
    });
    TypeRegistry {
        definitions,
        field_start,
        field_owner_count: None,
    }
}

fn legacy_type_definitions(bytes: &[u8], start: usize, end: usize) -> Vec<TypeDefinition<'_>> {
    let mut out = Vec::new();
    let mut at = start;
    while at < end {
        if let Some(declaration) = registry_declaration_at(bytes, at, end, b"UGS::") {
            let Some(name_end) = declaration.name_end() else {
                break;
            };
            let Some(registry_tail) = bytes.get(name_end..=name_end) else {
                break;
            };
            out.push(TypeDefinition {
                offset: declaration.offset,
                name: declaration.name,
                registry_tail,
            });
            let Some(next) = name_end.checked_add(1) else {
                break;
            };
            at = next;
        } else {
            let Some(next) = at.checked_add(1) else {
                break;
            };
            at = next;
        }
    }
    if let Some(last) = out.len().checked_sub(1) {
        for index in 0..last {
            let Some(tail_start) = out[index]
                .offset
                .checked_add(out[index].name.len())
                .and_then(|pos| pos.checked_add(1))
            else {
                break;
            };
            let Some(tail_end) = index
                .checked_add(1)
                .and_then(|next| out.get(next))
                .map(|next| next.offset)
            else {
                break;
            };
            if let Some(tail) = bytes.get(tail_start..tail_end) {
                out[index].registry_tail = tail;
            }
        }
    }
    out
}

pub(super) fn field_definitions(
    bytes: &[u8],
    start: usize,
    end: usize,
    owner_count: Option<NonZeroUsize>,
) -> Result<Vec<FieldDefinition<'_>>, CodecError> {
    if start > end {
        return Err(CodecError::Malformed(
            "NX field search offset overflow".into(),
        ));
    }
    Ok(all_field_definitions(bytes, start, end, owner_count))
}

pub(super) fn all_field_definitions(
    bytes: &[u8],
    start: usize,
    end: usize,
    owner_count: Option<NonZeroUsize>,
) -> Vec<FieldDefinition<'_>> {
    let mut out = Vec::new();
    let mut at = start;
    while at < end {
        if let Some(definition) = field_definition_at(bytes, at, end, owner_count) {
            let Some(next) = definition
                .name
                .len()
                .checked_add(1)
                .and_then(|n| n.checked_add(definition.registry_tail.len()))
                .and_then(|step| at.checked_add(step))
            else {
                break;
            };
            at = next;
            out.push(definition);
        } else {
            let Some(next) = at.checked_add(1) else {
                break;
            };
            at = next;
        }
    }
    bound_field_registry_tails(bytes, &mut out);
    expand_field_registry(bytes, out, owner_count)
}

fn following_field_definitions(
    bytes: &[u8],
    start: usize,
    end: usize,
    class_count: usize,
) -> Option<Vec<FieldDefinition<'_>>> {
    let mut definitions = Vec::new();
    let mut at = start;
    while at < end {
        let declaration = registry_declaration_at(bytes, at, end, b"")?;
        if declaration.name.starts_with("UGS::") || declaration.name.starts_with("m_") {
            return None;
        }
        let name_end = declaration.name_end()?;
        let (layout, width) = field_registry_layout_at(bytes.get(name_end..end)?)?;
        if usize::try_from(layout.owner_class.get())
            .ok()
            .is_none_or(|owner| owner > class_count)
        {
            return None;
        }
        let tail_end = name_end.checked_add(width)?;
        definitions.push(FieldDefinition {
            offset: at,
            name: declaration.name,
            registry_tail: bytes.get(name_end..tail_end)?,
        });
        at = tail_end;
    }

    Some(definitions)
}

fn expand_field_registry<'a>(
    bytes: &'a [u8],
    mut definitions: Vec<FieldDefinition<'a>>,
    owner_count: Option<NonZeroUsize>,
) -> Vec<FieldDefinition<'a>> {
    let Some(class_count) = owner_count.map(NonZeroUsize::get) else {
        return definitions;
    };
    let mut index: usize = 0;
    while let Some(next_index) = index.checked_add(1) {
        if next_index >= definitions.len() {
            break;
        }
        let definition = &definitions[index];
        let Some((layout, width)) = field_registry_layout_at(definition.registry_tail) else {
            index = next_index;
            continue;
        };
        if width == definition.registry_tail.len()
            || usize::try_from(layout.owner_class.get())
                .ok()
                .is_none_or(|owner| owner > class_count)
        {
            index = next_index;
            continue;
        }
        let Some(tail_start) = definition
            .offset
            .checked_add(definition.name.len())
            .and_then(|pos| pos.checked_add(1))
        else {
            break;
        };
        let Some(plain_start) = tail_start.checked_add(width) else {
            break;
        };
        let end = definitions[next_index].offset;
        let Some(plain) = following_field_definitions(bytes, plain_start, end, class_count) else {
            index = next_index;
            continue;
        };
        let Some(tail) = bytes.get(tail_start..plain_start) else {
            index = next_index;
            continue;
        };
        let added = plain.len();
        definitions[index].registry_tail = tail;
        definitions.splice(next_index..next_index, plain);
        let Some(after) = next_index.checked_add(added) else {
            break;
        };
        index = after;
    }
    definitions
}

fn bound_field_registry_tails<'a>(bytes: &'a [u8], definitions: &mut [FieldDefinition<'a>]) {
    if let Some(last) = definitions.len().checked_sub(1) {
        for index in 0..last {
            let Some(tail_start) = definitions[index]
                .offset
                .checked_add(definitions[index].name.len())
                .and_then(|pos| pos.checked_add(1))
            else {
                break;
            };
            let Some(tail_end) = index
                .checked_add(1)
                .and_then(|next| definitions.get(next))
                .map(|next| next.offset)
            else {
                break;
            };
            if let Some(tail) = bytes.get(tail_start..tail_end) {
                definitions[index].registry_tail = tail;
            }
        }
    }
}

fn field_definition_at(
    bytes: &[u8],
    at: usize,
    end: usize,
    owner_count: Option<NonZeroUsize>,
) -> Option<FieldDefinition<'_>> {
    let declaration = registry_declaration_at(bytes, at, end, b"m_")?;
    let name_end = declaration.name_end()?;
    let tail_end = if let Some(count) = owner_count {
        let (layout, width) = field_registry_layout_at(bytes.get(name_end..end)?)?;
        if usize::try_from(layout.owner_class.get()).ok()? > count.get() {
            return None;
        }
        name_end.checked_add(width)?
    } else {
        name_end.checked_add(1)?
    };
    Some(FieldDefinition {
        offset: declaration.offset,
        name: declaration.name,
        registry_tail: bytes.get(name_end..tail_end)?,
    })
}

#[cfg(test)]
mod tests;
