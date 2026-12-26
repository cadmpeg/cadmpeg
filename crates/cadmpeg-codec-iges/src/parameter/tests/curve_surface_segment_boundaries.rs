use super::association_links;
use super::reports_ambiguous_boundary;
use crate::test_support::decode;
use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};

#[test]
fn decode_uses_type144_entity_boundary_for_form0_association() {
    let result = decode(owned_test_file(&[
        OwnedTestEntity::new(108, 0, "PLANE", "00010000", "108,0,0,1,0,0,0,0,0,0;"),
        OwnedTestEntity::new(
            106,
            63,
            "OUTMODEL",
            "00010000",
            "106,1,5,0,0,0,1,0,1,1,0,1,0,0;",
        ),
        OwnedTestEntity::new(
            106,
            63,
            "OUTPCURV",
            "00010500",
            "106,1,5,0,0,0,1,0,1,1,0,1,0,0;",
        ),
        OwnedTestEntity::new(142, 0, "OUTBOUND", "00010000", "142,0,1,5,3,3;"),
        OwnedTestEntity::new(
            106,
            63,
            "INMODEL",
            "00010000",
            "106,1,5,0,0.25,0.25,0.75,0.25,0.75,0.75,0.25,0.75,0.25,0.25;",
        ),
        OwnedTestEntity::new(
            106,
            63,
            "INPCURV",
            "00010500",
            "106,1,5,0,0.25,0.25,0.75,0.25,0.75,0.75,0.25,0.75,0.25,0.25;",
        ),
        OwnedTestEntity::new(142, 0, "INBOUND", "00010000", "142,0,1,11,9,3;"),
        OwnedTestEntity::new(144, 0, "TRIMMED", "00000000", "144,1,1,1,7,13,1,17,0;"),
        OwnedTestEntity::new(
            212,
            0,
            "TARGET1",
            "00010100",
            "212,1,1,1,1,1,1.5707963267948966,0,0,0,0,0,0,1HA;",
        ),
    ]));

    assert!(!reports_ambiguous_boundary(&result));
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(
        association_links(&result, "iges:entity:directory#15"),
        cadmpeg_core::json!(["iges:entity:directory#17"])
    );
}
