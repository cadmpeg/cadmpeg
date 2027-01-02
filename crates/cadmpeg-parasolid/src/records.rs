// SPDX-License-Identifier: Apache-2.0
//! Neutral-binary node reading through base and embedded schema field lists.
//!
//! A node type's first occurrence in an embedded-schema stream carries its
//! effective field list as an edit program over the base schema. Later
//! occurrences reuse the established list.

#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use cadmpeg_core::decode::View;
use cadmpeg_core::printable::PrintableString;
use cadmpeg_core::CodecError;
use serde::{Deserialize, Serialize};

mod base;
pub mod deltas;
pub mod fields;
pub mod group;
pub mod normalize;
pub mod primary;
pub mod text;
pub mod transcode;

pub mod node_type;

pub use deltas::DeltasRecords;
pub use primary::{EdgeFrame, PrimaryRead, PrimaryReadLosses, PrimaryRecords};

/// The node index that a pointer states when it names no node.
pub(crate) const NULL_XMT: u32 = 1;

const BODY_TYPE_CODES: [(u8, cadmpeg_ir::topology::BodyKind); 4] = [
    (1, cadmpeg_ir::topology::BodyKind::Solid),
    (2, cadmpeg_ir::topology::BodyKind::Wire),
    (3, cadmpeg_ir::topology::BodyKind::Sheet),
    (6, cadmpeg_ir::topology::BodyKind::General),
];

/// The kind that a BODY `body_type` byte states (`parasolid.md` §5.3).
#[must_use]
pub fn stored_body_kind(body_type: u8) -> Option<cadmpeg_ir::topology::BodyKind> {
    BODY_TYPE_CODES
        .into_iter()
        .find_map(|(code, kind)| (code == body_type).then_some(kind))
}

