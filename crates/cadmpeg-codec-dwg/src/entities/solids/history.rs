// SPDX-License-Identifier: Apache-2.0
//! Parsers for `ACSH_*` solid-history nodes, `ACAD_EVALUATION_GRAPH` records,
//! and `ACDBASSOC*SURFACEACTIONBODY` associative surface action bodies.
//!
//! Shape geometry lives in the primary ACIS/ASM body streams. These objects
//! are parsed and counted so every untransferred history or associative
//! surface definition is reported with an exact loss naming its type.

use crate::bits::BitError;
use crate::model::ObjectPayload;
use crate::record::RecordStreams;

/// Maximum integer/double entries admitted in one history node list.
// resource-cap: MAX_HISTORY_ITEMS = 2
const MAX_HISTORY_ITEMS: usize = 65_536;

/// Classification of one solid-history, evaluation-graph, or associative surface object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SolidHistoryKind {
    History,
    Box,
    Wedge,
    Sphere,
    Cylinder,
    Cone,
    Pyramid,
    Torus,
    Boolean,
    Fillet,
    Chamfer,
    Brep,
    Extrusion,
    Sweep,
    Revolve,
    Loft,
    SubentColor,
    SubentMaterial,
    AssocPlaneSurface,
    AssocExtrudedSurface,
    AssocRevolvedSurface,
    AssocLoftedSurface,
    AssocSweptSurface,
    AssocNetworkSurface,
    AssocPatchSurface,
    AssocOffsetSurface,
    AssocFilletSurface,
    AssocBlendSurface,
    AssocTrimSurface,
    AssocExtendSurface,
}

impl SolidHistoryKind {
    pub(crate) const fn is_assoc_surface(self) -> bool {
        matches!(
            self,
            Self::AssocPlaneSurface
                | Self::AssocExtrudedSurface
                | Self::AssocRevolvedSurface
                | Self::AssocLoftedSurface
                | Self::AssocSweptSurface
                | Self::AssocNetworkSurface
                | Self::AssocPatchSurface
                | Self::AssocOffsetSurface
                | Self::AssocFilletSurface
                | Self::AssocBlendSurface
                | Self::AssocTrimSurface
                | Self::AssocExtendSurface
        )
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::History => "ACSH_HISTORY_CLASS",
            Self::Box => "ACSH_BOX_CLASS",
            Self::Wedge => "ACSH_WEDGE_CLASS",
            Self::Sphere => "ACSH_SPHERE_CLASS",
            Self::Cylinder => "ACSH_CYLINDER_CLASS",
            Self::Cone => "ACSH_CONE_CLASS",
            Self::Pyramid => "ACSH_PYRAMID_CLASS",
            Self::Torus => "ACSH_TORUS_CLASS",
            Self::Boolean => "ACSH_BOOLEAN_CLASS",
            Self::Fillet => "ACSH_FILLET_CLASS",
            Self::Chamfer => "ACSH_CHAMFER_CLASS",
            Self::Brep => "ACSH_BREP_CLASS",
            Self::Extrusion => "ACSH_EXTRUSION_CLASS",
            Self::Sweep => "ACSH_SWEEP_CLASS",
            Self::Revolve => "ACSH_REVOLVE_CLASS",
            Self::Loft => "ACSH_LOFT_CLASS",
            Self::SubentColor => "ACSH_SUBENT_COLOR_CLASS",
            Self::SubentMaterial => "ACSH_SUBENT_MATERIAL_CLASS",
            Self::AssocPlaneSurface => "ACDBASSOCPLANESURFACEACTIONBODY",
            Self::AssocExtrudedSurface => "ACDBASSOCEXTRUDEDSURFACEACTIONBODY",
            Self::AssocRevolvedSurface => "ACDBASSOCREVOLVEDSURFACEACTIONBODY",
            Self::AssocLoftedSurface => "ACDBASSOCLOFTEDSURFACEACTIONBODY",
            Self::AssocSweptSurface => "ACDBASSOCSWEPTSURFACEACTIONBODY",
            Self::AssocNetworkSurface => "ACDBASSOCNETWORKSURFACEACTIONBODY",
            Self::AssocPatchSurface => "ACDBASSOCPATCHSURFACEACTIONBODY",
            Self::AssocOffsetSurface => "ACDBASSOCOFFSETSURFACEACTIONBODY",
            Self::AssocFilletSurface => "ACDBASSOCFILLETSURFACEACTIONBODY",
            Self::AssocBlendSurface => "ACDBASSOCBLENDSURFACEACTIONBODY",
            Self::AssocTrimSurface => "ACDBASSOCTRIMSURFACEACTIONBODY",
            Self::AssocExtendSurface => "ACDBASSOCEXTENDSURFACEACTIONBODY",
        }
    }
}

