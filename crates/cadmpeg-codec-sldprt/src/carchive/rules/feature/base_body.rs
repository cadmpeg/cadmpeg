//! Imported base bodies: the `moBaseBody_c` head and trailer and the
//! `moAtom_c` records its head lists.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::mfc_string::MARKER as STRING_MARKER;
use std::collections::BTreeMap;

use cadmpeg_core::decode::View;

use super::super::super::reader::{bad, Ptr, Reader, Res, V};
use super::{bodyhead, feature, named, objat, PMARK};

const BASE_BODY_UNMARKED_ZEROS: usize = 64;

type HeadFields = BTreeMap<String, String>;

/// `moBaseBody_c`: the feature, its body head, its `moPMarkRecord_c` (or
/// [`BASE_BODY_UNMARKED_ZEROS`] zero bytes before a trailer) and, when present,
/// a `CString`, a u32 and the name, then the next object or u32 `0`.
pub(crate) fn basebody(r: &mut Reader<'_>) -> Res<V> {
    let (owner, head) = basebody_head(r)?;
    let (properties, result) = match head {
        Some(mut properties) => {
            let result = basebody_tail(r, &mut properties);
            (properties, result)
        }
        None => (BTreeMap::new(), Ok(V::None)),
    };
    if let Some(name) = owner {
        r.base_bodies.push(super::super::super::reader::BaseBody {
            lane: String::new(),
            name,
            properties,
            assumed: false,
            tail_unread: result.is_err(),
        });
    }
    result
}

pub(crate) fn basebody_head(r: &mut Reader<'_>) -> Res<(Option<String>, Option<HeadFields>)> {
    feature(r, "moBaseBody_c")?;
    let owner = r.open.last().and_then(|(_, at)| r.names.get(at)).cloned();
    if r.p == r.len() {
        return Ok((owner, None));
    }
    Ok((owner, Some(basebody_head_fields(r)?)))
}

pub(crate) fn basebody_head_fields(r: &mut Reader<'_>) -> Res<BTreeMap<String, String>> {
    let head = bodyhead(r, "moBaseBody_c")?;
    let mut properties = BTreeMap::new();
    for key in ["h", "n", "f", "m", "t", "g", "e", "x"] {
        if let Some(value) = head.get(key).as_int() {
            properties.insert(format!("BaseBodyHead_{key}"), value.to_string());
        }
    }
    if let V::Bytes(bytes) = head.get("XData") {
        properties.insert("BaseBodyHead_XData".into(), r.hex_bytes(bytes)?);
    }
    if let V::List(inputs) = head.get("N") {
        for (index, input) in inputs.iter().enumerate() {
            let reference = match input {
                V::Ptr(pointer) => match &**pointer {
                    Ptr::Null => Some(0),
                    Ptr::Ref { index, .. } => Some(*index),
                    Ptr::Obj { .. } => None,
                },
                _ => None,
            };
            if let Some(reference) = reference {
                properties.insert(format!("BaseBodyHead_N_Ref_{index}"), reference.to_string());
            }
            if let V::Ptr(pointer) = input {
                if let Ptr::Obj { class, value } = &**pointer {
                    if &**class == "moAtom_c" {
                        properties.insert(
                            format!("BaseBodyHead_N_Atom_Class_{index}"),
                            class.to_string(),
                        );
                        for key in ["header", "data"] {
                            if let V::Bytes(bytes) = value.get(key) {
                                properties.insert(
                                    format!("BaseBodyHead_N_Atom_{key}_{index}"),
                                    r.hex_bytes(bytes)?,
                                );
                            }
                        }
                    }
                }
            }
        }
    }
    if let V::List(values) = head.get("M") {
        for (index, value) in values.iter().enumerate() {
            if let Some(value) = value.as_int() {
                properties.insert(format!("BaseBodyHead_M_{index}"), value.to_string());
            }
        }
    }
    Ok(properties)
}

pub(crate) fn atom(r: &mut Reader<'_>) -> Res<V> {
    use crate::layout::{atom_compact_null_header as compact, atom_data};

    let header = if r.compact_base_body {
        let bytes = r.read_bytes(compact::LEN)?;
        if View::u16_le_at(&bytes, compact::NAME_TAG) != Some(0) {
            return Err(bad("compact atom name pointer is not null"));
        }
        bytes
    } else {
        let at = r.p;
        named(r)?;
        let len = r.p.checked_sub(at).ok_or_else(|| bad("atom header"))?;
        r.copy_bytes(at, len)?
    };
    let data = r.read_bytes(atom_data::LEN)?;
    Ok(V::map([
        ("header", V::Bytes(header)),
        ("data", V::Bytes(data)),
    ]))
}

pub(crate) fn basebody_tail(
    r: &mut Reader<'_>,
    properties: &mut BTreeMap<String, String>,
) -> Res<V> {
    if r.zeros(r.p, BASE_BODY_UNMARKED_ZEROS)
        && r.p
            .checked_add(BASE_BODY_UNMARKED_ZEROS)
            .is_some_and(|at| r.eq(at, &STRING_MARKER))
    {
        // Zero bytes in place of the mark record, then the trailer.
        r.skip(BASE_BODY_UNMARKED_ZEROS);
    } else {
        r.ptr(Some(PMARK))?;
    }
    let mut nm = V::None;
    if r.eq(r.p, &STRING_MARKER) {
        properties.insert("BaseBodyTrailerText".into(), r.cstring()?);
        properties.insert("BaseBodyTrailerWord".into(), r.u32()?.to_string());
        let name = r.cstring()?;
        properties.insert("BaseBodyTrailerName".into(), name.clone());
        nm = V::from(name);
    }
    if r.p < r.len() && !objat(r, r.p) {
        r.expect_zeros(4, "base body u32 0")?;
    }
    Ok(V::map([("name", nm)]))
}
