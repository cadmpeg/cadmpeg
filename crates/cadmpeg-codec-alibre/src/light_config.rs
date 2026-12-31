// SPDX-License-Identifier: Apache-2.0
//! The `LIGHT_CONFIGURATION_DATA` stream: a compact mirror of the
//! configuration list in `STEP_DATA` (`alibre.md` §1.3).
//!
//! Layout:
//! - `active_index: u32 LE` (attribute 1 of the active configuration in
//!   `STEP_DATA`)
//! - repeated configuration entries until end of stream:
//!   - `kind: u32 LE` (`1` for a part, `2` for an assembly)
//!   - `name`: big-endian 16-bit length and UTF-8 bytes (attribute 0)
//!   - `index: u32 LE` (attribute 1)
//!   - `flag: u8` (`1` when configuration attribute 5 is `1`, `0` when it is
//!     `2`)
//!   - `face_rgba: [u8; 4]` (attribute 11[0] as RGBA in a part; zero in an
//!     assembly)
//!   - `edge_rgba: [u8; 4]` (attribute 11[2] as RGBA in a part; zero in an
//!     assembly)
//!   - `tail: [u8; 16]` (all zero in every verified stream)
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;

use crate::container::DocumentKind;
use crate::part21::{Part21, Value};
use crate::references::framed_text;

const PART_KIND: u32 = 1;
const ASSEMBLY_KIND: u32 = 2;
const ZERO_COLOR: [u8; 4] = [0; 4];
const ZERO_TAIL: [u8; 16] = [0; 16];

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry<'a> {
    kind: u32,
    name: &'a str,
    index: u32,
    flag: u8,
    face_rgba: [u8; 4],
    edge_rgba: [u8; 4],
    tail: [u8; 16],
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LightConfigurations<'a> {
    active_index: u32,
    entries: Vec<Entry<'a>>,
}

