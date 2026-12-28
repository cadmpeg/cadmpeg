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
const SCOPE_ENTITY: u64 = 1400;
const EDGE_ROLE: u64 = 0x0000_0008_0000_0000;
const FACE_ROLE: u64 = 0x0000_0010_0000_0000;
const BASE_TYPE: &str = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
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

#[derive(Clone)]
pub(crate) enum Law {
    Radius(f64),
    Chord(f64),
    Offsets([f64; 2]),
    Variable {
        ends: [f64; 2],
        middle: Vec<[f64; 2]>,
    },
}

#[derive(Clone)]
pub(crate) struct Set {
    pub(crate) law: Law,
    pub(crate) reversed: bool,
    pub(crate) curvature_continuity: bool,
    pub(crate) tangent_chain: bool,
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

/// Constant sets of one type version in a scope with a compact flag run.
#[derive(Clone, Copy)]
struct Earlier {
    version: u32,
    corner: u8,
    paired: Option<PairedWeights>,
}

/// Two constant sets of one scope and the weights in its reference table.
#[derive(Clone, Copy)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent fixture toggles model orthogonal stream mutations"
)]
pub(crate) struct PairedWeights {
    pub(crate) layouts: [u32; 2],
    pub(crate) weights: [Option<f64>; 2],
    /// Each radius is before its weight in the reference table.
    pub(crate) is_radius_first: bool,
    /// Each set names the weight that the table pairs with the second.
    pub(crate) is_crossed: bool,
    /// The reference table lists a face group without members after each edge
    /// group.
    pub(crate) has_empty_face_groups: bool,
    /// The reference table does not list the weight of the second set.
    pub(crate) is_last_weight_unlisted: bool,
    /// The second set names a face group that the reference table lists after
    /// the first edge group, and the radius of the first set.
    pub(crate) is_radius_shared: bool,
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

    /// A constant set of version 4, 7, or 9 at `ordinal`, its edge group and its
    /// owners, in the layouts of DR-390 and `docs/formats/f3d.md` §3.1.
    fn earlier_constant(&mut self, ordinal: u32, radius: f64, version: u32) {
        let [_, group, edge] = set_records(ordinal);
        self.references.extend([u64::from(group), u64::from(edge)]);
        self.owner(group + 10, "Radius", radius);
        self.owner(group + 13, "TangencyWeight", 1.0);
        self.earlier_set(ordinal, version, [group + 10, group + 13], EDGE_ROLE);
    }

    /// The owner-local order of the weights is the reverse of the set order.
    fn paired_weights(&mut self, paired: PairedWeights) {
        let PairedWeights {
            layouts, weights, ..
        } = paired;
        let sets = [(0, 0.1), (1, 0.2)];
        for ((ordinal, _), weight) in sets.into_iter().zip(weights).rev() {
            if let Some(weight) = weight {
                self.owner(set_records(ordinal)[1] + 13, "TangencyWeight", weight);
            }
        }
        self.references.clear();
        for (((ordinal, radius), weight), layout) in sets.into_iter().zip(weights).zip(layouts) {
            let [_, group, edge] = set_records(ordinal);
            if paired.is_radius_shared && ordinal == 1 {
                let first = set_records(0)[1];
                self.earlier_set(ordinal, layout, [first + 10, first + 13], FACE_ROLE);
                continue;
            }
            self.references.extend([u64::from(group), u64::from(edge)]);
            if paired.is_radius_shared {
                let [_, face_group, face] = set_records(1);
                self.references
                    .extend([u64::from(face_group), u64::from(face)]);
            }
            if paired.has_empty_face_groups {
                let face_group = group + 50;
                self.references.push(u64::from(face_group));
                let body = operand_group(face_group, &[], FACE_ROLE);
                self.append(Kind::Group, face_group, &body);
                indexed_header(&mut self.bytes, *b"259", face_group);
            }
            let is_listed = ordinal == 0 || !paired.is_last_weight_unlisted;
            let weight = weight.filter(|_| is_listed).map(|_| u64::from(group + 13));
            if !paired.is_radius_first {
                self.references.extend(weight);
            }
            self.owner(group + 10, "Radius", radius);
            if paired.is_radius_first {
                self.references.extend(weight);
            }
            let named = if paired.is_crossed { 1 } else { ordinal };
            let named_weight = set_records(named)[1] + 13;
            self.earlier_set(ordinal, layout, [group + 10, named_weight], EDGE_ROLE);
        }
    }

    /// The constant set of `version` at `ordinal` with its radius and weight
    /// owners, and its operand group with `role`.
    fn earlier_set(&mut self, ordinal: u32, version: u32, [radius, weight]: [u32; 2], role: u64) {
        let [set_record, group, edge] = set_records(ordinal);
        let (flag, group_at, radius_at, ordinal_at, weight_at, length) = match version {
            4 => (23, 26, 57, 72, None, 80),
            7 => (23, 26, 58, 73, Some(77), 92),
            9 => (24, 27, 59, 74, Some(78), 93),
            _ => panic!("no fixture for version {version}"),
        };
        let mut body = vec![0; length - 11];
        let mut put = |at: usize, bytes: &[u8]| {
            body[at - 11..at - 11 + bytes.len()].copy_from_slice(bytes);
        };
        put(22, &[1]);
        put(flag, &[1]);
        put(ordinal_at, &ordinal.to_le_bytes());
        for (at, record) in [(group_at, group), (radius_at, radius)]
            .into_iter()
            .chain(weight_at.map(|at| (at, weight)))
        {
            let mut reference = Vec::new();
            push_reference_u64(&mut reference, u64::from(record));
            put(at, &reference);
        }
        self.append(Kind::Set, set_record, &body);
        self.append(
            Kind::Group,
            group,
            &operand_group(group, &[u64::from(edge)], role),
        );
        indexed_header(&mut self.bytes, *b"259", group);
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

        self.append(
            Kind::Group,
            group,
            &operand_group(group, &[u64::from(edge)], EDGE_ROLE),
        );
        indexed_header(&mut self.bytes, *b"259", group);
    }
}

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

