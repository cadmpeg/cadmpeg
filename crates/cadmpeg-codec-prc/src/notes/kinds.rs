// SPDX-License-Identifier: Apache-2.0
//! ISO 14739-1 markup type, per-type subtype, behavior bit, and font metadata
//! constants.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

/// Markup tessellation behavior flag: hidden.
pub(super) const MARKUP_TESS_IS_HIDDEN: u8 = 0x01;
/// Markup tessellation behavior flag: framed border.
pub(super) const MARKUP_TESS_HAS_FRAME: u8 = 0x02;

/// Graphics behavior bit indicating the entity is shown.
pub(super) const GRAPHICS_SHOW: u16 = 0x0001;
/// Graphics behavior bit indicating the entity is removed from the tree.
pub(super) const GRAPHICS_REMOVED: u16 = 0x2000;

/// ISO 14739-1 markup type (`PRC_TYPE_MKP_Markup.markup_type`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum MarkupKind {
    Unknown,
    Text,
    Dimension,
    Arrow,
    Balloon,
    CircleCenter,
    Coordinate,
    Datum,
    Fastener,
    Gdt,
    Locator,
    MeasurementPoint,
    Roughness,
    Welding,
    Table,
    Other,
    Raw(u32),
}

impl MarkupKind {
    /// Decodes a raw ISO 14739-1 `markup_type` integer.
    pub(crate) const fn from_raw(raw: u32) -> Self {
        match raw {
            0 => Self::Unknown,
            1 => Self::Text,
            2 => Self::Dimension,
            3 => Self::Arrow,
            4 => Self::Balloon,
            5 => Self::CircleCenter,
            6 => Self::Coordinate,
            7 => Self::Datum,
            8 => Self::Fastener,
            9 => Self::Gdt,
            10 => Self::Locator,
            11 => Self::MeasurementPoint,
            12 => Self::Roughness,
            13 => Self::Welding,
            14 => Self::Table,
            15 => Self::Other,
            other => Self::Raw(other),
        }
    }

    /// Stable snake-case label for diagnostics and source settings.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Text => "text",
            Self::Dimension => "dimension",
            Self::Arrow => "arrow",
            Self::Balloon => "balloon",
            Self::CircleCenter => "circle_center",
            Self::Coordinate => "coordinate",
            Self::Datum => "datum",
            Self::Fastener => "fastener",
            Self::Gdt => "gdt",
            Self::Locator => "locator",
            Self::MeasurementPoint => "measurement_point",
            Self::Roughness => "roughness",
            Self::Welding => "welding",
            Self::Table => "table",
            Self::Other => "other",
            Self::Raw(_) => "raw",
        }
    }
}

/// Per-type subtype (`PRC_TYPE_MKP_Markup.markup_subtype`). Subtypes restart at
/// `1` for each [`MarkupKind`]; `0` means unspecified.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum MarkupSubtype {
    None,
    DatumIdent,
    DatumTarget,
    DimensionDistance,
    DimensionDistanceOffset,
    DimensionDistanceCumulate,
    DimensionChamfer,
    DimensionSlope,
    DimensionOrdinate,
    DimensionRadius,
    DimensionRadiusTangent,
    DimensionRadiusCylinder,
    DimensionRadiusEdge,
    DimensionDiameter,
    DimensionDiameterTangent,
    DimensionDiameterCylinder,
    DimensionDiameterEdge,
    DimensionDiameterCone,
    DimensionLength,
    DimensionLengthCurvilinear,
    DimensionLengthCircular,
    DimensionAngle,
    GdtFcf,
    WeldingLine,
    WeldingSpot,
    OtherSymbolUser,
    OtherSymbolUtility,
    OtherSymbolCustom,
    OtherGeometricReference,
    Raw(u32),
}

impl MarkupSubtype {
    /// Decodes a raw `markup_subtype` in the context of its [`MarkupKind`].
    pub(crate) const fn from_raw(kind: MarkupKind, raw: u32) -> Self {
        if raw == 0 {
            return Self::None;
        }
        match (kind, raw) {
            (MarkupKind::Datum, 1) => Self::DatumIdent,
            (MarkupKind::Datum, 2) => Self::DatumTarget,
            (MarkupKind::Dimension, 1) => Self::DimensionDistance,
            (MarkupKind::Dimension, 2) => Self::DimensionDistanceOffset,
            (MarkupKind::Dimension, 3) => Self::DimensionDistanceCumulate,
            (MarkupKind::Dimension, 4) => Self::DimensionChamfer,
            (MarkupKind::Dimension, 5) => Self::DimensionSlope,
            (MarkupKind::Dimension, 6) => Self::DimensionOrdinate,
            (MarkupKind::Dimension, 7) => Self::DimensionRadius,
            (MarkupKind::Dimension, 8) => Self::DimensionRadiusTangent,
            (MarkupKind::Dimension, 9) => Self::DimensionRadiusCylinder,
            (MarkupKind::Dimension, 10) => Self::DimensionRadiusEdge,
            (MarkupKind::Dimension, 11) => Self::DimensionDiameter,
            (MarkupKind::Dimension, 12) => Self::DimensionDiameterTangent,
            (MarkupKind::Dimension, 13) => Self::DimensionDiameterCylinder,
            (MarkupKind::Dimension, 14) => Self::DimensionDiameterEdge,
            (MarkupKind::Dimension, 15) => Self::DimensionDiameterCone,
            (MarkupKind::Dimension, 16) => Self::DimensionLength,
            (MarkupKind::Dimension, 17) => Self::DimensionLengthCurvilinear,
            (MarkupKind::Dimension, 18) => Self::DimensionLengthCircular,
            (MarkupKind::Dimension, 19) => Self::DimensionAngle,
            (MarkupKind::Gdt, 1) => Self::GdtFcf,
            (MarkupKind::Welding, 1) => Self::WeldingLine,
            (MarkupKind::Welding, 2) => Self::WeldingSpot,
            (MarkupKind::Other, 1) => Self::OtherSymbolUser,
            (MarkupKind::Other, 2) => Self::OtherSymbolUtility,
            (MarkupKind::Other, 3) => Self::OtherSymbolCustom,
            (MarkupKind::Other, 4) => Self::OtherGeometricReference,
            (_, other) => Self::Raw(other),
        }
    }

