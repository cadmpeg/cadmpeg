use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::{Located, ReferenceRun};
use crate::test_support::{lp_ascii, lp_utf16};

pub(crate) fn metadata(
    types: &[(&str, u32, &[u64])],
    primary: &[(u64, u64)],
    secondary: &[(u64, u64)],
) -> Vec<u8> {
    let mut bytes = Vec::new();
    lp_ascii(&mut bytes, "Design");
    bytes.extend_from_slice(&0u32.to_le_bytes());
    lp_utf16(&mut bytes, "11111111-2222-3333-4444-555555555555");
    for value in [1234u32, 0, 0, 0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    lp_ascii(&mut bytes, "FusionDesignSegmentType");
    lp_ascii(&mut bytes, "Fusion");
    bytes.extend_from_slice(&0u64.to_le_bytes());
    bytes.extend_from_slice(&u32::try_from(types.len()).unwrap().to_le_bytes());
    for (guid, version, entities) in types {
        lp_ascii(&mut bytes, guid);
        lp_ascii(&mut bytes, "");
        bytes.extend_from_slice(&version.to_le_bytes());
        lp_ascii(&mut bytes, "Fusion");
        bytes.extend_from_slice(&u32::try_from(entities.len()).unwrap().to_le_bytes());
        for entity in *entities {
            bytes.extend_from_slice(&entity.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&0u32.to_le_bytes());
    for index in [primary, secondary] {
        bytes.extend_from_slice(&u32::try_from(index.len()).unwrap().to_le_bytes());
        for (entity, offset) in index {
            bytes.extend_from_slice(&entity.to_le_bytes());
            bytes.extend_from_slice(&offset.to_le_bytes());
        }
    }
    bytes
}

/// A Split Face scope that has its frame and one reference but no operation.
pub(crate) fn split_face_scope() -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#1",
        DesignFeatureKind::SplitFace,
        1,
    );
    scope
        .try_edit(|draft| {
            draft.byte_offset = 0;
            draft.frame_length = 408;
            draft.reference_count_offset = 120;
            draft.reference_members = ReferenceRun::located(vec![Located {
                value: 9,
                offset: 125,
            }]);
            draft.kind_offset = 143;
            draft.feature_ordinal_offset = 330;
            draft.paired_byte_offset = 408;
        })
        .unwrap();
    scope
}
