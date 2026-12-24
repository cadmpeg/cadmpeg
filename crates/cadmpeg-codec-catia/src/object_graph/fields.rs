// SPDX-License-Identifier: Apache-2.0
//! The tagged fields of a `7C0A` payload (`catia.md` §7.3.2).

use cadmpeg_core::decode::WorkBudget;

use super::{blob_end, ListItem, PayloadField};
use crate::native::feature_tree::{field_token, CatiaFieldToken};
use crate::wire::tokens::entity_identity;

/// List members that one field walk may read per payload byte.
///
/// A stored member takes at least two bytes. Any byte can also open a count
/// whose list fails at a later member, and each failed list reads the members
/// before that one again.
// resource-cap: MAX_MEMBER_READS_PER_PAYLOAD_BYTE = 4
const MAX_MEMBER_READS_PER_PAYLOAD_BYTE: usize = 4;

/// One entity token: `[05] [E5 <length> <bytes>] <identity>`,
/// `07 <identity> E5 <length> <bytes>`, or
/// `09 [E5 <length> <bytes>] <identity> <field>`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct EntityToken<'b> {
    /// Payload offset of the identity.
    pub(crate) offset: usize,
    /// Stored entity identity.
    pub(crate) identity: u32,
    /// Bytes of the `E5` descriptor.
    pub(crate) descriptor: Option<&'b [u8]>,
    /// The field of the entity that a `09` token selects.
    field: Option<CatiaFieldToken>,
    /// Whether the token starts with its identity.
    bare: bool,
    end: usize,
}

impl EntityToken<'_> {
    /// The identity of the entity of the graph that the token selects. Zero is
    /// no entity: the number beside a descriptor belongs to another document.
    /// `None` where a `09` token selects a field of its entity.
    pub(crate) fn entity(&self) -> Option<u32> {
        if self.descriptor.is_some() || self.identity == 0 {
            return Some(0);
        }
        self.field.is_none().then_some(self.identity)
    }
}

/// One `<entity> <persistent-id>` item of a counted list.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Member<'b> {
    pub(crate) entity: EntityToken<'b>,
    pub(crate) persistent_id: u32,
    end: usize,
}

/// A counted list whose every member is present.
#[derive(Debug, Clone, Copy)]
pub(crate) struct MemberList<'b> {
    reader: Reader<'b>,
    /// Offset of the selector between the count and the members.
    opener: usize,
    /// Offset of the first member.
    first: usize,
    pub(crate) len: usize,
}

impl<'b> MemberList<'b> {
    /// The members in stored order.
    pub(crate) fn members(self) -> impl Iterator<Item = Member<'b>> {
        let mut at = self.first;
        (0..self.len).map_while(move |_| {
            let member = self.reader.member(at)?;
            at = member.end;
            Some(member)
        })
    }

    fn opener_value(&self) -> Option<u32> {
        identity_before_end(self.reader.payload, self.opener).map(|(offset, _)| offset)
    }
}

/// Value of one payload field.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Value<'b> {
    /// One entity token.
    Entity(EntityToken<'b>),
    /// `<count> 81 (<entity> <persistent-id>){count}`.
    List(MemberList<'b>),
    /// `FD <entity> <field>`.
    FieldOf {
        entity: EntityToken<'b>,
        field: CatiaFieldToken,
    },
}

/// One `<field> <value>` segment.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Field<'b> {
    /// Payload offset of the field token.
    pub(crate) offset: usize,
    pub(crate) token: CatiaFieldToken,
    pub(crate) value: Value<'b>,
    end: usize,
}

/// Walk over the fields of one payload, up to its final `FE` run. The walk
/// tries list opener `0` first and admits a nonzero opener below the count only
/// when that retry reaches the final `FE` run.
pub(crate) struct Fields<'b> {
    entries: Vec<Field<'b>>,
    next: usize,
    uncovered: Option<usize>,
}

