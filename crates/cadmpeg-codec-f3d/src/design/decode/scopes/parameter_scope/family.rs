// SPDX-License-Identifier: Apache-2.0
//! Stable type identities of parameter-scope families.

use super::super::occurrence_transfer::{paste_prefix_table, PasteKind};
use crate::design::assembly::AS_BUILT_SCOPE_TYPE_GUID;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::records::feature::derived_base;
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use std::sync::OnceLock;

const FAMILIES: &[(&str, DesignFeatureKind)] = &[
    (
        "EC187027-FF97-48A3-8031-F923807E630B",
        DesignFeatureKind::Unfold,
    ),
    (
        "483D584F-29AA-46DA-ABA2-F139B0ED8100",
        DesignFeatureKind::Refold,
    ),
    (
        "1CF7B9E3-5DB6-4F9D-A131-6DE7535BFF52",
        DesignFeatureKind::Bend,
    ),
    (
        "ACE707B5-1490-4837-A69A-724A92CEB69F",
        DesignFeatureKind::ConvertToSheetMetal,
    ),
    (
        "DF92E94F-7F86-495F-814D-B3DD2D139C5E",
        DesignFeatureKind::Rip,
    ),
    (
        "25C0150F-1326-46F3-8F4F-BAA52D09251E",
        DesignFeatureKind::CornerClosure,
    ),
    (
        "359F7902-43B0-445C-8F4B-FED1D15B2680",
        DesignFeatureKind::Align,
    ),
    (AS_BUILT_SCOPE_TYPE_GUID, DesignFeatureKind::AsBuilt),
    (
        "8DFDD543-F823-43AA-BDAF-C638E023F0A0",
        DesignFeatureKind::Assemble,
    ),
    (
        "D7015B81-AB4D-4C89-BED7-AA4411E1964A",
        DesignFeatureKind::BaseFeature,
    ),
    (
        "99F6967E-ED35-4222-B906-5CCF0AC70B53",
        DesignFeatureKind::BaseMeshFeature,
    ),
    (
        "49004167-470D-4892-B50E-5C589B1486D2",
        DesignFeatureKind::BoundaryFill,
    ),
    (
        "F193B033-8CB7-4CC9-B18E-D1E06A07D72E",
        DesignFeatureKind::BoxPrimitive,
    ),
    (
        "11F1A5CE-2B57-4476-8480-6994621493C9",
        DesignFeatureKind::CPattern,
    ),
    (
        "0EE4A83E-464B-4235-A62F-984F15834C27",
        DesignFeatureKind::Canvas,
    ),
    (
        "F757D611-217B-4B72-9C41-B617BDCE43DA",
        DesignFeatureKind::Chamfer,
    ),
    (
        "DB2E4EDC-ADC2-4220-8A0C-011B6FE41C4F",
        DesignFeatureKind::CoilPrimitive,
    ),
    (
        "2A94257F-2020-4B19-9A68-103A2672F1B7",
        DesignFeatureKind::Combine,
    ),
    (
        "428B5C6E-8F2C-42D7-83B7-2C09BD91F83E",
        DesignFeatureKind::ComponentInsert,
    ),
    (
        "BA3059E4-4B23-4D02-9D18-E7BB95C991F3",
        DesignFeatureKind::CopyPasteBodies,
    ),
    (
        "6AA4C36C-52A2-48D2-A062-69FE123B84D1",
        DesignFeatureKind::CylinderPrimitive,
    ),
    (
        "1339A425-1AC9-4274-9311-7D61261B8B9E",
        DesignFeatureKind::Decal,
    ),
    (
        "29EF07D3-7BAF-4FA1-A28A-43A36279EA6D",
        DesignFeatureKind::DeleteFace,
    ),
    (
        "66E375EA-40F1-4115-8D83-0F23DD30593E",
        DesignFeatureKind::DerivedInstance,
    ),
    (
        "F4163A07-9E71-4C46-BD92-ACE5B5B40BED",
        DesignFeatureKind::Draft,
    ),
    (
        "C3A9ECCE-7D25-4432-A645-3A0D9687F22A",
        DesignFeatureKind::Emboss,
    ),
    (
        "DD405BC2-D673-44F0-8833-5CB2A1C186C7",
        DesignFeatureKind::Extrude,
    ),
    (
        super::super::fillet_set::SCOPE_TYPE_GUID,
        DesignFeatureKind::Fillet,
    ),
    (
        "6C90740C-229E-4EE5-8F35-A4E5AE4F7C73",
        DesignFeatureKind::Form,
    ),
    (
        "1C037A07-4A15-43F6-ABFC-BBF61B9038D4",
        DesignFeatureKind::Hole,
    ),
    (
        "02E8AA49-08B8-439C-A8C7-221BE20143D8",
        DesignFeatureKind::JointOrigin,
    ),
    (
        "4AE62DA3-1846-4C99-8B7F-41F09A397353",
        DesignFeatureKind::CoordinateSystem,
    ),
    (
        "B6678572-C095-4DD1-9348-614677DD0B4A",
        DesignFeatureKind::Loft,
    ),
    (
        "D1728651-3640-4CCF-8083-AF7703013978",
        DesignFeatureKind::Mirror,
    ),
    (
        "DDB7BC00-2E41-4BC1-8DA1-A0F104A67E71",
        DesignFeatureKind::Modify,
    ),
    (
        "64E40C8E-E564-469C-8690-5C4E77C1B02C",
        DesignFeatureKind::Move,
    ),
    (
        "74479086-4D54-4F6B-9A6A-0804C300DA08",
        DesignFeatureKind::Move,
    ),
    (
        "21B67709-045F-4903-B3FA-FD82E3DC3ADA",
        DesignFeatureKind::MoveFace,
    ),
    (
        "D087EFE5-2D28-42E6-BB45-61739E7D0204",
        DesignFeatureKind::OffsetFaces,
    ),
    (
        "B0B3D9E5-1C25-47BC-ABCD-E723F193DF1B",
        DesignFeatureKind::PathPattern,
    ),
    (
        "73615646-8752-4EE6-AD02-0B90804B7CD7",
        DesignFeatureKind::Pipe,
    ),
    (
        "AE12AD3F-BB81-4B59-9D34-A599E58E4BF6",
        DesignFeatureKind::RPattern,
    ),
    (
        "E8816367-E309-4C27-A220-7862EE1A3498",
        DesignFeatureKind::RPattern,
    ),
    (
        "4A782808-FBDD-4351-A10A-F7AE5693D330",
        DesignFeatureKind::RemoveBody,
    ),
    (
        "8BD31492-18F4-45C9-8512-D720CCFC2450",
        DesignFeatureKind::ReplaceFace,
    ),
    (
        "693D6578-4BCE-44F8-B15A-2CE5162A23EE",
        DesignFeatureKind::ReverseNormal,
    ),
    (
        "E3849A15-2FC6-42A0-AF3A-2F1D7273B406",
        DesignFeatureKind::Revolve,
    ),
    (super::super::rib::RIB_TYPE_GUID, DesignFeatureKind::Rib),
    (
        "548B7CBE-2184-4DB5-8B56-24418E5005DF",
        DesignFeatureKind::Scale,
    ),
    (
        super::super::direct_face::OWNER_SCALE_TYPE_GUID,
        DesignFeatureKind::Scale,
    ),
    (
        "E8063467-BC05-4688-8196-AECB90F0EFEE",
        DesignFeatureKind::Shell,
    ),
    (
        "8DA771B7-52ED-42FC-94E2-2353FE141373",
        DesignFeatureKind::Sketch,
    ),
    (
        "04A353F2-AA37-4163-9D4D-A07A7AA9AFA5",
        DesignFeatureKind::SpherePrimitive,
    ),
    (
        super::super::silhouette_split::TYPE_GUID,
        DesignFeatureKind::SilhouetteSplit,
    ),
    (
        cadmpeg_f3d_native::records::feature::motion_link::SCOPE_TYPE,
        DesignFeatureKind::MotionLink,
    ),
    (
        cadmpeg_f3d_native::records::feature::geometric_relationship::SCOPE_TYPE,
        DesignFeatureKind::GeometricRelationship,
    ),
    (
        "65CA3206-E33A-471E-8E40-2C72B57C6181",
        DesignFeatureKind::Split,
    ),
    (
        "7C5886AE-A774-4848-A89C-C3A578A9763A",
        DesignFeatureKind::SplitFace,
    ),
    (
        "2C122D9F-4F8A-6383-D14C-E00CE77B2226",
        DesignFeatureKind::SurfaceDeleteFace,
    ),
    (
        "8DA2F4A9-C420-419B-AD5D-9CC901DF0B78",
        DesignFeatureKind::UnStitch,
    ),
    (
        "D2BCAE08-CF42-4316-865F-8ED1DFD548E4",
        DesignFeatureKind::SurfaceExtend,
    ),
    (
        "1589BC73-D484-4A6E-8E69-2A1531E845F5",
        DesignFeatureKind::SurfaceOffset,
    ),
    (
        "BF77AE1A-E8F6-43AB-A325-A2C984AF1C6B",
        DesignFeatureKind::SurfacePatch,
    ),
    (
        "BB4EDD5D-0BE0-4E13-B667-365B7C99C972",
        DesignFeatureKind::SurfaceRuled,
    ),
    (
        "16722593-7399-4963-9EB3-656FE1949577",
        DesignFeatureKind::SurfaceStitch,
    ),
    (
        "FF1741AE-E78B-4A5F-8418-751899E12F66",
        DesignFeatureKind::SurfaceTrim,
    ),
    (
        "4082E43B-D693-40D7-B44B-26800C9148DB",
        DesignFeatureKind::SurfaceUntrim,
    ),
    (
        "FCBB1707-4450-46B3-9E65-0F61682EA8CA",
        DesignFeatureKind::Sweep,
    ),
    (
        "BCE0AD0E-377B-4A37-9F4F-112D0DAFEAA1",
        DesignFeatureKind::Thicken,
    ),
    (
        "584D9526-EF22-4F6F-9FE1-5FCF1F3CE575",
        DesignFeatureKind::Thread,
    ),
    (
        "13BE0EF0-467B-4F5A-BFFB-E0976171B678",
        DesignFeatureKind::TorusPrimitive,
    ),
    (super::super::rib::WEB_TYPE_GUID, DesignFeatureKind::Web),
    (
        "803DEC43-AEA6-42CC-B8D0-F593B5124BDD",
        DesignFeatureKind::WorkAxis,
    ),
    (
        "D869265F-F339-4751-A066-91D30F81FF08",
        DesignFeatureKind::WorkPlane,
    ),
    (
        "5F40832C-61AA-4A05-95B1-EFA0BA483138",
        DesignFeatureKind::WorkPoint,
    ),
];

