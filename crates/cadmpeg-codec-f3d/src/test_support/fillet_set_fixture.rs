// SPDX-License-Identifier: Apache-2.0
//! A generated design with one parameter-owned `Fillet` scope.

use super::streams_fixture::{
    append_companion, append_owner, design_metastream_with_records, generated_design_bulkstream,
    generated_design_types, GeneratedDesignMetastreamVariant,
};
use super::timeline_fixture::{append_timeline, TIMELINE_TYPE};
use super::zip_fixture::f3d_with_smbh_and_instance_properties_and_design_with_metastream;
use super::{indexed_header, lp_utf16, push_reference_u64};

const SCOPE: u32 = 1400;
const EDGE_ROLE: u64 = 0x0000_0008_0000_0000;
const BASE_TYPE: &str = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
/// The types of the records that the `Fillet` adds, in the order of
/// [`Kind`].
const TYPES: [&str; 5] = [
    "00000000-0000-0000-0000-000000001410",
    "00000000-0000-0000-0000-000000001500",
    "00000000-0000-0000-0000-000000001200",
    "00000000-0000-0000-0000-000000001201",
    "00000000-0000-0000-0000-000000001202",
];

#[derive(Clone, Copy)]
enum Kind {
    Set,
    Group,
    Owner,
    Parameter,
    Companion,
}

impl Kind {
    /// The place of the kind in [`TYPES`].
    fn place(self) -> usize {
        match self {
            Self::Set => 0,
            Self::Group => 1,
            Self::Owner => 2,
            Self::Parameter => 3,
            Self::Companion => 4,
        }
    }
}

/// The law of a set, with sizes in centimetres.
#[derive(Clone)]
pub(crate) enum Law {
    Radius(f64),
    Chord(f64),
    Offsets([f64; 2]),
    Variable {
        ends: [f64; 2],
        /// The position and the radius of each midpoint.
        middle: Vec<[f64; 2]>,
    },
}

#[derive(Clone)]
pub(crate) struct Set {
    pub(crate) law: Law,
    pub(crate) reversed: bool,
    pub(crate) curvature_continuity: bool,
    pub(crate) tangent_chain: bool,
    /// The value of every padding byte.
    pub(crate) padding: u8,
}

impl Set {
    pub(crate) fn new(law: Law) -> Self {
        Self {
            law,
            reversed: false,
            curvature_continuity: false,
            tangent_chain: true,
            padding: 0,
        }
    }
}

struct Stream {
    bytes: Vec<u8>,
    records: Vec<(u64, u64)>,
    first_class: usize,
    entities: [Vec<u64>; 5],
    references: Vec<u64>,
    local_ordinal: u32,
}

impl Stream {
    fn class(&self, kind: Kind) -> [u8; 3] {
        let class = self.first_class + kind.place();
        class.to_string().as_bytes().try_into().expect("class tag")
    }

    fn register(&mut self, kind: Kind, record: u32) {
        self.entities[kind.place()].push(u64::from(record));
    }

    fn append(&mut self, kind: Kind, record: u32, body: &[u8]) {
        let offset = u64::try_from(self.bytes.len()).expect("record offset");
        self.records.push((u64::from(record), offset));
        self.register(kind, record);
        let class = self.class(kind);
        indexed_header(&mut self.bytes, class, record);
        self.bytes.extend_from_slice(body);
    }

    /// An owner of the scope with its parameter and its companion.
    fn owner(&mut self, record: u32, role: &str, value: f64) {
        let (parameter, companion) = (record + 1, record + 2);
        let start = self.bytes.len();
        let class = self.class(Kind::Owner);
        append_owner(
            &mut self.bytes,
            &mut self.records,
            &class,
            [record, parameter, companion],
            SCOPE,
            self.local_ordinal,
        );
        self.local_ordinal += 1;
        self.bytes[start + 40..start + 48].copy_from_slice(&value.to_le_bytes());
        self.register(Kind::Owner, record);

        let (expression, unit) = match role {
            "TangencyWeight" | "MidParams" => (value.to_string(), None),
            _ => (format!("{} mm", value * 10.0), Some("mm")),
        };
        let name = format!("d{record}");
        let stored = crate::design::test_support::parameter_record(
            Some(record),
            &expression,
            role,
            unit,
            &name,
            value,
        );
        self.append(Kind::Parameter, parameter, &stored[11..]);

        let class = self.class(Kind::Companion);
        append_companion(
            &mut self.bytes,
            &mut self.records,
            &class,
            record,
            companion,
        );
        self.register(Kind::Companion, companion);
        self.references.push(u64::from(record));
    }

