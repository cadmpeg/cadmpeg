// SPDX-License-Identifier: Apache-2.0
//! Complete synthetic Pipe streams shared by source, native, and projection tests.

use super::{indexed_header, lp_utf16, push_marked_reference};
use crate::design::decode::meta;
use crate::native::F3dNative;
use crate::test_support::zip_fixture::manifest_archive;
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;

pub(crate) const BULK: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";
const META: &str = "FusionAssetName[Active]/Design1/MetaStream.dat";
const OTHER_META: &str = "FusionAssetName[Active]/Design2/MetaStream.dat";

/// Offset of the paired header in the Hole point-data frame.
const HOLE_POINT_DATA_PAIRED: usize = 197;

const POINT_DATA_FRAME: [&str; 13] = [
    "0300000032393963010000000000000000000000000000000000000000000000",
    "000000000000000000000000000000000040000000000000f83f000000000000",
    "00400a000000000000000000f0bf000000000000f0bf000000000000f0bf0100",
    "0000015f01000000000000000000000100000001820100000000000000000000",
    "0000040000000000000000000000000004010000601b5d4a0279fb3e04010000",
    "0165010000000000000000010000016401000000000000000000015701000000",
    "000000000003000000323538630100000000000000000000011b000000000000",
    "0000000300000032393164010000000000000000000000000000000001010100",
    "0000015f010000000000000000f48c2a91286006000163010000000000000000",
    "108d2a9128600600000000000000000003000000333938650100000000000000",
    "0000000001000000000000000000000000030000003330376601000000000000",
    "0000000000010000000001670100000000000000000003000000333937670100",
    "00000000000000000000001a010000000000007600000000000000",
];

/// A Hole point-data record (class tag 299) with its point and direction
/// lanes, its paired header, and the records that follow it, as a version-3
/// point-data record stores them, under record index `index`.
pub(crate) fn hole_point_data_frame(index: u32) -> Vec<u8> {
    let hex = POINT_DATA_FRAME.concat();
    let mut frame = (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
        .collect::<Vec<_>>();
    for at in [7, HOLE_POINT_DATA_PAIRED + 7] {
        frame[at..at + 4].copy_from_slice(&index.to_le_bytes());
    }
    frame
}

/// Where the type row of the appended Hole point-data record sits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PointDataRow {
    /// In the type table of the scope's own Design stream.
    InStream,
    /// In no type table.
    Absent,
    /// In the type table of another Design stream.
    OtherStream,
}

/// The spelling of every reference of the stream.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum References {
    /// Eleven bytes, without a type GUID.
    #[default]
    Plain,
    /// 51 bytes, with the type GUID of the target.
    Typed,
}

impl References {
    fn push(self, bytes: &mut Vec<u8>, target: u32) {
        use crate::records::feature::path_features::pipe;
        const PARAMETER: &str = "7A6A3D31-BE74-4E19-9115-20642944C2E4";
        const PRESENTATION: &str = "6CCF41D5-40BE-48ED-A834-18F3EAED6C57";
        let guid = match target {
            10 => pipe::PIPE_GUID,
            100 | 103 | 106 | 109 => pipe::SCALAR_GUID,
            101 | 104 | 107 | 110 => PARAMETER,
            200 => pipe::SETTINGS_GUID,
            300 | 310 => pipe::GROUP_GUID,
            400 => pipe::BODY_GUID,
            410 => pipe::PERSISTENT_GUID,
            _ => PRESENTATION,
        };
        match self {
            Self::Plain => push_marked_reference(bytes, target),
            Self::Typed => super::typed_local_reference(bytes, u64::from(target), guid),
        }
    }

    /// The scope tail after the kind, up to the paired header.
    fn push_tail(self, bytes: &mut Vec<u8>) {
        let tail = bytes.len();
        match self {
            Self::Plain => {
                bytes.resize(tail + 72, 0);
                bytes[tail..tail + 4].copy_from_slice(&1_u32.to_le_bytes());
                bytes[tail + 30..tail + 34].copy_from_slice(&u32::MAX.to_le_bytes());
            }
            Self::Typed => {
                bytes.extend_from_slice(&1_u32.to_le_bytes());
                bytes.extend_from_slice(&[0; 15]);
                self.push(bytes, 13);
                bytes.extend_from_slice(&6_u32.to_le_bytes());
                bytes.extend_from_slice(&64_u32.to_le_bytes());
                bytes.extend_from_slice(&0.25_f64.to_le_bytes());
                bytes.extend_from_slice(&64_u32.to_le_bytes());
                self.push(bytes, 12);
                bytes.extend_from_slice(&[0; 2]);
                self.push(bytes, 11);
                bytes.extend_from_slice(&[0; 2]);
            }
        }
    }
}

