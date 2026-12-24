// SPDX-License-Identifier: Apache-2.0

use super::{decode, RIB_TYPE_GUID, WEB_TYPE_GUID};
use crate::records::feature::rib::{DesignRibCurve, DesignRibOperation};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::{Located, ReferenceRun};

const SCOPE: u32 = 369;
const NULL_LINK: &str = "00000000-0000-0000-0000-000000000000";

#[derive(Clone)]
struct Prefix {
    property_block: bool,
    extended: Option<u8>,
    curves: Vec<(u64, u8)>,
    groups: Vec<u32>,
    controls: [u8; 5],
    depth: Option<u32>,
    owners: [u32; 3],
    extent: u32,
    body: u32,
    link: &'static str,
}

impl Prefix {
    fn rib() -> Self {
        Self {
            property_block: true,
            extended: None,
            curves: vec![(349, 1)],
            groups: vec![370],
            controls: [0, 0, 0, 1, 0],
            depth: None,
            owners: [388, 391, 385],
            extent: 0,
            body: 377,
            link: NULL_LINK,
        }
    }

    fn web() -> Self {
        Self {
            extended: Some(1),
            groups: vec![570, 577],
            owners: [595, 598, 592],
            body: 584,
            ..Self::rib()
        }
    }

    fn bytes(&self) -> Vec<u8> {
        let mut bytes = vec![0_u8; 20];
        if self.property_block {
            bytes.push(1);
            bytes.extend(0_u32.to_le_bytes());
        } else {
            bytes.push(0);
        }
        bytes.extend(self.extended);
        bytes.extend(u32::try_from(self.curves.len()).unwrap().to_le_bytes());
        for (curve, flag) in &self.curves {
            bytes.extend(curve.to_le_bytes());
            bytes.push(*flag);
        }
        bytes.extend(u32::try_from(self.groups.len()).unwrap().to_le_bytes());
        for group in &self.groups {
            marked(&mut bytes, *group);
        }
        bytes.extend(self.controls);
        match self.depth {
            Some(depth) => marked(&mut bytes, depth),
            None => bytes.push(0),
        }
        for owner in self.owners {
            marked(&mut bytes, owner);
        }
        bytes.extend(self.extent.to_le_bytes());
        bytes.extend(1_u32.to_le_bytes());
        marked(&mut bytes, self.body);
        bytes.extend(36_u32.to_le_bytes());
        for unit in self.link.encode_utf16() {
            bytes.extend(unit.to_le_bytes());
        }
        bytes.extend([0; 3]);
        bytes
    }

    fn table(&self) -> Vec<u32> {
        let mut table = self.groups.clone();
        table.push(self.body);
        table.extend(self.depth);
        table.extend(self.owners);
        table
    }
}

fn marked(bytes: &mut Vec<u8>, record: u32) {
    bytes.push(1);
    bytes.extend(record.to_le_bytes());
    bytes.extend([0; 6]);
}

fn decoded(
    kind: DesignFeatureKind,
    prefix: &Prefix,
    table: Vec<u32>,
    version: u32,
) -> Option<DesignRibOperation> {
    decoded_bytes(kind, &prefix.bytes(), table, version)
}

fn decoded_bytes(
    kind: DesignFeatureKind,
    bytes: &[u8],
    table: Vec<u32>,
    version: u32,
) -> Option<DesignRibOperation> {
    let end = u64::try_from(bytes.len()).unwrap();
    let guid = match kind {
        DesignFeatureKind::Web => WEB_TYPE_GUID,
        _ => RIB_TYPE_GUID,
    };
    let mut scope = DesignParameterScope::empty(
        &format!("f3d:test:design-parameter-scope#{SCOPE}"),
        kind,
        SCOPE,
    );
    scope
        .try_edit(|draft| {
            draft.byte_offset = 0;
            draft.reference_count_offset = end;
            let first = end + 5;
            let table_end = first + 11 * u64::try_from(table.len()).unwrap() + 7;
            draft.reference_members = ReferenceRun::located(
                (first..)
                    .step_by(11)
                    .zip(table)
                    .map(|(offset, value)| Located { value, offset })
                    .collect(),
            );
            draft.kind_offset = table_end;
            draft.feature_ordinal_offset = end + 300;
            draft.frame_length = end + 400;
            draft.paired_byte_offset = end + 400;
        })
        .unwrap();
    let types =
        crate::design::decode::meta::StreamTypes::from_iter([(u64::from(SCOPE), (guid, version))]);
    decode(bytes, &scope, &types)
}

