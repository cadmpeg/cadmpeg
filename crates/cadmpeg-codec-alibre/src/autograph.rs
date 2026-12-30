// SPDX-License-Identifier: Apache-2.0
//! The `AUTOGRAPH_DATA` stream: the names of the faces of the body and the
//! topology signatures of the history.
//!
//! The stream is a list of records, each a little-endian 32-bit length and
//! that many bytes of text. A face record reads `#<n>{512,0,<state>,0,<k>,<code>[,<d>...]}`
//! and an edge record inside a signature reads `{513,0,0[#<a>][#<b>]}`. A
//! signature record reads `#<n>[<target>]`, where the target is a face record
//! `#<f>` or an edge record. The `Autograph-Alibre-attrib` attribute of a
//! `SAB_DATA` face holds `[#<n>]`, the face record that names the face, and the
//! face that a later feature split from another holds `[#<n>#<p>...]`: the
//! record of the face it was split from, then a piece record for each split.
//! A piece record reads `#<p>{512,0,<state>,0,1[#<w>]}`: its state is the
//! state of the feature that split the face, and `w` is the face record of
//! that feature which bounds the piece. A fillet-face record reads
//! `#<n>{512,<i>,<state>,0,7,F[{513,0,0[#<a>][#<b>]}]}`: it names the face that
//! the fillet of that state made on its edge `i`, which lay between the faces
//! of the records `a` and `b`.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::View;

