// SPDX-License-Identifier: Apache-2.0
//! `AutoCAD` `.dwg` format version classification and dialect identity.

use cadmpeg_core::dialect::{DialectId, DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;

pub(crate) mod registry_ids;

use self::registry_ids::{
    DWG_AC1003, DWG_AC1004, DWG_AC1006, DWG_AC1009, DWG_AC1012, DWG_AC1014, DWG_AC1015, DWG_AC1018,
    DWG_AC1021, DWG_AC1024, DWG_AC1027, DWG_AC1032, DWG_AC1_40, DWG_AC2_10,
};

/// Container framing generation of a recognized `AutoCAD` `.dwg` version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContainerGeneration {
    /// Pre-R13 fixed-header/table legacy format (`AC1.40` through `AC1009`).
    Legacy,
    /// R13-R15 flat section-locator table (`AC1012`, `AC1014`, `AC1015`).
    R13ToR15,
    /// R2004/R2010/R2013/R2018 `AcFssFcAJMB` paged container (`AC1018`, `AC1024`, `AC1027`, `AC1032`).
    R2004Paged,
    /// R2007 Reed-Solomon paged container (`AC1021`).
    R2007ReedSolomon,
}

impl ContainerGeneration {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Legacy => "pre-r13-legacy",
            Self::R13ToR15 => "r13-r15-flat",
            Self::R2004Paged => "r2004-paged",
            Self::R2007ReedSolomon => "r2007-rs-paged",
        }
    }
}

/// Recognized `AutoCAD` `.dwg` format versions (pre-R13 legacy and R13 through R2018+).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DwgVersion {
    Ac140,
    Ac210,
    Ac1003,
    Ac1004,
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
}

impl DwgVersion {
    /// Parses the 6-byte ASCII DWG version signature at offset `0x00` for
    /// R13+ container framing.
    pub(crate) const fn from_tag(tag: [u8; 6]) -> Option<Self> {
        match &tag {
            b"AC1012" => Some(Self::Ac1012),
            b"AC1014" => Some(Self::Ac1014),
            b"AC1015" => Some(Self::Ac1015),
            b"AC1018" => Some(Self::Ac1018),
            b"AC1021" => Some(Self::Ac1021),
            b"AC1024" => Some(Self::Ac1024),
            b"AC1027" => Some(Self::Ac1027),
            b"AC1032" => Some(Self::Ac1032),
            _ => None,
        }
    }

    pub(crate) const fn tag(self) -> &'static str {
        match self {
            Self::Ac140 => "AC1.40",
            Self::Ac210 => "AC2.10",
            Self::Ac1003 => "AC1003",
            Self::Ac1004 => "AC1004",
            Self::Ac1006 => "AC1006",
            Self::Ac1009 => "AC1009",
            Self::Ac1012 => "AC1012",
            Self::Ac1014 => "AC1014",
            Self::Ac1015 => "AC1015",
            Self::Ac1018 => "AC1018",
            Self::Ac1021 => "AC1021",
            Self::Ac1024 => "AC1024",
            Self::Ac1027 => "AC1027",
            Self::Ac1032 => "AC1032",
        }
    }

    pub(crate) const fn release_label(self) -> &'static str {
        match self {
            Self::Ac140 => "R1.4",
            Self::Ac210 => "R2.10",
            Self::Ac1003 => "R2.6",
            Self::Ac1004 => "R9",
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
        }
    }

    pub(crate) const fn generation(self) -> ContainerGeneration {
        match self {
            Self::Ac140
            | Self::Ac210
            | Self::Ac1003
            | Self::Ac1004
            | Self::Ac1006
            | Self::Ac1009 => ContainerGeneration::Legacy,
            Self::Ac1012 | Self::Ac1014 | Self::Ac1015 => ContainerGeneration::R13ToR15,
            Self::Ac1018 | Self::Ac1024 | Self::Ac1027 | Self::Ac1032 => {
                ContainerGeneration::R2004Paged
            }
            Self::Ac1021 => ContainerGeneration::R2007ReedSolomon,
        }
    }

    /// Whether `AcDb:SummaryInfo` and `AcDb:AppInfo` strings use UTF-16LE.
    pub(crate) const fn uses_utf16_metadata(self) -> bool {
        matches!(
            self,
            Self::Ac1021 | Self::Ac1024 | Self::Ac1027 | Self::Ac1032
        )
    }

    pub(crate) const fn rank(self) -> u16 {
        match self {
            Self::Ac140 => 1983,
            Self::Ac210 => 1985,
            Self::Ac1003 => 1987,
            Self::Ac1004 => 1987,
            Self::Ac1006 => 1988,
            Self::Ac1009 => 1990,
            Self::Ac1012 => 1995,
            Self::Ac1014 => 1997,
            Self::Ac1015 => 2000,
            Self::Ac1018 => 2004,
            Self::Ac1021 => 2007,
            Self::Ac1024 => 2010,
            Self::Ac1027 => 2013,
            Self::Ac1032 => 2018,
        }
    }

    pub(crate) const fn is_at_least_r2000(self) -> bool {
        self.rank() >= 2000
    }

    pub(crate) const fn is_at_least_r2004(self) -> bool {
        self.rank() >= 2004
    }

    pub(crate) const fn is_at_least_r2007(self) -> bool {
        self.rank() >= 2007
    }

    pub(crate) const fn is_at_least_r2010(self) -> bool {
        self.rank() >= 2010
    }

    pub(crate) const fn is_at_least_r2013(self) -> bool {
        self.rank() >= 2013
    }

    pub(crate) const fn is_at_least_r2018(self) -> bool {
        self.rank() >= 2018
    }

    pub(crate) const fn dialect_id(self) -> DialectId {
        match self {
            Self::Ac140 => DWG_AC1_40,
            Self::Ac210 => DWG_AC2_10,
            Self::Ac1003 => DWG_AC1003,
            Self::Ac1004 => DWG_AC1004,
            Self::Ac1006 => DWG_AC1006,
            Self::Ac1009 => DWG_AC1009,
            Self::Ac1012 => DWG_AC1012,
            Self::Ac1014 => DWG_AC1014,
            Self::Ac1015 => DWG_AC1015,
            Self::Ac1018 => DWG_AC1018,
            Self::Ac1021 => DWG_AC1021,
            Self::Ac1024 => DWG_AC1024,
            Self::Ac1027 => DWG_AC1027,
            Self::Ac1032 => DWG_AC1032,
        }
    }
}

pub(crate) fn layers(
    version: DwgVersion,
    declared: impl IntoIterator<Item = (NonBlankString, String)>,
) -> DialectLayers {
    let mut matched = DialectMatch::admitted(version.dialect_id());
    for (key, value) in declared {
        matched = matched.with_declared_entry(key, &value);
    }
    DialectLayers::of(matched)
}
