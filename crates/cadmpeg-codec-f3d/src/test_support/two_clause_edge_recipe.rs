// SPDX-License-Identifier: Apache-2.0
//! An edge-recipe operand whose program has the two-clause tail.

use crate::records::decal::DesignRecordHeader;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::{Located, ReferenceRun};
use crate::records::recipes::{ConstructionRecipe, ConstructionRecipeKind};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::edge_identity::DesignEdgeOperand;
use crate::test_support::indexed_header;
use cadmpeg_core::serde_erase::json;

const STREAM: &str = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";
const SCOPE: u32 = 50;
const GROUP: u32 = 90;
const OPERAND: u32 = 100;

/// The Design reference of every prefix name.
pub(crate) const DESIGN_REFERENCE: u32 = 301;
/// The prefix names: the target edge, its support face, and the two edges
/// that adjoin the target.
pub(crate) const NAMES: [&str; 4] = ["8", "6", "-3", "3"];
/// Two clauses that share face name 1 and edge name 0.
pub(crate) const PROGRAM: [i32; 55] = [
    0, -1, 1, 1, -1, 2, -1, 1, 1, -1, 2, 2, -1, 0, 0, -1, 0, -1, 0, 0, -1, 1, 0, 4, 2, 1, 2, 3, 2,
    3, -1, 1, 1, -1, 2, 0, -1, 0, 0, -1, 3, -1, 0, 0, -1, 1, 0, 4, 3, 2, 3, 4, 3, 4, -1,
];

/// Two clauses that share face names 1 and 2 and edge name 3. The words also
/// have the standard grammar, whose first side names references 0 and 1.
pub(crate) const TWO_FACE_PROGRAM: [i32; 43] = [
    0, -1, 1, 1, -1, 2, -1, 2, 1, -1, 2, -1, 2, 3, -1, 0, 0, -1, 4, -1, 0, 0, -1, 0, -1, 2, 1, -1,
    2, -1, 2, 3, -1, 0, 0, -1, 5, -1, 0, 0, -1, 0, -1,
];

/// The records that own one decoded edge operand.
pub(crate) struct Decoded {
    pub(crate) scope: DesignParameterScope,
    pub(crate) group: DesignConstructionOperandGroup,
    pub(crate) header: DesignRecordHeader,
    pub(crate) recipe: ConstructionRecipe,
    pub(crate) operand: DesignEdgeOperand,
}

/// `names` pairs each prefix name with its Design references.
fn stream_bytes(names: &[(&str, &[u32])], program: &[i32]) -> (Vec<u8>, usize) {
    let mut bytes = Vec::new();
    for index in [OPERAND, OPERAND, OPERAND + 1, OPERAND + 2, OPERAND + 3] {
        indexed_header(&mut bytes, *b"777", index);
    }
    bytes.extend_from_slice(&[0; 10]);
    for value in [1u32, 3, u32::try_from(names.len()).unwrap()] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for (name, design_references) in names {
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&u32::try_from(name.len()).unwrap().to_le_bytes());
        bytes.extend_from_slice(name.as_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        let count = u32::try_from(design_references.len()).unwrap();
        bytes.extend_from_slice(&count.to_le_bytes());
        for value in design_references.iter().chain(&[0]) {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&16u32.to_le_bytes());
    let recipe_at = bytes.len();
    bytes.extend_from_slice(b"edge_recipe_data");
    for value in program {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    indexed_header(&mut bytes, *b"777", OPERAND + 4);
    (bytes, recipe_at)
}

/// Decodes the operand as the one member of a group of a `kind` scope.
pub(crate) fn decoded(kind: DesignFeatureKind) -> Decoded {
    let names = NAMES.map(|name| (name, &[DESIGN_REFERENCE][..]));
    let decoded = decoded_with(kind, &names, &PROGRAM);
    assert_eq!(decoded.operand.recipe_references.len(), NAMES.len());
    decoded
}

/// `decoded` with a final zero word, with which the standard grammar does not
/// read the program.
pub(crate) fn decoded_with_the_tail_alone(kind: DesignFeatureKind) -> Decoded {
    let names = NAMES.map(|name| (name, &[DESIGN_REFERENCE][..]));
    let decoded = decoded_with(kind, &names, &[&PROGRAM[..], &[0]].concat());
    assert!(decoded.operand.surface_patch_recipe_structure.is_some());
    assert!(decoded.operand.recipe_structure.is_none());
    decoded
}

/// `decoded` with other prefix names and another program.
pub(crate) fn decoded_with(
    kind: DesignFeatureKind,
    names: &[(&str, &[u32])],
    program: &[i32],
) -> Decoded {
    let (bytes, recipe_at) = stream_bytes(names, program);
    let mut scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#{SCOPE}"),
        kind,
        SCOPE,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated(vec![70, GROUP, OPERAND]);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    let mut group: DesignConstructionOperandGroup = json::from_value(cadmpeg_core::json!({
        "id": format!("{STREAM}:group#{SCOPE}-{GROUP}"),
        "scope_record_index": SCOPE,
        "scope_reference_ordinal": 1,
        "record_index": GROUP,
        "byte_offset": 1000,
        "class_tag": "332",
        "members": [],
        "member_offsets": [],
        "frame": {
            "member_count_offset": 1021,
            "opaque_index": 1,
            "opaque_index_offset": 1072,
            "opaque_scalar": 0.0,
            "opaque_scalar_offset": 1076,
            "variant": false
        },
        "role": crate::records::topology::extrude_selection::DesignOperandRole::BODIES_B.raw(),
        "role_offset": 1054,
        "paired_class_tag": "259",
        "paired_byte_offset": 1125
    }))
    .unwrap();
    group
        .try_set_members(vec![Located {
            value: OPERAND,
            offset: 1026,
        }])
        .unwrap();
    let header = DesignRecordHeader {
        id: format!("{STREAM}:design-record-header#0"),
        record_index: OPERAND,
        class_tag: "777".to_owned().try_into().unwrap(),
        byte_offset: 0,
    };
    let recipe = ConstructionRecipe {
        id: format!("{STREAM}:construction-recipe#{recipe_at}"),
        byte_offset: u64::try_from(recipe_at).unwrap(),
        kind: ConstructionRecipeKind::Edge,
        design: None,
        recipe_index: 0,
        record_index: None,
    };
    let archive = crate::test_support::body_reference_tail_fixture::archive(&bytes, &[]);
    let operands = crate::test_support::with_decode_context(|ctx| {
        crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            crate::design::decode::operands::edge_operands::decode_edge_operands(
                ctx,
                scan,
                std::slice::from_ref(&scope),
                std::slice::from_ref(&group),
                (std::slice::from_ref(&header), &[]),
                std::slice::from_ref(&recipe),
                &mut Vec::new(),
            )
            .unwrap()
        })
    });
    let [operand] = <[DesignEdgeOperand; 1]>::try_from(operands).expect("one edge operand");
    assert_eq!(operand.recipe_program, program);
    Decoded {
        scope,
        group,
        header,
        recipe,
        operand,
    }
}