const FACE_CLASS: &str = "512";
const EDGE_CLASS: &str = "513";
pub(crate) const EXTRUSION_KIND: u32 = 3;
pub(crate) const REVOLUTION_KIND: u32 = 5;
const FILLET_KIND: &str = "7";
const FILLET_CODE: &str = "F";
const PIECE_KIND: &str = "1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FaceCode {
    Lateral,
    Front,
    Back,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FaceRecord {
    pub(crate) state: u32,
    pub(crate) kind: u32,
    pub(crate) code: FaceCode,
    pub(crate) numbers: Vec<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PieceRecord {
    pub(crate) state: u32,
    pub(crate) wall: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FilletRecord {
    pub(crate) state: u32,
    pub(crate) edge: (u32, u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    Face(u32),
    Edge(u32, u32),
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Autograph {
    faces: BTreeMap<u32, FaceRecord>,
    fillets: BTreeMap<u32, FilletRecord>,
    pieces: BTreeMap<u32, PieceRecord>,
    signatures: BTreeMap<u32, Target>,
    /// Whether every record of the stream read.
    pub(crate) complete: bool,
}

fn number(text: &str) -> Option<u32> {
    text.strip_prefix('#')?.parse().ok()
}

pub(crate) fn edge(text: &str) -> Option<Target> {
    let inner = text.strip_prefix('{')?.strip_suffix('}')?;
    let (head, faces) = inner.split_once('[')?;
    let mut head = head.split(',');
    if head.next()? != EDGE_CLASS
        || head.next()? != "0"
        || head.next()? != "0"
        || head.next().is_some()
    {
        return None;
    }
    let faces = faces.strip_suffix(']')?;
    let (first, second) = faces.split_once("][")?;
    Some(Target::Edge(number(first)?, number(second)?))
}

fn face(body: &str) -> Option<FaceRecord> {
    let mut fields = body.split(',');
    if fields.next()? != FACE_CLASS || fields.next()? != "0" {
        return None;
    }
    let state = fields.next()?.parse().ok()?;
    if fields.next()? != "0" {
        return None;
    }
    let kind = fields.next()?.parse().ok()?;
    let code = match fields.next()? {
        "LF" => FaceCode::Lateral,
        "FF" => FaceCode::Front,
        "BF" => FaceCode::Back,
        _ => return None,
    };
    let numbers = fields
        .map(|field| field.parse().ok())
        .collect::<Option<Vec<u32>>>()?;
    Some(FaceRecord {
        state,
        kind,
        code,
        numbers,
    })
}

impl FaceRecord {
    pub(crate) fn from_signature(text: &str) -> Option<Self> {
        let body = text.strip_prefix("[{")?.strip_suffix("}]")?;
        if body.contains(['{', '[', '}', ']']) {
            return None;
        }
        face(body)
    }

    pub(crate) fn signature(&self) -> String {
        let code = match self.code {
            FaceCode::Lateral => "LF",
            FaceCode::Front => "FF",
            FaceCode::Back => "BF",
        };
        let mut text = format!("[{{{FACE_CLASS},0,{},0,{},{code}", self.state, self.kind);
        for number in &self.numbers {
            text.push(',');
            text.push_str(&number.to_string());
        }
        text.push_str("}]");
        text
    }
}

pub(crate) fn piece(head: &str, wall: &str) -> Option<PieceRecord> {
    let mut fields = head.split(',');
    if fields.next()? != FACE_CLASS || fields.next()? != "0" {
        return None;
    }
    let state = fields.next()?.parse().ok()?;
    if fields.next()? != "0" || fields.next()? != PIECE_KIND || fields.next().is_some() {
        return None;
    }
    Some(PieceRecord {
        state,
        wall: number(wall.strip_suffix(']')?)?,
    })
}

pub(crate) fn fillet(head: &str, target: &str) -> Option<FilletRecord> {
    let mut fields = head.split(',');
    if fields.next()? != FACE_CLASS || fields.next()?.parse::<u32>().is_err() {
        return None;
    }
    let state = fields.next()?.parse().ok()?;
    if fields.next()? != "0"
        || fields.next()? != FILLET_KIND
        || fields.next()? != FILLET_CODE
        || fields.next().is_some()
    {
        return None;
    }
    let Target::Edge(first, second) = edge(target.strip_suffix(']')?)? else {
        return None;
    };
    Some(FilletRecord {
        state,
        edge: (first, second),
    })
}

impl Autograph {
    /// Reads every record that is whole. A damaged record costs itself, and a
    /// cut frame ends the stream. `None` when the stream holds damage and no
    /// record at all.
    pub(crate) fn parse(mut stream: View<'_>) -> Option<Self> {
        let mut parsed = Self {
            complete: true,
            ..Self::default()
        };
        let mut read = false;
        while stream.remaining() > 0 {
            let text = stream
                .u32_le()
                .and_then(|length| usize::try_from(length).ok())
                .and_then(|length| stream.take(length));
            let Some(text) = text else {
                parsed.complete = false;
                break;
            };
            if parsed.record(text).is_some() {
                read = true;
            } else {
                parsed.complete = false;
            }
        }
        (parsed.complete || read).then_some(parsed)
    }

    /// Admits one record. A record of an unknown class reads and adds nothing.
    fn record(&mut self, text: &[u8]) -> Option<()> {
        let text = std::str::from_utf8(text).ok()?;
        let open = text.find(['{', '['])?;
        let id: u32 = text
            .strip_prefix('#')?
            .get(..open.checked_sub(1)?)?
            .parse()
            .ok()?;
        let body = text.get(open.checked_add(1)?..)?;
        let opener = text.as_bytes().get(open)?;
        if *opener == b'{' {
            let body = body.strip_suffix('}')?;
            let (head, tail) = body.split_once('[').unwrap_or((body, ""));
            if let Some(record) = face(head) {
                self.faces.insert(id, record);
            } else if let Some(record) = piece(head, tail) {
                self.pieces.insert(id, record);
            } else if let Some(record) = fillet(head, tail) {
                self.fillets.insert(id, record);
            }
        } else {
            let body = body.strip_suffix(']')?;
            let target = number(body).map(Target::Face).or_else(|| edge(body));
            if let Some(target) = target {
                self.signatures.insert(id, target);
            }
        }
        Some(())
    }

    pub(crate) fn face(&self, record: u32) -> Option<&FaceRecord> {
        self.faces.get(&record)
    }

    pub(crate) fn fillet(&self, record: u32) -> Option<&FilletRecord> {
        self.fillets.get(&record)
    }

    pub(crate) fn piece(&self, record: u32) -> Option<&PieceRecord> {
        self.pieces.get(&record)
    }

    pub(crate) fn target(&self, signature: &str) -> Option<Target> {
        self.signatures.get(&number(signature)?).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_inline_signature_is_a_face_record_in_brackets() {
        for text in [
            "[{512,0,1,0,3,FF}]",
            "[{512,0,1,0,3,BF}]",
            "[{512,0,1,0,3,LF,1}]",
            "[{512,0,2,0,3,LF,65537}]",
        ] {
            let record = FaceRecord::from_signature(text).unwrap();
            assert_eq!(record.signature(), text);
        }
        let record = FaceRecord::from_signature("[{512,0,2,0,3,LF,65537}]").unwrap();
        assert_eq!(
            record,
            FaceRecord {
                state: 2,
                kind: 3,
                code: FaceCode::Lateral,
                numbers: vec![65537],
            }
        );
        for text in [
            "{512,0,1,0,3,FF}",
            "[{513,0,1,0,3,FF}]",
            "[{512,0,1,0,3,XF}]",
            "[{512,0,1,0,3,FF,x}]",
            "[{512,0,1,0,3,F[{513,0,0[#0][#2]}]}]",
            "#4",
            "3922767D-C201-427B-AD5C-9C63204D57C0",
        ] {
            assert_eq!(FaceRecord::from_signature(text), None, "{text}");
        }
    }

    #[test]
    fn a_damaged_record_costs_only_itself() {
        let mut bytes = Vec::new();
        for text in ["#1{512,0,1,0,3,FF}", "x", "#3{512,0,1,0,3,BF}"] {
            bytes.extend_from_slice(&u32::try_from(text.len()).unwrap().to_le_bytes());
            bytes.extend_from_slice(text.as_bytes());
        }
        bytes.extend_from_slice(&[99, 0, 0, 0, b'#']);
        let parsed = Autograph::parse(View::over_retained(&bytes)).expect("the sound records");
        assert!(parsed.face(1).is_some());
        assert!(parsed.face(3).is_some());
    }

    #[test]
    fn a_stream_that_is_not_framed_does_not_parse() {
        let parse = |bytes: &[u8]| Autograph::parse(View::over_retained(bytes));
        assert_eq!(parse(&[9, 0, 0, 0, b'#']), None);
        assert_eq!(parse(&[1, 0]), None);
        assert!(parse(&[]).is_some());
    }
}