fn rib(prefix: &Prefix) -> Option<DesignRibOperation> {
    decoded(DesignFeatureKind::Rib, prefix, prefix.table(), 5)
}

#[test]
fn a_rib_to_the_next_material_reads_its_controls_and_owners() {
    let rib = rib(&Prefix::rib()).unwrap();
    assert_eq!(
        rib.curves,
        [DesignRibCurve {
            curve: Located {
                value: 349,
                offset: 29
            },
            flag: Located {
                value: true,
                offset: 37
            },
        }]
    );
    assert_eq!(
        rib.profile_groups,
        [Located {
            value: 370,
            offset: 43
        }]
    );
    assert_eq!(
        rib.flipped,
        Located {
            value: false,
            offset: 54
        }
    );
    assert_eq!(
        rib.symmetric,
        Located {
            value: true,
            offset: 56
        }
    );
    assert_eq!(rib.extended, None);
    assert_eq!(rib.depth_owner, None);
    assert_eq!(
        rib.draft_owner,
        Located {
            value: 388,
            offset: 60
        }
    );
    assert_eq!(
        rib.fillet_owner,
        Located {
            value: 391,
            offset: 71
        }
    );
    assert_eq!(
        rib.thickness_owner,
        Located {
            value: 385,
            offset: 82
        }
    );
    assert_eq!(
        rib.body_group,
        Located {
            value: 377,
            offset: 101
        }
    );
}

#[test]
fn a_rib_by_a_depth_reads_its_depth_owner_and_flip() {
    let prefix = Prefix {
        controls: [0, 1, 0, 1, 0],
        depth: Some(545),
        owners: [548, 551, 542],
        extent: 1,
        ..Prefix::rib()
    };
    let rib = rib(&prefix).unwrap();
    assert_eq!(
        rib.flipped,
        Located {
            value: true,
            offset: 54
        }
    );
    assert_eq!(
        rib.depth_owner,
        Some(Located {
            value: 545,
            offset: 59
        })
    );
    assert_eq!(rib.draft_owner.value, 548);
    assert_eq!(rib.thickness_owner.value, 542);
    assert_eq!(rib.body_group.offset, 111);
}

#[test]
fn a_web_reads_its_extend_byte_and_one_group_per_chain() {
    let prefix = Prefix::web();
    let web = decoded(DesignFeatureKind::Web, &prefix, prefix.table(), 2).unwrap();
    assert_eq!(
        web.extended,
        Some(Located {
            value: true,
            offset: 25
        })
    );
    assert_eq!(web.curves[0].curve.offset, 30);
    assert_eq!(
        web.profile_groups,
        [
            Located {
                value: 570,
                offset: 44
            },
            Located {
                value: 577,
                offset: 55
            }
        ]
    );
    assert_eq!(
        web.symmetric,
        Located {
            value: true,
            offset: 68
        }
    );
    assert_eq!(
        web.thickness_owner,
        Located {
            value: 592,
            offset: 94
        }
    );
    assert_eq!(
        web.body_group,
        Located {
            value: 584,
            offset: 113
        }
    );
    let prefix = Prefix {
        extended: Some(0),
        ..Prefix::web()
    };
    let web = decoded(DesignFeatureKind::Web, &prefix, prefix.table(), 2).unwrap();
    assert_eq!(
        web.extended,
        Some(Located {
            value: false,
            offset: 25
        })
    );
}