/// Source-layout perturbations that keep the native relation intact or
/// break it on purpose.
#[derive(Clone, Default)]
pub(crate) struct Layout {
    /// Rotate the scope reference table so the scalar lanes do not lead it.
    pub(crate) shift_lanes: bool,
    /// Renumber the dynamic class tags by rotating the type table.
    pub(crate) renumber: bool,
    /// Append an indexed reference that no Pipe relation claims.
    pub(crate) extra_reference: bool,
    /// The type version of a feature timeline whose one item is the Pipe.
    pub(crate) timeline: Option<u32>,
    /// Append a reference to a Hole point-data record, index 700, with its
    /// type row where the value says.
    pub(crate) hole_point_data: Option<PointDataRow>,
    /// The spelling of the references.
    pub(crate) references: References,
}

#[derive(Clone)]
pub(crate) struct Config {
    pub(crate) legacy: bool,
    pub(crate) hollow: bool,
    pub(crate) operation: u32,
    pub(crate) body_role: u32,
    pub(crate) values: [f64; 4],
    pub(crate) raw: [u8; 2],
    pub(crate) variant: bool,
    pub(crate) group_flags: &'static [u8],
    pub(crate) point_version: Option<u32>,
    /// Section frame after the prefix: the references it names in order,
    /// the byte at frame offset 55, the path reference, and the shape.
    pub(crate) section: Option<SectionFrame>,
    pub(crate) layout: Layout,
}

#[derive(Clone)]
pub(crate) struct SectionFrame {
    pub(crate) references: [u32; 5],
    pub(crate) separator: u8,
    pub(crate) path: u32,
    pub(crate) shape: u32,
}

impl SectionFrame {
    /// A frame that names the fixture's owners, settings and path.
    pub(crate) const fn of(shape: u32) -> Self {
        Self {
            references: [103, 100, 200, 106, 109],
            separator: 0,
            path: 310,
            shape,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            legacy: false,
            hollow: false,
            operation: 4,
            body_role: 4,
            values: [1.0, 0.0, 0.6, 0.15],
            raw: [1, 1],
            variant: false,
            group_flags: &[0, 0],
            point_version: None,
            section: None,
            layout: Layout::default(),
        }
    }
}

pub(crate) struct Fixture {
    pub(crate) bulk: Vec<u8>,
    pub(crate) meta: Vec<u8>,
    pub(crate) other_meta: Option<Vec<u8>>,
    pub(crate) records: Vec<(u64, u64)>,
    pub(crate) secondary: Vec<(u64, u64)>,
    pub(crate) lane_starts: [usize; 4],
    pub(crate) table: usize,
}

fn header(bytes: &mut Vec<u8>, class: u32, id: u32) {
    indexed_header(bytes, class.to_string().as_bytes().try_into().unwrap(), id);
    bytes.extend_from_slice(&[0; 8]);
}

