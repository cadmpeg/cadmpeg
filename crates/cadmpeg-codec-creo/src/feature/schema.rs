// SPDX-License-Identifier: Apache-2.0
//! Root feature-definition schema classes.

use std::cmp::Ordering;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SchemaClass {
    Hole,
    Round,
    Chamfer,
    Cut,
    Protrusion,
    DatumPlane,
    Section,
    Draft,
    Shell,
    DatumPoint,
    Surface,
    SurfaceMerge,
    DatumCurve,
    Flange,
    CoordinateSystem,
    Unknown(UnknownSchemaClass),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct UnknownSchemaClass(u32);

impl From<u32> for SchemaClass {
    fn from(code: u32) -> Self {
        match code {
            911 => Self::Hole,
            913 => Self::Round,
            914 => Self::Chamfer,
            916 => Self::Cut,
            917 => Self::Protrusion,
            923 => Self::DatumPlane,
            926 => Self::Section,
            927 => Self::Draft,
            928 => Self::Shell,
            931 => Self::DatumPoint,
            942 => Self::Surface,
            946 => Self::SurfaceMerge,
            949 => Self::DatumCurve,
            952 => Self::Flange,
            979 => Self::CoordinateSystem,
            _ => Self::Unknown(UnknownSchemaClass(code)),
        }
    }
}

impl SchemaClass {
    pub(crate) fn code(self) -> u32 {
        match self {
            Self::Hole => 911,
            Self::Round => 913,
            Self::Chamfer => 914,
            Self::Cut => 916,
            Self::Protrusion => 917,
            Self::DatumPlane => 923,
            Self::Section => 926,
            Self::Draft => 927,
            Self::Shell => 928,
            Self::DatumPoint => 931,
            Self::Surface => 942,
            Self::SurfaceMerge => 946,
            Self::DatumCurve => 949,
            Self::Flange => 952,
            Self::CoordinateSystem => 979,
            Self::Unknown(UnknownSchemaClass(code)) => code,
        }
    }

    /// Whether a feature of this class is reference geometry: a datum or a section, which makes
    /// no solid body.
    pub(crate) fn is_reference_geometry(self) -> bool {
        matches!(
            self,
            Self::DatumPlane
                | Self::DatumPoint
                | Self::DatumCurve
                | Self::CoordinateSystem
                | Self::Section
        )
    }
}

impl Ord for SchemaClass {
    fn cmp(&self, other: &Self) -> Ordering {
        self.code().cmp(&other.code())
    }
}

impl PartialOrd for SchemaClass {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for SchemaClass {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.code(), formatter)
    }
}
