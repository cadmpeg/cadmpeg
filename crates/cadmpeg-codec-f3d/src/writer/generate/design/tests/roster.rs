// SPDX-License-Identifier: Apache-2.0
//! The record roster of a written Base Feature design (f3d.md §3.1,
//! "Records of a Base Feature design"), read back from the archive's
//! segments.

use std::collections::BTreeSet;
use std::io::{Cursor, Read};

use super::{loss, scoped_cube, u64_at, write_bytes};

/// One segment's `MetaStream` fields and its `BulkStream`.
pub(super) struct Segment {
    /// `(type GUID, base GUID, version, add-in, entity IDs)` in table order.
    types: Vec<(String, String, u32, String, Vec<u64>)>,
    pub(super) primary: Vec<(u64, u64)>,
    bulk: Vec<u8>,
}

/// The indices of the records of `design` whose type GUID starts with
/// `prefix`, in primary table order.
pub(super) fn records_of(design: &Segment, prefix: &str) -> Vec<u64> {
    design
        .primary
        .iter()
        .map(|(index, _)| *index)
        .filter(|index| design.type_of(*index).0.starts_with(prefix))
        .collect()
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, count: usize) -> &[u8] {
        let slice = &self.bytes[self.at..self.at + count];
        self.at += count;
        slice
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().expect("four bytes"))
    }
    fn u64(&mut self) -> u64 {
        u64::from_le_bytes(self.take(8).try_into().expect("eight bytes"))
    }
    fn ascii(&mut self) -> String {
        let length = usize::try_from(self.u32()).expect("length");
        String::from_utf8(self.take(length).to_vec()).expect("ASCII")
    }
    fn utf16(&mut self) -> String {
        let length = usize::try_from(self.u32()).expect("length");
        let units = self
            .take(2 * length)
            .chunks(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect::<Vec<_>>();
        String::from_utf16(&units).expect("UTF-16")
    }
    fn pairs(&mut self) -> Vec<(u64, u64)> {
        let count = self.u32();
        (0..count).map(|_| (self.u64(), self.u64())).collect()
    }
}

fn member(archive: &[u8], name: &str) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(Cursor::new(archive)).expect("a ZIP archive");
    let mut bytes = Vec::new();
    zip.by_name(&format!(
        "{}/{name}",
        crate::manifest::GENERATED_DESIGN_ASSET_FOLDER
    ))
    .unwrap_or_else(|_| panic!("the member {name}"))
    .read_to_end(&mut bytes)
    .expect("the member reads");
    bytes
}

pub(super) fn segment(archive: &[u8], folder: &str) -> Segment {
    let meta = member(archive, &format!("{folder}/MetaStream.dat"));
    let mut reader = Reader {
        bytes: &meta,
        at: 0,
    };
    let _ = reader.ascii();
    let _ = reader.u32();
    let _ = reader.utf16();
    let _ = [reader.u32(), reader.u32(), reader.u32(), reader.u32()];
    let _ = reader.ascii();
    let _ = reader.ascii();
    let _ = (reader.u32(), reader.u32());
    let types = (0..reader.u32())
        .map(|_| {
            let guid = reader.ascii();
            let base = reader.ascii();
            let version = reader.u32();
            let add_in = reader.ascii();
            let ids = (0..reader.u32()).map(|_| reader.u64()).collect();
            (guid, base, version, add_in, ids)
        })
        .collect();
    for _ in 0..reader.u32() {
        let _ = reader.u64();
    }
    let primary = reader.pairs();
    let _ = reader.pairs();
    let _ = reader.u64();
    Segment {
        types,
        primary,
        bulk: member(archive, &format!("{folder}/BulkStream.dat")),
    }
}

impl Segment {
    /// The bytes of record `index`, bounded by the next primary entry.
    pub(super) fn record(&self, index: u64) -> &[u8] {
        let position = self
            .primary
            .iter()
            .position(|(id, _)| *id == index)
            .unwrap_or_else(|| panic!("record {index}"));
        let start = usize::try_from(self.primary[position].1).expect("offset");
        let end = self
            .primary
            .get(position + 1)
            .map_or(self.bulk.len(), |(_, next)| {
                usize::try_from(*next).expect("offset")
            });
        &self.bulk[start..end]
    }

    /// The type GUID and version of record `index`.
    pub(super) fn type_of(&self, index: u64) -> (&str, u32) {
        self.types
            .iter()
            .find(|row| row.4.contains(&index))
            .map_or_else(
                || panic!("record {index} has a type"),
                |row| (row.0.as_str(), row.2),
            )
    }

    /// The record indices of the type `guid`, each with the type's version.
    pub(super) fn records_of(&self, guid: &str) -> Vec<(u64, u32)> {
        self.types
            .iter()
            .filter(|row| row.0.eq_ignore_ascii_case(guid))
            .flat_map(|row| row.4.iter().map(|index| (*index, row.2)))
            .collect()
    }
}

fn design() -> (Segment, Vec<u8>) {
    let (_, _, bytes) = write_bytes(&scoped_cube());
    (segment(&bytes, "FusionDesignSegmentType1"), bytes)
}