impl<'b> Fields<'b> {
    /// Walk `payload`. A field token selects one of the `entry_count` entries
    /// of the graph catalog, or an entry of any ordinal where the catalog is
    /// not known.
    pub(crate) fn new(payload: &'b [u8], entry_count: Option<usize>) -> Self {
        let limit = payload
            .len()
            .checked_mul(MAX_MEMBER_READS_PER_PAYLOAD_BYTE)
            .unwrap_or(payload.len());
        let budget = WorkBudget::new(limit);
        let final_run = final_run_start(payload);
        let reader = Reader {
            payload,
            entry_count,
            allow_nonzero_offset: false,
        };
        let (mut entries, mut uncovered) = reader.walk(final_run, &budget);
        if uncovered.is_some() && !budget.exhausted() {
            let retry = Reader {
                allow_nonzero_offset: true,
                ..reader
            };
            let (retry_fields, retry_uncovered) = retry.walk(final_run, &budget);
            if retry_uncovered.is_none() {
                entries = retry_fields;
                uncovered = retry_uncovered;
            }
        }
        Self {
            entries,
            next: 0,
            uncovered,
        }
    }

    /// Offset of the first byte the fields read so far do not cover. `None`
    /// where they reach the final `FE` run.
    pub(crate) fn uncovered(&self) -> Option<usize> {
        self.entries
            .get(self.next)
            .map(|field| field.offset)
            .or(self.uncovered)
    }
}

impl<'b> Iterator for Fields<'b> {
    type Item = Field<'b>;

    fn next(&mut self) -> Option<Field<'b>> {
        let field = self.entries.get(self.next).copied()?;
        self.next += 1;
        Some(field)
    }
}

/// The start of the `FE` run that ends `payload`, or its length without one.
pub(super) fn final_run_start(payload: &[u8]) -> usize {
    payload.len()
        - payload
            .iter()
            .rev()
            .take_while(|byte| **byte == 0xfe)
            .count()
}

#[derive(Debug, Clone, Copy)]
struct Reader<'b> {
    payload: &'b [u8],
    entry_count: Option<usize>,
    allow_nonzero_offset: bool,
}

impl<'b> Reader<'b> {
    fn walk(&self, final_run: usize, member_reads: &WorkBudget) -> (Vec<Field<'b>>, Option<usize>) {
        let mut fields = Vec::new();
        let mut at = 0;
        while !self.in_final_run(final_run, at) {
            let Some(field) = self.field(final_run, at, member_reads) else {
                return (fields, Some(at));
            };
            at = field.end;
            fields.push(field);
        }
        (fields, None)
    }
    fn in_final_run(&self, final_run: usize, at: usize) -> bool {
        (final_run..self.payload.len()).contains(&at)
    }

    /// Whether a value can end at `at`.
    fn ends_value(&self, final_run: usize, at: usize) -> bool {
        self.in_final_run(final_run, at) || self.field_token(at).is_some()
    }

