// SPDX-License-Identifier: Apache-2.0
//! The references of an assembly to its component files.
//!
//! An inclusion references a `REPOSITORYVERSIONREFERENCE`, and the
//! `CONSTITUENTS` stream repeats each reference as text. The `VERSION` stream
//! of a file states the reference that names the file itself, in the same
//! text (`alibre.md` §5.3).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;

use cadmpeg_core::decode::View;
use cadmpeg_core::text::NamedCount;

use crate::part21::{Instance, Value};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Reference {
    drive: String,
    path: String,
    /// The document GUID in upper case.
    document: String,
    kind: i64,
    last: i64,
}

const NIL_GUID: &str = "00000000-0000-0000-0000-000000000000";

/// Alibre repository document kind for 2D drawing files (`.AD_DRW`).
pub(crate) const DRAWING_KIND: i64 = 3;

/// A reference as a stream states it, with the GUID of its repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Record {
    repository: String,
    v3_name: Option<String>,
    repo_type: Option<String>,
    reference: Reference,
}

impl Record {
    pub(crate) fn document_id(&self) -> &str {
        &self.reference.document
    }

    pub(crate) fn kind(&self) -> i64 {
        self.reference.kind
    }

    pub(crate) fn reference(&self) -> &Reference {
        &self.reference
    }

    /// Whether every field of a `VERSION` stream is either projected or matches
    /// the constant values observed across verified files (`alibre.md` §1.3).
    pub(crate) fn is_carried_version(&self, expected_kind: i64) -> bool {
        self.repository == NIL_GUID
            && self.v3_name.as_deref() == Some("")
            && self.repo_type.as_deref() == Some("File")
            && self.reference.kind == expected_kind
            && self.reference.last == 1
    }
}

fn attribute<'t>(tag: &'t str, name: &str) -> Option<&'t str> {
    let (_, rest) = tag.split_once(&format!(" {name}=\""))?;
    rest.split_once('"').map(|(value, _)| value)
}

/// The record of the text `<Repository .../>:<path>|<GUID>||<kind>|<n>`, or of
/// the second copy in a `CONSTITUENTS` record, which has two more empty fields
/// before the last integer.
fn record(text: &str) -> Option<Record> {
    let (tag, rest) = text.split_once("/>:")?;
    let tag = tag.strip_prefix("<Repository")?;
    let fields = rest.split('|').collect::<Vec<_>>();
    let ([path, document, "", kind, last] | [path, document, "", kind, "", "", "", last]) =
        fields.as_slice()
    else {
        return None;
    };
    if !cadmpeg_core::text::is_guid_hyphenated(document) {
        return None;
    }
    Some(Record {
        repository: attribute(tag, "Guid")?.to_owned(),
        v3_name: attribute(tag, "V3Name").map(str::to_owned),
        repo_type: attribute(tag, "Type").map(str::to_owned),
        reference: Reference {
            drive: attribute(tag, "Name")?.to_owned(),
            path: (*path).to_owned(),
            document: document.to_ascii_uppercase(),
            kind: kind.parse().ok()?,
            last: last.parse().ok()?,
        },
    })
}

/// The next text of a stream (`alibre.md` §5.3): a big-endian 16-bit length and that many bytes.
pub(crate) fn framed_text<'a>(stream: &mut View<'a>) -> Option<&'a str> {
    let length = usize::from(stream.u16_be()?);
    std::str::from_utf8(stream.take(length)?).ok()
}

/// The records of a `CONSTITUENTS` stream that read.
#[derive(Debug, PartialEq)]
pub(crate) struct Constituents {
    pub(crate) records: Vec<Record>,
    /// The records that do not read. A cut frame ends the stream and counts once.
    pub(crate) damaged: usize,
}

impl Constituents {
    pub(crate) fn note(&self) -> Option<String> {
        (self.damaged > 0).then(|| {
            format!(
                "{} record(s) of the CONSTITUENTS stream do not read and are left out",
                self.damaged
            )
        })
    }
}

/// Reads every record that is whole. A damaged record costs itself.
pub(crate) fn constituents(mut stream: View<'_>) -> Constituents {
    let mut read = Constituents {
        records: Vec::new(),
        damaged: 0,
    };
    while stream.remaining() > 0 {
        let text = stream
            .u16_be()
            .and_then(|length| stream.take(usize::from(length)));
        let Some(text) = text else {
            read.damaged = read.damaged.checked_add(1).unwrap_or(read.damaged);
            break;
        };
        match constituent(text) {
            Some(record) => read.records.push(record),
            None => read.damaged = read.damaged.checked_add(1).unwrap_or(read.damaged),
        }
    }
    read
}