#[test]
fn a_prefix_outside_the_layout_is_refused() {
    let refused = [
        Prefix {
            controls: [2, 0, 0, 1, 0],
            ..Prefix::rib()
        },
        Prefix {
            controls: [0, 0, 2, 1, 0],
            ..Prefix::rib()
        },
        Prefix {
            controls: [0, 0, 0, 1, 2],
            ..Prefix::rib()
        },
        Prefix {
            curves: Vec::new(),
            ..Prefix::rib()
        },
        Prefix {
            curves: vec![(349, 2)],
            ..Prefix::rib()
        },
        Prefix {
            controls: [0, 2, 0, 1, 0],
            ..Prefix::rib()
        },
        Prefix {
            controls: [0, 0, 0, 2, 0],
            ..Prefix::rib()
        },
        Prefix {
            extent: 1,
            ..Prefix::rib()
        },
        Prefix {
            depth: Some(545),
            ..Prefix::rib()
        },
        Prefix {
            groups: Vec::new(),
            ..Prefix::rib()
        },
        Prefix {
            link: "4f1e0c2a-0000-0000-0000-000000000000",
            ..Prefix::rib()
        },
    ];
    for prefix in &refused {
        assert_eq!(
            rib(prefix),
            None,
            "controls {:?} extent {}",
            prefix.controls,
            prefix.extent
        );
    }
    let prefix = Prefix {
        extended: Some(2),
        ..Prefix::web()
    };
    assert_eq!(
        decoded(DesignFeatureKind::Web, &prefix, prefix.table(), 2),
        None
    );
}

#[test]
fn a_prefix_needs_its_type_version_and_its_references_in_the_table() {
    let prefix = Prefix::rib();
    assert_eq!(
        decoded(DesignFeatureKind::Rib, &prefix, prefix.table(), 4),
        None
    );
    let web = Prefix::web();
    assert_eq!(decoded(DesignFeatureKind::Web, &web, web.table(), 5), None);
    assert_eq!(
        decoded(DesignFeatureKind::Web, &prefix, prefix.table(), 2),
        None
    );
    let mut table = prefix.table();
    table.retain(|record| *record != 391);
    assert_eq!(decoded(DesignFeatureKind::Rib, &prefix, table, 5), None);
}

#[test]
fn every_fixed_head_and_tail_byte_is_checked() {
    let prefix = Prefix::rib();
    let bytes = prefix.bytes();
    let tail = 92;
    for at in [11, 19, 20, 21, 25, 37, tail + 4, tail + 95, tail + 97] {
        let mut changed = bytes.clone();
        changed[at] ^= 0x02;
        assert_eq!(
            decoded_bytes(DesignFeatureKind::Rib, &changed, prefix.table(), 5),
            None,
            "byte {at}"
        );
    }
    let mut longer = bytes;
    longer.push(0);
    assert_eq!(
        decoded_bytes(DesignFeatureKind::Rib, &longer, prefix.table(), 5),
        None
    );

    let web = Prefix::web();
    let bytes = web.bytes();
    for at in [26, 38] {
        let mut changed = bytes.clone();
        changed[at] ^= 0x02;
        assert_eq!(
            decoded_bytes(DesignFeatureKind::Web, &changed, web.table(), 2),
            None,
            "byte {at}"
        );
    }
}

/// The stored values of `operation`, without their offsets.
fn values(operation: &DesignRibOperation) -> String {
    let json = cadmpeg_core::serde_erase::json::to_value(operation).unwrap();
    let mut out = Vec::new();
    collect_values(&json, &mut out);
    out.join(",")
}

fn collect_values(json: &serde_json::Value, out: &mut Vec<String>) {
    match json {
        serde_json::Value::Object(map) => {
            for (key, value) in map {
                if key != "offset" {
                    out.push(key.clone());
                    collect_values(value, out);
                }
            }
        }
        serde_json::Value::Array(items) => items.iter().for_each(|item| collect_values(item, out)),
        other => out.push(other.to_string()),
    }
}

#[test]
fn both_head_forms_read_the_same_controls_and_owners() {
    for (kind, block, version) in [
        (DesignFeatureKind::Rib, Prefix::rib(), 5),
        (DesignFeatureKind::Web, Prefix::web(), 2),
    ] {
        let no_block = Prefix {
            property_block: false,
            ..block.clone()
        };
        let with_block =
            decoded(kind.clone(), &block, block.table(), version).expect("the block form");
        let without_block = decoded(kind.clone(), &no_block, no_block.table(), version)
            .expect("the form without a block");
        assert_eq!(values(&with_block), values(&without_block), "{kind:?}");
        assert_eq!(
            with_block.curves[0].curve.offset,
            without_block.curves[0].curve.offset + 4,
            "{kind:?}"
        );
    }
}

