// SPDX-License-Identifier: Apache-2.0
//! Synthetic naming reports (`catia.md` §7.7).

/// One result of a report.
pub(crate) struct ResultRow {
    pub(crate) id: u32,
    pub(crate) entity: u32,
    pub(crate) members: Vec<u32>,
    /// Written from version 12.
    pub(crate) sources: Vec<u32>,
    pub(crate) tags: Vec<u32>,
}

/// One member of a report.
pub(crate) struct MemberRow {
    pub(crate) id: u32,
    pub(crate) result: u32,
    /// A text, or `*` and an integer in hexadecimal digits.
    pub(crate) key: &'static str,
    pub(crate) sources: Vec<u32>,
    pub(crate) tags: Vec<u32>,
}

fn long(bytes: &mut Vec<u8>, value: usize) {
    bytes.extend(u32::try_from(value).expect("a u32 value").to_le_bytes());
}

fn short(bytes: &mut Vec<u8>, value: usize) {
    bytes.extend(u16::try_from(value).expect("a u16 value").to_le_bytes());
}

fn words(bytes: &mut Vec<u8>, values: &[u32]) {
    bytes.extend(values.iter().flat_map(|value| value.to_le_bytes()));
}

fn row(bytes: &mut Vec<u8>, kind: u8, id: u32, body: &[u8]) {
    bytes.extend([kind, 0]);
    bytes.extend(id.to_le_bytes());
    long(bytes, body.len());
    bytes.extend(body);
}

/// A report of `version`. Each optional field that the version has holds 9.
/// The members of a version before 11 have no last byte.
pub(crate) fn report(version: u8, results: &[ResultRow], members: &[MemberRow]) -> Vec<u8> {
    report_with_ends(version, results, members, true)
}

/// A report of `version` whose members have a last byte where `ends_members`.
pub(crate) fn report_with_ends(
    version: u8,
    results: &[ResultRow],
    members: &[MemberRow],
    ends_members: bool,
) -> Vec<u8> {
    let optional = |from: u8, bytes: &[u8]| {
        if version >= from {
            bytes.to_vec()
        } else {
            Vec::new()
        }
    };
    let mut bytes = vec![version, 0, 1, 9, 0, 0, 0];
    bytes.extend(optional(16, &[9, 0, 0, 0]));
    long(&mut bytes, results.len());
    for result in results {
        let mut body = vec![0, 1, 2, 3, 4, 5, 6, 7, 8, 4, 0];
        body.extend(result.entity.to_le_bytes());
        body.extend(optional(10, &[1]));
        if version < 11 {
            short(&mut body, result.members.len());
        } else {
            long(&mut body, result.members.len());
        }
        words(&mut body, &result.members);
        // One extra word, and one tag entry without a tag.
        body.extend(optional(10, &[1, 0, 7, 0, 0, 0]));
        short(&mut body, result.tags.len() + 1);
        body.extend([0, 0]);
        for tag in &result.tags {
            body.extend([4, 0]);
            body.extend(tag.to_le_bytes());
        }
        if version >= 12 {
            short(&mut body, result.sources.len());
            words(&mut body, &result.sources);
        }
        body.extend(optional(13, &[9, 0, 0, 0]));
        row(&mut bytes, 2, result.id, &body);
    }
    long(&mut bytes, members.len());
    for member in members {
        let mut body = member.result.to_le_bytes().to_vec();
        short(&mut body, member.sources.len());
        words(&mut body, &member.sources);
        body.push(0);
        if member.key.is_empty() {
            short(&mut body, 0);
        } else if let Some(key) = member.key.strip_prefix('*') {
            short(&mut body, 4);
            long(&mut body, usize::from_str_radix(key, 16).expect("a key"));
        } else {
            short(&mut body, member.key.len() + 4);
            long(&mut body, member.key.len());
            body.extend(member.key.as_bytes());
        }
        // The second key is an integer.
        body.extend([4, 0, 5, 0, 0, 0]);
        body.extend(optional(10, &[1]));
        body.extend(optional(15, &[9]));
        body.extend(optional(10, &[0, 0]));
        short(&mut body, member.tags.len());
        for tag in &member.tags {
            body.extend([4, 0]);
            body.extend(tag.to_le_bytes());
        }
        if ends_members {
            body.push(0);
        }
        row(&mut bytes, 3, member.id, &body);
    }
    bytes
}

/// The segment of a report of `version` whose results have an entity and a tag
/// each.
pub(crate) fn tagged(version: u8, results: &[(u8, u8)]) -> Vec<u8> {
    let results = (1..)
        .zip(results)
        .map(|(id, &(entity, tag))| ResultRow {
            id,
            entity: u32::from(entity),
            members: Vec::new(),
            sources: Vec::new(),
            tags: vec![u32::from(tag)],
        })
        .collect::<Vec<_>>();
    segment(&report(version, &results, &[]))
}

/// The `FINJPL` segment that stores `report` after a property table of twelve
/// bytes.
pub(crate) fn segment(report: &[u8]) -> Vec<u8> {
    let mut bytes = b"FINJPL  ".to_vec();
    bytes.extend(12_u32.to_be_bytes());
    bytes.extend([0; 8]);
    bytes.extend(report);
    bytes
}
