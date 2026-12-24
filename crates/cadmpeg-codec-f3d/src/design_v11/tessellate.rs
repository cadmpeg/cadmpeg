// SPDX-License-Identifier: Apache-2.0
//! The stored selector and operands of a `MeshTessellate` in the v11 design
//! layer.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};

use crate::records::feature::mesh_tessellation::DesignMeshTessellation;

fn integer(value: u32) -> NativeOption {
    NativeOption::Integer(Dimension::Literal(i64::from(value)))
}

/// The quad flag, the refinement selector, the declared operand count and each
/// read operand of `tessellation` as options of the native operation. CADIR v11
/// has no operation that tessellates B-rep bodies, so the operation stays
/// native.
///
/// An `operand:N` option is a list of the record number of operand `N`, then
/// the record numbers of its construction-operand group and of the mesh body
/// it produces. The list holds only the record number where the operand
/// record could not be read.
pub(super) fn options(tessellation: &DesignMeshTessellation) -> NativeOptions {
    let codec = cadmpeg_ir::codec_id!("f3d");
    let mut options = NativeOptions::new();
    let mut put = |name: String, option: NativeOption| {
        if let Some(key) = CodecName::new(&codec, &name) {
            options.insert(key, option);
        }
    };
    if let Some(quads) = tessellation.quads {
        put(
            "quads".to_owned(),
            NativeOption::Bool(Dimension::Literal(quads)),
        );
    }
    if let Some(refinement) = tessellation.refinement {
        put("refinement".to_owned(), integer(u32::from(refinement)));
    }
    if let Some(count) = tessellation.operand_count {
        put("operand_count".to_owned(), integer(count));
    }
    for (ordinal, operand) in tessellation.operands.iter().enumerate() {
        let Some(operand) = operand else {
            continue;
        };
        let mut members = vec![integer(operand.record_index)];
        members.extend(operand.group.map(integer));
        members.extend(operand.body.map(integer));
        put(format!("operand:{ordinal}"), NativeOption::List(members));
    }
    options
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::records::feature::mesh_tessellation::DesignMeshTessellationOperand;

    fn key(name: &str) -> CodecName {
        CodecName::new(&cadmpeg_ir::codec_id!("f3d"), name).expect("name")
    }

    #[test]
    fn selector_count_and_operands_are_stated() {
        let tessellation = DesignMeshTessellation {
            owners: [Some(1), Some(2), Some(3), Some(4)],
            operand_count: Some(2),
            operands: vec![
                Some(DesignMeshTessellationOperand {
                    record_index: 10,
                    group: Some(11),
                    body: Some(12),
                }),
                Some(DesignMeshTessellationOperand {
                    record_index: 20,
                    group: None,
                    body: None,
                }),
            ],
            quads: Some(true),
            refinement: Some(3),
            deviations: Vec::new(),
        };
        let options = options(&tessellation);
        assert_eq!(
            options[&key("quads")],
            NativeOption::Bool(Dimension::Literal(true))
        );
        assert_eq!(options[&key("refinement")], integer(3));
        assert_eq!(options[&key("operand_count")], integer(2));
        assert_eq!(
            options[&key("operand:0")],
            NativeOption::List(vec![integer(10), integer(11), integer(12)])
        );
        assert_eq!(
            options[&key("operand:1")],
            NativeOption::List(vec![integer(20)])
        );
        assert_eq!(options.len(), 5);
    }

    #[test]
    fn an_unread_selector_is_not_stated() {
        let tessellation = DesignMeshTessellation {
            owners: [None; 4],
            operand_count: None,
            operands: vec![None],
            quads: None,
            refinement: None,
            deviations: Vec::new(),
        };
        assert!(options(&tessellation).is_empty());
    }
}
