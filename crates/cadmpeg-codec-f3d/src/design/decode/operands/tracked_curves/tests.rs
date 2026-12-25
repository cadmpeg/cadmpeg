// SPDX-License-Identifier: Apache-2.0

use super::{Records, Registration, TrackedCurve, CURVE, ENTRY, TABLE};
use crate::design::profile_select::absent_curves::bind_absent_profile_curves;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::metastream::{MetaStream, RecordIndexEntry};
use crate::records::entity_header::{BaseTypeGuid, SegmentTypeData};
use crate::records::feature::scope::{
    DesignExtrudeScope, DesignParameterScope, DesignScopePayload,
};
use crate::records::identity::ReferenceRun;
use crate::records::sketch_geometry::SketchCurveIdentity;
use crate::records::topology::sketch_profile::DesignSketchProfileOperand;
use crate::test_support::manifest_fixture::write_synthetic_manifests;
use crate::test_support::streams_fixture::design_metastream_with_records;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use std::collections::BTreeSet;
use std::io::{Cursor, Write};

const TABLE_RECORD: u32 = 40;

fn kind(registration: &Registration) -> SegmentTypeData {
    SegmentTypeData {
        byte_offset: 0,
        type_guid: registration.guid.to_owned().try_into().unwrap(),
        type_guid_offset: 0,
        base_type_guid: BaseTypeGuid::Guid {
            value: registration.base.to_owned().try_into().unwrap(),
            offset: 0,
        },
        version: registration.version,
        version_offset: 0,
        module: registration.module.into(),
        entities: ReferenceRun::unlocated(Vec::new()),
    }
}

/// How the bytes spell what the readers accept in more than one form.
#[derive(Clone, Copy, Default)]
struct Form {
    /// The code units of the custom label.
    label: u32,
    /// Whether references carry their type GUID.
    typed: bool,
    /// Whether an entry stores `1` and a zero word before its reference.
    longer: bool,
}

struct Stream {
    bytes: Vec<u8>,
    meta: MetaStream,
}

impl Stream {
    fn reference(&mut self, target: u32, registration: &Registration, typed: bool) {
        self.bytes.push(1);
        self.bytes
            .extend_from_slice(&u64::from(target).to_le_bytes());
        if typed {
            self.bytes.extend_from_slice(&36_u32.to_le_bytes());
            self.bytes.extend_from_slice(registration.guid.as_bytes());
        }
        self.bytes.extend_from_slice(&[0; 2]);
    }

    fn header(&mut self, class: usize, index: u32) {
        self.meta.records.push(RecordIndexEntry {
            entity_id: u64::from(index),
            bulk_offset: u64_from_index(self.bytes.len()),
        });
        self.bytes.extend_from_slice(&3_u32.to_le_bytes());
        self.bytes
            .extend_from_slice((256 + class).to_string().as_bytes());
        self.bytes.extend_from_slice(&index.to_le_bytes());
    }

    fn tracked(&self) -> Option<Vec<TrackedCurve>> {
        Records::new(&self.bytes, &self.meta).tracked_curves(0)
    }
}

