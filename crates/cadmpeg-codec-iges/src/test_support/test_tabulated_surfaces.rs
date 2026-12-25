// SPDX-License-Identifier: Apache-2.0
//! Tabulated-surface byte fixtures for crate tests.

use crate::test_support::test_owned::{
    owned_test_file_with_fields, DirectoryFields, OwnedTestEntity, FIXTURE_GLOBAL,
};

pub(crate) fn placed_tabulated_hyperbola_file() -> Vec<u8> {
    placed_tabulated_hyperbola_file_with_global(FIXTURE_GLOBAL)
}

pub(crate) fn placed_tabulated_hyperbola_file_with_global(global: &[u8]) -> Vec<u8> {
    owned_test_file_with_fields(
        &[
            OwnedTestEntity::new(
                104,
                2,
                "HYPERBOL",
                "00010000",
                "104,0.25,0,-0.1111111111111111,0,0,-1,0,2,0,3.086161269630487,3.525603580931404;",
            ),
            OwnedTestEntity::new(
                124,
                0,
                "FRAME",
                "00000000",
                "124,1,0,0,10,0,1,0,20,0,0,1,30;",
            ),
            OwnedTestEntity::new(
                122,
                0,
                "TABULATE",
                "00000000",
                "122,1,3.086161269630487,3.525603580931404,2;",
            ),
        ],
        global,
        DirectoryFields {
            line_fonts: &[(1, 1), (5, 1)],
            transforms: &[(5, 3)],
            ..DirectoryFields::default()
        },
    )
}

pub(crate) fn placed_tabulated_line_file() -> Vec<u8> {
    placed_tabulated_line_file_with_global(FIXTURE_GLOBAL)
}

pub(crate) fn placed_tabulated_line_file_with_global(global: &[u8]) -> Vec<u8> {
    placed_tabulated_curve_file_with_transform(
        global,
        110,
        b"110,0,0,0,1,0,0;",
        b"124,1,0,0,10,0,1,0,20,0,0,1,30;",
    )
}

pub(crate) fn placed_tabulated_nurbs_overflow_file() -> Vec<u8> {
    placed_tabulated_curve_file_with_transform(
        FIXTURE_GLOBAL,
        126,
        b"126,2,2,1,0,0,0,0,0,0,1,1,1,1,0.5,1,0,0,0,1,1,0,9D307,0,0,0,1,0,0,1;",
        b"124,1,0,0,9D307,0,1,0,0,0,0,1,0;",
    )
}

fn placed_tabulated_curve_file_with_transform(
    global: &[u8],
    entity_type: i64,
    directrix: &[u8],
    transform: &[u8],
) -> Vec<u8> {
    owned_test_file_with_fields(
        &[
            OwnedTestEntity::new(entity_type, 0, "DIRECTRX", "00010000", directrix),
            OwnedTestEntity::new(124, 0, "FRAME", "00000000", transform),
            OwnedTestEntity::new(122, 0, "TABULATE", "00000000", "122,1,0,0,2;"),
        ],
        global,
        DirectoryFields {
            line_fonts: &[(1, 1), (5, 1)],
            transforms: &[(5, 3)],
            ..DirectoryFields::default()
        },
    )
}
