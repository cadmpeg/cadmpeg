// SPDX-License-Identifier: Apache-2.0
//! The stored selector and operands of a `MeshTessellate` in the v11 design
//! layer.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};

use cadmpeg_f3d_native::records::feature::mesh_tessellation::DesignMeshTessellation;

fn integer(value: u32) -> NativeOption {
    NativeOption::Integer(Dimension::Literal(i64::from(value)))
}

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