    /// The edge recipe of the first set, with a Position scope without ordered
    /// references between its records. Its closing header has no fixed record
    /// distance. The types of the two records follow the timeline type.
    fn edge_past_a_position(&mut self) {
        let edge = set_records(0)[2];
        let class = |place: usize| -> [u8; 3] {
            let class = self.first_class + TYPES.len() + 1 + place;
            class.to_string().as_bytes().try_into().expect("class tag")
        };
        let (edge_class, position_class) = (class(0), class(1));
        self.records.push((
            u64::from(edge),
            u64::try_from(self.bytes.len()).expect("edge offset"),
        ));
        indexed_header(&mut self.bytes, edge_class, edge);
        indexed_header(&mut self.bytes, edge_class, edge);
        self.records.push((
            500,
            u64::try_from(self.bytes.len()).expect("Position offset"),
        ));
        self.bytes
            .extend(super::position::without_references(position_class));
        for record in [edge + 1, edge + 2, edge + 3] {
            indexed_header(&mut self.bytes, edge_class, record);
        }
        self.bytes.extend_from_slice(&16_u32.to_le_bytes());
        self.bytes.extend_from_slice(b"edge_recipe_data");
        for value in [-1_i32, -1, 2, 0, -1, 1, -1, 7] {
            self.bytes.extend_from_slice(&value.to_le_bytes());
        }
        indexed_header(&mut self.bytes, edge_class, edge + 80);
    }

    /// The set at `ordinal`, its edge group and its owners. The set frame is
    /// the current form of `docs/formats/f3d.md` §3.1.
    fn set(&mut self, ordinal: u32, set: &Set) {
        let [set_record, group, edge] = set_records(ordinal);
        self.references.extend([u64::from(group), u64::from(edge)]);
        let mut next = group + 10;
        let mut owner = |stream: &mut Self, role: &str, value: f64| {
            let record = next;
            next += 3;
            stream.owner(record, role, value);
            u64::from(record)
        };
        let (mut chord, mut radius) = (None, None);
        let mut offsets = [None, None];
        let (mut positions, mut radii) = (Vec::new(), Vec::new());
        match &set.law {
            Law::Radius(value) => radius = Some(owner(self, "Radius", *value)),
            Law::Chord(value) => chord = Some(owner(self, "ChordLen", *value)),
            Law::Offsets([one, two]) => {
                offsets = [("EdgeOffset1", one), ("EdgeOffset2", two)]
                    .map(|(role, value)| Some(owner(self, role, *value)));
            }
            Law::Variable { ends, middle } => {
                radii.push(owner(self, "StartRadius", ends[0]));
                radii.push(owner(self, "EndRadius", ends[1]));
                for [position, value] in middle {
                    positions.push(owner(self, "MidParams", *position));
                    radii.push(owner(self, "MidRadius", *value));
                }
            }
        }
        let weight = owner(self, "TangencyWeight", 1.0);

        let mut body = vec![0; 10];
        body.extend(
            [
                offsets[0].is_some(),
                chord.is_some(),
                radius.is_some(),
                set.reversed,
                set.curvature_continuity,
                set.tangent_chain,
            ]
            .map(u8::from),
        );
        body.push(0);
        nullable(&mut body, chord);
        push_reference_u64(&mut body, u64::from(group));
        body.push(0);
        nullable(&mut body, offsets[0]);
        nullable(&mut body, offsets[1]);
        body.extend_from_slice(&[0; 4]);
        run(&mut body, &positions);
        body.extend_from_slice(&[0; 4]);
        run(&mut body, &radii);
        body.extend_from_slice(&[0; 4]);
        nullable(&mut body, radius);
        body.extend_from_slice(&[set.padding; 4]);
        body.extend_from_slice(&ordinal.to_le_bytes());
        push_reference_u64(&mut body, weight);
        body.extend_from_slice(&[set.padding; 4]);
        self.append(Kind::Set, set_record, &body);

        self.append(Kind::Group, group, &edge_group(group, edge));
        indexed_header(&mut self.bytes, *b"259", group);
    }
}

/// The set, its edge group and the edge that the group names.
fn set_records(ordinal: u32) -> [u32; 3] {
    let first = 1500 + ordinal * 100;
    [1410 + ordinal, first, first + 5]
}

fn nullable(out: &mut Vec<u8>, target: Option<u64>) {
    match target {
        Some(target) => push_reference_u64(out, target),
        None => out.push(0),
    }
}

fn run(out: &mut Vec<u8>, targets: &[u64]) {
    let count = u32::try_from(targets.len()).expect("run length");
    out.extend_from_slice(&count.to_le_bytes());
    for target in targets {
        push_reference_u64(out, *target);
    }
}