fn parse(mut stream: View<'_>) -> Option<LightConfigurations<'_>> {
    let active_index = stream.u32_le()?;
    let mut entries = Vec::new();
    while stream.remaining() > 0 {
        let kind = stream.u32_le()?;
        let name = framed_text(&mut stream)?;
        let index = stream.u32_le()?;
        let flag = stream.u8()?;
        let face_rgba: [u8; 4] = stream.take(4)?.try_into().ok()?;
        let edge_rgba: [u8; 4] = stream.take(4)?.try_into().ok()?;
        let tail: [u8; 16] = stream.take(16)?.try_into().ok()?;
        entries.push(Entry {
            kind,
            name,
            index,
            flag,
            face_rgba,
            edge_rgba,
            tail,
        });
    }
    (!entries.is_empty()).then_some(LightConfigurations {
        active_index,
        entries,
    })
}

pub(crate) fn argb_i32_to_rgba(value: i64) -> Option<[u8; 4]> {
    let bits = i32::try_from(value).ok()?.to_be_bytes();
    Some([bits[1], bits[2], bits[3], bits[0]])
}

/// Whether `LIGHT_CONFIGURATION_DATA` matches the `STEP_DATA` configuration
/// records with no unverified fields.
pub(crate) fn is_carried(stream: View<'_>, part: &Part21, kind: DocumentKind) -> bool {
    let Some(parsed) = parse(stream) else {
        return false;
    };
    let (root_class, list_attr, active_attr, cfg_class, expected_kind) = match kind {
        DocumentKind::Part => ("DESIGNPART", 26, 27, "DESIGNPARTCONFIGURATION", PART_KIND),
        DocumentKind::Assembly => (
            "DESIGNASSEMBLY",
            25,
            26,
            "DESIGNASSEMBLYCONFIGURATION",
            ASSEMBLY_KIND,
        ),
        DocumentKind::Drawing => return false,
    };
    let mut roots = part
        .instances
        .values()
        .filter(|instance| instance.name == root_class);
    let (Some(root), None) = (roots.next(), roots.next()) else {
        return false;
    };
    let Some(configs) = root.arg(list_attr).and_then(Value::refs) else {
        return false;
    };
    let Some(active_id) = root.arg(active_attr).and_then(Value::as_ref) else {
        return false;
    };
    let Some(active_index) = part
        .of(active_id, cfg_class)
        .and_then(|cfg| cfg.arg(1))
        .and_then(Value::as_int)
        .and_then(|value| u32::try_from(value).ok())
    else {
        return false;
    };
    if parsed.active_index != active_index || parsed.entries.len() != configs.len() {
        return false;
    }
    parsed.entries.iter().zip(configs).all(|(entry, cfg_id)| {
        let Some(cfg) = part.of(cfg_id, cfg_class) else {
            return false;
        };
        let Some(name) = cfg.arg(0).and_then(Value::as_str) else {
            return false;
        };
        let Some(index) = cfg
            .arg(1)
            .and_then(Value::as_int)
            .and_then(|value| u32::try_from(value).ok())
        else {
            return false;
        };
        let expected_flag = match cfg.arg(5).and_then(Value::as_int) {
            Some(1) => 1,
            Some(2) => 0,
            _ => return false,
        };
        let (expected_face, expected_edge) = match kind {
            DocumentKind::Part => {
                let Some(colors) = cfg.arg(11).and_then(Value::as_list) else {
                    return false;
                };
                let (Some(face), Some(edge)) = (
                    colors
                        .first()
                        .and_then(Value::as_int)
                        .and_then(argb_i32_to_rgba),
                    colors
                        .get(2)
                        .and_then(Value::as_int)
                        .and_then(argb_i32_to_rgba),
                ) else {
                    return false;
                };
                (face, edge)
            }
            DocumentKind::Assembly | DocumentKind::Drawing => (ZERO_COLOR, ZERO_COLOR),
        };
        entry.kind == expected_kind
            && entry.name == name
            && entry.index == index
            && entry.flag == expected_flag
            && entry.face_rgba == expected_face
            && entry.edge_rgba == expected_edge
            && entry.tail == ZERO_TAIL
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    fn parse_step(text: &str) -> Part21 {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
        crate::part21::parse(&ctx, text.as_bytes()).unwrap()
    }

    fn encode(active_index: u32, entries: &[Entry<'_>]) -> Vec<u8> {
        let mut out = active_index.to_le_bytes().to_vec();
        for entry in entries {
            out.extend_from_slice(&entry.kind.to_le_bytes());
            out.extend_from_slice(&u16::try_from(entry.name.len()).unwrap().to_be_bytes());
            out.extend_from_slice(entry.name.as_bytes());
            out.extend_from_slice(&entry.index.to_le_bytes());
            out.push(entry.flag);
            out.extend_from_slice(&entry.face_rgba);
            out.extend_from_slice(&entry.edge_rgba);
            out.extend_from_slice(&entry.tail);
        }
        out
    }

    #[test]
    fn matching_part_and_assembly_light_configs_are_carried() {
        let part = parse_step(
            "DATA;
#1=DESIGNPARTCONFIGURATION('Config<1>',0,0,2,3225,1,1,-1,(),(),($),(-1973791,0,-13158601,0,0,0,0));
#2=DESIGNPART('',(),(),$,$,$,$,(),0,$,2,2,1,1,(),(),(),$,$,(),$,$,0,0,0,.F.,(#1),#1,3,$);
ENDSEC;",
        );
        let bytes = encode(
            0,
            &[Entry {
                kind: 1,
                name: "Config<1>",
                index: 0,
                flag: 1,
                face_rgba: [0xe1, 0xe1, 0xe1, 0xff],
                edge_rgba: [0x37, 0x37, 0x37, 0xff],
                tail: ZERO_TAIL,
            }],
        );
        assert!(is_carried(
            View::over_retained(&bytes),
            &part,
            DocumentKind::Part
        ));

        let mut nonzero_tail = bytes.clone();
        *nonzero_tail.last_mut().unwrap() = 1;
        assert!(!is_carried(
            View::over_retained(&nonzero_tail),
            &part,
            DocumentKind::Part
        ));

        let wrong_color = encode(
            0,
            &[Entry {
                kind: 1,
                name: "Config<1>",
                index: 0,
                flag: 1,
                face_rgba: [0x00, 0xe1, 0xe1, 0xff],
                edge_rgba: [0x37, 0x37, 0x37, 0xff],
                tail: ZERO_TAIL,
            }],
        );
        assert!(!is_carried(
            View::over_retained(&wrong_color),
            &part,
            DocumentKind::Part
        ));
    }

    #[test]
    fn multi_config_assembly_verifies_names_indices_and_flags() {
        let asm = parse_step(
            "DATA;
#1=DESIGNASSEMBLYCONFIGURATION('Config<1>',0,0,2,3326,2,-1,-1);
#2=DESIGNASSEMBLYCONFIGURATION('Alt',1,0,2,3326,2,-1,-1);
#3=DESIGNASSEMBLY('',(),(),$,$,$,$,(),0,$,2,2,1,1,(),(),(),$,$,(),(),(),(),(),$,(#1,#2),#1);
ENDSEC;",
        );
        let entries = [
            Entry {
                kind: 2,
                name: "Config<1>",
                index: 0,
                flag: 0,
                face_rgba: ZERO_COLOR,
                edge_rgba: ZERO_COLOR,
                tail: ZERO_TAIL,
            },
            Entry {
                kind: 2,
                name: "Alt",
                index: 1,
                flag: 0,
                face_rgba: ZERO_COLOR,
                edge_rgba: ZERO_COLOR,
                tail: ZERO_TAIL,
            },
        ];
        let bytes = encode(0, &entries);
        assert!(is_carried(
            View::over_retained(&bytes),
            &asm,
            DocumentKind::Assembly
        ));

        let wrong_active = encode(1, &entries);
        assert!(!is_carried(
            View::over_retained(&wrong_active),
            &asm,
            DocumentKind::Assembly
        ));
    }
}
