// SPDX-License-Identifier: Apache-2.0
//! Shared Autodesk FBX node-tree representation used by binary and ASCII parsers.

use cadmpeg_ir::report::loss::LossNote;

use crate::dialect::FbxDialect;

/// Parsed FBX document tree produced by either the binary or ASCII parser.
#[derive(Debug, Clone)]
pub(crate) struct FbxDocument {
    pub(crate) dialect: FbxDialect,
    /// Binary file header version (e.g. `7400`, `7500`) or ASCII header comment version.
    pub(crate) binary_version: Option<u32>,
    /// Top-level FBX node records.
    pub(crate) nodes: Vec<FbxNode>,
    /// Total node count visited across the tree.
    pub(crate) total_node_count: usize,
    /// Transfer losses emitted during framing/node-tree parsing.
    pub(crate) losses: Vec<LossNote>,
}

/// One named FBX node record with typed properties and nested child nodes.
#[derive(Debug, Clone)]
pub(crate) struct FbxNode {
    pub(crate) name: String,
    pub(crate) properties: Vec<FbxProperty>,
    pub(crate) children: Vec<FbxNode>,
}

/// One typed FBX node property value.
#[derive(Debug, Clone)]
pub(crate) enum FbxProperty {
    Bool(bool),
    I16(i16),
    I32(i32),
    I64(i64),
    F32(f32),
    F64(f64),
    String(String),
    /// Byte length of an opaque binary `R` property (payload omitted from retained AST).
    RawLen(usize),
    /// Retained binary `R` payload bytes (e.g. embedded `Video` `Content` PNG/JPEG).
    RawBytes(Vec<u8>),
    BoolArray(Vec<bool>),
    I32Array(Vec<i32>),
    I64Array(Vec<i64>),
    F32Array(Vec<f32>),
    F64Array(Vec<f64>),
}

impl FbxProperty {
    /// Returns the number of elements for typed array properties.
    pub(crate) fn array_len(&self) -> Option<usize> {
        match self {
            Self::BoolArray(v) => Some(v.len()),
            Self::I32Array(v) => Some(v.len()),
            Self::I64Array(v) => Some(v.len()),
            Self::F32Array(v) => Some(v.len()),
            Self::F64Array(v) => Some(v.len()),
            _ => None,
        }
    }

    /// Returns the byte length for opaque or retained binary `R` properties.
    pub(crate) fn raw_len(&self) -> Option<usize> {
        match self {
            Self::RawLen(len) => Some(*len),
            Self::RawBytes(bytes) => Some(bytes.len()),
            _ => None,
        }
    }

    /// Returns retained raw bytes for binary `R` properties, when kept.
    pub(crate) fn as_raw_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::RawBytes(bytes) => Some(bytes.as_slice()),
            _ => None,
        }
    }

    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(text) => Some(text.as_str()),
            _ => None,
        }
    }

    pub(crate) fn as_i64(&self) -> Option<i64> {
        match *self {
            Self::I16(v) => Some(i64::from(v)),
            Self::I32(v) => Some(i64::from(v)),
            Self::I64(v) => Some(v),
            Self::Bool(v) => Some(i64::from(v)),
            _ => None,
        }
    }

    pub(crate) fn as_f64(&self) -> Option<f64> {
        match *self {
            Self::F32(v) => Some(f64::from(v)),
            Self::F64(v) => Some(v),
            Self::I16(v) => Some(f64::from(v)),
            Self::I32(v) => Some(f64::from(v)),
            Self::I64(v) => i32::try_from(v).ok().map(f64::from),
            _ => None,
        }
    }

    pub(crate) fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(v) => Some(*v),
            Self::I16(v) => Some(*v != 0),
            Self::I32(v) => Some(*v != 0),
            Self::I64(v) => Some(*v != 0),
            Self::F32(v) => Some(*v != 0.0),
            Self::F64(v) => Some(*v != 0.0),
            Self::String(text) => match text.trim() {
                "1" | "T" | "Y" | "true" | "TRUE" => Some(true),
                "0" | "F" | "N" | "false" | "FALSE" => Some(false),
                _ => None,
            },
            _ => None,
        }
    }
}

impl FbxNode {
    pub(crate) fn child(&self, name: &str) -> Option<&Self> {
        self.children.iter().find(|child| child.name == name)
    }

    pub(crate) fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Self> {
        self.children.iter().filter(move |child| child.name == name)
    }

    /// Extracts floating-point array elements from a nested ASCII `a:` child
    /// node, a binary array property, or inline scalar properties.
    pub(crate) fn extract_f64_values(&self) -> Option<Vec<f64>> {
        if let Some(a_node) = self.child("a") {
            return extract_f64_from_props(&a_node.properties);
        }
        extract_f64_from_props(&self.properties)
    }

    /// Extracts 32-bit integer array elements from a nested ASCII `a:` child
    /// node, a binary array property, or inline scalar properties.
    pub(crate) fn extract_i32_values(&self) -> Option<Vec<i32>> {
        if let Some(a_node) = self.child("a") {
            return extract_i32_from_props(&a_node.properties);
        }
        extract_i32_from_props(&self.properties)
    }
}

fn extract_f64_from_props(props: &[FbxProperty]) -> Option<Vec<f64>> {
    for prop in props {
        match prop {
            FbxProperty::F64Array(values) => return Some(values.clone()),
            FbxProperty::F32Array(values) => {
                return Some(values.iter().map(|&v| f64::from(v)).collect());
            }
            FbxProperty::I32Array(values) => {
                return Some(values.iter().map(|&v| f64::from(v)).collect());
            }
            FbxProperty::I64Array(values) => {
                let mut out = Vec::with_capacity(values.len());
                for &v in values {
                    out.push(i32::try_from(v).ok().map(f64::from)?);
                }
                return Some(out);
            }
            _ => {}
        }
    }
    if props.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(props.len());
    for prop in props {
        out.push(prop.as_f64()?);
    }
    Some(out)
}

fn extract_i32_from_props(props: &[FbxProperty]) -> Option<Vec<i32>> {
    for prop in props {
        match prop {
            FbxProperty::I32Array(values) => return Some(values.clone()),
            FbxProperty::I64Array(values) => {
                let mut out = Vec::with_capacity(values.len());
                for &v in values {
                    out.push(i32::try_from(v).ok()?);
                }
                return Some(out);
            }
            _ => {}
        }
    }
    if props.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(props.len());
    for prop in props {
        let v = prop.as_i64()?;
        out.push(i32::try_from(v).ok()?);
    }
    Some(out)
}

/// Splits an FBX object name encoded as binary `"Name\0\x01Class"` or ASCII
/// `"Class::Name"` into a clean display name.
pub(crate) fn clean_object_name(raw: &str) -> String {
    if let Some((name, _class)) = raw.split_once("\0\x01") {
        return name.trim().to_owned();
    }
    if let Some((_class, name)) = raw.split_once("::") {
        return name.trim().to_owned();
    }
    raw.trim_matches('\0').trim().to_owned()
}