/// One `CONSTITUENTS` record, which holds two copies of one reference.
fn constituent(text: &[u8]) -> Option<Record> {
    let (first, second) = std::str::from_utf8(text).ok()?.split_once(":?/")?;
    let read = record(first)?;
    (record(second)? == read).then_some(read)
}

pub(crate) fn version(mut stream: View<'_>) -> Option<Record> {
    let read = record(framed_text(&mut stream)?)?;
    (stream.remaining() == 0).then_some(read)
}

pub(crate) fn stated(entity: &Instance) -> Option<Reference> {
    let text = |index: usize| entity.arg(index).and_then(Value::as_str).map(str::to_owned);
    let integer = |index: usize| entity.arg(index).and_then(Value::as_int);
    Some(Reference {
        drive: text(1)?,
        path: text(2)?,
        document: text(3)?.to_ascii_uppercase(),
        kind: integer(6)?,
        last: integer(7)?,
    })
}

pub(crate) fn unmapped(entity: &Instance) -> Vec<usize> {
    let empty = |index: usize| {
        entity
            .arg(index)
            .is_none_or(|value| *value == Value::Null || value.as_str().is_some_and(str::is_empty))
    };
    let first = entity
        .arg(0)
        .is_some_and(|value| value.as_int() != Some(1))
        .then_some(0);
    first
        .into_iter()
        .chain([4, 5].into_iter().filter(|index| !empty(*index)))
        .chain((8..entity.args.len()).filter(|index| !empty(*index)))
        .collect()
}

pub(crate) fn repeats(records: &[Record], own: Option<&Record>) -> bool {
    own.is_some_and(|own| {
        records
            .iter()
            .all(|record| record.repository == own.repository)
    })
}

/// How the records differ from `references`. A damaged record may state a
/// reference that no whole record states, so damage hides the lacking ones.
pub(crate) fn difference<'r>(
    constituents: &Constituents,
    references: impl Iterator<Item = &'r Reference>,
) -> Option<String> {
    let listed = constituents
        .records
        .iter()
        .map(|record| &record.reference)
        .collect::<BTreeSet<_>>();
    let placed = references.collect::<BTreeSet<_>>();
    let names = |only: Vec<&&Reference>| {
        NamedCount::of(only.iter().map(|reference| {
            let name = reference.path.rsplit('/').next().unwrap_or(&reference.path);
            format!("{name} ({})", reference.document)
        }))
    };
    let extra = listed.difference(&placed).collect::<Vec<_>>();
    let missing = if constituents.damaged == 0 {
        placed.difference(&listed).collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    if extra.is_empty() && missing.is_empty() {
        return None;
    }
    let mut parts = Vec::new();
    for (only, verb, what) in [
        (extra, "holds", "record(s) that no inclusion references"),
        (missing, "lacks", "reference(s) of the inclusions"),
    ] {
        if !only.is_empty() {
            parts.push(format!("it {verb} {} {what}: {}", only.len(), names(only)));
        }
    }
    Some(parts.join("; "))
}

impl Reference {
    pub(crate) fn differs(&self, own: &Record) -> Option<String> {
        let file = &own.reference;
        let what = match (self.kind != file.kind, self.last != file.last) {
            (false, false) => return None,
            (true, false) => "another kind",
            (false, true) => "another last integer",
            (true, true) => "another kind and another last integer",
        };
        Some(format!(
            "the inclusion references the kind {} and the last integer {}, and the file states {what}",
            self.kind, self.last
        ))
    }

    pub(crate) fn kind(&self) -> i64 {
        self.kind
    }

    pub(crate) fn path(&self) -> &str {
        &self.path
    }

    pub(crate) fn document_id(&self) -> &str {
        &self.document
    }
}

pub(crate) const EXTENSIONS: [&str; 6] =
    ["AD_PRT", "AD_ASM", "ad_prt", "ad_asm", "AD_SMP", "ad_smp"];

pub(crate) fn extensions(kind: Option<i64>) -> impl Iterator<Item = &'static str> {
    let stated = match kind {
        Some(1) => "AD_PRT",
        Some(2) => "AD_ASM",
        Some(7) => "AD_SMP",
        _ => "",
    };
    let of_kind = move |extension: &&str| extension.eq_ignore_ascii_case(stated);
    EXTENSIONS
        .into_iter()
        .filter(of_kind)
        .chain(EXTENSIONS.into_iter().filter(move |name| !of_kind(name)))
}

