// SPDX-License-Identifier: Apache-2.0
//! Synthetic PSM predecessor chains in exact-length compound streams.

const FREE: u32 = u32::MAX;
const END: u32 = 0xffff_fffe;
const SECTOR: usize = 512;

fn word(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn half(bytes: &mut [u8], at: usize, value: u16) {
    bytes[at..at + 2].copy_from_slice(&value.to_le_bytes());
}

fn section(count: u16) -> Vec<u8> {
    let mut bytes = vec![0; 20];
    bytes[..4].copy_from_slice(b"ePyT");
    half(&mut bytes, 10, count);
    half(&mut bytes, 14, count);
    bytes
}

fn streams(previous: [u32; 2], reverse: bool) -> Vec<(&'static str, Vec<u8>)> {
    let mut cluster = 0x6c90_f544_u32.to_le_bytes().to_vec();
    cluster.extend(2_u32.to_le_bytes());
    let mut map = b"sseg".to_vec();
    map.extend([2_u16, 0, 3, 0].into_iter().flat_map(u16::to_le_bytes));
    let mut objects = Vec::new();
    for ((id, name), previous) in [(1_u32, "JMProtrusionFunction"), (2, "JMCutoutFunction")]
        .into_iter()
        .zip(previous)
    {
        let mut bytes = vec![0; 132];
        half(&mut bytes, 0, 0x5151);
        word(&mut bytes, 4, id);
        bytes.extend(6_u32.to_le_bytes());
        bytes.extend([0xee; 6]);
        bytes.extend(u32::try_from(name.len() + 1).unwrap().to_le_bytes());
        bytes.extend(name.as_bytes());
        bytes.push(0);
        let end = bytes.len();
        bytes.resize(end + 44, 0);
        word(&mut bytes, end + 40, previous);
        objects.push((id, bytes));
    }
    if reverse {
        objects.reverse();
    }
    for (id, bytes) in objects {
        map.extend(16_u16.to_le_bytes());
        map.extend(u32::try_from(cluster.len()).unwrap().to_le_bytes());
        map.extend(id.to_le_bytes());
        map.extend([0; 8]);
        cluster.extend(bytes);
    }
    let mut types = section(1);
    types.extend([0xa5; 16]);
    types.extend(0_u32.to_le_bytes());
    types.extend(1_u16.to_le_bytes());
    types.extend(u16::MAX.to_le_bytes());
    types.extend(7_u32.to_le_bytes());
    types.extend(11_u16.to_le_bytes());
    types.extend(b"PartObject\0");
    types.extend(2_u16.to_le_bytes());
    types.extend(b"x\0");
    types.extend(section(0));
    vec![
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMtypetable", types),
    ]
}

fn compound(streams: Vec<(&str, Vec<u8>)>) -> Vec<u8> {
    let mut entries = vec![
        ("Root Entry", None, 0),
        ("PSMroots", Some(Vec::new()), 0),
        ("JSitesList", Some(Vec::new()), 0),
        ("PSMspacemap", None, 0),
    ];
    for (path, bytes) in streams {
        let (name, parent) = path
            .split_once('/')
            .map_or((path, 0), |(_, name)| (name, 3));
        entries.push((name, Some(bytes), parent));
    }
    let dirs = entries.len().div_ceil(4);
    let mut mini = Vec::new();
    let mut mini_fat = vec![FREE; 128];
    let mut starts = vec![END; entries.len()];
    for (index, (_, data, _)) in entries.iter().enumerate() {
        let Some(data) = data.as_ref().filter(|data| !data.is_empty()) else {
            continue;
        };
        let first = mini.len() / 64;
        let count = data.len().div_ceil(64);
        starts[index] = u32::try_from(first).unwrap();
        mini.extend(data);
        mini.resize((first + count) * 64, 0);
        for i in first..first + count {
            mini_fat[i] = if i + 1 == first + count {
                END
            } else {
                u32::try_from(i + 1).unwrap()
            };
        }
    }
    let mini_sectors = mini.len().div_ceil(SECTOR);
    let fat_at = dirs + 1 + mini_sectors;
    let mut file = [0_u8; SECTOR].to_vec();
    file.resize((fat_at + 2) * SECTOR, 0);
    file[..8].copy_from_slice(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]);
    for (at, value) in [(24, 0x3e), (26, 3), (28, 0xfffe), (30, 9), (32, 6)] {
        half(&mut file, at, value);
    }
    for (at, value) in [
        (44, 1),
        (48, 0),
        (56, 4096),
        (60, u32::try_from(dirs).unwrap()),
        (64, 1),
        (68, END),
    ] {
        word(&mut file, at, value);
    }
    for i in 0..109 {
        word(
            &mut file,
            76 + 4 * i,
            if i == 0 {
                u32::try_from(fat_at).unwrap()
            } else {
                FREE
            },
        );
    }
    for (index, (name, data, _)) in entries.iter().enumerate() {
        let at = SECTOR + 128 * index;
        for (i, unit) in name.encode_utf16().enumerate() {
            half(&mut file, at + 2 * i, unit);
        }
        half(
            &mut file,
            at + 64,
            u16::try_from((name.len() + 1) * 2).unwrap(),
        );
        file[at + 66] = if index == 0 {
            5
        } else if data.is_some() {
            2
        } else {
            1
        };
        file[at + 67] = 1;
        word(&mut file, at + 68, FREE);
        word(&mut file, at + 72, FREE);
        word(&mut file, at + 76, FREE);
        let mut children: Vec<usize> = (1..entries.len())
            .filter(|&i| entries[i].2 == index)
            .collect();
        children.sort_by_key(|&i| (entries[i].0.len(), entries[i].0.to_uppercase()));
        if let Some(&child) = children.first() {
            word(&mut file, at + 76, u32::try_from(child).unwrap());
        }
        word(
            &mut file,
            at + 116,
            if index == 0 {
                u32::try_from(dirs + 1).unwrap()
            } else {
                starts[index]
            },
        );
        let len = if index == 0 {
            mini.len()
        } else {
            data.as_ref().map_or(0, Vec::len)
        };
        file[at + 120..at + 128].copy_from_slice(&u64::try_from(len).unwrap().to_le_bytes());
    }
    for index in 0..entries.len() {
        let mut children: Vec<usize> = (1..entries.len())
            .filter(|&i| entries[i].2 == index)
            .collect();
        children.sort_by_key(|&i| (entries[i].0.len(), entries[i].0.to_uppercase()));
        for pair in children.windows(2) {
            word(
                &mut file,
                SECTOR + pair[0] * 128 + 72,
                u32::try_from(pair[1]).unwrap(),
            );
        }
    }
    file[SECTOR + 80..SECTOR + 96].copy_from_slice(&[
        0x80, 0x2e, 0xc5, 0x23, 0x98, 0x46, 0xce, 0x11, 0xb3, 7, 8, 0, 0x36, 0x3a, 0x1e, 2,
    ]);
    for (i, value) in mini_fat.into_iter().enumerate() {
        word(&mut file, (dirs + 1) * SECTOR + i * 4, value);
    }
    let mini_at = (dirs + 2) * SECTOR;
    file[mini_at..mini_at + mini.len()].copy_from_slice(&mini);
    let fat = (fat_at + 1) * SECTOR;
    file[fat..].fill(0xff);
    for i in 0..dirs {
        word(
            &mut file,
            fat + 4 * i,
            if i + 1 == dirs {
                END
            } else {
                u32::try_from(i + 1).unwrap()
            },
        );
    }
    word(&mut file, fat + 4 * dirs, END);
    for i in dirs + 1..fat_at {
        word(
            &mut file,
            fat + 4 * i,
            if i + 1 == fat_at {
                END
            } else {
                u32::try_from(i + 1).unwrap()
            },
        );
    }
    word(&mut file, fat + 4 * fat_at, 0xffff_fffd);
    file
}

pub(crate) fn documents() -> Vec<(&'static str, Vec<u8>)> {
    [
        ("predecessor-chain", [0, 1], false),
        ("reverse-objects", [0, 1], true),
        ("self-reference", [1, 1], false),
        ("parent-cycle", [2, 1], false),
    ]
    .into_iter()
    .map(|(name, previous, reverse)| (name, compound(streams(previous, reverse))))
    .collect()
}
