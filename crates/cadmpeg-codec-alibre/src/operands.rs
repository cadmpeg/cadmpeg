// SPDX-License-Identifier: Apache-2.0
//! The element that an operand of an assembly constraint names.
//!
//! The topology signature of an operand is the GUID of an origin datum of the
//! component or a face record between square brackets (`alibre.md` §5.2.1).
//! The `AUTOGRAPH_DATA` stream of a part writes three more forms between its
//! brackets: an edge record, a fillet-face record, and a piece record (§4.7).
//! No connector is read for these, and the refusal names the form.

use std::collections::BTreeMap;

use cadmpeg_core::text::is_guid_hyphenated;

use crate::assembly::{Datum, DatumKind, Datums};
use crate::autograph::{edge, fillet, piece, FaceRecord};

/// Why a face that a part names offers no connector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoConnector {
    /// A later feature split the face, so its record names no single face.
    Split,
    /// The surface of the face, which is neither a plane nor a cylinder.
    Surface(&'static str),
}

/// The faces of a part that offer no connector, by the inline signature of
/// their face record.
pub(crate) type NoConnectors = BTreeMap<String, NoConnector>;

/// The elements of a component that a constraint can name.
#[derive(Debug, Clone, Default)]
pub(crate) struct Elements {
    pub(crate) datums: Datums,
    pub(crate) refused: NoConnectors,
}

/// The element that a topology signature names, by the form of its text.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Element {
    /// An origin datum, by its GUID in upper case.
    Datum(String),
    /// A face, by the signature of its face record.
    Face(String),
    /// An edge between two faces.
    Edge,
    /// The face that a fillet made on an edge.
    FilletFace,
    /// A piece of a face that a later feature split.
    Piece,
    /// A text of no form that a public file shows.
    Unread,
}

impl Element {
    fn of(signature: &str) -> Self {
        if is_guid_hyphenated(signature) {
            return Self::Datum(signature.to_ascii_uppercase());
        }
        if let Some(record) = FaceRecord::from_signature(signature) {
            return Self::Face(record.signature());
        }
        let Some(record) = signature
            .strip_prefix('[')
            .and_then(|text| text.strip_suffix(']'))
        else {
            return Self::Unread;
        };
        if edge(record).is_some() {
            return Self::Edge;
        }
        let Some((head, tail)) = record
            .strip_prefix('{')
            .and_then(|text| text.strip_suffix('}'))
            .and_then(|text| text.split_once('['))
        else {
            return Self::Unread;
        };
        if fillet(head, tail).is_some() {
            Self::FilletFace
        } else if piece(head, tail).is_some() {
            Self::Piece
        } else {
            Self::Unread
        }
    }
}

/// The datum of the kind `wanted` that `signature` names among the `elements`
/// of the component `file`, or the reason it names none.
pub(crate) fn named<'e>(
    elements: Option<&'e Elements>,
    file: &str,
    signature: &str,
    wanted: DatumKind,
) -> Result<&'e Datum, String> {
    let element = Element::of(signature);
    let key = match &element {
        Element::Datum(key) | Element::Face(key) => key,
        Element::Edge => {
            return Err(format!(
                "the topology signature {signature:?} names an edge of {file}, and the decode reads no connector on an edge"
            ))
        }
        Element::FilletFace => {
            return Err(format!(
                "the topology signature {signature:?} names a fillet face of {file}, and the decode reads no connector on a fillet face"
            ))
        }
        Element::Piece => {
            return Err(format!(
                "the topology signature {signature:?} names a piece of a split face of {file}, and the decode reads no connector on a piece"
            ))
        }
        Element::Unread => {
            return Err(format!(
                "the topology signature {signature:?} of the component {file} is neither the GUID of a datum nor the face record of a face; the decode reads no other form"
            ))
        }
    };
    let Some(elements) = elements else {
        return Err(format!(
            "the component {file} is not decoded, so {signature} is unknown"
        ));
    };
    let Some(datum) = elements.datums.get(key) else {
        return Err(match (&element, elements.refused.get(key)) {
            (Element::Datum(_), _) => format!("the GUID {signature} names no datum of {file}"),
            (_, Some(NoConnector::Split)) => format!(
                "the face record {signature} of {file} was split by a later feature, so it names no single face (alibre.md section 4.7)"
            ),
            (_, Some(NoConnector::Surface(surface))) => format!(
                "the face record {signature} names a face of {file} on a {surface}, and the decode reads a connector on a plane or a cylinder only"
            ),
            (_, None) => format!(
                "the face record {signature} names no face of {file} that the part names (alibre.md section 4.7)"
            ),
        });
    };
    if datum.kind != wanted {
        return Err(format!(
            "{signature} names a {} of {file}, where the mate needs one of the kind {}",
            datum.kind.word(),
            wanted.word()
        ));
    }
    Ok(datum)
}