    fn field(
        &self,
        final_run: usize,
        offset: usize,
        member_reads: &WorkBudget,
    ) -> Option<Field<'b>> {
        let (token, at) = self.field_token(offset)?;
        let value = self
            .field_of(final_run, at)
            .or_else(|| self.list(final_run, at, member_reads));
        let (value, end) = match value {
            Some(value) => value,
            None if member_reads.exhausted() => return None,
            None => {
                let entity = self.entity(at)?;
                (Value::Entity(entity), entity.end)
            }
        };
        Some(Field {
            offset,
            token,
            value,
            end,
        })
    }

    fn field_token(&self, at: usize) -> Option<(CatiaFieldToken, usize)> {
        let (token, rest) = field_token(self.payload.get(at..)?)?;
        let ordinal = token.ordinal()?;
        self.entry_count
            .is_none_or(|count| ordinal < count)
            .then_some((token, self.payload.len() - rest.len()))
    }

    fn field_of(&self, final_run: usize, at: usize) -> Option<(Value<'b>, usize)> {
        (self.payload.get(at) == Some(&0xfd)).then_some(())?;
        let entity = self.entity(at + 1)?;
        let (field, end) = self.field_token(entity.end)?;
        self.ends_value(final_run, end)
            .then_some((Value::FieldOf { entity, field }, end))
    }

    fn list(
        &self,
        final_run: usize,
        at: usize,
        member_reads: &WorkBudget,
    ) -> Option<(Value<'b>, usize)> {
        let (count, opener, _, first) = list_header(self.payload, at, self.allow_nonzero_offset)?;
        let len = usize::try_from(count).ok()?;
        if len > (self.payload.len() - first) / 2 {
            return None;
        }
        let mut end = first;
        for _ in 0..len {
            member_reads.charge().then_some(())?;
            end = self.member(end)?.end;
        }
        let list = MemberList {
            reader: *self,
            opener,
            first,
            len,
        };
        self.ends_value(final_run, end)
            .then_some((Value::List(list), end))
    }

    fn member(&self, at: usize) -> Option<Member<'b>> {
        let (entity, pid) = self.list_member(at)?;
        let (persistent_id, end) = pid?;
        Some(Member {
            entity,
            persistent_id,
            end,
        })
    }

    fn list_member(&self, at: usize) -> Option<(EntityToken<'b>, Option<(u32, usize)>)> {
        let entity = self.entity(at)?;
        let pid = self.identity(entity.end);
        Some((entity, pid))
    }

    fn entity(&self, at: usize) -> Option<EntityToken<'b>> {
        let form = self
            .payload
            .get(at)
            .filter(|byte| matches!(byte, 0x05 | 0x07 | 0x09));
        let start = at + usize::from(form.is_some());
        let leading = match form {
            Some(0x07) => None,
            _ => self.descriptor(start),
        };
        let offset = leading.map_or(start, |(_, end)| end);
        let (identity, end) = self.identity(offset)?;
        let mut token = EntityToken {
            offset,
            identity,
            descriptor: leading.map(|(bytes, _)| bytes),
            field: None,
            bare: offset == at,
            end,
        };
        match form {
            Some(0x07) => {
                let (bytes, end) = self.descriptor(end)?;
                token.descriptor = Some(bytes);
                token.end = end;
            }
            Some(0x09) => {
                let (field, end) = self.field_token(end)?;
                token.field = Some(field);
                token.end = end;
            }
            _ => {}
        }
        Some(token)
    }

    /// The bytes of the `E5 <length:u32le> <bytes>` descriptor at `at`.
    fn descriptor(&self, at: usize) -> Option<(&'b [u8], usize)> {
        (self.payload.get(at) == Some(&0xe5)).then_some(())?;
        let end = blob_end(self.payload, at)?;
        Some((self.payload.get(at + 5..end)?, end))
    }

    /// An identity token that leaves the final byte of the payload.
    fn identity(&self, at: usize) -> Option<(u32, usize)> {
        identity_before_end(self.payload, at)
    }
}

/// An identity token that leaves the final byte of `payload`.
fn identity_before_end(payload: &[u8], at: usize) -> Option<(u32, usize)> {
    entity_identity(payload, at).filter(|(_, end)| *end < payload.len())
}

/// Read `<count> <opener>` at `at` and return `(count, opener_offset, opener_value, first)`.
fn list_header(
    payload: &[u8],
    at: usize,
    allow_nonzero_offset: bool,
) -> Option<(u32, usize, u32, usize)> {
    let (count, opener) = identity_before_end(payload, at)?;
    let (offset, first) = identity_before_end(payload, opener)?;
    if offset != 0 && (!allow_nonzero_offset || count == 0 || offset >= count) {
        return None;
    }
    Some((count, opener, offset, first))
}