/// The identity pairs of a curve record and the primary identities at each end.
type Curve<'a> = (&'a [(u64, u64)], [&'a [u64]; 2]);

/// An item tail at offset zero, its table, and per curve an entry record and a
/// curve record. A curve record holds the listed identity pairs.
fn stream(form: Form, curves: &[Curve<'_>]) -> Stream {
    let mut stream = Stream {
        bytes: Vec::new(),
        meta: MetaStream {
            types: [&TABLE, &ENTRY, &CURVE].map(kind).into(),
            records: Vec::new(),
            secondary_records: Vec::new(),
        },
    };
    for word in [1, 0, form.label] {
        stream.bytes.extend_from_slice(&word.to_le_bytes());
    }
    for _ in 0..form.label {
        stream.bytes.extend_from_slice(&[b'a', 0]);
    }
    stream.bytes.extend_from_slice(&[0; 7]);
    stream.reference(TABLE_RECORD, &TABLE, form.typed);
    stream.bytes.extend_from_slice(&[0xff; 5]);

    stream.header(0, TABLE_RECORD);
    stream.bytes.extend_from_slice(&[0; 10]);
    let count = u32::try_from(curves.len()).unwrap();
    stream.bytes.extend_from_slice(&count.to_le_bytes());
    let records = (50_u32..).step_by(2).zip(curves).collect::<Vec<_>>();
    for (key, (entry, _)) in (3_u64..).zip(&records) {
        stream.reference(*entry, &ENTRY, form.typed);
        stream.bytes.extend_from_slice(&key.to_le_bytes());
    }
    for (entry, (identities, ends)) in records {
        stream.header(1, entry);
        stream.bytes.extend_from_slice(&[0; 9]);
        if form.longer {
            stream.bytes.extend_from_slice(&[1, 0, 0, 0, 0]);
        } else {
            stream.bytes.push(0);
        }
        stream.reference(entry + 1, &CURVE, form.typed);
        stream.bytes.push(0);
        stream.header(2, entry + 1);
        stream.bytes.extend_from_slice(&[0; 10]);
        for word in [1, 0, u32::try_from(identities.len()).unwrap()] {
            stream.bytes.extend_from_slice(&word.to_le_bytes());
        }
        for (primary, secondary) in *identities {
            stream.bytes.extend_from_slice(&3_u32.to_le_bytes());
            stream.bytes.extend_from_slice(&primary.to_le_bytes());
            stream.bytes.extend_from_slice(&secondary.to_le_bytes());
            for word in [1_u32, 1, 2, 0, 0] {
                stream.bytes.extend_from_slice(&word.to_le_bytes());
            }
        }
        for end in ends {
            let count = u32::try_from(end.len()).unwrap();
            stream.bytes.extend_from_slice(&count.to_le_bytes());
            for identity in *end {
                stream.bytes.extend_from_slice(&identity.to_le_bytes());
            }
        }
    }
    stream
}

fn two_curves(form: Form) -> Stream {
    stream(
        form,
        &[
            (&[(115, 0)], [&[103], &[109]]),
            (&[(106, 90)], [&[103, 104], &[]]),
        ],
    )
}

fn expected() -> Vec<TrackedCurve> {
    vec![
        TrackedCurve {
            primary_id: 115,
            secondary_id: 0,
            ends: [vec![103], vec![109]],
        },
        TrackedCurve {
            primary_id: 106,
            secondary_id: 90,
            ends: [vec![103, 104], vec![]],
        },
    ]
}

#[test]
fn the_table_of_an_item_tail_names_its_curves_in_every_form() {
    for label in [0, 3] {
        for typed in [false, true] {
            for longer in [false, true] {
                let stream = two_curves(Form {
                    label,
                    typed,
                    longer,
                });
                assert_eq!(
                    stream.tracked(),
                    Some(expected()),
                    "{label} {typed} {longer}"
                );
            }
        }
    }
}

#[test]
fn a_count_beyond_the_stream_reads_no_table() {
    let mut stream = two_curves(Form::default());
    let table = usize::try_from(stream.meta.records[0].bulk_offset).unwrap();
    stream.bytes[table + 21..table + 25].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(stream.tracked(), None);
}

const BULK_STREAM: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";

/// An archive whose Design stream holds `stream` after `lead` bytes.
fn archive(stream: &Stream, lead: usize) -> Vec<u8> {
    let types = [&TABLE, &ENTRY, &CURVE].map(|registration| {
        (
            registration.guid,
            registration.base,
            registration.version,
            registration.module,
            [].as_slice(),
        )
    });
    let records = stream
        .meta
        .records
        .iter()
        .map(|record| (record.entity_id, record.bulk_offset + u64_from_index(lead)))
        .collect::<Vec<_>>();
    let mut bulk = vec![0; lead];
    bulk.extend_from_slice(&stream.bytes);
    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut zip, stored);
    for (name, bytes) in [
        (BULK_STREAM.to_owned(), bulk),
        (
            BULK_STREAM.replace("BulkStream", "MetaStream"),
            design_metastream_with_records(&types, &records),
        ),
    ] {
        zip.start_file(name, stored).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// The curve `primary_id` of Sketch 42 in the stream `scope`.
fn held(scope: &str, primary_id: u64) -> SketchCurveIdentity {
    SketchCurveIdentity {
        id: format!("{scope}:curve#{primary_id}"),
        record_index: 1,
        owner_reference: Some(42),
        geometry_group: None,
        class_tag: crate::records::references::DesignClassTag::try_from("450".to_owned()).unwrap(),
        byte_offset: 0,
        geometry_offset: 0,
        entity_genesis: None,
        primary_id: std::num::NonZeroU64::new(primary_id).unwrap(),
        secondary_id: 0,
        geometry: None,
        planar_z_noise: None,
        tail_marker: None,
        construction: None,
        fixed: None,
    }
}

/// An Extrude scope that stores one region of `curves` in Sketch 42.
fn region_scope(scope: &str, curves: &[u64]) -> DesignParameterScope {
    let members = curves
        .iter()
        .map(|id| {
            json!({
                "kind": 3, "kind_offset": 0, "curve_primary_id": id, "curve_primary_id_offset": 4,
                "incidence_words": [0, 0, 0, 0, 1, 1, 0, 0], "incidence_words_offset": 8,
            })
        })
        .collect::<Vec<_>>();
    let operand: DesignSketchProfileOperand = json::from_value(json!({
        "scope_reference_ordinal": 0, "record_index": 10, "byte_offset": 10,
        "class_tag": "343", "asset_id": "01234567-89ab-cdef-0123-456789abcdef",
        "asset_id_offset": 20, "entity_id": "Sketch_42", "entity_suffix": 42,
        "entity_reference_offset": 100, "paired_class_tag": "265", "paired_byte_offset": 200,
        "region_selection": {
            "record_index": 13, "byte_offset": 300, "class_tag": "302", "region_count_offset": 336,
            "regions": [{"member_count_offset": 340, "members": members, "hole": false}],
            "companion_class_tag": "260", "companion_byte_offset": 700,
        }
    }))
    .unwrap();
    DesignParameterScope::empty(
        &format!("{scope}:scope#7"),
        DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_profile: Some(operand),
            ..Default::default()
        })),
        7,
    )
}