    /// Stable snake-case label for diagnostics and source settings.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::DatumIdent => "datum_ident",
            Self::DatumTarget => "datum_target",
            Self::DimensionDistance => "distance",
            Self::DimensionDistanceOffset => "distance_offset",
            Self::DimensionDistanceCumulate => "distance_cumulate",
            Self::DimensionChamfer => "chamfer",
            Self::DimensionSlope => "slope",
            Self::DimensionOrdinate => "ordinate",
            Self::DimensionRadius => "radius",
            Self::DimensionRadiusTangent => "radius_tangent",
            Self::DimensionRadiusCylinder => "radius_cylinder",
            Self::DimensionRadiusEdge => "radius_edge",
            Self::DimensionDiameter => "diameter",
            Self::DimensionDiameterTangent => "diameter_tangent",
            Self::DimensionDiameterCylinder => "diameter_cylinder",
            Self::DimensionDiameterEdge => "diameter_edge",
            Self::DimensionDiameterCone => "diameter_cone",
            Self::DimensionLength => "length",
            Self::DimensionLengthCurvilinear => "length_curvilinear",
            Self::DimensionLengthCircular => "length_circular",
            Self::DimensionAngle => "angle",
            Self::GdtFcf => "fcf",
            Self::WeldingLine => "line",
            Self::WeldingSpot => "spot",
            Self::OtherSymbolUser => "symbol_user",
            Self::OtherSymbolUtility => "symbol_utility",
            Self::OtherSymbolCustom => "symbol_custom",
            Self::OtherGeometricReference => "geometric_reference",
            Self::Raw(_) => "raw",
        }
    }
}

/// Character set flag that writers set beside a character set index.
const CHARSET_UNICODE_FLAG: u32 = 0x4000_0000;

/// Named ISO 14739-1 font character set labels for low indices (`0..=31`).
pub(super) const fn charset_label(charset: u32) -> &'static str {
    let base = charset & !CHARSET_UNICODE_FLAG;
    match base {
        0 => "roman",
        1 => "japanese",
        2 => "traditional_chinese",
        3 => "korean",
        4 => "arabic",
        5 => "hebrew",
        6 => "greek",
        7 => "cyrillic",
        8 => "right_left",
        9 => "devanagari",
        10 => "gurmukhi",
        11 => "gujarati",
        12 => "oriya",
        13 => "bengali",
        14 => "tamil",
        15 => "telugu",
        16 => "kannada",
        17 => "malayalam",
        18 => "sinhalese",
        19 => "burmese",
        20 => "khmer",
        21 => "thai",
        22 => "laotian",
        23 => "georgian",
        24 => "armenian",
        25 => "simplified_chinese",
        26 => "tibetan",
        27 => "mongolian",
        28 => "geez",
        29 => "east_european_roman",
        30 => "vietnamese",
        31 => "extended_arabic",
        _ => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_subtypes_reset_per_type() {
        assert_eq!(
            MarkupSubtype::from_raw(MarkupKind::Datum, 1),
            MarkupSubtype::DatumIdent
        );
        assert_eq!(
            MarkupSubtype::from_raw(MarkupKind::Gdt, 1),
            MarkupSubtype::GdtFcf
        );
        assert_eq!(
            MarkupSubtype::from_raw(MarkupKind::Dimension, 1),
            MarkupSubtype::DimensionDistance
        );
        assert_eq!(
            MarkupSubtype::from_raw(MarkupKind::Dimension, 4),
            MarkupSubtype::DimensionChamfer
        );
        assert_eq!(
            MarkupSubtype::from_raw(MarkupKind::Dimension, 7),
            MarkupSubtype::DimensionRadius
        );
        assert_eq!(
            MarkupSubtype::from_raw(MarkupKind::Dimension, 11),
            MarkupSubtype::DimensionDiameter
        );
        assert_eq!(
            MarkupSubtype::from_raw(MarkupKind::Dimension, 12),
            MarkupSubtype::DimensionDiameterTangent
        );
        assert_eq!(
            MarkupSubtype::from_raw(MarkupKind::Dimension, 13),
            MarkupSubtype::DimensionDiameterCylinder
        );
        assert_eq!(
            MarkupSubtype::from_raw(MarkupKind::Dimension, 16),
            MarkupSubtype::DimensionLength
        );
        assert_eq!(
            MarkupSubtype::from_raw(MarkupKind::Dimension, 19),
            MarkupSubtype::DimensionAngle
        );
        assert_eq!(
            MarkupSubtype::from_raw(MarkupKind::Other, 5),
            MarkupSubtype::Raw(5)
        );
    }
}