impl Fixture {
    pub(crate) fn new(config: Config) -> Self {
        use crate::records::feature::path_features::pipe;
        let references = config.layout.references;
        let tags = if config.layout.renumber {
            [261, 262, 263, 264, 256, 257, 258, 259, 260]
        } else {
            [256, 257, 258, 259, 260, 261, 262, 263, 264]
        };
        let mut refs = vec![100, 103, 106, 109, 200];
        let body = matches!(config.operation, 1..=3);
        let mut groups = Vec::new();
        if body {
            groups.push((300_u32, config.body_role, 400_u32));
        }
        groups.push((310, 5, 410));
        for (group, _, member) in &groups {
            refs.extend([*group, *member]);
        }
        if config.point_version.is_some() {
            refs.extend([500, 510]);
        }
        if config.layout.extra_reference {
            refs.push(10);
        }
        if config.layout.hole_point_data.is_some() {
            refs.push(700);
        }
        if config.layout.shift_lanes {
            refs.rotate_left(4);
        }
        let mut bulk = Vec::new();
        header(&mut bulk, tags[0], 10);
        bulk.extend_from_slice(&[0, u8::from(config.legacy)]);
        if config.legacy {
            bulk.extend_from_slice(&0_u32.to_le_bytes());
        }
        bulk.push(u8::from(config.hollow));
        bulk.extend_from_slice(&config.operation.to_le_bytes());
        bulk.extend_from_slice(&config.raw);
        if config.point_version.is_some() {
            references.push(&mut bulk, 500);
        }
        if let Some(frame) = &config.section {
            for id in frame.references {
                references.push(&mut bulk, id);
            }
            bulk.push(frame.separator);
            references.push(&mut bulk, frame.path);
            bulk.extend_from_slice(&frame.shape.to_le_bytes());
        }
        let table = bulk.len().max(64);
        bulk.resize(table, 0);
        bulk.extend_from_slice(&u32::try_from(refs.len()).unwrap().to_le_bytes());
        for id in &refs {
            references.push(&mut bulk, *id);
        }
        bulk.extend_from_slice(
            &match references {
                References::Plain => u32::MAX,
                References::Typed => 7,
            }
            .to_le_bytes(),
        );
        lp_utf16(&mut bulk, "Pipe");
        references.push_tail(&mut bulk);
        let mut records = vec![(10, 0)];
        let mut secondary = vec![(10, u64_from_index(bulk.len()))];
        header(&mut bulk, tags[1], 10);
        let mut lane_starts = [0; 4];
        for (ordinal, lane_start) in lane_starts.iter_mut().enumerate() {
            let id = 100 + 3 * u32::try_from(ordinal).unwrap();
            let start = bulk.len();
            *lane_start = start;
            records.push((u64::from(id), u64_from_index(start)));
            header(&mut bulk, tags[2], id);
            bulk.extend_from_slice(&[1, 1, 0, 0, 0]);
            references.push(&mut bulk, 10);
            bulk.extend_from_slice(&u32::try_from(ordinal).unwrap().to_le_bytes());
            bulk.push(0);
            bulk.extend_from_slice(&config.values[ordinal].to_le_bytes());
            references.push(&mut bulk, id + 1);
            bulk.extend_from_slice(&u32::try_from(ordinal).unwrap().to_le_bytes());
            bulk.extend_from_slice(&[0; 4]);
            references.push(&mut bulk, 10);
            if config.variant {
                bulk.extend_from_slice(&[1, 1, 0]);
            } else {
                bulk.extend_from_slice(&[0, 0]);
            }
            references.push(&mut bulk, id + 2);
            bulk.push(0);
            references.push(&mut bulk, 10);
            let plain = if config.variant { 104 } else { 103 };
            let growth = match references {
                References::Plain => 0,
                References::Typed => 5 * 40,
            };
            assert_eq!(bulk.len() - start, plain + growth);
            secondary.push((u64::from(id), u64_from_index(bulk.len())));
            header(&mut bulk, tags[1], id);
        }
        records.push((200, u64_from_index(bulk.len())));
        header(&mut bulk, tags[3], 200);
        bulk.extend_from_slice(&0_u32.to_le_bytes());
        bulk.extend_from_slice(&1.0_f64.to_le_bytes());
        secondary.push((200, u64_from_index(bulk.len())));
        header(&mut bulk, tags[1], 200);
        for (id, role, member) in &groups {
            records.push((u64::from(*id), u64_from_index(bulk.len())));
            header(&mut bulk, tags[4], *id);
            bulk.extend_from_slice(&[0, 0]);
            bulk.extend_from_slice(&1_u32.to_le_bytes());
            references.push(&mut bulk, *member);
            bulk.extend_from_slice(&[0, 0]);
            bulk.extend_from_slice(&0_u32.to_le_bytes());
            bulk.extend_from_slice(&(u64::from(*role) << 32).to_le_bytes());
            bulk.extend_from_slice(&[0; 10]);
            bulk.extend_from_slice(&1_u32.to_le_bytes());
            bulk.extend_from_slice(&0.0_f64.to_le_bytes());
            bulk.extend_from_slice(&1_u32.to_le_bytes());
            references.push(&mut bulk, id + 2);
            bulk.extend_from_slice(config.group_flags);
            references.push(&mut bulk, id + 1);
            bulk.push(0);
            references.push(&mut bulk, 10);
            secondary.push((u64::from(*id), u64_from_index(bulk.len())));
            header(&mut bulk, tags[1], *id);
            records.push((u64::from(*member), u64_from_index(bulk.len())));
            header(
                &mut bulk,
                if *role == 5 { tags[6] } else { tags[5] },
                *member,
            );
            bulk.extend_from_slice(&[0; 8]);
            secondary.push((u64::from(*member), u64_from_index(bulk.len())));
            header(&mut bulk, tags[1], *member);
        }
        if let Some(version) = config.point_version {
            records.push((500, u64_from_index(bulk.len())));
            header(&mut bulk, tags[8], 500);
            bulk.extend_from_slice(&[0, 0]);
            bulk.extend_from_slice(&0_u32.to_le_bytes());
            bulk.extend_from_slice(&[0; 16]);
            bulk.push(0);
            for coordinate in [0.25_f64, 0.5, 0.75] {
                bulk.extend_from_slice(&coordinate.to_le_bytes());
            }
            bulk.extend_from_slice(&1_u32.to_le_bytes());
            if version == 3 {
                bulk.extend_from_slice(&[0; 24]);
            }
            bulk.extend_from_slice(&1_u32.to_le_bytes());
            references.push(&mut bulk, 510);
            secondary.push((500, u64_from_index(bulk.len())));
            header(&mut bulk, tags[1], 500);
            records.push((510, u64_from_index(bulk.len())));
            header(&mut bulk, tags[7], 510);
            bulk.extend_from_slice(&[0; 8]);
            secondary.push((510, u64_from_index(bulk.len())));
            header(&mut bulk, tags[1], 510);
        }
        if config.layout.hole_point_data.is_some() {
            let start = bulk.len();
            records.push((700, u64_from_index(start)));
            bulk.extend(hole_point_data_frame(700));
            secondary.push((700, u64_from_index(start + HOLE_POINT_DATA_PAIRED)));
        }
        if config.layout.timeline.is_some() {
            records.push((600, u64_from_index(bulk.len())));
            header(&mut bulk, 265, 600);
            bulk.extend_from_slice(&[0, 0]);
            references.push(&mut bulk, 200);
            bulk.extend_from_slice(&1_u32.to_le_bytes());
            references.push(&mut bulk, 10);
        }
        let body_ids = if body { vec![400] } else { Vec::new() };
        let group_ids = groups
            .iter()
            .map(|(id, _, _)| u64::from(*id))
            .collect::<Vec<_>>();
        let mut point_ids = if config.point_version.is_some() {
            vec![500]
        } else {
            Vec::new()
        };
        if config.layout.hole_point_data == Some(PointDataRow::InStream) {
            point_ids.push(700);
        }
        let selection_ids = if config.point_version.is_some() {
            vec![510]
        } else {
            Vec::new()
        };
        let mut types = vec![
            (pipe::PIPE_GUID, pipe::PIPE_BASE, 2, "Fusion", &[10_u64][..]),
            (pipe::PIPE_BASE, "", 0, "Fusion", &[][..]),
            (
                pipe::SCALAR_GUID,
                pipe::SCALAR_BASE,
                0,
                "Fusion",
                &[100, 103, 106, 109][..],
            ),
            (
                "9414C87F-8EA3-465D-9F78-FF2FF5E9881F",
                "60F291CB-499B-4AB1-B0E5-340368671724",
                1,
                "Fusion",
                &[200][..],
            ),
            (
                pipe::GROUP_GUID,
                "F8CD0BB3-2CE6-4236-8C1B-6D0638BF215F",
                1,
                "Fusion",
                group_ids.as_slice(),
            ),
            (
                "9716F783-676D-42E0-93F9-EBF273E7C035",
                "6144EA59-3ACA-4172-9F14-A6531E94D69B",
                1,
                "Fusion",
                body_ids.as_slice(),
            ),
            (
                "5A1BF548-241F-46FD-9FB5-E4B05126EB9D",
                "6144EA59-3ACA-4172-9F14-A6531E94D69B",
                1,
                "Fusion",
                &[410][..],
            ),
            (
                "5662F619-2281-4AD9-93DC-1FCFDA1062E7",
                "6144EA59-3ACA-4172-9F14-A6531E94D69B",
                3,
                "Fusion",
                selection_ids.as_slice(),
            ),
            (
                pipe::POINT_GUID,
                pipe::GROUP_GUID,
                config.point_version.unwrap_or(2),
                "Fusion",
                point_ids.as_slice(),
            ),
        ];
        if config.layout.renumber {
            types.rotate_left(4);
        }
        if let Some(version) = config.layout.timeline {
            types.push((
                meta::FEATURE_TIMELINE_TYPE_GUID,
                meta::FEATURE_TIMELINE_BASE_TYPE_GUID,
                version,
                "Fusion",
                &[600][..],
            ));
        }
        let mut meta = super::streams_fixture::design_metastream_with_records(&types, &records);
        let at = meta.len() - 20;
        let mut secondary_bytes = Vec::new();
        secondary_bytes.extend_from_slice(&u32::try_from(secondary.len()).unwrap().to_le_bytes());
        for (id, offset) in &secondary {
            secondary_bytes.extend_from_slice(&id.to_le_bytes());
            secondary_bytes.extend_from_slice(&offset.to_le_bytes());
        }
        meta.splice(at..at + 4, secondary_bytes);
        let other_meta =
            (config.layout.hole_point_data == Some(PointDataRow::OtherStream)).then(|| {
                super::streams_fixture::design_metastream_with_records(
                    &[(pipe::POINT_GUID, pipe::GROUP_GUID, 3, "Fusion", &[700][..])],
                    &[],
                )
            });
        Self {
            bulk,
            meta,
            other_meta,
            records,
            secondary,
            lane_starts,
            table,
        }
    }