/// Decode the `3B` object list at `at`, sharing [`list_header`] and
/// [`Reader::list_member`] with [`Reader::list`]. Returns
/// `(field, end, nonzero_opener)`.
pub(super) fn decode_list(
    payload: &[u8],
    at: usize,
    entry_count: Option<usize>,
    allow_nonzero_offset: bool,
) -> Option<(PayloadField, usize, bool)> {
    let (members, header_end) = identity_before_end(payload, at + 1)?;
    let declared_count = members.checked_add(1)?;
    if members == 0 {
        return Some((
            PayloadField::List {
                declared_count,
                items: Vec::new(),
                unclosed: false,
                offset: at,
            },
            header_end,
            false,
        ));
    }
    let (_, opener_offset, opener_value, mut end) =
        list_header(payload, at + 1, allow_nonzero_offset)?;
    let reader = Reader {
        payload,
        entry_count,
        allow_nonzero_offset,
    };
    let mut items = Vec::new();
    let mut unclosed = false;
    let mut member_offset = opener_offset;
    for member in 0..members {
        let Some((entity, pid)) = reader.list_member(end) else {
            break;
        };
        items.push(match entity.field {
            Some(field) => ListItem::FieldOf {
                value: if entity.descriptor.is_some() {
                    0
                } else {
                    entity.identity
                },
                field,
                offset: member_offset,
            },
            None => ListItem::Reference {
                value: entity.entity().unwrap_or(0),
                offset: member_offset,
            },
        });
        end = entity.end;
        let Some((persistent_id, next)) = pid else {
            unclosed = member + 1 == members;
            break;
        };
        member_offset = if payload[entity.end] == 0x81 {
            entity.end
        } else {
            items.push(ListItem::Atom {
                value: persistent_id,
                offset: entity.end,
            });
            next
        };
        end = next;
    }
    Some((
        PayloadField::List {
            declared_count,
            items,
            unclosed,
            offset: at,
        },
        end,
        opener_value != 0,
    ))
}

/// Field-level facts derived in one [`Fields::new`] walk over a `7C0A` payload.
pub(super) struct PayloadAnalysis {
    /// Offsets of `81` bytes that open no entity, in ascending order.
    pub(super) null_references: Vec<usize>,
    /// Field offsets of complete lists with a nonzero opener selector, in
    /// ascending order.
    pub(super) nonzero_list_offsets: Vec<usize>,
}

/// Analyse `payload` with [`Fields::new`] so [`super::decode_payload_with_catalog`]
/// reuses its null-reference and nonzero-list-opener decisions.
pub(super) fn analyze(payload: &[u8], entry_count: Option<usize>) -> PayloadAnalysis {
    let mut nulls = NullReferences {
        payload,
        offsets: Vec::new(),
    };
    let mut nonzero_list_offsets = Vec::new();
    for field in Fields::new(payload, entry_count) {
        match field.value {
            Value::Entity(entity) | Value::FieldOf { entity, .. } => nulls.entity(&entity),
            Value::List(list) => {
                if list.opener_value().is_some_and(|offset| offset != 0) {
                    nonzero_list_offsets.push(field.offset);
                }
                nulls.zero(list.opener);
                for member in list.members() {
                    nulls.entity(&member.entity);
                    nulls.zero(member.entity.end);
                }
            }
        }
    }
    PayloadAnalysis {
        null_references: nulls.offsets,
        nonzero_list_offsets,
    }
}

/// Offsets of the `81` bytes in the fields of a payload that open no entity,
/// in ascending order.
#[cfg(test)]
pub(super) fn null_references(payload: &[u8]) -> Vec<usize> {
    analyze(payload, None).null_references
}

struct NullReferences<'b> {
    payload: &'b [u8],
    offsets: Vec<usize>,
}

impl NullReferences<'_> {
    fn zero(&mut self, at: usize) {
        if self.payload.get(at) == Some(&0x81) {
            self.offsets.push(at);
        }
    }

    fn entity(&mut self, token: &EntityToken<'_>) {
        if token.bare && token.identity != 0 {
            self.offsets.pop_if(|zero| *zero + 1 == token.offset);
        }
        self.zero(token.offset);
    }
}

#[cfg(test)]
mod tests;
