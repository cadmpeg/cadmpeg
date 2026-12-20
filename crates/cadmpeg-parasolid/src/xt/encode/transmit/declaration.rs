// SPDX-License-Identifier: Apache-2.0
//! First-use declarations of node types absent from base 13006.
//!
//! A stream with an embedded schema token declares such a type at its first
//! use: the field count, the type name and description, and one descriptor
//! for each field. An edit program over a base type states the descriptor of
//! each inserted or appended field in the same form.

/// One field of a first-use type declaration.
pub(super) struct Descriptor {
    name: &'static str,
    /// Pointer class; zero for a value field.
    class: u16,
    /// Value type code of a value field.
    data_type: &'static str,
    /// Whether the field has variable extent.
    variable: bool,
}

pub(super) const fn value(name: &'static str, data_type: &'static str) -> Descriptor {
    Descriptor {
        name,
        class: 0,
        data_type,
        variable: false,
    }
}

pub(super) const fn pointer(name: &'static str, class: u16) -> Descriptor {
    Descriptor {
        name,
        class,
        data_type: "",
        variable: false,
    }
}

pub(super) const fn variable(
    name: &'static str,
    class: u16,
    data_type: &'static str,
) -> Descriptor {
    Descriptor {
        name,
        class,
        data_type,
        variable: true,
    }
}

/// The first-use declaration of the node type `name` with `fields`.
pub(super) fn declare(name: &str, description: &str, fields: &[Descriptor]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    out.push(u8::try_from(fields.len()).ok()?);
    short_string(&mut out, name)?;
    short_string(&mut out, description)?;
    for field in fields {
        out.extend(field.encoded()?);
    }
    Some(out)
}

impl Descriptor {
    /// The field descriptor: name, pointer class, extent, the value type of a
    /// value field, and the transmit flag of a variable field.
    pub(super) fn encoded(&self) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        short_string(&mut out, self.name)?;
        out.extend_from_slice(&self.class.to_be_bytes());
        let elements: u16 = if self.variable { 2 } else { 1 };
        out.extend_from_slice(&elements.to_be_bytes());
        if self.class == 0 {
            short_string(&mut out, self.data_type)?;
        }
        if self.variable {
            out.push(1);
        }
        Some(out)
    }
}

fn short_string(out: &mut Vec<u8>, text: &str) -> Option<()> {
    out.push(u8::try_from(text.len()).ok()?);
    out.extend_from_slice(text.as_bytes());
    Some(())
}