#[test]
fn a_presence_byte_other_than_zero_or_one_or_a_nonempty_block_is_refused() {
    for (kind, prefix, version) in [
        (DesignFeatureKind::Rib, Prefix::rib(), 5),
        (DesignFeatureKind::Web, Prefix::web(), 2),
    ] {
        let bytes = prefix.bytes();
        for presence in [2, 0xff] {
            let mut changed = bytes.clone();
            changed[20] = presence;
            assert_eq!(
                decoded_bytes(kind.clone(), &changed, prefix.table(), version),
                None,
                "{kind:?} presence {presence}"
            );
        }
        let mut counted = bytes;
        counted[21] = 1;
        assert_eq!(
            decoded_bytes(kind.clone(), &counted, prefix.table(), version),
            None,
            "{kind:?} property count 1"
        );
    }
}

#[test]
fn the_presence_byte_of_the_other_form_is_refused() {
    for (kind, prefix, version) in [
        (DesignFeatureKind::Rib, Prefix::rib(), 5),
        (DesignFeatureKind::Web, Prefix::web(), 2),
    ] {
        let mut block = prefix.bytes();
        block[20] = 0;
        assert_eq!(
            decoded_bytes(kind.clone(), &block, prefix.table(), version),
            None,
            "{kind:?} block form with presence 0"
        );
        let no_block_prefix = Prefix {
            property_block: false,
            ..prefix
        };
        let mut no_block = no_block_prefix.bytes();
        no_block[20] = 1;
        assert_eq!(
            decoded_bytes(kind.clone(), &no_block, no_block_prefix.table(), version),
            None,
            "{kind:?} form without a block with presence 1"
        );
    }
}

#[test]
fn every_fixed_head_byte_of_the_form_without_a_block_is_checked() {
    for (kind, prefix, version, fixed) in [
        (
            DesignFeatureKind::Rib,
            Prefix {
                property_block: false,
                ..Prefix::rib()
            },
            5,
            [11, 19, 21, 22, 23, 24, 33],
        ),
        (
            DesignFeatureKind::Web,
            Prefix {
                property_block: false,
                ..Prefix::web()
            },
            2,
            [11, 19, 22, 23, 24, 25, 34],
        ),
    ] {
        let bytes = prefix.bytes();
        assert!(decoded_bytes(kind.clone(), &bytes, prefix.table(), version).is_some());
        for at in fixed {
            let mut changed = bytes.clone();
            changed[at] ^= 0x02;
            assert_eq!(
                decoded_bytes(kind.clone(), &changed, prefix.table(), version),
                None,
                "{kind:?} byte {at}"
            );
        }
    }
}

#[test]
fn a_wall_reads_every_curve_entry() {
    let one = Prefix::rib();
    let prefix = Prefix {
        curves: vec![(360, 1), (366, 0), (349, 1)],
        ..Prefix::rib()
    };
    let (one, rib) = (rib(&one).unwrap(), rib(&prefix).unwrap());
    let entries = rib
        .curves
        .iter()
        .map(|entry| (entry.curve.value, entry.curve.offset, entry.flag.value))
        .collect::<Vec<_>>();
    assert_eq!(
        entries,
        [(360, 29, true), (366, 38, false), (349, 47, true)]
    );
    assert_eq!(rib.profile_groups[0].value, one.profile_groups[0].value);
    assert_eq!(rib.thickness_owner.value, one.thickness_owner.value);
    assert_eq!(rib.body_group.offset, one.body_group.offset + 18);
}

#[test]
fn a_curve_count_past_the_scope_is_refused() {
    let prefix = Prefix::rib();
    let mut bytes = prefix.bytes();
    bytes[25..29].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(
        decoded_bytes(DesignFeatureKind::Rib, &bytes, prefix.table(), 5),
        None
    );
}

#[test]
fn the_wall_control_bytes_without_an_established_effect_are_kept() {
    for (at, controls) in [[1, 0, 0, 1, 0], [0, 0, 1, 1, 0], [0, 0, 0, 1, 1]]
        .into_iter()
        .enumerate()
    {
        let rib = rib(&Prefix {
            controls,
            ..Prefix::rib()
        })
        .unwrap();
        for (index, control) in rib.wall_controls.iter().enumerate() {
            assert_eq!(control.value, index == at);
            assert_eq!(control.offset, 53 + 2 * u64::try_from(index).unwrap());
        }
        assert!(!rib.flipped.value);
        assert!(rib.symmetric.value);
    }
}
