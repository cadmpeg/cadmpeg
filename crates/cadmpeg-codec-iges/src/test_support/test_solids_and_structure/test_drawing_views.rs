// SPDX-License-Identifier: Apache-2.0
//! View and drawing byte fixtures for the drawing projection tests.

use crate::test_support::test_owned::{
    owned_test_file, owned_test_file_with_fields, owned_test_file_with_global, DirectoryFields,
    OwnedTestEntity, FIXTURE_GLOBAL,
};

/// A logically dependent Type 410 Form 0 view with the default scale and no
/// clipping planes.
pub(crate) fn placed_view() -> OwnedTestEntity {
    OwnedTestEntity::new(410, 0, "VIEW", "00020100", "410,1,1,0,0,0,0,0,0;")
}

/// A logically dependent Type 410 Form 1 perspective view.
pub(crate) fn placed_perspective_view() -> OwnedTestEntity {
    OwnedTestEntity::new(
        410,
        1,
        "PERSP",
        "00020100",
        "410,2,1.5,0,0,1,0,0,0,0,0,10,0,1,0,5,-2,2,-1,1,3,-5,5;",
    )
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
        entities.push(OwnedTestEntity::new(
            406,
            *form,
            "PROPERTY",
            "00010000",
            *parameters,
        ));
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
    entities.push(OwnedTestEntity::new(404, 0, "DRAWING", "00000100", drawing));
    owned_test_file_with_global(&entities, global)
}

/// A Type 108 plane at D1 and a Type 410 Form 0 view at D3 whose left
/// clipping plane is that plane.
pub(crate) fn clipped_view_file() -> Vec<u8> {
    owned_test_file(&[
        OwnedTestEntity::new(108, 0, "PLANE", "00000100", "108,0,0,1,0,0,0,0,0,0;"),
        OwnedTestEntity::new(410, 0, "VIEW", "00000100", "410,1,1,1,0,0,0,0,0;"),
    ])
}

/// A Type 124 Form 0 transformation at D1 with the Parameter Data `matrix`,
/// and a Type 410 Form 0 view at D3 whose model-to-view transformation it is.
pub(crate) fn transformed_view_file(matrix: &[u8]) -> Vec<u8> {
    owned_test_file_with_fields(
        &[
            OwnedTestEntity::new(124, 0, "FRAME", "00000000", matrix),
            OwnedTestEntity::new(410, 0, "VIEW", "00000100", "410,1,2,0,0,0,0,0,0;"),
        ],
        FIXTURE_GLOBAL,
        DirectoryFields {
            transforms: &[(3, 1)],
            ..DirectoryFields::default()
        },
    )
}

/// A Type 124 Form 1 reflection at D1, a Type 124 Form 0 identity at D3
/// whose parent transformation is D1, and a Type 410 Form 0 view at D5 whose
/// model-to-view transformation is D3.
pub(crate) fn reflected_view_file() -> Vec<u8> {
    owned_test_file_with_fields(
        &[
            OwnedTestEntity::new(
                124,
                1,
                "MIRROR",
                "00000000",
                "124,-1,0,0,0,0,1,0,0,0,0,1,0;",
            ),
            OwnedTestEntity::new(124, 0, "FRAME", "00000000", "124,1,0,0,0,0,1,0,0,0,0,1,0;"),
            OwnedTestEntity::new(410, 0, "VIEW", "00000100", "410,1,1,0,0,0,0,0,0;"),
        ],
        FIXTURE_GLOBAL,
        DirectoryFields {
            transforms: &[(3, 1), (5, 3)],
            ..DirectoryFields::default()
        },
    )
}