/// Parsed summary of a solid-history, evaluation-graph, or associative surface record.
#[derive(Debug, Clone)]
pub(crate) struct SolidHistoryData {
    pub(crate) kind: SolidHistoryKind,
}

macro_rules! history_parser {
    ($fn_name:ident, $kind:expr) => {
        pub(crate) fn $fn_name(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
            parse_history_object(rec, $kind)
        }
    };
}

history_parser!(parse_acsh_history, SolidHistoryKind::History);
history_parser!(parse_acsh_box, SolidHistoryKind::Box);
history_parser!(parse_acsh_wedge, SolidHistoryKind::Wedge);
history_parser!(parse_acsh_sphere, SolidHistoryKind::Sphere);
history_parser!(parse_acsh_cylinder, SolidHistoryKind::Cylinder);
history_parser!(parse_acsh_cone, SolidHistoryKind::Cone);
history_parser!(parse_acsh_pyramid, SolidHistoryKind::Pyramid);
history_parser!(parse_acsh_torus, SolidHistoryKind::Torus);
history_parser!(parse_acsh_boolean, SolidHistoryKind::Boolean);
history_parser!(parse_acsh_fillet, SolidHistoryKind::Fillet);
history_parser!(parse_acsh_chamfer, SolidHistoryKind::Chamfer);
history_parser!(parse_acsh_brep, SolidHistoryKind::Brep);
history_parser!(parse_acsh_extrusion, SolidHistoryKind::Extrusion);
history_parser!(parse_acsh_sweep, SolidHistoryKind::Sweep);
history_parser!(parse_acsh_revolve, SolidHistoryKind::Revolve);
history_parser!(parse_acsh_loft, SolidHistoryKind::Loft);
history_parser!(parse_acsh_subent_color, SolidHistoryKind::SubentColor);
history_parser!(parse_acsh_subent_material, SolidHistoryKind::SubentMaterial);
history_parser!(
    parse_assoc_plane_surface,
    SolidHistoryKind::AssocPlaneSurface
);
history_parser!(
    parse_assoc_extruded_surface,
    SolidHistoryKind::AssocExtrudedSurface
);
history_parser!(
    parse_assoc_revolved_surface,
    SolidHistoryKind::AssocRevolvedSurface
);
history_parser!(
    parse_assoc_lofted_surface,
    SolidHistoryKind::AssocLoftedSurface
);
history_parser!(
    parse_assoc_swept_surface,
    SolidHistoryKind::AssocSweptSurface
);
history_parser!(
    parse_assoc_network_surface,
    SolidHistoryKind::AssocNetworkSurface
);
history_parser!(
    parse_assoc_patch_surface,
    SolidHistoryKind::AssocPatchSurface
);
history_parser!(
    parse_assoc_offset_surface,
    SolidHistoryKind::AssocOffsetSurface
);
history_parser!(
    parse_assoc_fillet_surface,
    SolidHistoryKind::AssocFilletSurface
);
history_parser!(
    parse_assoc_blend_surface,
    SolidHistoryKind::AssocBlendSurface
);
history_parser!(parse_assoc_trim_surface, SolidHistoryKind::AssocTrimSurface);
history_parser!(
    parse_assoc_extend_surface,
    SolidHistoryKind::AssocExtendSurface
);