fn f64_at(bytes: &[u8], at: usize) -> f64 {
    f64::from_le_bytes(bytes[at..at + 8].try_into().expect("eight bytes"))
}

#[test]
fn an_unmodeled_or_unset_length_unit_falls_back_to_mm_with_a_loss() {
    use cadmpeg_ir::design::units::{UnitSymbol, UnitSystem};
    use cadmpeg_ir::products::{ExternalDocument, ProductDefinition};
    for (units, label) in [
        (None, "no declared length unit"),
        (
            Some(UnitSystem {
                length: UnitSymbol::Km,
                angle: Some(UnitSymbol::Deg),
                mass: None,
                time: None,
            }),
            "length unit Km",
        ),
    ] {
        let mut ir = scoped_cube();
        // The root definition the design scope names, so that the writer
        // reads its units.
        let mut definition = ProductDefinition::root(super::root(), ExternalDocument::default());
        definition.bodies = ir
            .geometry
            .bodies
            .iter()
            .map(|body| body.id.clone())
            .collect();
        definition.units = units;
        ir.model.product_definitions.push(definition);
        let (report, _, _) = write_bytes(&ir);
        assert!(
            loss(&report, "export/record.residual-unavailable")
                .iter()
                .any(|message| message.contains("MmMKS")
                    && message.contains(label)
                    && message.contains("record 0")),
            "{label}: {:#?}",
            report.losses
        );
    }
}

/// The three components of the vector at `at` in `record`.
fn vector_at(record: &[u8], at: usize) -> [f64; 3] {
    [0, 1, 2].map(|axis| f64_at(record, at + 8 * axis))
}

/// The largest difference between a stored and an expected direction component.
const EPS_DIRECTION: f64 = 1e-9;

fn assert_vector(found: [f64; 3], expected: [f64; 3]) {
    for axis in 0..3 {
        assert!(
            (found[axis] - expected[axis]).abs() < EPS_DIRECTION,
            "{found:?} {expected:?}"
        );
    }
}

#[test]
fn the_written_up_axis_reads_back_with_every_stored_direction_matching_it() {
    use crate::layout::base_feature_asset_settings as settings;
    use crate::layout::base_feature_camera as camera;
    use cadmpeg_ir::up_axis::UpAxis;
    let sqrt3 = 3f64.sqrt();
    for (stated, read, front, up, home_normal, top, right) in [
        (
            None,
            UpAxis::Z,
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, -1.0, 1.0],
            [0.0, 0.0, -1.0],
            [0.0, 0.0, 1.0],
        ),
        (
            Some(UpAxis::Z),
            UpAxis::Z,
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, -1.0, 1.0],
            [0.0, 0.0, -1.0],
            [0.0, 0.0, 1.0],
        ),
        (
            Some(UpAxis::Y),
            UpAxis::Y,
            [0.0, 0.0, -1.0],
            [0.0, 1.0, 0.0],
            [1.0, 1.0, 1.0],
            [0.0, -1.0, 0.0],
            [0.0, 1.0, 0.0],
        ),
    ] {
        let mut ir = scoped_cube();
        ir.up_axis = stated;
        let (_, decoded, bytes) = write_bytes(&ir);
        assert_eq!(decoded.up_axis, Some(read));
        let design = segment(&bytes, "FusionDesignSegmentType1");
        let settings_record = design.record(0);
        assert_vector(vector_at(settings_record, settings::FRONT_A), front);
        assert_vector(vector_at(settings_record, settings::UP_A), up);
        assert_vector(vector_at(settings_record, settings::FRONT_B), front);
        assert_vector(vector_at(settings_record, settings::UP_B), up);
        // The named views: TOP, FRONT, RIGHT, HOME (cameras 164, 166, 168, 170).
        let view = |index: u64| design.record(index);
        assert_vector(vector_at(view(166), camera::TARGET), front);
        assert_vector(vector_at(view(166), camera::UP), up);
        assert_vector(vector_at(view(164), camera::TARGET), top);
        assert_vector(vector_at(view(168), camera::UP), right);
        let home = view(170);
        assert_vector(vector_at(home, camera::UP), up);
        let (eye, target) = (
            vector_at(home, camera::EYE),
            vector_at(home, camera::TARGET),
        );
        assert_vector(target, [0.5; 3]);
        let extents = [
            f64_at(home, camera::EXTENT_0),
            f64_at(home, camera::EXTENT_1),
        ];
        let distance = 2.5 * extents[0].max(extents[1]);
        let offset = [0, 1, 2].map(|axis| eye[axis] - target[axis]);
        assert_vector(offset, home_normal.map(|value| value * distance / sqrt3));
        // The settings view blocks repeat the HOME camera.
        assert_vector(vector_at(settings_record, 126), up);
        assert_vector(vector_at(settings_record, 222), up);
    }
}

