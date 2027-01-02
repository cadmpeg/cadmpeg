// SPDX-License-Identifier: Apache-2.0
//! The header fields of a `srf_array` row, which surfaces and curves both read.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SurfaceKind {
    /// `geom_type = 0x22`.
    Plane,
    /// `geom_type = 0x24`.
    Cylinder,
    /// `geom_type = 0x25`.
    Cone,
    /// `geom_type = 0x26`: a torus when the prototype's `radius1` is
    /// nonzero, a sphere when `radius1 = 0` ([spec §3.3](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md#33-torus-and-sphere-representation)).
    TorusOrSphere,
    /// `geom_type = 0x28`.
    Spline,
    /// `geom_type = 0x29`: fillet surface family.
    Fillet,
    /// `geom_type = 0x2b`: surface of revolution (`srf_rev`).
    Revolution,
    Extrusion(ExtrusionVariant),
}

impl SurfaceKind {
    pub(crate) fn same_family(self, other: Self) -> bool {
        std::mem::discriminant(&self) == std::mem::discriminant(&other)
    }

    pub(crate) fn from_byte(value: u8) -> Option<Self> {
        match value {
            0x22 => Some(Self::Plane),
            0x24 => Some(Self::Cylinder),
            0x25 => Some(Self::Cone),
            0x26 => Some(Self::TorusOrSphere),
            0x28 => Some(Self::Spline),
            0x29 => Some(Self::Fillet),
            0x2a => Some(Self::Extrusion(ExtrusionVariant::Linear)),
            0x2c => Some(Self::Extrusion(ExtrusionVariant::TabulatedCylinder)),
            _ => None,
        }
    }

    pub(crate) const fn canonical_type_byte(self) -> u8 {
        match self {
            Self::Plane => 0x22,
            Self::Cylinder => 0x24,
            Self::Cone => 0x25,
            Self::TorusOrSphere => 0x26,
            Self::Spline => 0x28,
            Self::Fillet => 0x29,
            Self::Revolution => 0x2b,
            Self::Extrusion(ExtrusionVariant::Linear) => 0x2a,
            Self::Extrusion(ExtrusionVariant::TabulatedCylinder) => 0x2c,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExtrusionVariant {
    /// `geom_type = 0x2a`.
    Linear,
    /// `geom_type = 0x2c`.
    TabulatedCylinder,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BoundaryType {
    Code00,
    Code01,
    Code06,
    Code08,
    CodeF6,
}

impl BoundaryType {
    pub(crate) fn from_byte(value: u8) -> Option<Self> {
        match value {
            0x00 => Some(Self::Code00),
            0x01 => Some(Self::Code01),
            0x06 => Some(Self::Code06),
            0x08 => Some(Self::Code08),
            0xf6 => Some(Self::CodeF6),
            _ => None,
        }
    }

    pub(crate) const fn code(self) -> u8 {
        match self {
            Self::Code00 => 0x00,
            Self::Code01 => 0x01,
            Self::Code06 => 0x06,
            Self::Code08 => 0x08,
            Self::CodeF6 => 0xf6,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SurfaceRow {
    pub(crate) id: u32,
    pub(crate) kind: SurfaceKind,
    pub(crate) feature_id: u32,
    /// `true` when the row's orientation byte is `0xf6` (reversed), `false`
    /// when it is `0x01` (as-stored orientation).
    pub(crate) reversed: bool,
    /// The row's `boundary_type` byte: one of `0x00`, `0x01`, `0x06`, `0x08`,
    /// or `0xf6`.
    pub(crate) boundary_type: BoundaryType,
    pub(crate) next_surface: u32,
    pub(crate) offset: usize,
}

pub(crate) fn unique_surface_row<'a>(
    rows: impl IntoIterator<Item = &'a SurfaceRow>,
    id: u32,
) -> Option<&'a SurfaceRow> {
    let matches = rows.into_iter().filter(|row| row.id == id);
    cadmpeg_core::decode::exactly_one(matches)
}