/// The BODY `body_type` byte that represents `kind` (`parasolid.md` §5.3).
#[must_use]
pub fn body_type_code(kind: cadmpeg_ir::topology::BodyKind) -> u8 {
    BODY_TYPE_CODES
        .into_iter()
        .find_map(|(code, candidate)| (candidate == kind).then_some(code))
        .unwrap_or(6)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BaseVersion {
    V11000,
    V11004,
    V13006,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SchemaBase {
    Known(BaseVersion),
    Unestablished { base: u32 },
}

impl SchemaBase {
    #[must_use]
    pub(crate) fn parse(token: &str) -> Option<Self> {
        let component = token.rsplit('_').next()?;
        if component.is_empty() || !component.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        Some(match component {
            "11000" => Self::Known(BaseVersion::V11000),
            "11004" => Self::Known(BaseVersion::V11004),
            "13006" => Self::Known(BaseVersion::V13006),
            _ => Self::Unestablished {
                base: component.parse().ok()?,
            },
        })
    }

    #[must_use]
    pub(crate) const fn number(self) -> u32 {
        match self {
            Self::Known(BaseVersion::V11000) => 11000,
            Self::Known(BaseVersion::V11004) => 11004,
            Self::Known(BaseVersion::V13006) => 13006,
            Self::Unestablished { base } => base,
        }
    }
}

/// The established field-list set that a direct schema token frames with
/// when its schema number has no established field lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssumedFieldLists {
    /// Schema 1012: early pre-11004 field lists without `INTERSECTION.chart`,
    /// curve/surface `x_axis`, `BODY` boundary chains, or `FIN.curve`.
    V1012,
    /// Schema 3000: early pre-11004 field lists adding `INTERSECTION.chart`,
    /// analytic `x_axis` fields, and `ATTRIB_DEF.{next,identifier}`.
    V3000,
    /// Schemas 4035 and 4039: pre-11004 field lists adding `FIN.curve`, curve
    /// `tolerance`, and `BODY` trailing tolerance and boundary pointers.
    V4039,
    /// Schemas 5054 and 5059: pre-11004 field lists with integer
    /// `BODY.{state,body_type}`, `BODY` boundary chains, and topology
    /// tolerance links.
    V5059,
    /// Schema 7007: base 11004 without `BODY.{owner,nom_geom_state}`,
    /// `FIN.attributes_features`, `LIST.notransmit`, and with 13
    /// `ATTRIB_DEF.legal_owners` flags.
    V7007,
    /// Schema 9003: base 11004 without `BODY.nom_geom_state`,
    /// `FIN.attributes_features`, `LIST.notransmit`, and with 13
    /// `ATTRIB_DEF.legal_owners` flags.
    V9003,
    /// Schema 9008: base 11004 without `BODY.nom_geom_state`,
    /// `FIN.attributes_features`, and with 13 `ATTRIB_DEF.legal_owners` flags.
    V9008,
    /// Schema 10004: base 11004 without `FIN.attributes_features` and with 13
    /// `ATTRIB_DEF.legal_owners` flags.
    V10004,
    /// Base schema 11004.
    V11004,
    /// Schema 12006: base 11004 with the two-field base-13006 `CURVE_DATA`
    /// (135) list.
    V12006,
    /// Schemas 14000 to 16100: base 13006 with the schema-30100 LIST list.
    V16100,
    /// Schema 19008: base 13006 with the 27-field `BODY` index-map trailer and
    /// the schema-30100 `LIST` and `POINTER_LIS_BLOCK` lists.
    V19008,
    /// Schema 26105: base 13006 with the schema-26105 edits and an assumed
    /// part-list type.
    V26105,
    /// Schema 30000: base 13006 with the schema-30000 edits.
    V30000,
    /// Schema 30100: base 13006 with the schema-30100 edits and added types.
    V30100,
    /// Schema 35001: schema 30100 with `BODY` lattice pointers, the extra
    /// `REGION` pointer before `type`, and 16 `ATTRIB_DEF.legal_owners` flags.
    V35001,
}

impl AssumedFieldLists {
    #[must_use]
    pub(crate) const fn for_schema(schema: u32) -> Option<Self> {
        match schema {
            1012 => Some(Self::V1012),
            3000 => Some(Self::V3000),
            4035 | 4039 => Some(Self::V4039),
            5054 | 5059 => Some(Self::V5059),
            7007 => Some(Self::V7007),
            9003 => Some(Self::V9003),
            9008 => Some(Self::V9008),
            10004 => Some(Self::V10004),
            12006 => Some(Self::V12006),
            11004..13006 => Some(Self::V11004),
            14000..=16100 => Some(Self::V16100),
            19008 => Some(Self::V19008),
            26105 => Some(Self::V26105),
            30000 => Some(Self::V30000),
            30100..=32001 => Some(Self::V30100),
            34001 | 35001 => Some(Self::V35001),
            _ => None,
        }
    }

    pub(crate) const fn base(self) -> BaseVersion {
        match self {
            Self::V1012
            | Self::V3000
            | Self::V4039
            | Self::V5059
            | Self::V7007
            | Self::V9003
            | Self::V9008
            | Self::V10004
            | Self::V11004
            | Self::V12006 => BaseVersion::V11004,
            Self::V16100
            | Self::V19008
            | Self::V26105
            | Self::V30000
            | Self::V30100
            | Self::V35001 => BaseVersion::V13006,
        }
    }
}

impl std::fmt::Display for AssumedFieldLists {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::V1012 => f.write_str("schema 1012 over base 11004"),
            Self::V3000 => f.write_str("schema 3000 over base 11004"),
            Self::V4039 => f.write_str("schema 4039 over base 11004"),
            Self::V5059 => f.write_str("schema 5059 over base 11004"),
            Self::V7007 => f.write_str("schema 7007 over base 11004"),
            Self::V9003 => f.write_str("schema 9003 over base 11004"),
            Self::V9008 => f.write_str("schema 9008 over base 11004"),
            Self::V10004 => f.write_str("schema 10004 over base 11004"),
            Self::V11004 => f.write_str("schema 11004"),
            Self::V12006 => f.write_str("schema 12006 over base 11004"),
            Self::V16100 => f.write_str("base 13006 with the schema-30100 LIST list"),
            Self::V19008 => f.write_str(
                "schema 19008 over base 13006 with BODY index maps and schema-30100 LIST lists",
            ),
            Self::V26105 => f.write_str("schema 26105 with an assumed type-176 list"),
            Self::V30000 => {
                f.write_str("schema 30000 with the schema-30100 mesh and polyline lists")
            }
            Self::V30100 => f.write_str("schema 30100"),
            Self::V35001 => f.write_str("schema 35001 over schema 30100"),
        }
    }
}

