// SPDX-License-Identifier: Apache-2.0
//! A generated design with one `SurfaceRuled` scope.

use super::streams_fixture::{
    design_metastream_with_records, generated_design_bulkstream, generated_design_types,
    GeneratedDesignMetastreamVariant,
};
use super::timeline_fixture::{append_timeline, TIMELINE_TYPE};
use super::zip_fixture::f3d_with_smbh_and_instance_properties_and_design_with_metastream;
use super::{indexed_header, lp_utf16, push_reference_u64};
use crate::records::feature::work_geometry::POINT_DIRECTION_TYPE_GUID;

const SCOPE: u32 = 1400;
const DISTANCE_OWNER: u64 = 1410;
const ANGLE_OWNER: u64 = 1411;
const EDGE_GROUP: u64 = 1420;
const EDGE: u64 = 1421;
const INPUT_GROUP: u64 = 1430;
const INPUT_EDGE: u64 = 1431;
const CARRIER: u32 = 1440;
const SELECTOR: u64 = 1441;
const CREATED_BODY_NODE: u64 = 1450;
const TAIL_RECORDS: [u64; 4] = [1460, 1461, 1462, 1463];

/// The header and the controls of the scope.
#[derive(Clone, Copy, Default)]
pub(crate) struct Controls {
    /// Whether the header omits the property block.
    pub(crate) no_property_block: bool,
    /// The presence byte, where it is not `0` for an omitted block and `1` for
    /// a stored one.
    pub(crate) property_flag: Option<u8>,
    /// The GUID after the reference runs, in place of the null GUID.
    pub(crate) guid: Option<&'static str>,
    pub(crate) alternate_face: bool,
    pub(crate) mitered_corner: bool,
    /// `0` for normal, `1` for tangent, `2` for a selected direction.
    pub(crate) ruled_type: u32,
    /// The vector of the point-direction record that ends the input run.
    pub(crate) direction: Option<[f64; 3]>,
    /// The registered version of that record, `4` where it is not given.
    pub(crate) carrier_version: Option<u32>,
    /// The custom name of the feature. The scope tail then stores a reference
    /// in its slot.
    pub(crate) name: Option<&'static str>,
}

impl Controls {
    fn carrier_version(self) -> u32 {
        self.carrier_version.unwrap_or(4)
    }
}

fn run(out: &mut Vec<u8>, records: &[u64]) {
    let count = u32::try_from(records.len()).expect("run length");
    out.extend_from_slice(&count.to_le_bytes());
    for record in records {
        push_reference_u64(out, *record);
    }
}

