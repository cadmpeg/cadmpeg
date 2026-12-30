// SPDX-License-Identifier: Apache-2.0
//! The shared neutral solid cylinder with a stated support role on each
//! curve.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::{CadIr, SourceGeometryRole, SourceObjectAssociation};

fn support(key: &str) -> SourceObjectAssociation {
    SourceObjectAssociation {
        geometry_role: Some(SourceGeometryRole::Support),
        ..SourceObjectAssociation::new(
            cadmpeg_ir::codec_id!("iges"),
            NonBlankString::new(key).expect("non-blank key"),
        )
    }
}

pub(crate) fn solid_cylinder() -> CadIr {
    cadmpeg_test_support::solids::cylinder_with_curve_sources(|key| Some(support(key)))
}