/// A direct schema token whose node sequence frames with an assumed
/// field-list set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AssumedSchema {
    /// Schema number from the token's last component.
    pub schema: u32,
    /// The field-list set the node sequence frames with.
    pub lists: AssumedFieldLists,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct UnestablishedBase {
    pub(crate) base: u32,
    pub(crate) offset: usize,
    pub(crate) embedded: bool,
}

pub mod instance;

/// Field type code of one schema field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DataType {
    /// `u`: one unsigned byte.
    #[serde(rename = "u")]
    Byte,
    /// `c`: one character byte.
    #[serde(rename = "c")]
    Char,
    /// `l`: one logical byte, zero or one.
    #[serde(rename = "l")]
    Logical,
    /// `n`: one big-endian u16 short.
    #[serde(rename = "n")]
    Short,
    /// `w`: one big-endian u16 word.
    #[serde(rename = "w")]
    Word,
    /// `d`: one big-endian u32 integer.
    #[serde(rename = "d")]
    Integer,
    /// `p`: one biased-index node pointer.
    #[serde(rename = "p")]
    Pointer,
    /// `f`: one big-endian binary64 real.
    #[serde(rename = "f")]
    Real,
    /// `i`: two reals, an interval.
    #[serde(rename = "i")]
    Interval,
    /// `v`: three reals, a vector.
    #[serde(rename = "v")]
    Vector,
    /// `b`: six reals, a box.
    #[serde(rename = "b")]
    Box,
    /// `h`: one Hvec value.
    #[serde(rename = "h")]
    Hvec,
    /// `t`: one tag, stored as a biased-index node reference.
    #[serde(rename = "t")]
    Tag,
    /// A declared type code without an established instance width.
    #[serde(skip)]
    Unestablished(u8),
}

impl DataType {
    const CODES: [(u8, Self); 13] = [
        (b'u', Self::Byte),
        (b'c', Self::Char),
        (b'l', Self::Logical),
        (b'n', Self::Short),
        (b'w', Self::Word),
        (b'd', Self::Integer),
        (b'p', Self::Pointer),
        (b'f', Self::Real),
        (b'i', Self::Interval),
        (b'v', Self::Vector),
        (b'b', Self::Box),
        (b'h', Self::Hvec),
        (b't', Self::Tag),
    ];

    fn read(value: &str) -> Option<Self> {
        let &[code] = value.as_bytes() else {
            return None;
        };
        match code {
            b'q' => Some(Self::Unestablished(code)),
            _ => Self::CODES
                .iter()
                .find_map(|&(stated, data_type)| (stated == code).then_some(data_type)),
        }
    }

    fn code(self) -> Option<u8> {
        match self {
            Self::Unestablished(code) => Some(code),
            _ => Self::CODES
                .iter()
                .find_map(|&(code, data_type)| (data_type == self).then_some(code)),
        }
    }
}

/// One effective field of a node type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "FieldWire")]
pub struct SchemaField {
    /// Field name.
    pub name: PrintableString<String>,
    /// Field type code.
    pub data_type: DataType,
    pub(crate) pointer_class: u16,
    /// Element extent: zero is scalar, one is variable, a greater value is a fixed array.
    pub n_elements: u32,
    /// Whether instances transmit the field.
    pub transmit: bool,
}

