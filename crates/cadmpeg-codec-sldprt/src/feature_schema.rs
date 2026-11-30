//! Per-feature schema declarations shared across history projection, neutral
//! synchronization, and design-loss auditing.
//!
//! Native enum tokens are single static tables. The read path parses them
//! case-insensitively; the write path formats the canonical spelling.

use cadmpeg_ir::features::surface_inputs::{SurfaceContinuity, SurfaceExtension, TrimRegion};

/// Native spellings for [`SurfaceContinuity`], in write-canonical form. The
/// read path matched these case-insensitively (`contact`/`tangent`/`curvature`).
const SURFACE_CONTINUITY_TOKENS: &[(&str, SurfaceContinuity)] = &[
    ("Contact", SurfaceContinuity::Contact),
    ("Tangent", SurfaceContinuity::Tangent),
    ("Curvature", SurfaceContinuity::Curvature),
];

/// Native spellings for the trim-surface keep region (`inside`/`outside`).
const TRIM_REGION_TOKENS: &[(&str, TrimRegion)] = &[
    ("Inside", TrimRegion::Inside),
    ("Outside", TrimRegion::Outside),
];

/// Native spellings for the surface-extension method (`natural`/`linear`).
const SURFACE_EXTENSION_TOKENS: &[(&str, SurfaceExtension)] = &[
    ("Natural", SurfaceExtension::Natural),
    ("Linear", SurfaceExtension::Linear),
];

/// Parse a native token case-insensitively against a token table, returning the
/// typed variant or `None` for an unrecognized spelling.
fn parse_token<T: Clone>(table: &[(&'static str, T)], raw: &str) -> Option<T> {
    table
        .iter()
        .find(|(token, _)| raw.eq_ignore_ascii_case(token))
        .map(|(_, value)| value.clone())
}

/// Parse a filled-surface continuity order from its native token.
pub(crate) fn parse_surface_continuity(raw: &str) -> Option<SurfaceContinuity> {
    parse_token(SURFACE_CONTINUITY_TOKENS, raw)
}

/// Parse a trim-surface keep region from its native token.
pub(crate) fn parse_trim_region(raw: &str) -> Option<TrimRegion> {
    parse_token(TRIM_REGION_TOKENS, raw)
}

/// Parse a surface-extension method from its native token.
pub(crate) fn parse_surface_extension(raw: &str) -> Option<SurfaceExtension> {
    parse_token(SURFACE_EXTENSION_TOKENS, raw)
}
