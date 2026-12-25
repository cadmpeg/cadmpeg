// SPDX-License-Identifier: Apache-2.0
//! The generated-name attribute of the ASM kernel stream.

use cadmpeg_asm::sab::{Record, Token};
use cadmpeg_ir::attributes::{AttributeValue, SourceAttribute};

use super::edge_selection::history_section;

/// The class of an attribute that states its family as a text.
const CUSTOM_CLASS: &str = "ATTRIB_CUSTOM";
/// The common attribute fields before the fields of the class.
const COMMON_FIELDS: usize = 5;

/// The fields of an attribute after its class name.
pub(crate) trait AttributeFields {
    fn text(&self, at: usize) -> Option<&str>;
    /// Each field from `from`: its value when it is an integer.
    fn integers(&self, from: usize) -> impl Iterator<Item = Option<i64>>;
    fn len(&self) -> usize;
}

impl AttributeFields for Record {
    fn text(&self, at: usize) -> Option<&str> {
        match self.chunk(at)? {
            Token::Str(text) => Some(text),
            _ => None,
        }
    }

    fn integers(&self, from: usize) -> impl Iterator<Item = Option<i64>> {
        self.chunks().skip(from).map(|token| match token {
            Token::Long(value) => Some(*value),
            _ => None,
        })
    }

    fn len(&self) -> usize {
        self.chunk_len()
    }
}

impl AttributeFields for Vec<Option<AttributeValue>> {
    fn text(&self, at: usize) -> Option<&str> {
        match self.get(at)? {
            Some(AttributeValue::String(text)) => Some(text),
            _ => None,
        }
    }

    fn integers(&self, from: usize) -> impl Iterator<Item = Option<i64>> {
        self.iter().skip(from).map(|value| match value {
            Some(AttributeValue::Integer(value)) => Some(*value),
            _ => None,
        })
    }

    fn len(&self) -> usize {
        self.len()
    }
}

/// The leading class of a kernel record, for an active record or a
/// history-section snapshot.
pub(crate) fn leading_class(record: &Record) -> Option<&str> {
    if history_section(&record.name) {
        match record.tokens.first()? {
            Token::SubIdent(class) => Some(class),
            _ => None,
        }
    } else {
        record.name.split('-').next()
    }
}

/// Whether a kernel record is an attribute that states its family as a text.
pub(crate) fn is_custom(record: &Record) -> bool {
    leading_class(record) == Some(CUSTOM_CLASS)
}

/// Whether the class chain of a kernel record ends with `classes`.
pub(crate) fn chain_ends_with(record: &Record, classes: &[&str]) -> bool {
    let last = classes.iter().rev().copied();
    if !history_section(&record.name) {
        return record.name.rsplit('-').take(classes.len()).eq(last);
    }
    let chain: Vec<_> = record
        .tokens
        .iter()
        .map_while(|token| match token {
            Token::SubIdent(class) | Token::Ident(class) => Some(class.as_str()),
            _ => None,
        })
        .collect();
    chain.into_iter().rev().take(classes.len()).eq(last)
}

/// The entity that owns an attribute record: the last common field.
pub(crate) fn owner(record: &Record) -> Option<i64> {
    let mut fields = record.chunks();
    match std::array::from_fn(|_| fields.next()) {
        [Some(Token::Ref(_)), Some(Token::Long(_)), Some(Token::Ref(_)), Some(Token::Ref(_)), Some(Token::Ref(owner))] => {
            Some(*owner)
        }
        _ => None,
    }
}

/// A generated name: its family, the schema it states, one `(source, name)`
/// pair for each generator, and the tail of the family.
pub(crate) struct NamingAttribute<'a, F> {
    pub(crate) family: &'a str,
    pub(crate) schema: i64,
    /// Whether the attribute states its family as a text.
    pub(crate) custom: bool,
    fields: &'a F,
    first_pair: usize,
    pairs: usize,
}

impl<'a> NamingAttribute<'a, Record> {
    pub(crate) fn of_record(record: &'a Record) -> Option<Self> {
        Self::read(leading_class(record)?, record)
    }
}

impl<'a> NamingAttribute<'a, Vec<Option<AttributeValue>>> {
    pub(crate) fn of_attribute(attribute: &'a SourceAttribute) -> Option<Self> {
        Self::read(attribute.name.split('-').next()?, &attribute.values)
    }
}

impl<'a, F: AttributeFields> NamingAttribute<'a, F> {
    /// The name of an attribute whose leading class is `class`. A custom
    /// attribute stores its family and the integers 1 and 44. Any other class
    /// is the family, and the attribute stores the schema. A positive count
    /// and that many pairs follow.
    fn read(class: &'a str, fields: &'a F) -> Option<Self> {
        let custom = class == CUSTOM_CLASS;
        let (family, schema_at) = if custom {
            (fields.text(COMMON_FIELDS)?, COMMON_FIELDS + 2)
        } else {
            (class, COMMON_FIELDS)
        };
        let mut head = fields.integers(schema_at);
        let schema = head.next()??;
        if custom && (schema != 44 || fields.integers(schema_at - 1).next()?? != 1) {
            return None;
        }
        let pairs = usize::try_from(head.next()??).ok()?;
        let first_pair = schema_at + 2;
        if pairs == 0 || pairs > fields.len().checked_sub(first_pair)? / 2 {
            return None;
        }
        Some(Self {
            family,
            schema,
            custom,
            fields,
            first_pair,
            pairs,
        })
    }

    /// The `(source, name)` pairs, or `None` when a member is no integer.
    pub(crate) fn pairs(&self) -> Option<Vec<(i64, i64)>> {
        let mut values = self.fields.integers(self.first_pair);
        (0..self.pairs)
            .map(|_| Some((values.next()??, values.next()??)))
            .collect()
    }

    /// The feature sources of the pairs, or `None` when one is no source index.
    pub(crate) fn sources<C: FromIterator<u32>>(&self) -> Option<C> {
        let mut values = self.fields.integers(self.first_pair);
        (0..self.pairs)
            .map(|_| {
                let source = u32::try_from(values.next()??).ok()?;
                values.next()??;
                Some(source)
            })
            .collect()
    }

    /// The tail, or `None` when a value is no integer.
    pub(crate) fn tail(&self) -> Option<Vec<i64>> {
        self.fields
            .integers(self.first_pair + 2 * self.pairs)
            .collect()
    }
}