pub(in crate::design::decode) const PASTE_TYPE: &str = "D57B1A22-9D5A-4D7D-A909-E08C579612CA";

pub(super) fn paste_scope_prefix(
    guid: &str,
    bytes: &[u8],
    start: usize,
) -> Option<(usize, DesignFeatureKind)> {
    if !guid.eq_ignore_ascii_case(PASTE_TYPE) {
        return None;
    }
    let copy = paste_prefix_table(PasteKind::Copy, bytes, start)
        .map(|table_at| (table_at, DesignFeatureKind::CopyPaste));
    let cut = paste_prefix_table(PasteKind::Cut, bytes, start)
        .map(|table_at| (table_at, DesignFeatureKind::native("CutPaste")));
    match (copy, cut) {
        (Some(_), Some(_)) => None,
        (Some(copy), None) => Some(copy),
        (None, Some(cut)) => Some(cut),
        (None, None) => None,
    }
}

const NATIVE_FAMILIES: &[(&str, &str)] = &[
    (super::super::position::TYPE_GUID, "Position"),
    (derived_base::TYPE_GUID, derived_base::FAMILY),
    ("6050B41C-C7D0-49DF-B5B9-DEC19A6682D2", "Mesh"),
    ("62B85DC3-27B5-47BA-9F13-B2527B72EE49", "Convert Mesh"),
    ("EE0E56E8-5894-4D65-BAF4-9DAAF811307F", "MeshCombine"),
    ("E3EB3760-4362-48D6-ABF3-698B0C12C5A9", "MeshPlaneCut"),
    ("BE693D4C-741E-4794-A93E-5BFED71E9E13", "MeshReduce"),
    ("828DDA62-2750-447D-8728-06C9B7C2B117", "MeshRemesh"),
    ("57A2E341-A23A-469D-B41D-59B57A9AD8B8", "MeshRemove"),
    ("68691143-5EE3-428E-9CD3-F728E4718559", "MeshRepair"),
    ("4AB7A6BD-C40C-4C44-B7CA-0D415B6E4412", "MeshReverseNormals"),
    ("8FFFCBD2-7102-4A62-BCA0-8229A3C3B9DB", "MeshSection"),
    ("6B6FDE2E-D9B9-4866-9D07-3123C919B0D2", "MeshSeparate"),
    ("1514CDB8-BB81-4895-A953-7B12F4504F99", "MeshShell"),
    ("F84CD988-9696-458D-8AF3-795D12E6B9EF", "MeshSmooth"),
    ("86133A9B-B604-4283-B9BA-C5D365F72763", "MeshTessellate"),
];