#[test]
fn two_writes_are_identical() {
    let (_, _, first) = write_bytes(&scoped_cube());
    let (_, _, second) = write_bytes(&scoped_cube());
    assert!(first == second, "the archive is a function of the document");
}

/// `name` with each lowercase 36-character GUID replaced by `<uuid>`.
fn masked(name: &str) -> String {
    let is_guid = |text: &str| {
        text.len() == 36
            && text.char_indices().all(|(at, character)| match at {
                8 | 13 | 18 | 23 => character == '-',
                _ => character.is_ascii_digit() || ('a'..='f').contains(&character),
            })
    };
    let mut out = String::new();
    let mut at = 0;
    while at < name.len() {
        if name.get(at..at + 36).is_some_and(is_guid) {
            out.push_str("<uuid>");
            at += 36;
        } else {
            let character = name[at..].chars().next().expect("a character");
            out.push(character);
            at += character.len_utf8();
        }
    }
    out
}

#[test]
fn the_archive_holds_the_stated_members() {
    let (_, _, bytes) = write_bytes(&scoped_cube());
    let zip = zip::ZipArchive::new(Cursor::new(bytes.clone())).expect("a ZIP archive");
    let names = zip
        .file_names()
        .map(|name| masked(&name.expect("a member name")))
        .collect::<BTreeSet<_>>();
    let folder = crate::manifest::GENERATED_DESIGN_ASSET_FOLDER;
    let mut expected = ["Manifest.dat".to_owned(), "Properties.dat".to_owned()]
        .into_iter()
        .collect::<BTreeSet<_>>();
    for name in [
        "Manifest.dat",
        "FusionDesignSegmentType1/MetaStream.dat",
        "FusionDesignSegmentType1/BulkStream.dat",
        "FusionACTSegmentType1/MetaStream.dat",
        "FusionACTSegmentType1/BulkStream.dat",
        "FusionBrowserSegmentType1/MetaStream.dat",
        "FusionBrowserSegmentType1/BulkStream.dat",
        "Breps.BlobParts/BREP.<uuid>.smbh",
        "Breps.BlobParts/BREP.<uuid>.smb",
        "DesignConfigurationTable.BlobParts/DesignConfigurationTable.<uuid>.dsgcfg",
        "DesignConfigurationTable.BlobParts/DesignConfigurationRule.<uuid>.dsgcfgrule",
        "Images.BlobParts/",
    ] {
        expected.insert(format!("{folder}/{name}"));
    }
    assert_eq!(names, expected);
    let (design, _) = design();
    for (record, at) in [(185, 62), (186, 61)] {
        let mut reader = Reader {
            bytes: design.record(record),
            at,
        };
        let basename = reader.utf16();
        let configuration = member(
            &bytes,
            &format!("DesignConfigurationTable.BlobParts/{basename}"),
        );
        assert_eq!(configuration, b"{}");
    }
}

/// The flags word and the `scale` of a binary ASM stream.
fn stream_header(stream: &[u8]) -> (u64, f64) {
    let mut at = 47;
    for _ in 0..3 {
        at += 2 + usize::from(stream[at + 1]);
    }
    assert_eq!(stream[at], 0x06);
    (u64_at(stream, 39), f64_at(stream, at + 1))
}

#[test]
fn the_snapshot_is_the_solved_part_of_the_history_stream() {
    let (design, archive) = design();
    let basename = |record: u64, at: usize| {
        let mut reader = Reader {
            bytes: design.record(record),
            at,
        };
        reader.utf16()
    };
    let history = member(&archive, &format!("Breps.BlobParts/{}", basename(197, 53)));
    let snapshot = member(&archive, &format!("Breps.BlobParts/{}", basename(195, 64)));
    assert_eq!(stream_header(&history), (3, 40.0));
    assert_eq!(stream_header(&snapshot), (2, 10.0));
    let has = |stream: &[u8], text: &[u8]| stream.windows(text.len()).any(|window| window == text);
    assert!(has(&history, b"History"));
    assert!(!has(&snapshot, b"History"));
    assert!(snapshot.ends_with(b"data"));
    assert!(snapshot.len() < history.len());
}

#[test]
fn stated_inch_unit_is_written_and_read_back() {
    use cadmpeg_ir::design::units::{UnitSymbol, UnitSystem};
    use cadmpeg_ir::products::{ExternalDocument, ProductDefinition};
    let mut ir = scoped_cube();
    let mut definition = ProductDefinition::root(super::root(), ExternalDocument::default());
    definition.bodies = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect();
    definition.units = Some(UnitSystem {
        length: UnitSymbol::In,
        angle: None,
        mass: None,
        time: None,
    });
    ir.model.product_definitions.push(definition);
    let (report, decoded, _) = write_bytes(&ir);
    assert!(!loss(&report, "export/record.residual-unavailable")
        .iter()
        .any(|message| message.contains("no declared length unit")));
    let units = decoded
        .model
        .product_definitions
        .iter()
        .find_map(|definition| definition.units.as_ref())
        .expect("written units");
    assert_eq!(units.length, UnitSymbol::In);
    assert_eq!(units.angle, None);
}
