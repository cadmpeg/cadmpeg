// SPDX-License-Identifier: Apache-2.0
//! The generated-name attribute of the ASM kernel stream.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_asm::kernel_header::KernelFamily;
use cadmpeg_asm::sab::{Record, Token};
use cadmpeg_ir::attributes::{AttributeValue, SourceAttribute};

const CUSTOM_CLASS: &str = "ATTRIB_CUSTOM";
const COMMON_FIELDS: usize = 5;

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

pub(crate) fn record_name(record: &Record) -> &str {
    if KernelFamily::of_history_section_end(&record.name).is_some() {
        match record.tokens.first() {
            Some(Token::SubIdent(name) | Token::Ident(name)) => return name.as_str(),
            _ => return "",
        }
    }
    &record.name
}

pub(crate) fn record_head(record: &Record) -> &str {
    let name = record_name(record);
    name.split('-').next().unwrap_or(name)
}

pub(crate) fn leading_class(record: &Record) -> Option<&str> {
    if KernelFamily::of_history_section_end(&record.name).is_some() {
        match record.tokens.first()? {
            Token::SubIdent(class) => Some(class),
            _ => None,
        }
    } else {
        record.name.split('-').next()
    }
}

pub(crate) fn is_custom(record: &Record) -> bool {
    leading_class(record) == Some(CUSTOM_CLASS)
}

pub(crate) fn chain_ends_with(record: &Record, classes: &[&str]) -> bool {
    let last = classes.iter().rev().copied();
    if KernelFamily::of_history_section_end(&record.name).is_none() {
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

pub(crate) fn owner(record: &Record) -> Option<i64> {
    let mut fields = record.chunks();
    match std::array::from_fn(|_| fields.next()) {
        [Some(Token::Ref(_)), Some(Token::Long(_)), Some(Token::Ref(_)), Some(Token::Ref(_)), Some(Token::Ref(owner))] => {
            Some(*owner)
        }
        _ => None,
    }
}

pub(crate) struct NamingAttribute<'a, F> {
    pub(crate) family: &'a str,
    pub(crate) schema: i64,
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
    fn read(class: &'a str, fields: &'a F) -> Option<Self> {
        let custom = class == CUSTOM_CLASS;
        let (family, schema_at): (&'a str, usize) = if custom {
            (fields.text(COMMON_FIELDS)?, COMMON_FIELDS.checked_add(2)?)
        } else {
            (class, COMMON_FIELDS)
        };
        let mut head = fields.integers(schema_at);
        let schema = head.next()??;
        if custom && (schema != 44 || fields.integers(schema_at.checked_sub(1)?).next()?? != 1) {
            return None;
        }
        let pairs = usize::try_from(head.next()??).ok()?;
        let first_pair = schema_at.checked_add(2)?;
        if pairs == 0 || pairs > fields.len().checked_sub(first_pair)?.checked_div(2_usize)? {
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

    pub(crate) fn pairs(&self) -> Option<Vec<(i64, i64)>> {
        let mut values = self.fields.integers(self.first_pair);
        (0..self.pairs)
            .map(|_| Some((values.next()??, values.next()??)))
            .collect()
    }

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

    pub(crate) fn tail(&self) -> Option<Vec<i64>> {
        let tail_start = self
            .first_pair
            .checked_add(self.pairs.checked_mul(2_usize)?)?;
        self.fields.integers(tail_start).collect()
    }
}