#[cfg(test)]
mod tests {
    use super::{named, Datum, DatumKind, Element, Elements, NoConnector};

    #[test]
    fn a_signature_states_its_element_by_its_form() {
        let datum = "3922767D-C201-427B-AD5C-9C63204D57C0";
        for (signature, element) in [
            (datum, Element::Datum(datum.to_owned())),
            (
                "[{512,0,2,0,3,LF,65537}]",
                Element::Face("[{512,0,2,0,3,LF,65537}]".to_owned()),
            ),
            ("[{513,0,0[#0][#12]}]", Element::Edge),
            ("[{512,3,2,0,7,F[{513,0,0[#0][#2]}]}]", Element::FilletFace),
            ("[{512,0,2,0,1[#7]}]", Element::Piece),
            // A fillet record of another kind, an edge between one face, and
            // the reference of a part to its own signature records.
            ("[{512,0,1,0,3,F[{513,0,0[#0][#2]}]}]", Element::Unread),
            ("[{513,0,0[#0]}]", Element::Unread),
            ("#4", Element::Unread),
            ("[#4]", Element::Unread),
            ("", Element::Unread),
        ] {
            assert_eq!(Element::of(signature), element, "{signature}");
        }
    }

    #[test]
    fn each_refusal_names_the_element_and_the_file() {
        let mut elements = Elements::default();
        let point = "76DB99F7-A2D4-4FF2-9868-E33FF2AE4CFA";
        elements.datums.insert(
            point.to_owned(),
            Datum {
                kind: DatumKind::Point,
                origin: [0.0; 3],
                direction: [0.0, 0.0, 1.0],
                reference: None,
                name: None,
            },
        );
        for (number, refusal) in [
            NoConnector::Surface("cone"),
            NoConnector::Surface("sphere"),
            NoConnector::Split,
        ]
        .into_iter()
        .enumerate()
        {
            elements
                .refused
                .insert(format!("[{{512,0,1,0,5,LF,{number}}}]"), refusal);
        }
        for (signature, words) in [
            (point, "names a point of part"),
            ("[{512,0,1,0,5,LF,0}]", "names a face of part on a cone"),
            ("[{512,0,1,0,5,LF,1}]", "names a face of part on a sphere"),
            (
                "[{512,0,1,0,5,LF,2}]",
                "of part was split by a later feature",
            ),
            ("[{512,0,1,0,5,LF,3}]", "names no face of part"),
            ("[{513,0,0[#0][#2]}]", "names an edge of part"),
            (
                "[{512,0,2,0,7,F[{513,0,0[#0][#2]}]}]",
                "names a fillet face of part",
            ),
            (
                "[{512,0,2,0,1[#7]}]",
                "names a piece of a split face of part",
            ),
        ] {
            let reason = named(Some(&elements), "part", signature, DatumKind::Axis).unwrap_err();
            assert!(reason.contains(words), "{signature}: {reason}");
            assert!(reason.contains(signature), "{signature}: {reason}");
        }
    }
}