#[derive(Deserialize)]
struct FieldWire {
    name: PrintableString<String>,
    data_type: DataType,
    pointer_class: u16,
    n_elements: u32,
    transmit: bool,
}

impl TryFrom<FieldWire> for SchemaField {
    type Error = &'static str;
    fn try_from(wire: FieldWire) -> Result<Self, Self::Error> {
        if wire.pointer_class != 0 && wire.data_type != DataType::Pointer {
            return Err("pointer_class: requires pointer data_type");
        }
        if wire.n_elements != 1 && !wire.transmit {
            return Err("transmit: a fixed effective field must be transmitted");
        }
        Ok(Self {
            name: wire.name,
            data_type: wire.data_type,
            pointer_class: wire.pointer_class,
            n_elements: wire.n_elements,
            transmit: wire.transmit,
        })
    }
}

/// The effective field list of one node type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaPlan {
    /// Node type.
    pub kind: u16,
    /// Effective fields in instance order.
    pub fields: Vec<SchemaField>,
    /// Name declared by a node type absent from the base schema.
    #[serde(skip)]
    pub custom_name: Option<String>,
    /// Description declared by a node type absent from the base schema.
    #[serde(skip)]
    pub custom_description: Option<String>,
}

impl SchemaPlan {
    /// Whether the plan is the base-13006 field list of `kind` followed by the scalar pointer fields `tail`.
    pub fn matches_base_with_pointer_tail(&self, kind: u16, tail: &[(&str, u16)]) -> bool {
        if self.kind != kind {
            return false;
        }
        let Some(original) = base::fields(BaseVersion::V13006, self.kind) else {
            return false;
        };
        self.fields
            .iter()
            .map(|field| {
                (
                    field.name.as_str(),
                    field.data_type,
                    field.pointer_class,
                    field.n_elements,
                    field.transmit,
                )
            })
            .eq(original
                .iter()
                .map(|field| {
                    (
                        field.name,
                        field.data_type,
                        field.pointer_class,
                        field.n_elements,
                        field.transmit,
                    )
                })
                .chain(
                    tail.iter()
                        .map(|(name, class)| (*name, DataType::Pointer, *class, 0, true)),
                ))
    }

    pub(crate) fn matches_fields<'a>(
        &self,
        kind: u16,
        expected: impl Iterator<Item = (&'a str, DataType, u16)>,
    ) -> bool {
        self.kind == kind
            && self
                .fields
                .iter()
                .map(|field| {
                    (
                        field.name.as_str(),
                        field.data_type,
                        field.pointer_class,
                        field.n_elements,
                        field.transmit,
                    )
                })
                .eq(expected.map(|(name, kind, class)| (name, kind, class, 0, true)))
    }
}

#[derive(Clone, Copy)]
struct BorrowedField<'a> {
    name: &'a str,
    data_type: DataType,
    pointer_class: u16,
    n_elements: u32,
    transmit: bool,
}

impl<'a> BorrowedField<'a> {
    const fn new(
        name: &'a str,
        data_type: DataType,
        pointer_class: u16,
        n_elements: u32,
        transmit: bool,
    ) -> Self {
        Self {
            name,
            data_type,
            pointer_class,
            n_elements,
            transmit,
        }
    }

    /// Append the descriptor that [`descriptor`] reads.
    fn write(&self, out: &mut Vec<u8>) -> Option<()> {
        write_short_string(out, self.name)?;
        out.extend_from_slice(&self.pointer_class.to_be_bytes());
        crate::pointer::write(out, self.n_elements.checked_add(1)?)?;
        if self.pointer_class == 0 {
            out.extend([1, self.data_type.code()?]);
        }
        if self.n_elements == 1 {
            out.push(u8::from(self.transmit));
        }
        Some(())
    }
}

