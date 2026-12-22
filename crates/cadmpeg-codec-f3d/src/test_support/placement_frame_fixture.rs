// SPDX-License-Identifier: Apache-2.0
//! A generated design whose one timeline item is a `JointOrigin` or a
//! `CoordinateSystem` with a version-16 placement carrier.

use super::streams_fixture::{
    design_metastream_with_records, generated_design_bulkstream, generated_design_types,
    GeneratedDesignMetastreamVariant,
};
use super::zip_fixture::f3d_with_smbh_and_instance_properties_and_design_with_metastream;
use super::{indexed_header, lp_ascii, lp_utf16, push_marked_reference, push_reference_u64};

const TIMELINE: u32 = 35;
const SCOPE: u32 = 2400;
const CARRIER: u32 = 2401;
const CONSTRUCTION: u32 = 2402;

/// The feature that owns the carrier.
#[derive(Clone, Copy)]
pub(crate) enum Owner {
    JointOrigin,
    CoordinateSystem,
}

/// The fields of the carrier.
#[derive(Clone, Copy)]
pub(crate) struct Placement {
    pub(crate) owner: Owner,
    /// The number of input references.
    pub(crate) inputs: u32,
    /// The byte at carrier offset 67.
    pub(crate) flip: u8,
    /// The row-major matrix, with its translation in centimetres.
    pub(crate) matrix: [[f64; 4]; 4],
}

impl Placement {
    fn name(self) -> &'static str {
        match self.owner {
            Owner::JointOrigin => "JointOrigin",
            Owner::CoordinateSystem => "CoordinateSystem",
        }
    }

    /// The scope type and its version.
    fn scope_type(self) -> (&'static str, u32) {
        match self.owner {
            Owner::JointOrigin => ("02E8AA49-08B8-439C-A8C7-221BE20143D8", 2),
            Owner::CoordinateSystem => ("4AE62DA3-1846-4C99-8B7F-41F09A397353", 0),
        }
    }

    /// The number of scalar owners before the inputs.
    fn owners(self) -> u32 {
        match self.owner {
            Owner::JointOrigin => 4,
            Owner::CoordinateSystem => 6,
        }
    }

    fn append_scope(self, out: &mut Vec<u8>, tag: [u8; 3]) {
        indexed_header(out, tag, SCOPE);
        out.extend_from_slice(&[0; 10]);
        out.extend_from_slice(&2_u32.to_le_bytes());
        push_marked_reference(out, CARRIER);
        push_marked_reference(out, CONSTRUCTION);
        out.extend_from_slice(&u32::MAX.to_le_bytes());
        lp_utf16(out, self.name());
        out.extend_from_slice(&1_u32.to_le_bytes());
        out.extend_from_slice(&[0; 74]);
        indexed_header(out, tag, SCOPE);
        out.extend_from_slice(&[0; 19]);
    }

    fn append_carrier(self, out: &mut Vec<u8>, tag: [u8; 3]) {
        indexed_header(out, tag, CARRIER);
        out.extend_from_slice(&[0; 37]);
        out.push(1);
        push_marked_reference(out, CONSTRUCTION);
        out.extend_from_slice(&[0; 7]);
        out.extend_from_slice(&[self.flip, 0]);
        for value in self.matrix.into_iter().flatten() {
            out.extend_from_slice(&value.to_le_bytes());
        }
        out.extend_from_slice(&[0; 35]);
        out.extend_from_slice(&20_u32.to_le_bytes());
        out.push(0);
        for count in [self.owners(), self.inputs] {
            out.extend_from_slice(&count.to_le_bytes());
            for _ in 0..count {
                push_marked_reference(out, CONSTRUCTION);
            }
        }
        out.extend_from_slice(&[0; 77]);
        push_marked_reference(out, SCOPE);
        indexed_header(out, tag, CARRIER);
    }
}

/// An archive whose one timeline item owns `placement`.
pub(crate) fn f3d_with_placement(smbh: &[u8], placement: Placement) -> Vec<u8> {
    let (mut bulk, mut records) = generated_design_bulkstream();
    let mut types = generated_design_types(GeneratedDesignMetastreamVariant::Base);
    let first = 256 + types.len();
    let tag = |row: usize| -> [u8; 3] {
        (first + row)
            .to_string()
            .as_bytes()
            .try_into()
            .expect("three digits")
    };
    let mut at = |record: u32, bulk: &[u8]| {
        records.push((
            u64::from(record),
            u64::try_from(bulk.len()).expect("record offset"),
        ));
    };
    at(SCOPE, &bulk);
    placement.append_scope(&mut bulk, tag(0));
    at(CARRIER, &bulk);
    placement.append_carrier(&mut bulk, tag(1));
    at(CONSTRUCTION, &bulk);
    indexed_header(&mut bulk, tag(2), CONSTRUCTION);
    bulk.extend_from_slice(&[0; 21]);
    at(TIMELINE, &bulk);
    indexed_header(&mut bulk, tag(3), TIMELINE);
    bulk.extend_from_slice(&[0; 4]);
    lp_ascii(&mut bulk, "Timeline");
    bulk.extend_from_slice(&[0, 0]);
    push_reference_u64(&mut bulk, u64::from(SCOPE));
    bulk.extend_from_slice(&1_u32.to_le_bytes());
    push_reference_u64(&mut bulk, u64::from(SCOPE));

    let (scope_guid, scope_version) = placement.scope_type();
    types.extend([
        (scope_guid, "", scope_version, "Fusion", &[2400][..]),
        (
            "7B6C3C2D-4096-4E6D-B225-699E8C2D9355",
            "",
            16,
            "Fusion",
            &[2401][..],
        ),
        (
            "00000000-0000-0000-0000-000000002402",
            "",
            1,
            "Fusion",
            &[2402][..],
        ),
        (
            "2F4C1849-1A5A-4F6C-A086-8DD445CBF94B",
            "98542EB9-A4F2-4137-A808-DBB5B3CD6159",
            2,
            "Fusion",
            &[35][..],
        ),
    ]);
    let metastream = design_metastream_with_records(&types, &records);
    f3d_with_smbh_and_instance_properties_and_design_with_metastream(smbh, &[], &bulk, &metastream)
}
