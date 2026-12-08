// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use std::io::Cursor;

use crate::records::feature::assembly_features::{
    DesignComponentInsertConstruction, DesignComponentInsertMatrix,
};
use crate::test_support::legacy_attributed_external_placement;
use crate::test_support::native_fixture::f3d_native;
use crate::F3dCodec;

use super::document_with_placement;

/// An insert dragged and then moved by a joint: its carrier repeats the
/// insertion matrix, and the legacy attributed external carrier of the same
/// record and role keeps the moved pose. The insert binds that reference only
/// while it holds its own frame's placement, for that carrier and role.
#[test]
fn a_component_insert_binds_a_legacy_carrier_that_kept_its_moved_pose() {
    let role = "aaaabbbb-cccc-dddd-eeee-ffff00001111";
    let moved = [
        [1.0, 0.0, 0.0, 2.0],
        [0.0, 1.0, 0.0, 3.0],
        [0.0, 0.0, 1.0, 4.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let inserted = [
        [1.0, 0.0, 0.0, 5.0],
        [0.0, 1.0, 0.0, 6.0],
        [0.0, 0.0, 1.0, 7.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let frame = legacy_attributed_external_placement(role, true, Some(moved));
    let decoded = F3dCodec
        .decode(
            &mut Cursor::new(document_with_placement(role, frame)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let native = f3d_native(decoded.ir());
    let references = native.xref_references.clone();
    let reference = &references[0];
    let source = reference.placement_source.as_ref().unwrap();
    let construction = DesignComponentInsertConstruction {
        relation_record_index: 1,
        carrier_record_index: u32::try_from(source.carrier_record_index).unwrap(),
        occurrence_identity: None,
        neutron_role: role.into(),
        neutron_role_offset: 0,
        occurrence_key: None,
        placement: Some(DesignComponentInsertMatrix {
            scope: crate::records::identity::Located {
                value: inserted.try_into().unwrap(),
                offset: 0,
            },
            carrier_offset: Some(0),
        }),
    };
    let stream = source.stream.clone();
    let bound = |references: &[crate::records::xref::XrefReference],
                 construction: &DesignComponentInsertConstruction| {
        crate::xref::component_insert_reference(references, &stream, construction).is_some()
    };
    assert!(bound(&references, &construction));

    let other_carrier = DesignComponentInsertConstruction {
        carrier_record_index: construction.carrier_record_index + 1,
        ..construction.clone()
    };
    assert!(!bound(&references, &other_carrier));

    // A reference that holds neither the scope transform nor its own frame's
    // placement stays unbound.
    let mut overridden = references.clone();
    overridden[0].transform = Some(
        [
            [1.0, 0.0, 0.0, 9.0],
            [0.0, 1.0, 0.0, 9.0],
            [0.0, 0.0, 1.0, 9.0],
            [0.0, 0.0, 0.0, 1.0],
        ]
        .try_into()
        .unwrap(),
    );
    assert!(!bound(&overridden, &construction));
}