/// The edits by which a stream over base 13006 states the fields that schema
/// 30100 appends to `kind`.
pub(crate) fn appended_fields(kind: u16) -> Option<Vec<u8>> {
    let stated = base::fields(BaseVersion::V13006, kind)?.len();
    let fields = base::assumed_fields(AssumedFieldLists::V30100, kind)?;
    let mut out = vec![u8::try_from(fields.len()).ok()?];
    out.extend(std::iter::repeat_n(b'C', stated));
    for field in fields.get(stated..)? {
        out.push(b'A');
        field.write(&mut out)?;
    }
    out.push(b'Z');
    Some(out)
}

/// The declaration by which a stream over base 13006 states the fields of
/// schema 30100 for `kind`, a type that the base does not have.
pub(crate) fn declared_fields(kind: u16, description: &str) -> Option<Vec<u8>> {
    let fields = base::assumed_fields(AssumedFieldLists::V30100, kind)?;
    let mut out = vec![u8::try_from(fields.len()).ok()?];
    write_short_string(&mut out, node_type::name(kind)?)?;
    write_short_string(&mut out, description)?;
    for field in fields {
        field.write(&mut out)?;
    }
    Some(out)
}

fn write_short_string(out: &mut Vec<u8>, text: &str) -> Option<()> {
    out.push(u8::try_from(text.len()).ok()?);
    out.extend_from_slice(text.as_bytes());
    Some(())
}

fn short_string<'a>(view: &mut View<'a>) -> Option<&'a str> {
    let count = usize::from(view.u8()?);
    let text = std::str::from_utf8(view.take(count)?).ok()?;
    PrintableString::new(text).ok()?;
    Some(text)
}

/// Token source for one embedded schema edit program or new-type declaration.
pub(crate) trait SchemaSource {
    type Error;
    fn opcode(&mut self) -> Result<Option<u8>, Self::Error>;
    fn short_string(&mut self) -> Result<Option<String>, Self::Error>;
    fn short(&mut self) -> Result<Option<u16>, Self::Error>;
    fn index(&mut self) -> Result<Option<u32>, Self::Error>;
    fn transmit_flag(&mut self) -> Result<Option<u8>, Self::Error>;
}

impl SchemaSource for View<'_> {
    type Error = std::convert::Infallible;

    fn opcode(&mut self) -> Result<Option<u8>, Self::Error> {
        Ok(self.u8())
    }

    fn short_string(&mut self) -> Result<Option<String>, Self::Error> {
        Ok(short_string(self).map(str::to_owned))
    }

    fn short(&mut self) -> Result<Option<u16>, Self::Error> {
        Ok(self.u16_be())
    }

    fn index(&mut self) -> Result<Option<u32>, Self::Error> {
        Ok(positive(self))
    }

    fn transmit_flag(&mut self) -> Result<Option<u8>, Self::Error> {
        Ok(self.u8())
    }
}

/// Read one positive integer in the biased index encoding and return its logical value.
///
/// A nonnegative `i16` holds the value plus one. A negative `i16` remainder and a
/// positive `i16` quotient hold `quotient * 32767 + |remainder|` plus one.
pub fn positive(view: &mut View<'_>) -> Option<u32> {
    crate::pointer::read(view)?.checked_sub(1)
}

fn descriptor<S: SchemaSource>(source: &mut S) -> Result<Option<SchemaField>, S::Error> {
    let Some(name) = source.short_string()? else {
        return Ok(None);
    };
    let Ok(name) = PrintableString::new(name) else {
        return Ok(None);
    };
    let Some(pointer_class) = source.short()? else {
        return Ok(None);
    };
    let Some(n_elements) = source.index()? else {
        return Ok(None);
    };
    let data_type = if pointer_class == 0 {
        let Some(code) = source.short_string()? else {
            return Ok(None);
        };
        let Some(data_type) = DataType::read(&code) else {
            return Ok(None);
        };
        data_type
    } else {
        DataType::Pointer
    };
    let transmit = if n_elements == 1 {
        match source.transmit_flag()? {
            Some(0) => false,
            Some(1) => true,
            _ => return Ok(None),
        }
    } else {
        true
    };
    Ok(Some(SchemaField {
        name,
        data_type,
        pointer_class,
        n_elements,
        transmit,
    }))
}