fn parse_history_object(
    rec: &mut RecordStreams<'_>,
    kind: SolidHistoryKind,
) -> Result<ObjectPayload, BitError> {
    if kind.is_assoc_surface() {
        drain_streams(rec);
        return Ok(ObjectPayload::Slice(Box::new(SolidHistoryData { kind })));
    }

    if matches!(kind, SolidHistoryKind::History) {
        if rec.data.remaining() >= 4 {
            let _major = rec.data.read_bl()?;
            let _minor = rec.data.read_bl()?;
            if rec.handles.remaining() >= 8 {
                let _owner_id = rec.read_handle()?;
            }
            if rec.data.remaining() >= 4 {
                let _node_id = rec.data.read_bl()?;
                let _show_history = rec.data.read_b()?;
                let _record_history = rec.data.read_b()?;
            }
        }
        drain_streams(rec);
        return Ok(ObjectPayload::Slice(Box::new(SolidHistoryData { kind })));
    }

    // Parse common `AcDbEvalExpr` + `AcDbShHistoryNode` prefix on ACSH_* primitives.
    if read_eval_expr(rec).is_ok() && read_history_node(rec).is_ok() {
        match kind {
            SolidHistoryKind::Box | SolidHistoryKind::Wedge => {
                if rec.data.read_bl().is_ok()
                    && rec.data.read_bl().is_ok()
                    && rec.data.read_bd().is_ok()
                    && rec.data.read_bd().is_ok()
                {
                    let _h = rec.data.read_bd();
                }
            }
            SolidHistoryKind::Cylinder | SolidHistoryKind::Cone => {
                if rec.data.read_bl().is_ok()
                    && rec.data.read_bl().is_ok()
                    && rec.data.read_bd().is_ok()
                    && rec.data.read_bd().is_ok()
                    && rec.data.read_bd().is_ok()
                {
                    let _xr = rec.data.read_bd();
                }
            }
            SolidHistoryKind::Torus => {
                if rec.data.read_bl().is_ok()
                    && rec.data.read_bl().is_ok()
                    && rec.data.read_bd().is_ok()
                {
                    let _mr = rec.data.read_bd();
                }
            }
            SolidHistoryKind::Sphere => {
                if rec.data.read_bl().is_ok() && rec.data.read_bl().is_ok() {
                    let _r = rec.data.read_bd();
                }
            }
            SolidHistoryKind::Boolean => {
                if rec.data.read_bl().is_ok()
                    && rec.data.read_bl().is_ok()
                    && rec.data.read_rc().is_ok()
                    && rec.data.read_bl().is_ok()
                {
                    let _op2 = rec.data.read_bl();
                }
            }
            SolidHistoryKind::Fillet => {
                let _ok = read_fillet_tail(rec);
            }
            SolidHistoryKind::Chamfer => {
                let _ok = read_chamfer_tail(rec);
            }
            SolidHistoryKind::Brep
                if rec.data.read_bl().is_ok()
                    && rec.data.read_bl().is_ok()
                    && matches!(rec.data.read_b(), Ok(false))
                    && rec.data.read_b().is_ok() =>
            {
                let av = rec.data.read_bs()?;
                skip_inline_acis(rec, av)?;
            }
            _ => {}
        }
    }

    drain_streams(rec);
    Ok(ObjectPayload::Slice(Box::new(SolidHistoryData { kind })))
}

fn read_eval_expr(rec: &mut RecordStreams<'_>) -> Result<u32, BitError> {
    let _parent_id = rec.data.read_bl()?;
    let _major = rec.data.read_bl()?;
    let _minor = rec.data.read_bl()?;
    let value_code = rec.data.read_bs_signed()?;
    match value_code {
        10 | 11 => {
            let _pt = rec.data.read_2rd()?;
        }
        40 => {
            let _val = rec.data.read_bd()?;
        }
        90 => {
            let _val = rec.data.read_bl()?;
        }
        91 => {
            if rec.handles.remaining() >= 8 {
                let _h = rec.read_handle()?;
            }
        }
        1 | 300 => {
            let _text = rec.read_string()?;
        }
        70 => {
            let _val = rec.data.read_bs()?;
        }
        290 => {
            let _flag = rec.data.read_b()?;
        }
        280 => {
            let _byte = rec.data.read_rc()?;
        }
        _ => {}
    }
    rec.data.read_bl()
}