/// The labeled scope tail whose reference slot is filled.
fn push_renamed_tail(out: &mut Vec<u8>, name: &str) {
    let [first, slot, second, third] = TAIL_RECORDS;
    out.extend_from_slice(&1_u32.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    lp_utf16(out, name);
    out.extend_from_slice(&[0; 7]);
    push_reference_u64(out, first);
    push_reference_u64(out, slot);
    // The preceding state, the two evaluation epochs and the duration.
    out.extend_from_slice(&[0; 20]);
    push_reference_u64(out, second);
    out.extend_from_slice(&[1, 0, 0]);
    push_reference_u64(out, third);
    out.extend_from_slice(&[0; 2]);
}

/// The `SurfaceRuled` scope frame of `docs/formats/f3d.md`.
fn scope(controls: Controls) -> Vec<u8> {
    let mut out = Vec::new();
    indexed_header(&mut out, *b"268", SCOPE);
    out.extend_from_slice(&[0; 9]);
    let stored = !controls.no_property_block;
    out.push(controls.property_flag.unwrap_or(u8::from(stored)));
    if stored {
        out.extend_from_slice(&0_u32.to_le_bytes());
    }
    out.extend_from_slice(&[
        u8::from(controls.alternate_face),
        u8::from(controls.mitered_corner),
        0,
    ]);
    push_reference_u64(&mut out, ANGLE_OWNER);
    push_reference_u64(&mut out, DISTANCE_OWNER);
    out.extend_from_slice(&controls.ruled_type.to_le_bytes());

    let carrier = controls.direction.map(|_| u64::from(CARRIER));
    let mut inputs = vec![INPUT_GROUP];
    inputs.extend(carrier);
    run(&mut out, &[EDGE_GROUP]);
    out.extend_from_slice(&0_u32.to_le_bytes());
    run(&mut out, &[CREATED_BODY_NODE]);
    out.extend_from_slice(&0_u32.to_le_bytes());
    run(&mut out, &inputs);
    lp_utf16(
        &mut out,
        controls
            .guid
            .unwrap_or("00000000-0000-0000-0000-000000000000"),
    );
    out.extend_from_slice(&[0; 3]);

    let mut references = vec![
        DISTANCE_OWNER,
        ANGLE_OWNER,
        EDGE_GROUP,
        EDGE,
        INPUT_GROUP,
        INPUT_EDGE,
    ];
    references.extend(carrier.into_iter().flat_map(|carrier| [carrier, SELECTOR]));
    run(&mut out, &references);
    out.extend_from_slice(&0_u32.to_le_bytes());
    lp_utf16(&mut out, "SurfaceRuled");
    if let Some(name) = controls.name {
        push_renamed_tail(&mut out, name);
    } else {
        out.extend_from_slice(&1_u32.to_le_bytes());
        out.extend_from_slice(&[0; 74]);
    }
    indexed_header(&mut out, *b"261", SCOPE);
    out
}

/// A point-direction record of `version` whose one input is `SELECTOR`.
fn point_direction(class_tag: [u8; 3], version: u32, direction: [f64; 3]) -> Vec<u8> {
    let mut out = Vec::new();
    indexed_header(&mut out, class_tag, CARRIER);
    out.extend_from_slice(&[0; 10]);
    out.extend_from_slice(&0_u32.to_le_bytes());
    for value in [4.0, 1.5, 0.0]
        .into_iter()
        .chain(direction)
        .chain([0.0, 0.0])
    {
        out.extend_from_slice(&f64::to_le_bytes(value));
    }
    out.extend_from_slice(&0_u32.to_le_bytes());
    if version == 4 {
        out.push(0);
    }
    if version != 1 {
        for value in [-1.0_f64; 3] {
            out.extend_from_slice(&value.to_le_bytes());
        }
    }
    run(&mut out, &[SELECTOR]);
    indexed_header(&mut out, *b"261", CARRIER);
    out
}

/// An archive whose one timeline item is a `SurfaceRuled` that stores
/// `controls`.
pub(crate) fn f3d_with_ruled_surface(smbh: &[u8], controls: Controls) -> Vec<u8> {
    let (mut bulk, mut records) = generated_design_bulkstream();
    let mut types = generated_design_types(GeneratedDesignMetastreamVariant::BaseFeature);
    let mut append = |record: u32, frame: &[u8]| {
        let offset = u64::try_from(bulk.len()).expect("record offset");
        records.push((u64::from(record), offset));
        bulk.extend_from_slice(frame);
    };
    append(SCOPE, &scope(controls));
    if let Some(direction) = controls.direction {
        let class_tag = (256 + types.len()).to_string();
        let class_tag = class_tag.as_bytes().try_into().expect("class tag");
        append(
            CARRIER,
            &point_direction(class_tag, controls.carrier_version(), direction),
        );
        types.push((
            POINT_DIRECTION_TYPE_GUID,
            "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee",
            controls.carrier_version(),
            "Geometry",
            &[1440],
        ));
    }
    append_timeline(&mut bulk, &mut records, types.len(), u64::from(SCOPE));
    types.push(TIMELINE_TYPE);
    let metastream = design_metastream_with_records(&types, &records);
    f3d_with_smbh_and_instance_properties_and_design_with_metastream(smbh, &[], &bulk, &metastream)
}