/// The item tail starts at the feature ordinal of the scope. A curve of the
/// same identity in another stream is no curve of the Sketch.
#[test]
fn an_extrude_with_an_absent_curve_reads_the_table_of_its_stream() {
    let scope = crate::ids::native_scope(BULK_STREAM);
    let scopes = [
        region_scope(&scope, &[103, 115, 109, 112]),
        region_scope(&scope, &[103, 106, 109, 112]),
    ];
    let lead = usize::try_from(scopes[0].feature_ordinal_offset()).unwrap();
    let mut curves = [103, 106, 109, 112].map(|id| held(&scope, id)).to_vec();
    curves.push(held(&crate::ids::native_scope("Other/BulkStream.dat"), 115));
    let mut extrusions = scopes
        .iter()
        .map(|scope| {
            let profile = PlanarProfileRef::Native(String::new());
            crate::test_support::extrusion::new_body(scope, ProfileRef::Planar(profile))
        })
        .collect::<Vec<_>>();
    let archive = archive(&two_curves(Form::default()), lead);
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        bind_absent_profile_curves(scan, &mut extrusions, &[], &[], &curves)
    })
    .unwrap();
    let absent = extrusions[0].absent_curves.as_ref().unwrap();
    assert_eq!(absent.identities, BTreeSet::from([115]));
    assert_eq!(absent.tracked, expected());
    assert!(extrusions[1].absent_curves.is_none());
}