fn read_history_node(rec: &mut RecordStreams<'_>) -> Result<u32, BitError> {
    let _major = rec.data.read_bl()?;
    let _minor = rec.data.read_bl()?;
    for _ in 0..16 {
        let _entry = rec.data.read_bd()?;
    }
    let _color = rec.read_cmc()?;
    let step_id = rec.data.read_bl()?;
    if rec.handles.remaining() >= 8 {
        let _material = rec.read_handle()?;
    }
    Ok(step_id)
}

fn read_fillet_tail(rec: &mut RecordStreams<'_>) -> Result<(), BitError> {
    let _major = rec.data.read_bl()?;
    let _minor = rec.data.read_bl()?;
    let _method = rec.data.read_bl()?;
    skip_bl_list(rec)?;
    skip_bd_list(rec)?;
    skip_bd_list(rec)?;
    skip_bd_list(rec)?;
    Ok(())
}

fn read_chamfer_tail(rec: &mut RecordStreams<'_>) -> Result<(), BitError> {
    let _major = rec.data.read_bl()?;
    let _minor = rec.data.read_bl()?;
    let _method = rec.data.read_bl()?;
    let _d1 = rec.data.read_bd()?;
    let _d2 = rec.data.read_bd()?;
    skip_bl_list(rec)?;
    let _base_flag = rec.data.read_bl()?;
    Ok(())
}

fn skip_bl_list(rec: &mut RecordStreams<'_>) -> Result<(), BitError> {
    let count = usize::try_from(rec.data.read_bl()?).map_err(|_| BitError::InvalidLength)?;
    if count > MAX_HISTORY_ITEMS {
        return Err(BitError::InvalidLength);
    }
    for _ in 0..count {
        let _item = rec.data.read_bl()?;
    }
    Ok(())
}

fn skip_bd_list(rec: &mut RecordStreams<'_>) -> Result<(), BitError> {
    let count = usize::try_from(rec.data.read_bl()?).map_err(|_| BitError::InvalidLength)?;
    if count > MAX_HISTORY_ITEMS {
        return Err(BitError::InvalidLength);
    }
    for _ in 0..count {
        let _item = rec.data.read_bd()?;
    }
    Ok(())
}

fn skip_inline_acis(rec: &mut RecordStreams<'_>, acis_version: u16) -> Result<(), BitError> {
    use crate::entities::solids::parser::{MAX_SAT_BLOCKS, MAX_SAT_BLOCK_BYTES};
    if acis_version == 1 {
        for _ in 0..MAX_SAT_BLOCKS {
            let block_len =
                usize::try_from(rec.data.read_bl()?).map_err(|_| BitError::InvalidLength)?;
            if block_len == 0 {
                return Ok(());
            }
            if block_len > MAX_SAT_BLOCK_BYTES {
                return Err(BitError::InvalidLength);
            }
            rec.data
                .skip_bits(block_len.checked_mul(8).ok_or(BitError::LengthOverflow)?)?;
        }
        return Err(BitError::InvalidLength);
    }
    if acis_version == 2 {
        let rem = rec.data.remaining();
        if rem > 0 {
            rec.data.skip_bits(rem)?;
        }
        return Ok(());
    }
    Err(BitError::InvalidCode)
}

/// Drains unmapped history/associative-surface tails so `database.rs` does not
/// report noisy unconsumed-bit diagnostics on objects already accounted for by
/// an explicit slice loss.
fn drain_streams(rec: &mut RecordStreams<'_>) {
    let drem = rec.data.remaining();
    if drem > 0 && rec.data.skip_bits(drem).is_err() {
        return;
    }
    if let Some(ref mut s) = rec.strings {
        let srem = s.remaining();
        if srem > 0 && s.skip_bits(srem).is_err() {
            return;
        }
    }
    let hrem = rec.handles.remaining();
    if hrem > 0 && rec.handles.skip_bits(hrem).is_err() {}
}
