// SPDX-License-Identifier: Apache-2.0
//! Field-linked values of `BasicText` and `LargeText`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::attributes::{self, signed_integer as integer, text, Value};
use crate::psb::expect;
use cadmpeg_core::decode::View;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Token<'a> {
    Null,
    Open,
    Array(usize),
    Values(&'a [u8]),
    Integer(Option<i64>),
    Real(Option<f64>),
    Text(&'a [u8]),
}
struct Field<'a> {
    name: &'a [u8],
    kind: u8,
    next: Option<usize>,
    count: Option<usize>,
}
pub(super) struct Walker<'a> {
    view: View<'a>,
    fields: Vec<Field<'a>>,
    current: Option<usize>,
}

impl<'a> Walker<'a> {
    pub(super) fn new(mut view: View<'a>) -> Option<Self> {
        view.skip(cadmpeg_core::bytes::find(view.window(), b"\xe0\x00")?)?;
        Some(Self {
            view,
            fields: Vec::new(),
            current: None,
        })
    }
    pub(super) fn name(&self, field: usize) -> Option<&'a [u8]> {
        Some(self.fields.get(field)?.name)
    }

    fn size(&mut self) -> Option<usize> {
        usize::try_from(integer(&mut self.view)?.0?).ok()
    }
    fn levels(&mut self) -> Option<()> {
        while let Some(head @ 0xf0..=0xf4) = self.view.unread().first().copied() {
            self.view.skip(1)?;
            if head == 0xf4 {
                self.size()?;
            }
        }
        Some(())
    }
    fn scalar(&mut self, kind: u8) -> Option<Token<'a>> {
        match kind {
            1 | 5 | 9 => integer(&mut self.view).map(|value| Token::Integer(value.0)),
            2 => match attributes::real(&mut self.view)? {
                Value::Real(value) => Some(Token::Real(value)),
                _ => None,
            },
            10 => text(&mut self.view).map(Token::Text),
            _ => None,
        }
    }
    pub(super) fn event(&mut self) -> Option<(usize, Token<'a>)> {
        self.levels()?;
        let field = match self.view.unread() {
            [0xe0, kind, ..] if *kind <= 0x12 => {
                self.view.skip(1)?;
                let kind = self.view.u8()?;
                let name = text(&mut self.view)?;
                (!name.is_empty()
                    && name
                        .iter()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"_()".contains(byte)))
                .then_some(())?;
                self.fields.push(Field {
                    name,
                    kind,
                    next: None,
                    count: None,
                });
                self.fields.len().checked_sub(1)?
            }
            [0xf7, ..] => {
                self.view.skip(1)?;
                self.size()?.checked_sub(1)?
            }
            _ => self.fields.get(self.current?)?.next?,
        };
        self.levels()?;
        if let Some(previous) = self.current {
            self.fields.get_mut(previous)?.next = Some(field);
        }
        self.current = Some(field);
        let kind = self.fields.get(field)?.kind;
        let token = if kind == 0 {
            match self.view.u8()? {
                0xe1 => Token::Null,
                0xe2 | 0xe3 => Token::Open,
                head @ (0xf8 | 0xf9) => {
                    let count = self.size()?;
                    if head == 0xf9 {
                        self.size()?;
                    }
                    self.view.counted(u64::try_from(count).ok()?, 1)?;
                    crate::psb::consume_if(&mut self.view, 0xf0)?;
                    expect(&mut self.view, b"\xf7")?;
                    (self.size()?.checked_sub(1)? == field).then_some(())?;
                    expect(&mut self.view, b"\xfb")?;
                    self.fields.get_mut(field)?.next = Some(field);
                    Token::Array(count)
                }
                _ => return None,
            }
        } else {
            if matches!(self.view.unread().first(), Some(0xf8 | 0xf9)) {
                let matrix = self.view.u8()? == 0xf9;
                let mut count = self.size()?;
                if matrix {
                    count = count.checked_mul(self.size()?)?;
                }
                self.fields.get_mut(field)?.count = Some(count);
            }
            if let Some(count) = self.fields.get(field)?.count {
                let raw = self.view.unread();
                let mut read = 0_usize;
                while read < count {
                    let repeats = match self.view.unread().first().copied()? {
                        head @ 0xe4..=0xe7 if read > 0 && kind != 10 => {
                            self.view.skip(1)?;
                            if head == 0xe7 {
                                self.size()?
                            } else {
                                crate::psb::repeat_run(&[head], 0, |_, _| None)?.0
                            }
                        }
                        _ => {
                            self.scalar(kind)?;
                            1
                        }
                    };
                    read = read.checked_add(repeats)?;
                }
                (read == count).then_some(())?;
                Token::Values(raw.get(..raw.len().checked_sub(self.view.unread().len())?)?)
            } else {
                self.scalar(kind)?
            }
        };
        Some((field, token))
    }
}

#[cfg(test)]
mod tests;
