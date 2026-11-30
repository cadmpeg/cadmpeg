// SPDX-License-Identifier: Apache-2.0
//! The `AUTOGRAPH_DATA` stream: the names of the faces of the body and the
//! topology signatures of the history.
//!
//! The stream is a list of records, each a little-endian 32-bit length and
//! that many bytes of text. A face record reads `#<n>{512,0,<state>,0,<k>,<code>[,<d>...]}`
//! and an edge record inside a signature reads `{513,0,0[#<a>][#<b>]}`. A
//! signature record reads `#<n>[<target>]`, where the target is a face record
//! `#<f>` or an edge record. The `Autograph-Alibre-attrib` attribute of a
//! `SAB_DATA` face holds `[#<n>]`, the face record that names the face.

use std::collections::BTreeMap;

use cadmpeg_core::decode::View;

/// The record class of a face record.
const FACE_CLASS: &str = "512";
/// The record class of an edge record.
const EDGE_CLASS: &str = "513";

/// The code a face record states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FaceCode {
    /// `LF`: a lateral face of the feature.
    Lateral,
    /// `FF`: the front face of the feature.
    Front,
    /// `BF`: the back face of the feature.
    Back,
}

/// One face record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FaceRecord {
    /// The state of the face: the index of the `DESIGNSTATE` of the feature that
    /// made the face, and the `StateID-Alibre-attrib` of the face.
    pub(crate) state: u32,
    /// The integer after the second zero, which the decoder compares as
    /// stated and does not read.
    pub(crate) k: u32,
    pub(crate) code: FaceCode,
    /// The numbers that follow the code.
    pub(crate) numbers: Vec<u32>,
}

/// What a signature record selects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    /// A face, by its face record.
    Face(u32),
    /// An edge, by the two face records beside it.
    Edge(u32, u32),
}

/// The parsed stream.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Autograph {
    faces: BTreeMap<u32, FaceRecord>,
    signatures: BTreeMap<u32, Target>,
}

/// The number of a `#<n>` reference.
fn number(text: &str) -> Option<u32> {
    text.strip_prefix('#')?.parse().ok()
}

/// The two face records of `{513,0,0[#<a>][#<b>]}`.
fn edge(text: &str) -> Option<Target> {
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

/// The face record of the text between the braces of `#<n>{...}`.
fn face(body: &str) -> Option<FaceRecord> {
    let mut fields = body.split(',');
    if fields.next()? != FACE_CLASS || fields.next()? != "0" {
        return None;
    }
    let state = fields.next()?.parse().ok()?;
    if fields.next()? != "0" {
        return None;
    }
    let k = fields.next()?.parse().ok()?;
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
        k,
        code,
        numbers,
    })
}

impl FaceRecord {
    /// The face record that an inline signature `[{512,0,<s>,0,<k>,<code>[,<d>...]}]`
    /// states, the text of a record of the stream between braces and in square
    /// brackets. `None` for any other text, a fillet-face record included.
    pub(crate) fn from_signature(text: &str) -> Option<Self> {
        let body = text.strip_prefix("[{")?.strip_suffix("}]")?;
        if body.contains(['{', '[', '}', ']']) {
            return None;
        }
        face(body)
    }

    /// The inline signature of the record: the text that `from_signature`
    /// reads back.
    pub(crate) fn signature(&self) -> String {
        let code = match self.code {
            FaceCode::Lateral => "LF",
            FaceCode::Front => "FF",
            FaceCode::Back => "BF",
        };
        let mut text = format!("[{{{FACE_CLASS},0,{},0,{},{code}", self.state, self.k);
        for number in &self.numbers {
            text.push(',');
            text.push_str(&number.to_string());
        }
        text.push_str("}]");
        text
    }
}

impl Autograph {
    /// The records of the stream. `None` where the stream is not a sequence of
    /// length-prefixed text records. A record of a class the decoder does not
    /// read is skipped.
    pub(crate) fn parse(mut stream: View<'_>) -> Option<Self> {
        let mut parsed = Self::default();
        while stream.remaining() > 0 {
            let length = usize::try_from(stream.u32_le()?).ok()?;
            let text = stream.take(length)?;
            let text = std::str::from_utf8(text).ok()?;
            let open = text.find(['{', '['])?;
            let id: u32 = text.strip_prefix('#')?.get(..open - 1)?.parse().ok()?;
            let body = text.get(open + 1..)?;
            let opener = text.as_bytes().get(open)?;
            if *opener == b'{' {
                let body = body.strip_suffix('}')?;
                if let Some(record) = face(body.split('[').next()?) {
                    parsed.faces.insert(id, record);
                }
            } else {
                let body = body.strip_suffix(']')?;
                let target = number(body).map(Target::Face).or_else(|| edge(body));
                if let Some(target) = target {
                    parsed.signatures.insert(id, target);
                }
            }
        }
        Some(parsed)
    }

    /// The face record `record`.
    pub(crate) fn face(&self, record: u32) -> Option<&FaceRecord> {
        self.faces.get(&record)
    }

    /// What the topology signature `signature`, of the form `#<n>`, selects.
    pub(crate) fn target(&self, signature: &str) -> Option<Target> {
        self.signatures.get(&number(signature)?).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(records: &[&str]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for record in records {
            bytes.extend_from_slice(&u32::try_from(record.len()).unwrap().to_le_bytes());
            bytes.extend_from_slice(record.as_bytes());
        }
        bytes
    }

    #[test]
    fn face_records_and_signatures_parse() {
        let bytes = stream(&[
            "#0{512,0,1,0,3,LF,1}",
            "#1{512,0,1,0,3,FF}",
            "#2{512,0,1,0,3,BF}",
            "#3{512,0,2,0,7,F[{513,0,0[#0][#2]}]}",
            "#0[{513,0,0[#0][#2]}]",
            "#1[#2]",
        ]);
        let parsed = Autograph::parse(View::over_retained(&bytes)).unwrap();
        assert_eq!(
            parsed.face(0),
            Some(&FaceRecord {
                state: 1,
                k: 3,
                code: FaceCode::Lateral,
                numbers: vec![1],
            })
        );
        assert_eq!(parsed.face(1).unwrap().code, FaceCode::Front);
        assert_eq!(parsed.face(2).unwrap().code, FaceCode::Back);
        // A fillet face record is not a face the decoder names.
        assert_eq!(parsed.face(3), None);
        assert_eq!(parsed.target("#0"), Some(Target::Edge(0, 2)));
        assert_eq!(parsed.target("#1"), Some(Target::Face(2)));
        assert_eq!(parsed.target("#2"), None);
        assert_eq!(parsed.target("0"), None);
    }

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
                k: 3,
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
    fn a_stream_that_is_not_framed_does_not_parse() {
        let parse = |bytes: &[u8]| Autograph::parse(View::over_retained(bytes));
        assert_eq!(parse(&[9, 0, 0, 0, b'#']), None);
        assert_eq!(parse(&[1, 0]), None);
        assert!(parse(&[]).is_some());
    }
}
