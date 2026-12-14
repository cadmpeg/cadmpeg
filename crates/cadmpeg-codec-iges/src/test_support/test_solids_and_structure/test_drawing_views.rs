// SPDX-License-Identifier: Apache-2.0
//! View and drawing byte fixtures for the drawing projection tests.

use crate::test_support::test_cards::{
    card, directory_card, fixed_ascii_with_global, global_card_count, parameter_card,
};
use crate::test_support::test_owned::{
    owned_test_file, owned_test_file_with_global, OwnedTestEntity,
};

/// A logically dependent Type 410 Form 0 view with the default scale and no
/// clipping planes.
pub(crate) fn placed_view() -> OwnedTestEntity {
    OwnedTestEntity {
        entity_type: 410,
        form: 0,
        label: "VIEW".into(),
        status: "00020100",
        parameters: "410,1,1,0,0,0,0,0,0;".into(),
    }
}

/// A logically dependent Type 410 Form 1 perspective view.
pub(crate) fn placed_perspective_view() -> OwnedTestEntity {
    OwnedTestEntity {
        entity_type: 410,
        form: 1,
        label: "PERSP".into(),
        status: "00020100",
        parameters: "410,2,1.5,0,0,1,0,0,0,0,0,10,0,1,0,5,-2,2,-1,1,3,-5,5;".into(),
    }
}

/// `view` at D1, the Type 406 properties `properties` (form and Parameter
/// Data) at D3, D5, and so on, and a Type 404 Form 0 drawing that places the
/// view with origin (10, 20), lists no annotation, and points to each
/// property.
pub(crate) fn sheet_file(view: OwnedTestEntity, properties: &[(i64, &str)]) -> Vec<u8> {
    sheet_file_with_global(MILLIMETRE_GLOBAL, view, properties)
}

/// A Global record of model unit millimetre and model scale 1.
const MILLIMETRE_GLOBAL: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,64,38,6,308,15,0H,1.0,2,2HMM,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;";

/// [`sheet_file`] with the Global record `global`.
pub(crate) fn sheet_file_with_global(
    global: &[u8],
    view: OwnedTestEntity,
    properties: &[(i64, &str)],
) -> Vec<u8> {
    let mut entities = vec![view];
    let mut pointers = Vec::new();
    for (index, (form, parameters)) in properties.iter().enumerate() {
        entities.push(OwnedTestEntity {
            entity_type: 406,
            form: *form,
            label: "PROPERTY".into(),
            status: "00010000",
            parameters: (*parameters).into(),
        });
        pointers.push((2 * index + 3).to_string());
    }
    let drawing = if pointers.is_empty() {
        "404,1,1,10,20,0;".to_owned()
    } else {
        format!(
            "404,1,1,10,20,0,0,{},{};",
            pointers.len(),
            pointers.join(",")
        )
    };
    entities.push(OwnedTestEntity {
        entity_type: 404,
        form: 0,
        label: "DRAWING".into(),
        status: "00000100",
        parameters: drawing,
    });
    owned_test_file_with_global(&entities, global)
}

/// A Type 108 plane at D1 and a Type 410 Form 0 view at D3 whose left
/// clipping plane is that plane.
pub(crate) fn clipped_view_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity {
            entity_type: 108,
            form: 0,
            label: "PLANE".into(),
            status: "00000100",
            parameters: "108,0,0,1,0,0,0,0,0,0;".into(),
        },
        OwnedTestEntity {
            entity_type: 410,
            form: 0,
            label: "VIEW".into(),
            status: "00000100",
            parameters: "410,1,1,1,0,0,0,0,0;".into(),
        },
    ])
}

/// A Type 124 Form 0 transformation at D1 with the Parameter Data `matrix`,
/// and a Type 410 Form 0 view at D3 whose model-to-view transformation it is.
pub(crate) fn transformed_view_file(matrix: &[u8]) -> Vec<u8> {
    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;";
    let mut bytes = fixed_ascii_with_global(global);
    bytes.truncate(bytes.len() - 81);
    bytes.extend(directory_card(
        ["124", "1", "0", "0", "0", "0", "0", "0", "00000000"],
        1,
    ));
    bytes.extend(directory_card(
        ["124", "0", "0", "1", "0", "", "", "FRAME", "0"],
        2,
    ));
    bytes.extend(directory_card(
        ["410", "2", "0", "0", "0", "0", "1", "0", "00000100"],
        3,
    ));
    bytes.extend(directory_card(
        ["410", "0", "0", "1", "0", "", "", "VIEW", "0"],
        4,
    ));
    bytes.extend(parameter_card(matrix, 1, 1));
    bytes.extend(parameter_card(b"410,1,2,0,0,0,0,0,0;", 3, 2));
    let global_cards = global_card_count(global);
    bytes.extend(card(
        format!("S0000001G{global_cards:07}D0000004P0000002").as_bytes(),
        b'T',
        1,
    ));
    bytes
}

/// A Type 124 Form 1 reflection at D1, a Type 124 Form 0 identity at D3
/// whose parent transformation is D1, and a Type 410 Form 0 view at D5 whose
/// model-to-view transformation is D3.
pub(crate) fn reflected_view_file() -> Vec<u8> {
    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;";
    let mut bytes = fixed_ascii_with_global(global);
    bytes.truncate(bytes.len() - 81);
    for (sequence, first, second) in [
        (
            1,
            ["124", "1", "0", "0", "0", "0", "0", "0", "00000000"],
            ["124", "0", "0", "1", "1", "", "", "MIRROR", "0"],
        ),
        (
            3,
            ["124", "2", "0", "0", "0", "0", "1", "0", "00000000"],
            ["124", "0", "0", "1", "0", "", "", "FRAME", "0"],
        ),
        (
            5,
            ["410", "3", "0", "0", "0", "0", "3", "0", "00000100"],
            ["410", "0", "0", "1", "0", "", "", "VIEW", "0"],
        ),
    ] {
        bytes.extend(directory_card(first, sequence));
        bytes.extend(directory_card(second, sequence + 1));
    }
    bytes.extend(parameter_card(b"124,-1,0,0,0,0,1,0,0,0,0,1,0;", 1, 1));
    bytes.extend(parameter_card(b"124,1,0,0,0,0,1,0,0,0,0,1,0;", 3, 2));
    bytes.extend(parameter_card(b"410,1,1,0,0,0,0,0,0;", 5, 3));
    let global_cards = global_card_count(global);
    bytes.extend(card(
        format!("S0000001G{global_cards:07}D0000006P0000003").as_bytes(),
        b'T',
        1,
    ));
    bytes
}
