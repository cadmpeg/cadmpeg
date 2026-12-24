// SPDX-License-Identifier: Apache-2.0
//! The references of an assembly to its component files.
//!
//! An inclusion references a `REPOSITORYVERSIONREFERENCE`, and the
//! `CONSTITUENTS` stream repeats each reference as text. The `VERSION` stream
//! of a file states the reference that names the file itself, in the same
//! text (`alibre.md` §5.3).

use std::collections::BTreeSet;

use cadmpeg_core::decode::View;

use crate::part21::{Instance, Value};

/// A reference to a document.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Reference {
    /// The drive letter.
    drive: String,
    /// The path without the drive and the extension.
    path: String,
    /// The document GUID in upper case.
    document: String,
    /// The integer that tells a part (1), an assembly (2), and a sheet-metal
    /// part (7).
    kind: i64,
    /// The integer after the kind, 1 in every public file.
    last: i64,
}

/// A reference as a stream states it, with the GUID of its repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Record {
    repository: String,
    reference: Reference,
}

/// The value of the attribute `name` of an XML start tag.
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
    let (path, document, kind, last) = match fields.as_slice() {
        [path, document, "", kind, last] | [path, document, "", kind, "", "", "", last] => {
            (path, document, kind, last)
        }
        _ => return None,
    };
    if !cadmpeg_core::text::is_guid_hyphenated(document) {
        return None;
    }
    Some(Record {
        repository: attribute(tag, "Guid")?.to_owned(),
        reference: Reference {
            drive: attribute(tag, "Name")?.to_owned(),
            path: (*path).to_owned(),
            document: document.to_ascii_uppercase(),
            kind: kind.parse().ok()?,
            last: last.parse().ok()?,
        },
    })
}

/// The next text of a stream: a big-endian 16-bit length and that many bytes.
fn text<'a>(stream: &mut View<'a>) -> Option<&'a str> {
    let length = usize::from(stream.u16_be()?);
    std::str::from_utf8(stream.take(length)?).ok()
}

/// The records of a `CONSTITUENTS` stream. `None` where a byte of the stream
/// belongs to no record, or the two copies of a record differ.
pub(crate) fn constituents(mut stream: View<'_>) -> Option<Vec<Record>> {
    let mut records = Vec::new();
    while stream.remaining() > 0 {
        let (first, second) = text(&mut stream)?.split_once(":?/")?;
        let read = record(first)?;
        if record(second)? != read {
            return None;
        }
        records.push(read);
    }
    Some(records)
}

/// The record of a `VERSION` stream, which names the file that holds it.
/// `None` where the stream holds another text.
pub(crate) fn version(mut stream: View<'_>) -> Option<Record> {
    let read = record(text(&mut stream)?)?;
    (stream.remaining() == 0).then_some(read)
}

/// The reference of a `REPOSITORYVERSIONREFERENCE`.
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

/// The attributes of a `REPOSITORYVERSIONREFERENCE` that state another value
/// than every public file does and that no record of the decode carries.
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

/// Whether the `CONSTITUENTS` records state nothing that the decode does not
/// read elsewhere: each names the repository that the `VERSION` stream `own` of
/// the assembly names.
pub(crate) fn repeats(records: &[Record], own: Option<&Record>) -> bool {
    own.is_some_and(|own| {
        records
            .iter()
            .all(|record| record.repository == own.repository)
    })
}