/// The payload of a construction group whose one member is `edge`.
fn edge_group(group: u32, edge: u32) -> Vec<u8> {
    let mut out = vec![0; 10];
    run(&mut out, &[u64::from(edge)]);
    out.extend_from_slice(&[0; 2]);
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(&EDGE_ROLE.to_le_bytes());
    out.extend_from_slice(&[0; 10]);
    out.extend_from_slice(&1_u32.to_le_bytes());
    out.extend_from_slice(&1.0_f64.to_le_bytes());
    out.extend_from_slice(&1_u32.to_le_bytes());
    push_reference_u64(&mut out, u64::from(group + 2));
    out.extend_from_slice(&[0; 2]);
    push_reference_u64(&mut out, u64::from(group + 1));
    out.push(0);
    push_reference_u64(&mut out, u64::from(SCOPE));
    out
}

/// The `Fillet` scope whose reference table is `references`. `run_flag` is the
/// flag of its flag run whose meaning is open.
fn scope(count: u32, references: &[u64], run_flag: bool) -> Vec<u8> {
    let column = |place: usize| {
        (0..count)
            .map(|ordinal| u64::from(set_records(ordinal)[place]))
            .collect::<Vec<_>>()
    };
    let mut out = Vec::new();
    indexed_header(&mut out, *b"268", SCOPE);
    out.extend_from_slice(&[0; 10]);
    run(&mut out, &column(0));
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(&[1, 0, u8::from(run_flag)]);
    out.extend_from_slice(&[0; 9]);
    run(&mut out, &column(1));
    lp_utf16(&mut out, "00000000-0000-0000-0000-000000000000");
    out.extend_from_slice(&[0; 3]);
    run(&mut out, references);
    out.extend_from_slice(&0_u32.to_le_bytes());
    lp_utf16(&mut out, "Fillet");
    out.extend_from_slice(&1_u32.to_le_bytes());
    out.extend_from_slice(&[0; 74]);
    indexed_header(&mut out, *b"261", SCOPE);
    out
}

/// An archive whose one timeline item is a `Fillet` with `sets`.
pub(crate) fn f3d_with_fillet(smbh: &[u8], sets: &[Set]) -> Vec<u8> {
    archive(smbh, sets, true, false)
}

/// [`f3d_with_fillet`] whose flag run stores zero in the flag whose meaning is
/// open.
pub(crate) fn f3d_with_clear_run_flag(smbh: &[u8], sets: &[Set]) -> Vec<u8> {
    archive(smbh, sets, false, false)
}

/// [`f3d_with_fillet`] with the edge recipe of the first set, whose records a
/// Position scope without ordered references divides.
pub(crate) fn f3d_with_fillet_edge_past_a_position(smbh: &[u8], sets: &[Set]) -> Vec<u8> {
    archive(smbh, sets, true, true)
}

fn archive(smbh: &[u8], sets: &[Set], run_flag: bool, edge_past_a_position: bool) -> Vec<u8> {
    let (bytes, records) = generated_design_bulkstream();
    let mut types: Vec<(&str, &str, u32, &str, &[u64])> =
        generated_design_types(GeneratedDesignMetastreamVariant::BaseFeature);
    let mut stream = Stream {
        bytes,
        records,
        first_class: 256 + types.len(),
        entities: Default::default(),
        references: Vec::new(),
        local_ordinal: 0,
    };
    for (ordinal, set) in (0..).zip(sets) {
        stream.set(ordinal, set);
    }
    if edge_past_a_position {
        stream.edge_past_a_position();
    }
    let count = u32::try_from(sets.len()).expect("set count");
    let offset = u64::try_from(stream.bytes.len()).expect("scope offset");
    stream.records.push((u64::from(SCOPE), offset));
    let scope = scope(count, &stream.references, run_flag);
    stream.bytes.extend_from_slice(&scope);
    for (guid, entities) in TYPES.into_iter().zip(&stream.entities) {
        types.push((guid, BASE_TYPE, 1, "Fusion", entities));
    }
    append_timeline(
        &mut stream.bytes,
        &mut stream.records,
        types.len(),
        u64::from(SCOPE),
    );
    types.push(TIMELINE_TYPE);
    if edge_past_a_position {
        types.push((
            "00000000-0000-0000-0000-000000001505",
            BASE_TYPE,
            1,
            "Fusion",
            &[1505],
        ));
        types.push((
            crate::design::decode::scopes::position::TYPE_GUID,
            "",
            6,
            "Fusion",
            &[500],
        ));
    }
    let metastream = design_metastream_with_records(&types, &stream.records);
    f3d_with_smbh_and_instance_properties_and_design_with_metastream(
        smbh,
        &[],
        &stream.bytes,
        &metastream,
    )
}