    pub(crate) fn archive(&self) -> Vec<u8> {
        let mut entries = vec![(BULK, self.bulk.as_slice()), (META, self.meta.as_slice())];
        if let Some(other_meta) = &self.other_meta {
            entries.push((OTHER_META, other_meta.as_slice()));
        }
        manifest_archive(&entries)
    }

    pub(crate) fn decode(&self, ctx: &DecodeContext<'_>) -> Result<F3dNative, CodecError> {
        self.decode_with_losses(ctx).map(|(native, _)| native)
    }

    pub(crate) fn decode_with_losses(
        &self,
        ctx: &DecodeContext<'_>,
    ) -> Result<(F3dNative, Vec<cadmpeg_ir::report::loss::LossNote>), CodecError> {
        self.with_scan(|scan| {
            let mut losses = Vec::new();
            let mut native = F3dNative {
                design_types: crate::design::decode::meta::decode_types(scan)?,
                ..Default::default()
            };
            let ids = self
                .records
                .iter()
                .map(|(id, _)| (crate::ids::native_scope(BULK), u32::try_from(*id).unwrap()))
                .collect::<Vec<_>>();
            native.design_record_headers =
                crate::design::decode::sketch::decode_related_record_headers(scan, &ids)?;
            native.design_parameter_owners =
                crate::design::decode::parameters::decode_parameter_owners(
                    scan,
                    &[],
                    &native.design_record_headers,
                )?
                .owners;
            native.design_parameter_scopes =
                crate::design::decode::scopes::parameter_scope::decode_parameter_scopes(
                    ctx,
                    scan,
                    &crate::design::decode::scopes::parameter_scope::ParameterScopeSources {
                        entities: &[],
                        types: &native.design_types,
                        parameters: &[],
                        parameter_owners: &native.design_parameter_owners,
                        component_occurrences: &[],
                        recipes: &[],
                        sheet_metal_settings: &[],
                    },
                )?
                .scopes;
            native.design_construction_operand_groups =
                crate::design::decode::operands::construction_groups::decode_construction_operand_groups(
                    scan,
                    &mut native.design_parameter_scopes,
                    &native.design_record_headers,
                    &native.design_types,
                )?;
            crate::design::decode::scopes::pipe::bind_constructions(
                scan,
                &crate::design::decode::scopes::pipe::PipeSources {
                    types: &native.design_types,
                    headers: &native.design_record_headers,
                    owners: &native.design_parameter_owners,
                    groups: &native.design_construction_operand_groups,
                },
                &mut native.design_parameter_scopes,
                &mut losses,
            )?;
            Ok((native, losses))
        })
    }

    pub(crate) fn with_scan<T>(
        &self,
        f: impl FnOnce(&crate::container::ContainerScan<'_>) -> T,
    ) -> T {
        super::zip_fixture::with_scan(&self.archive(), f)
    }
}
