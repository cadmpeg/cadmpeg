// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_f3d_native::records::entity_header::{BaseTypeGuid, SegmentType, SegmentTypeData};
use cadmpeg_f3d_native::records::identity::ReferenceRun;

#[test]
fn unread_pins_keep_their_registered_entity_ids() {
    const STREAM: &str = "f3d:Design/MetaStream.dat";
    let records = Records {
        design_types: vec![SegmentType::try_new(
            format!("{STREAM}:design-type#0"),
            SegmentTypeData {
                byte_offset: 0,
                type_guid: PIN_TYPE_GUID.to_owned().try_into().unwrap(),
                type_guid_offset: 0,
                base_type_guid: BaseTypeGuid::Absent,
                version: 1,
                version_offset: 0,
                module: "Fusion".to_owned(),
                entities: ReferenceRun::unlocated(vec![900, 901]),
            },
        )
        .unwrap()],
        ..Default::default()
    };
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut losses = Vec::new();
    let native = pins(&mut ir, &records, &mut losses);
    assert_eq!(
        native.unread,
        BTreeMap::from([(
            String::new(),
            NamedRecords::from_iter([
                "f3d:Design/MetaStream.dat entity 900",
                "f3d:Design/MetaStream.dat entity 901",
            ]),
        )])
    );
    assert!(native.fixed.is_empty());
    assert!(losses.is_empty());
    let empty = pins(&mut ir, &Records::default(), &mut losses);
    assert!(empty.unread.is_empty());
}