const INVALID_NIBBLE: u8 = 0xFF;

#[rustfmt::skip]
const HEX_NIBBLE: [u8; 256] = [
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    10, 11, 12, 13, 14, 15,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE,
    10, 11, 12, 13, 14, 15,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE, INVALID_NIBBLE,
    INVALID_NIBBLE,
];

fn parse_uuid_u128(guid: &str) -> Option<u128> {
    const HEX_POSITIONS: [usize; 32] = [
        0, 1, 2, 3, 4, 5, 6, 7, 9, 10, 11, 12, 14, 15, 16, 17, 19, 20, 21, 22, 24, 25, 26, 27, 28,
        29, 30, 31, 32, 33, 34, 35,
    ];
    let bytes: &[u8; 36] = guid.as_bytes().try_into().ok()?;
    if bytes[8] != b'-' || bytes[13] != b'-' || bytes[18] != b'-' || bytes[23] != b'-' {
        return None;
    }
    let mut value = 0_u128;
    for pos in HEX_POSITIONS {
        let nibble = HEX_NIBBLE[usize::from(bytes[pos])];
        if nibble == INVALID_NIBBLE {
            return None;
        }
        value = value.checked_shl(4)? | u128::from(nibble);
    }
    Some(value)
}

fn guid_table() -> &'static FastMap<u128, DesignFeatureKind> {
    static TABLE: OnceLock<FastMap<u128, DesignFeatureKind>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = FastMap::default();
        for &(registered, family) in NATIVE_FAMILIES {
            if let Some(key) = parse_uuid_u128(registered) {
                table
                    .entry(key)
                    .or_insert_with(|| DesignFeatureKind::native(family));
            }
        }
        for (registered, kind) in FAMILIES {
            if let Some(key) = parse_uuid_u128(registered) {
                table.entry(key).or_insert_with(|| kind.clone());
            }
        }
        for (registered, _, kind) in
            cadmpeg_f3d_native::records::feature::mesh_face_groups::SCOPE_TYPES
        {
            if let Some(key) = parse_uuid_u128(registered) {
                table.entry(key).or_insert_with(|| kind.clone());
            }
        }
        table
    })
}

