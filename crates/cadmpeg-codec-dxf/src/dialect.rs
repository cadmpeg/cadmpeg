// SPDX-License-Identifier: Apache-2.0
//! `AutoCAD` `.dxf` encoding, version classification, and dialect identity.

use cadmpeg_core::dialect::{DialectId, DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::ContainerKind;

pub(crate) mod registry_ids;

use self::registry_ids::{
    DXF_AC1006, DXF_AC1009, DXF_AC1012, DXF_AC1014, DXF_AC1015, DXF_AC1018, DXF_AC1021, DXF_AC1024,
    DXF_AC1027, DXF_AC1032, DXF_UNVERSIONED,
};

/// Wire encoding of a recognized `AutoCAD` `.dxf` file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DxfEncoding {
    /// Line-oriented ASCII/text group-code and value pairs.
    Ascii,
    /// Binary DXF with the 22-byte sentinel and 1-byte group codes (`0xFF` escape).
    Binary1Byte,
    /// Binary DXF with the 22-byte sentinel and 2-byte little-endian group codes.
    Binary2Byte,
}

impl DxfEncoding {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Ascii => "ascii",
            Self::Binary1Byte => "binary-1byte",
            Self::Binary2Byte => "binary-2byte",
        }
    }

    pub(crate) const fn container_kind(self) -> ContainerKind {
        match self {
            Self::Ascii => ContainerKind::Flat,
            Self::Binary1Byte | Self::Binary2Byte => ContainerKind::Binary,
        }
    }
}

/// Recognized `AutoCAD` `.dxf` `$ACADVER` versions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DxfVersion {
    Ac1006,
    Ac1009,
    Ac1012,
    Ac1014,
    Ac1015,
    Ac1018,
    Ac1021,
    Ac1024,
    Ac1027,
    Ac1032,
    /// Valid DXF stream without a recognized `$ACADVER` header variable.
    Unversioned,
}

impl DxfVersion {
    /// Parses a trimmed `$ACADVER` string value.
    pub(crate) fn from_tag(tag: &str) -> Option<Self> {
        match tag {
            "AC1006" => Some(Self::Ac1006),
            "AC1009" => Some(Self::Ac1009),
            "AC1012" => Some(Self::Ac1012),
            "AC1014" => Some(Self::Ac1014),
            "AC1015" => Some(Self::Ac1015),
            "AC1018" => Some(Self::Ac1018),
            "AC1021" => Some(Self::Ac1021),
            "AC1024" => Some(Self::Ac1024),
            "AC1027" => Some(Self::Ac1027),
            "AC1032" => Some(Self::Ac1032),
            _ => None,
        }
    }

    pub(crate) const fn release_label(self) -> &'static str {
        match self {
            Self::Ac1006 => "R10",
            Self::Ac1009 => "R11/R12",
            Self::Ac1012 => "R13",
            Self::Ac1014 => "R14",
            Self::Ac1015 => "R2000",
            Self::Ac1018 => "R2004",
            Self::Ac1021 => "R2007",
            Self::Ac1024 => "R2010",
            Self::Ac1027 => "R2013",
            Self::Ac1032 => "R2018",
            Self::Unversioned => "unversioned",
        }
    }

    /// Returns `true` for `AC1021` (`AutoCAD` 2007) and newer drawings whose text
    /// is encoded as UTF-8 rather than `$DWGCODEPAGE`.
    pub(crate) const fn uses_utf8(self) -> bool {
        matches!(
            self,
            Self::Ac1021 | Self::Ac1024 | Self::Ac1027 | Self::Ac1032
        )
    }

    pub(crate) const fn dialect_id(self) -> DialectId {
        match self {
            Self::Ac1006 => DXF_AC1006,
            Self::Ac1009 => DXF_AC1009,
            Self::Ac1012 => DXF_AC1012,
            Self::Ac1014 => DXF_AC1014,
            Self::Ac1015 => DXF_AC1015,
            Self::Ac1018 => DXF_AC1018,
            Self::Ac1021 => DXF_AC1021,
            Self::Ac1024 => DXF_AC1024,
            Self::Ac1027 => DXF_AC1027,
            Self::Ac1032 => DXF_AC1032,
            Self::Unversioned => DXF_UNVERSIONED,
        }
    }
}

/// Maps `$INSUNITS` numeric values to short unit labels.
pub(crate) const fn insunits_label(code: i64) -> Option<&'static str> {
    Some(match code {
        0 => "unitless",
        1 => "inches",
        2 => "feet",
        3 => "miles",
        4 => "millimeters",
        5 => "centimeters",
        6 => "meters",
        7 => "kilometers",
        8 => "microinches",
        9 => "mils",
        10 => "yards",
        11 => "angstroms",
        12 => "nanometers",
        13 => "microns",
        14 => "decimeters",
        15 => "decameters",
        16 => "hectometers",
        17 => "gigameters",
        18 => "astronomical_units",
        19 => "light_years",
        20 => "parsecs",
        21 => "us_survey_feet",
        22 => "us_survey_inches",
        23 => "us_survey_yards",
        24 => "us_survey_miles",
        _ => return None,
    })
}

pub(crate) fn layers(
    version: DxfVersion,
    declared: impl IntoIterator<Item = (NonBlankString, String)>,
) -> DialectLayers {
    let mut matched = DialectMatch::admitted(version.dialect_id());
    for (key, value) in declared {
        matched = matched.with_declared_entry(key, &value);
    }
    DialectLayers::of(matched)
}
