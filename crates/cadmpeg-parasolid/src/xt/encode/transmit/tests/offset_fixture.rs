// SPDX-License-Identifier: Apache-2.0
//! The offset surface definitions the transmit tests write.

/// An offset of `support` by `distance`, with an ASM record that states
/// `u_sense` where it is given.
pub(super) fn offset(
    support: cadmpeg_ir::ids::SurfaceId,
    distance: f64,
    u_sense: Option<i64>,
    linear_support_extension: bool,
) -> cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition {
    let construction = match u_sense {
        Some(u_sense) => {
            cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::try_new(
                support,
                distance,
                cadmpeg_ir::geometry::OffsetAsm::Legacy {
                    u_sense,
                    v_sense: 0,
                    flags: cadmpeg_ir::geometry::LegacyExtensionFlags::Absent {},
                    cache: None,
                },
            )
            .expect("an admitted offset")
        }
        None => cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::neutral(
            support,
            cadmpeg_ir::scalar::FiniteReal::new(distance).expect("a finite distance"),
        ),
    };
    cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Offset(
        if linear_support_extension {
            construction.with_linear_support_extension(true)
        } else {
            construction
        },
    )
}