fn operand_group(group: u32, members: &[u64], role: u64) -> Vec<u8> {
    let mut out = vec![0; 10];
    run(&mut out, members);
    out.extend_from_slice(&[0; 2]);
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(&role.to_le_bytes());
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

fn scope(count: u32, references: &[u64], class: [u8; 3], flag_run: &[u8]) -> Vec<u8> {
    let column = |place: usize| {
        (0..count)
            .map(|ordinal| u64::from(set_records(ordinal)[place]))
            .collect::<Vec<_>>()
    };
    let mut out = Vec::new();
    indexed_header(&mut out, class, SCOPE);
    out.extend_from_slice(&[0; 10]);
    run(&mut out, &column(0));
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(flag_run);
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

pub(crate) fn f3d_with_fillet(smbh: &[u8], sets: &[Set]) -> Vec<u8> {
    archive(smbh, sets, true, false, None)
}

pub(crate) fn f3d_with_clear_run_flag(smbh: &[u8], sets: &[Set]) -> Vec<u8> {
    archive(smbh, sets, false, false, None)
}

pub(crate) fn f3d_with_fillet_edge_past_a_position(smbh: &[u8], sets: &[Set]) -> Vec<u8> {
    archive(smbh, sets, true, true, None)
}

/// One constant set of `version` under the compact flag run `corner 01`.
pub(crate) fn f3d_with_earlier_fillet(smbh: &[u8], version: u32, corner: u8) -> Vec<u8> {
    let sets = [Set::new(Law::Radius(0.1))];
    let earlier = Earlier {
        version,
        corner,
        paired: None,
    };
    archive(smbh, &sets, true, false, Some(earlier))
}

/// Two sets of type version 4 in the given layouts, each weight paired with its
/// set by the reference table alone.
pub(crate) fn f3d_with_paired_fillet_weights(smbh: &[u8], paired: PairedWeights) -> Vec<u8> {
    let sets = [0.1, 0.2].map(|radius| Set::new(Law::Radius(radius)));
    let earlier = Earlier {
        version: 4,
        corner: 1,
        paired: Some(paired),
    };
    archive(smbh, &sets, true, false, Some(earlier))
}

fn archive(
    smbh: &[u8],
    sets: &[Set],
    run_flag: bool,
    edge_past_a_position: bool,
    earlier: Option<Earlier>,
) -> Vec<u8> {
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
    let paired = earlier.and_then(|earlier| earlier.paired);
    if let Some(paired) = paired {
        stream.paired_weights(paired);
    }
    let unpaired = if paired.is_some() { &[] } else { sets };
    for (ordinal, set) in (0..).zip(unpaired) {
        match (earlier, &set.law) {
            (Some(earlier), Law::Radius(radius)) => {
                stream.earlier_constant(ordinal, *radius, earlier.version);
            }
            _ => stream.set(ordinal, set),
        }
    }
    if edge_past_a_position {
        stream.edge_past_a_position();
    }
    let count = u32::try_from(sets.len()).expect("set count");
    let offset = u64::try_from(stream.bytes.len()).expect("scope offset");
    stream.records.push((u64::from(SCOPE), offset));
    let compact_run;
    let current_run = [1, 0, u8::from(run_flag)];
    let flag_run: &[u8] = match earlier {
        Some(earlier) => {
            compact_run = [earlier.corner, 1];
            &compact_run
        }
        None => &current_run,
    };
    let scope = scope(count, &stream.references, *b"268", flag_run);
    stream.bytes.extend_from_slice(&scope);
    for (place, (guid, entities)) in TYPES.into_iter().zip(&stream.entities).enumerate() {
        let (guid, version) = if place == Kind::Set.place() {
            let version = earlier.map_or(10, |earlier| earlier.version);
            ("4A557CE2-375C-4F69-AA76-2403109F1493", version)
        } else {
            (guid, 1)
        };
        types.push((guid, BASE_TYPE, version, "Fusion", entities));
    }
    append_timeline(
        &mut stream.bytes,
        &mut stream.records,
        types.len(),
        u64::from(SCOPE),
    );
    types.push(TIMELINE_TYPE);
    let row = types
        .iter_mut()
        .find(|(.., entities)| *entities == [SCOPE_ENTITY])
        .expect("the type row of the scope");
    *row = (
        "A07D5F17-68CB-464D-9935-BF68E98A865F",
        BASE_TYPE,
        if earlier.is_some() { 2 } else { 3 },
        "Fusion",
        &[SCOPE_ENTITY],
    );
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