/// How the `CONSTITUENTS` records differ from the references of the
/// inclusions, where they do.
pub(crate) fn difference<'r>(
    records: &[Record],
    references: impl Iterator<Item = &'r Reference>,
) -> Option<String> {
    let listed = records
        .iter()
        .map(|record| &record.reference)
        .collect::<BTreeSet<_>>();
    let placed = references.collect::<BTreeSet<_>>();
    let names = |only: Vec<&&Reference>| {
        only.iter()
            .take(MAX_NAMES)
            .map(|reference| {
                let name = reference.path.rsplit('/').next().unwrap_or(&reference.path);
                format!("{name} ({})", reference.document)
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let extra = listed.difference(&placed).collect::<Vec<_>>();
    let missing = placed.difference(&listed).collect::<Vec<_>>();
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

/// Most references that one difference lists.
// resource-cap: MAX_NAMES = 4
const MAX_NAMES: usize = 8;

impl Reference {
    /// How the file that states `own` in its `VERSION` stream differs from the
    /// reference in the two integers. The text gives the integers of the
    /// reference and no value of the stream.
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

    /// The integer that tells a part, an assembly, and a sheet-metal part.
    pub(crate) fn kind(&self) -> i64 {
        self.kind
    }
}

/// The extensions of the component files.
pub(crate) const EXTENSIONS: [&str; 6] =
    ["AD_PRT", "AD_ASM", "ad_prt", "ad_asm", "AD_SMP", "ad_smp"];

/// The extensions in the order that the decode tries them: the one of the kind
/// that the reference states first.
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
    use super::{
        constituents, difference, extensions, repeats, stated, unmapped, version, EXTENSIONS,
    };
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
    fn a_record_is_a_big_endian_length_and_two_copies_of_one_reference() {
        let mut bytes = twice("box", BOX);
        bytes.extend(twice("pin", PIN));
        let records = constituents(View::over_retained(&bytes)).unwrap();
        assert_eq!(records.len(), 2);
        let references = [entity("pin", PIN), entity("box", BOX)]
            .iter()
            .map(|entity| stated(entity).unwrap())
            .collect::<Vec<_>>();
        // The order of the records is not the order of the inclusions.
        assert_eq!(difference(&records, references.iter()), None);

        // A length that does not reach the end, and two copies that differ.
        bytes.pop();
        assert_eq!(constituents(View::over_retained(&bytes)), None);
        let odd = framed(&format!(
            "{}:?/{}",
            one("box", BOX, "|"),
            one("pin", BOX, "||||")
        ));
        assert_eq!(constituents(View::over_retained(&odd)), None);
        assert_eq!(constituents(View::over_retained(&[])), Some(Vec::new()));
    }

    #[test]
    fn a_difference_names_the_references_of_each_side() {
        let records = constituents(View::over_retained(&twice("box", BOX))).unwrap();
        let pin = stated(&entity("pin", PIN)).unwrap();
        let text = difference(&records, [&pin].into_iter()).unwrap();
        assert!(
            text.contains(&format!(
                "it holds 1 record(s) that no inclusion references: box ({BOX})"
            )) && text.contains(&format!(
                "it lacks 1 reference(s) of the inclusions: pin ({PIN})"
            )),
            "{text}"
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

        let records = constituents(View::over_retained(&twice("box", BOX))).unwrap();
        assert!(repeats(&records, Some(&own)));
        assert!(!repeats(&records, None));
        let mut other = own;
        other.repository = "S".to_owned();
        assert!(!repeats(&records, Some(&other)));
    }

    #[test]
    fn a_reference_attribute_with_another_value_is_unmapped() {
        let mut entity = entity("box", BOX);
        assert_eq!(unmapped(&entity), Vec::<usize>::new());
        entity.args[0] = Value::Int(3);
        entity.args[4] = Value::Str("x".to_owned());
        entity.args[8] = Value::Ref(4);
        assert_eq!(unmapped(&entity), [0, 4, 8]);
    }

    #[test]
    fn the_extension_of_the_stated_kind_comes_first() {
        for (kind, first) in [
            (Some(1), ["AD_PRT", "ad_prt"]),
            (Some(2), ["AD_ASM", "ad_asm"]),
            (Some(7), ["AD_SMP", "ad_smp"]),
            (Some(99), ["AD_PRT", "AD_ASM"]),
            (None, ["AD_PRT", "AD_ASM"]),
        ] {
            let order = extensions(kind).collect::<Vec<_>>();
            assert_eq!(order[..2], first, "{kind:?}");
            assert_eq!(order.len(), EXTENSIONS.len(), "{kind:?}");
        }
    }
}
