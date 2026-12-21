// SPDX-License-Identifier: Apache-2.0
//! The version-3 grammar of an `Assemble` tail in the short closing form: two
//! associated references, the zero separator, the two flag bytes and a
//! closing reference to the scope.

use super::*;

const SCOPE: u32 = 30;
/// The construction record of the fixture's second connector.
const SECOND_CONSTRUCTION: u32 = 20;

/// The plain version-3 fixture with its tail replaced by the short closing
/// form whose associated references are `associated`.
fn short_closing_fixture(
    associated: [u32; 2],
) -> (Vec<u8>, DesignParameterScope, StreamTypes<'static>) {
    let (bytes, mut scope, _, types) = fixture(false, false, false, 8);
    let ordinal_at = usize::try_from(scope.feature_ordinal_offset()).unwrap();
    let mut out = bytes[..ordinal_at].to_vec();
    out.extend(1_u32.to_le_bytes());
    out.extend([0; 8]);
    out.extend(2_u32.to_le_bytes());
    for index in associated {
        reference(&mut out, index, false);
    }
    out.extend([0; 3]);
    reference(&mut out, 60, false);
    out.push(0);
    out.extend(0_u32.to_le_bytes());
    out.extend(7_u32.to_le_bytes());
    out.extend(0_f64.to_le_bytes());
    out.extend(9_u32.to_le_bytes());
    reference(&mut out, 61, false);
    out.extend([0, 0]);
    reference(&mut out, 62, false);
    reference(&mut out, SCOPE, false);
    out.push(0);
    let end = out.len();
    assert_eq!(end - ordinal_at, 109);
    indexed_header(&mut out, *b"498", SCOPE);
    scope
        .try_edit(|draft| {
            draft.frame_length = u64_from_index(end);
            draft.paired_byte_offset = u64_from_index(end);
        })
        .unwrap();
    (out, scope, types)
}

#[test]
fn the_short_closing_tail_names_the_scope_and_the_second_connector_construction() {
    let (bytes, scope, types) = short_closing_fixture([SCOPE, SECOND_CONSTRUCTION]);
    let grammar = parse(&bytes, &scope, &types).unwrap();
    assert_eq!(
        grammar.frames[1].reference_record_index,
        SECOND_CONSTRUCTION
    );
    let links = grammar.tail_links.unwrap();
    assert_eq!(links.count.value, 2);
    assert_eq!(
        links
            .references
            .iter()
            .map(|reference| reference.value)
            .collect::<Vec<_>>(),
        [SCOPE, SECOND_CONSTRUCTION]
    );
}

#[test]
fn the_short_closing_tail_refuses_associated_references_to_other_records() {
    for associated in [
        [SCOPE, SECOND_CONSTRUCTION + 1],
        [SECOND_CONSTRUCTION, SCOPE],
        [SCOPE, 10],
    ] {
        let (bytes, scope, types) = short_closing_fixture(associated);
        assert!(parse(&bytes, &scope, &types).is_none(), "{associated:?}");
    }
}
