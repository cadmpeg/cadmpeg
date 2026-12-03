use crate::layout::{
    move_face_marker_one_prologue as one, move_face_marker_zero_prologue as zero,
    move_face_typed_marker_one_prologue as typed_one,
    move_face_typed_marker_zero_prologue as typed_zero,
};
use crate::test_support::{indexed_header, lp_utf16, push_marked_reference};
use std::io::{Cursor, Write};

pub(crate) const TRANSFORM_GUID: &str = "84E6245F-1CDC-4FB8-8048-163A85FAD3F0";
pub(crate) const OTHER_GUID: &str = "00000000-0000-4000-8000-000000000001";
pub(crate) const GROUP_GUID: &str = "2CA5A1CD-C99B-4C9B-91AF-57989148E841";
pub(crate) const TRANSLATION: [[f64; 4]; 4] = [
    [1., 0., 0., 0.25],
    [0., 1., 0., -0.5],
    [0., 0., 1., 0.],
    [0., 0., 0., 1.],
];

#[derive(Clone)]
pub(crate) struct MoveFaceFrame {
    pub(crate) class: [u8; 3],
    pub(crate) matrix: [[f64; 4]; 4],
    pub(crate) form: u32,
    pub(crate) malformed: bool,
    pub(crate) version_3_length: bool,
    pub(crate) length: Option<usize>,
}

impl Default for MoveFaceFrame {
    fn default() -> Self {
        Self {
            class: *b"257",
            matrix: TRANSLATION,
            form: 5,
            malformed: false,
            version_3_length: false,
            length: None,
        }
    }
}