pub(crate) fn from_type_guid(guid: &str) -> Option<DesignFeatureKind> {
    guid_table().get(&parse_uuid_u128(guid)?).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn linear_from_type_guid(guid: &str) -> Option<DesignFeatureKind> {
        if let Some((_, family)) = NATIVE_FAMILIES
            .iter()
            .find(|(registered, _)| registered.eq_ignore_ascii_case(guid))
        {
            return Some(DesignFeatureKind::native(family));
        }
        FAMILIES
            .iter()
            .find(|(registered, _)| registered.eq_ignore_ascii_case(guid))
            .map(|(_, kind)| kind.clone())
            .or_else(|| {
                cadmpeg_f3d_native::records::feature::mesh_face_groups::SCOPE_TYPES
                    .iter()
                    .find(|(registered, _, _)| registered.eq_ignore_ascii_case(guid))
                    .map(|(_, _, kind)| kind.clone())
            })
    }

    fn mixed_case(guid: &str) -> String {
        guid.chars()
            .enumerate()
            .map(|(i, ch)| {
                if i % 2 == 0 {
                    ch.to_ascii_lowercase()
                } else {
                    ch.to_ascii_uppercase()
                }
            })
            .collect()
    }

    #[test]
    fn guid_table_matches_linear_scan_exhaustively() {
        let all = NATIVE_FAMILIES
            .iter()
            .map(|(guid, _)| *guid)
            .chain(FAMILIES.iter().map(|(guid, _)| *guid))
            .chain(
                cadmpeg_f3d_native::records::feature::mesh_face_groups::SCOPE_TYPES
                    .iter()
                    .map(|(guid, _, _)| *guid),
            );
        for registered in all {
            assert!(
                parse_uuid_u128(registered).is_some(),
                "registered GUID must parse: {registered}"
            );
            for variant in [
                registered.to_ascii_uppercase(),
                registered.to_ascii_lowercase(),
                mixed_case(registered),
            ] {
                assert_eq!(
                    from_type_guid(&variant),
                    linear_from_type_guid(&variant),
                    "mismatch for {variant}"
                );
            }
        }
        for invalid in [
            "",
            "00000000-0000-0000-0000-000000000000",
            "EC187027-FF97-48A3-8031-F923807E630",
            "EC187027-FF97-48A3-8031-F923807E630B0",
            "EC187027_FF97-48A3-8031-F923807E630B",
            "EC187027-FF97_48A3-8031-F923807E630B",
            "EC187027-FF97-48A3_8031-F923807E630B",
            "EC187027-FF97-48A3-8031_F923807E630B",
            "EC187027-FF97-48A3-8031-F923807E630G",
            "éééééééé-éééé-éééé-éééé-éééééé",
            "EC187027-FF97-48A3-8031-F923807E63é",
        ] {
            assert_eq!(
                from_type_guid(invalid),
                linear_from_type_guid(invalid),
                "invalid mismatch for {invalid:?}"
            );
        }
        assert_eq!(parse_uuid_u128("éééééééé-éééé-éééé-éééé-éééééé"), None);
    }
}