#[cfg(test)]
mod tests {
    use super::{constituents, difference, repeats, stated, version};
    use crate::part21::{Instance, Value};
    use cadmpeg_core::decode::View;

    const BOX: &str = "58F88938-2D66-43CA-BFF8-892C49CE60A9";
    const PIN: &str = "E0C65765-C804-49D5-BFE7-0F8BF928B47C";

    fn one(name: &str, guid: &str, gap: &str) -> String {
        format!(
            "<Repository Guid=\"R\" Name=\"C\" V3Name=\"\" Type=\"File\"/>:/w/{name}|{guid}||1{gap}1"
        )
    }

    fn framed(text: &str) -> Vec<u8> {
        let mut bytes = u16::try_from(text.len()).unwrap().to_be_bytes().to_vec();
        bytes.extend_from_slice(text.as_bytes());
        bytes
    }

    fn twice(name: &str, guid: &str) -> Vec<u8> {
        framed(&format!(
            "{}:?/{}",
            one(name, guid, "|"),
            one(name, guid, "||||")
        ))
    }

    fn entity(name: &str, guid: &str) -> Instance {
        Instance {
            id: 9,
            name: "REPOSITORYVERSIONREFERENCE".to_owned(),
            args: vec![
                Value::Int(1),
                Value::Str("C".to_owned()),
                Value::Str(format!("/w/{name}")),
                Value::Str(guid.to_owned()),
                Value::Str(String::new()),
                Value::Str(String::new()),
                Value::Int(1),
                Value::Int(1),
                Value::Null,
            ],
            parts: Vec::new(),
        }
    }

    #[test]
    fn a_damaged_record_may_state_a_reference_that_the_others_lack() {
        let references = [entity("pin", PIN), entity("box", BOX)]
            .iter()
            .map(|entity| stated(entity).unwrap())
            .collect::<Vec<_>>();
        let mut bytes = twice("box", BOX);
        let whole = constituents(View::over_retained(&bytes));
        assert!(difference(&whole, references.iter()).is_some());
        bytes.extend(framed("damaged"));
        let damaged = constituents(View::over_retained(&bytes));
        assert_eq!(difference(&damaged, references.iter()), None);
        assert!(difference(&damaged, references[..0].iter()).is_some());
    }

    #[test]
    fn a_record_is_a_big_endian_length_and_two_copies_of_one_reference() {
        let mut bytes = twice("box", BOX);
        bytes.extend(twice("pin", PIN));
        let records = constituents(View::over_retained(&bytes));
        assert_eq!(records.records.len(), 2);
        let references = [entity("pin", PIN), entity("box", BOX)]
            .iter()
            .map(|entity| stated(entity).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(difference(&records, references.iter()), None);

        bytes.pop();
        let cut = constituents(View::over_retained(&bytes));
        assert_eq!((cut.records.len(), cut.damaged), (1, 1));
        let odd = framed(&format!(
            "{}:?/{}",
            one("box", BOX, "|"),
            one("pin", BOX, "||||")
        ));
        let none = constituents(View::over_retained(&odd));
        assert_eq!((none.records.len(), none.damaged), (0, 1));
        let mut after = odd;
        after.extend(twice("box", BOX));
        let after = constituents(View::over_retained(&after));
        assert_eq!((after.records.len(), after.damaged), (1, 1));
        assert_eq!(
            constituents(View::over_retained(&[])),
            super::Constituents {
                records: Vec::new(),
                damaged: 0
            }
        );
    }

    #[test]
    fn a_version_stream_states_the_reference_that_names_its_file() {
        let own = version(View::over_retained(&framed(&one("box", BOX, "|")))).unwrap();
        let mut entity = entity("elsewhere", BOX);
        assert_eq!(stated(&entity).unwrap().differs(&own), None);
        entity.args[7] = Value::Int(2);
        let text = stated(&entity).unwrap().differs(&own).unwrap();
        assert!(
            text.contains("the last integer 2, and the file states another last integer"),
            "{text}"
        );

        let records = constituents(View::over_retained(&twice("box", BOX)))
            .records;
        assert!(repeats(&records, Some(&own)));
        assert!(!repeats(&records, None));
        let mut other = own;
        other.repository = "S".to_owned();
        assert!(!repeats(&records, Some(&other)));
    }
}
