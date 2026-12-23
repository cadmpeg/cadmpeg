use crate::test_support::test_owned::{
    owned_test_file, owned_test_file_with_fields, DirectoryFields, OwnedTestEntity, FIXTURE_GLOBAL,
};

pub(crate) fn asymmetric_parameter_domain_surface_file() -> Vec<u8> {
    owned_test_file(&[OwnedTestEntity::new(
        128,
        0,
        "SURFACE",
        "00010000",
        "128,1,1,1,1,0,0,1,0,0,0,0,1,1,-2,-2,2,2,1,1,1,1,0,0,0,0,1,0,0,1,0,1,0,1,0,1,-2,2;",
    )])
}

pub(crate) fn alternate_asymmetric_parameter_domain_surface_file() -> Vec<u8> {
    owned_test_file(&[OwnedTestEntity::new(
        128,
        0,
        "SURFACE",
        "00010000",
        "128,1,1,1,1,0,0,1,0,0,0,0,1,1,-2,-2,2,2,1,1,1,1,0,0,0,0,1,0,0,1,0,1,0,1,0,-2,1,2;",
    )])
}

pub(crate) fn subrange_nurbs_surface_file() -> Vec<u8> {
    owned_test_file(&[OwnedTestEntity::new(
        128,
        0,
        "SURFACE",
        "00010000",
        "128,1,1,1,1,0,0,1,0,0,0,0,1,1,-2,-2,2,2,1,1,1,1,0,0,0,0,1,0,0,1,0,1,0,1,0.2,0.8,-1,1;",
    )])
}

pub(crate) fn nested_transformed_point_file() -> Vec<u8> {
    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,0.5,10,2HCM,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;";
    owned_test_file_with_fields(
        &[
            OwnedTestEntity::new(124, 0, "PARENT", "00000000", "124,1,0,0,0,0,1,0,2,0,0,1,0;"),
            OwnedTestEntity::new(124, 1, "LOCAL", "00000000", "124,-1,0,0,1,0,1,0,0,0,0,1,0;"),
            OwnedTestEntity::new(116, 0, "POINT", "00000000", "116,1,2,3;"),
        ],
        global,
        DirectoryFields {
            transforms: &[(3, 1), (5, 3)],
            ..DirectoryFields::default()
        },
    )
}

pub(crate) fn transform_chain_overflow_file(transform_count: u32) -> Vec<u8> {
    assert!(transform_count > 0);
    let mut entities = Vec::new();
    let mut transforms = Vec::new();
    for index in 0..transform_count {
        let sequence = 1 + index * 2;
        let transform = if index + 1 < transform_count {
            sequence + 2
        } else {
            0
        };
        entities.push(OwnedTestEntity::new(
            124,
            0,
            "TRANS",
            "00000000",
            "124,1,0,0,0,0,1,0,0,0,0,1,0;",
        ));
        transforms.push((sequence, i64::from(transform)));
    }
    transforms.push((1 + transform_count * 2, 1));
    entities.push(OwnedTestEntity::new(
        116,
        0,
        "POINT",
        "00000000",
        "116,1,2,3;",
    ));
    owned_test_file_with_fields(
        &entities,
        FIXTURE_GLOBAL,
        DirectoryFields {
            transforms: &transforms,
            ..DirectoryFields::default()
        },
    )
}