pub(crate) struct MoveFaceFixture {
    pub(crate) references: Vec<u32>,
    pub(crate) marker_one: bool,
    /// The two marked prologue references and the ordered table use the
    /// inline-typed spelling, with these transform and group type GUIDs.
    pub(crate) typed: Option<(&'static str, &'static str)>,
    pub(crate) group_mark: Option<u32>,
    pub(crate) group_role: Option<u64>,
    pub(crate) prefix: u8,
    pub(crate) with_metadata: bool,
    pub(crate) with_timeline: bool,
    pub(crate) types: Vec<(&'static str, u32)>,
    pub(crate) frames: Vec<MoveFaceFrame>,
}

impl Default for MoveFaceFixture {
    fn default() -> Self {
        Self {
            references: vec![50, 60, 71],
            marker_one: false,
            typed: None,
            group_mark: Some(50),
            group_role: Some(0x0000_0010_0000_0000),
            prefix: 0,
            with_metadata: true,
            with_timeline: false,
            types: vec![
                ("21B67709-045F-4903-B3FA-FD82E3DC3ADA", 1),
                (TRANSFORM_GUID, 2),
                (OTHER_GUID, 2),
            ],
            frames: vec![MoveFaceFrame::default()],
        }
    }
}

/// A 51-byte inline-typed local reference.
fn push_typed_reference(bytes: &mut Vec<u8>, target: u32, guid: &str) {
    bytes.push(1);
    bytes.extend_from_slice(&u64::from(target).to_le_bytes());
    bytes.extend_from_slice(&36_u32.to_le_bytes());
    bytes.extend_from_slice(guid.as_bytes());
    bytes.extend_from_slice(&[0, 0]);
}

impl MoveFaceFixture {
    pub(crate) fn archive(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, *b"256", 17);
        bytes.resize(zero::MARKER, 0);
        bytes[zero::PREFIX_FIELDS] = self.prefix;
        bytes.push(u8::from(self.marker_one));
        if self.marker_one {
            bytes.extend_from_slice(&0_u32.to_le_bytes());
        }
        bytes.push(1);
        let push_reference = |bytes: &mut Vec<u8>, target: u32, guid: &str| {
            if self.typed.is_some() {
                push_typed_reference(bytes, target, guid);
            } else {
                push_marked_reference(bytes, target);
            }
        };
        let (transform_guid, group_guid) = self.typed.unwrap_or((TRANSFORM_GUID, GROUP_GUID));
        push_reference(&mut bytes, 71, transform_guid);
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        if let Some(group) = self.group_mark {
            push_reference(&mut bytes, group, group_guid);
        } else {
            bytes.extend_from_slice(&[0; 11]);
        }
        bytes.resize(
            match (self.typed.is_some(), self.marker_one) {
                (false, false) => zero::REFERENCE_COUNT,
                (false, true) => one::REFERENCE_COUNT,
                (true, false) => typed_zero::REFERENCE_COUNT,
                (true, true) => typed_one::REFERENCE_COUNT,
            },
            0,
        );
        bytes.extend_from_slice(&u32::try_from(self.references.len()).unwrap().to_le_bytes());
        for &reference in &self.references {
            push_reference(&mut bytes, reference, OTHER_GUID);
        }
        bytes.extend_from_slice(&7_u32.to_le_bytes());
        lp_utf16(&mut bytes, "MoveFace");
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        if self.typed.is_some() {
            // The typed scope tail: three 51-byte references around the
            // previous history state and the ordinal and scalar lane.
            bytes.extend_from_slice(&[0; 15]);
            push_typed_reference(&mut bytes, 18, OTHER_GUID);
            bytes.extend_from_slice(&6_u32.to_le_bytes());
            bytes.extend_from_slice(&64_u32.to_le_bytes());
            bytes.extend_from_slice(&0.25_f64.to_le_bytes());
            bytes.extend_from_slice(&64_u32.to_le_bytes());
            push_typed_reference(&mut bytes, 19, OTHER_GUID);
            bytes.extend_from_slice(&[0; 2]);
            push_typed_reference(&mut bytes, 20, OTHER_GUID);
            bytes.extend_from_slice(&[0; 2]);
        } else {
            bytes.extend_from_slice(&[0; 73]);
        }
        indexed_header(&mut bytes, *b"259", 17);
        for frame in &self.frames {
            let start = bytes.len();
            indexed_header(&mut bytes, frame.class, 71);
            bytes.extend_from_slice(&[0; 10]);
            bytes.extend_from_slice(&0_f64.to_le_bytes());
            for ordinal in 0..6_u32 {
                if ordinal == 5 {
                    bytes.extend_from_slice(&0_u32.to_le_bytes());
                }
                if frame.form == 2 && ordinal >= 2 {
                    push_marked_reference(&mut bytes, 90 + ordinal);
                } else {
                    bytes.push(0);
                }
            }
            bytes.extend_from_slice(&0_u32.to_le_bytes());
            bytes.extend_from_slice(&frame.form.to_le_bytes());
            bytes.push(if frame.malformed { 7 } else { 0 });
            for value in frame.matrix.into_iter().flatten() {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            let length = match frame.form {
                0 => 283,
                1 => 273,
                2 => 293,
                _ => 253,
            };
            let length = frame
                .length
                .unwrap_or(length + 3 * usize::from(frame.version_3_length));
            bytes.resize(start + length, 0);
            indexed_header(&mut bytes, *b"259", 71);
        }
        if let Some(role) = self.group_role {
            indexed_header(&mut bytes, *b"260", 50);
            bytes.extend_from_slice(&[0; 10]);
            bytes.extend_from_slice(&1_u32.to_le_bytes());
            push_marked_reference(&mut bytes, 60);
            bytes.extend_from_slice(&[0; 2]);
            bytes.extend_from_slice(&0_u32.to_le_bytes());
            bytes.extend_from_slice(&role.to_le_bytes());
            bytes.extend_from_slice(&[0; 10]);
            bytes.extend_from_slice(&1_u32.to_le_bytes());
            bytes.extend_from_slice(&0_f64.to_le_bytes());
            bytes.extend_from_slice(&1_u32.to_le_bytes());
            push_marked_reference(&mut bytes, 52);
            bytes.extend_from_slice(&[0, 1]);
            push_marked_reference(&mut bytes, 51);
            bytes.push(0);
            push_marked_reference(&mut bytes, 17);
            indexed_header(&mut bytes, *b"261", 50);
        }
        let timeline_at = bytes.len();
        if self.with_timeline {
            super::lp_ascii(&mut bytes, "263");
            bytes.extend_from_slice(&35_u64.to_le_bytes());
            super::lp_ascii(&mut bytes, "Timeline");
            bytes.extend_from_slice(&[0, 0]);
            super::push_reference_u64(&mut bytes, 17);
            bytes.extend_from_slice(&1_u32.to_le_bytes());
            super::push_reference_u64(&mut bytes, 17);
        }
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = crate::zip_write::file_options(zip::CompressionMethod::Stored);
        super::manifest_fixture::write_synthetic_manifests(&mut zip, options);
        zip.start_file("FusionAssetName[Active]/Design1/BulkStream.dat", options)
            .unwrap();
        zip.write_all(&bytes).unwrap();
        if self.with_metadata {
            let empty: &[u64] = &[];
            let mut types = self
                .types
                .iter()
                .enumerate()
                .map(|(index, &(guid, version))| {
                    (
                        guid,
                        "",
                        version,
                        "Fusion",
                        if self.with_timeline && index == 0 {
                            &[17][..]
                        } else {
                            empty
                        },
                    )
                })
                .collect::<Vec<_>>();
            if self.with_timeline {
                for guid in [
                    "00000000-0000-0000-0000-000000000111",
                    "00000000-0000-0000-0000-000000000112",
                    "00000000-0000-0000-0000-000000000113",
                    "00000000-0000-0000-0000-000000000114",
                ] {
                    types.push((guid, "", 0, "Fusion", empty));
                }
                types.push((
                    "2F4C1849-1A5A-4F6C-A086-8DD445CBF94B",
                    "98542EB9-A4F2-4137-A808-DBB5B3CD6159",
                    2,
                    "Fusion",
                    &[35],
                ));
            }
            zip.start_file("FusionAssetName[Active]/Design1/MetaStream.dat", options)
                .unwrap();
            let metadata = if self.with_timeline {
                super::streams_fixture::design_metastream_with_records(
                    &types,
                    &[(17, 0), (35, u64::try_from(timeline_at).unwrap())],
                )
            } else {
                super::streams_fixture::design_metastream(&types)
            };
            zip.write_all(&metadata).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }
}