fn read_definition(
    view: &mut View<'_>,
    version: BaseVersion,
    kind: u16,
    count: u8,
) -> Option<SchemaPlan> {
    match read_edit_program(view, version, kind, count) {
        Ok(plan) => plan,
        Err(never) => match never {},
    }
}

pub(crate) fn read_edit_program<S: SchemaSource>(
    source: &mut S,
    version: BaseVersion,
    kind: u16,
    count: u8,
) -> Result<Option<SchemaPlan>, S::Error> {
    let original = base::fields(version, kind);

    let mut fields = Vec::new();
    let mut custom = None;
    if count == 255 {
        let Some(original) = original else {
            return Ok(None);
        };
        for field in original {
            let Ok(field) = own_field(field) else {
                return Ok(None);
            };
            fields.push(field);
        }
    } else if let Some(original) = original {
        let mut cursor = 0_usize;
        loop {
            let Some(opcode) = source.opcode()? else {
                return Ok(None);
            };
            if opcode == b'Z' {
                break;
            }
            let field = match opcode {
                b'C' | b'D' => {
                    let Some(field) = original.get(cursor) else {
                        return Ok(None);
                    };
                    let Some(next_cursor) = cursor.checked_add(1) else {
                        return Ok(None);
                    };
                    cursor = next_cursor;
                    if opcode == b'C' {
                        let Ok(field) = own_field(field) else {
                            return Ok(None);
                        };
                        Some(field)
                    } else {
                        None
                    }
                }
                b'I' if cursor < original.len() => descriptor(source)?,
                b'A' if cursor == original.len() => descriptor(source)?,
                _ => return Ok(None),
            };
            if let Some(field) = field {
                if fields.len() == usize::from(count) {
                    return Ok(None);
                }
                fields.push(field);
            }
        }
        if fields.len() != usize::from(count) {
            return Ok(None);
        }
    } else {
        let Some(name) = source.short_string()? else {
            return Ok(None);
        };
        let Some(description) = source.short_string()? else {
            return Ok(None);
        };
        custom = Some((name, description));
        for _ in 0..count {
            let Some(field) = descriptor(source)? else {
                return Ok(None);
            };
            fields.push(field);
        }
    }
    let (custom_name, custom_description) = match custom {
        Some((name, description)) => (Some(name), Some(description)),
        None => (None, None),
    };
    Ok(Some(SchemaPlan {
        kind,
        fields,
        custom_name,
        custom_description,
    }))
}

pub(crate) fn base_plan(
    version: BaseVersion,
    assumed: Option<AssumedFieldLists>,
    kind: u16,
) -> Result<Option<SchemaPlan>, CodecError> {
    match assumed {
        Some(lists) => base::assumed_fields(lists, kind),
        None => base::fields(version, kind),
    }
    .map(|fields| own_definition(kind, fields))
    .transpose()
}

fn own_field(field: &BorrowedField<'_>) -> Result<SchemaField, CodecError> {
    let name = PrintableString::new(field.name.to_owned())
        .map_err(|_| CodecError::Malformed("invalid Parasolid schema field name".into()))?;
    Ok(SchemaField {
        name,
        data_type: field.data_type,
        pointer_class: field.pointer_class,
        n_elements: field.n_elements,
        transmit: field.transmit,
    })
}

fn own_definition(kind: u16, fields: &[BorrowedField<'_>]) -> Result<SchemaPlan, CodecError> {
    let mut owned = Vec::new();
    owned
        .try_reserve_exact(fields.len())
        .map_err(|_| CodecError::Malformed("Parasolid schema field allocation failed".into()))?;
    for field in fields {
        owned.push(own_field(field)?);
    }
    Ok(SchemaPlan {
        kind,
        fields: owned,
        custom_name: None,
        custom_description: None,
    })
}

#[cfg(test)]
mod tests;
