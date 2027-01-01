// SPDX-License-Identifier: Apache-2.0
//! Writable formats and registry-owned CLI format words.

use crate::registry::RegistryLoadError;
use cadmpeg_core::dialect::DialectId;
use cadmpeg_ir::ids::FormatId;

/// An output format this build can write.
///
/// Not a `ValueEnum`: `--to` takes `FORMAT[:DIALECT]`, and clap cannot parse
/// the dialect half. [`Format::from_name`] resolves the writable subset of the
/// registry-owned format vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Format {
    /// CADIR JSON. Also spelled `json`.
    Cadir,
    /// ISO 10303-21 STEP.
    #[cfg(feature = "step")]
    Step,
    /// `FreeCAD` `.FCStd`.
    #[cfg(feature = "fcstd")]
    Fcstd,
    /// Autodesk Fusion `.f3d`.
    #[cfg(feature = "f3d")]
    F3d,
    /// `SolidWorks` `.sldprt`.
    #[cfg(feature = "sldprt")]
    Sldprt,
    /// Rhino `.3dm`. Also spelled `3dm`.
    #[cfg(feature = "rhino")]
    Rhino,
    /// IGES `.igs` or `.iges`. Also spelled `igs`.
    #[cfg(feature = "iges")]
    Iges,
    /// `OpenUSD` `.usda` text layer, or a `.usdz` package.
    #[cfg(feature = "usd")]
    Usd,
    /// `SolidCraft` `.sc` or `.solidcraft`. Also spelled `sc`.
    #[cfg(feature = "solidcraft")]
    Solidcraft,
    /// Parasolid transmit file (`.x_b`, `.xmt_bin`).
    #[cfg(feature = "xt")]
    Xt,
    /// Open CASCADE text `BRep` (`.brep`, `.brp`).
    #[cfg(feature = "brep")]
    Brep,
    /// ISO 23952 Quality Information Framework (`.qif`).
    #[cfg(feature = "qif")]
    Qif,
    /// `MuJoCo` MJCF model (`.xml`, `.mjcf`).
    #[cfg(feature = "mjcf")]
    Mjcf,
    /// URDF robot model (`.urdf`) with its meshes beside it.
    #[cfg(feature = "urdf")]
    Urdf,
    /// STL triangle mesh.
    #[cfg(feature = "stl")]
    Stl,
    /// Wavefront OBJ triangle mesh.
    #[cfg(feature = "obj")]
    Obj,
    /// 3MF package.
    #[cfg(feature = "3mf")]
    ThreeMf,
    /// Stanford PLY triangle mesh.
    #[cfg(feature = "ply")]
    Ply,
    /// OFF triangle mesh.
    #[cfg(feature = "off")]
    Off,
}

impl Format {
    /// Whether `name` is a format word in the output grammar, independent of
    /// whether this build can write it.
    pub fn is_known_name(name: &str) -> Result<bool, RegistryLoadError> {
        crate::registry::is_format_name(name)
    }

    /// Every output format this build carries, in registry order.
    pub fn all() -> impl Iterator<Item = Self> {
        [
            Self::Cadir,
            #[cfg(feature = "step")]
            Self::Step,
            #[cfg(feature = "fcstd")]
            Self::Fcstd,
            #[cfg(feature = "f3d")]
            Self::F3d,
            #[cfg(feature = "sldprt")]
            Self::Sldprt,
            #[cfg(feature = "rhino")]
            Self::Rhino,
            #[cfg(feature = "iges")]
            Self::Iges,
            #[cfg(feature = "usd")]
            Self::Usd,
            #[cfg(feature = "solidcraft")]
            Self::Solidcraft,
            #[cfg(feature = "xt")]
            Self::Xt,
            #[cfg(feature = "brep")]
            Self::Brep,
            #[cfg(feature = "qif")]
            Self::Qif,
            #[cfg(feature = "mjcf")]
            Self::Mjcf,
            #[cfg(feature = "urdf")]
            Self::Urdf,
            #[cfg(feature = "stl")]
            Self::Stl,
            #[cfg(feature = "obj")]
            Self::Obj,
            #[cfg(feature = "3mf")]
            Self::ThreeMf,
            #[cfg(feature = "ply")]
            Self::Ply,
            #[cfg(feature = "off")]
            Self::Off,
        ]
        .into_iter()
    }

    /// The format an output-format word names, by id or by accepted alias.
    ///
    /// Returns `None` for a known read-only format as well as for an unknown
    /// word. Call [`Self::is_known_name`] first when that distinction matters.
    /// `registry::tests::compiled_write_catalogs_match_registry_policy` proves
    /// no compiled target's local id or alias is also a format word.
    pub fn from_name(name: &str) -> Result<Option<Self>, RegistryLoadError> {
        let canonical = crate::registry::canonical_format_name(name)?;
        Ok(canonical
            .and_then(|canonical| Self::all().find(|format| format.name().as_str() == canonical)))
    }

    /// The output-format words this build accepts, for a refusal message.
    #[must_use]
    pub fn vocabulary() -> String {
        Self::all()
            .map(|format| format.name().as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The format a filename extension names, case-insensitively.
    #[must_use]
    pub fn from_extension(extension: &str) -> Option<Self> {
        let extension = extension.to_ascii_lowercase();
        Self::all().find(|format| {
            format
                .descriptor()
                .1
                .extensions
                .contains(&extension.as_str())
        })
    }

    /// The format whose reader accepts a filename extension that its writer
    /// does not write, case-insensitively.
    #[must_use]
    pub fn read_only_extension(extension: &str) -> Option<Self> {
        let extension = extension.to_ascii_lowercase();
        Self::all().find(|format| {
            let (input, output) = format.descriptor();
            input.input_extensions().contains(&extension.as_str())
                && !output.extensions.contains(&extension.as_str())
        })
    }

    /// The lowercase filename extensions this format's writer writes.
    #[must_use]
    pub fn output_extensions(self) -> &'static [&'static str] {
        self.descriptor().1.extensions
    }

    /// The dialect that a filename extension of this format names,
    /// case-insensitively, for an extension that names one.
    #[must_use]
    pub fn dialect_for_extension(self, extension: &str) -> Option<DialectId> {
        let extension = extension.to_ascii_lowercase();
        self.descriptor()
            .1
            .extension_dialects
            .iter()
            .find(|(candidate, _)| *candidate == extension)
            .map(|(_, dialect)| DialectId::from_static(*dialect))
    }

    /// The stable format id, which is also its canonical `--to` spelling.
    #[must_use]
    pub fn name(self) -> FormatId {
        self.descriptor().0.id()
    }

    /// Whether this format's encoder always emits a binary container.
    #[must_use]
    pub fn is_binary(self) -> bool {
        self.descriptor().1.physics.is_binary()
    }

    /// Whether this format's encoder emits a binary container for `dialect`.
    #[must_use]
    pub fn is_binary_dialect(self, dialect: &DialectId) -> bool {
        self.is_binary()
            || self
                .descriptor()
                .1
                .binary_dialects
                .iter()
                .any(|binary| DialectId::from_static(*binary) == *dialect)
    }
}

#[cfg(all(test, any(feature = "step", feature = "usd", feature = "xt")))]
mod tests {
    use super::Format;

    #[cfg(feature = "step")]
    #[test]
    fn output_aliases_resolve_through_the_identity_registry() {
        assert_eq!(
            Format::from_name("stp").expect("embedded registry loads"),
            Some(Format::Step)
        );
        assert_eq!(
            Format::from_name("json").expect("embedded registry loads"),
            Some(Format::Cadir)
        );
        assert_eq!(
            Format::from_name("inventor").expect("embedded registry loads"),
            None
        );
        assert_eq!(
            Format::from_name("ipt").expect("embedded registry loads"),
            None
        );
    }

    #[cfg(feature = "usd")]
    #[test]
    fn usd_extensions_select_encoder_dialect_ids() {
        assert_eq!(
            Format::Usd.dialect_for_extension("USDZ").unwrap().as_str(),
            "usd:usdz"
        );
        assert_eq!(
            Format::Usd.dialect_for_extension("usdc").unwrap().as_str(),
            "usd:usdc-0.8.0"
        );
        assert_eq!(Format::Usd.dialect_for_extension("usda"), None);
        assert!(!Format::Usd.is_binary());
        assert!(Format::Usd
            .is_binary_dialect(&cadmpeg_core::dialect::DialectId::parse("usd:usdz").unwrap()));
        assert!(Format::Usd.is_binary_dialect(
            &cadmpeg_core::dialect::DialectId::parse("usd:usdc-0.8.0").unwrap()
        ));
        assert!(!Format::Usd
            .is_binary_dialect(&cadmpeg_core::dialect::DialectId::parse("usd:usda-1.0").unwrap()));
    }

    #[cfg(feature = "xt")]
    #[test]
    fn a_read_only_extension_names_its_format_and_the_written_extensions() {
        for extension in ["x_b", "xmt_bin", "XMT_BIN"] {
            assert_eq!(Format::from_extension(extension), Some(Format::Xt));
            assert_eq!(Format::read_only_extension(extension), None);
        }
        for extension in ["x_t", "X_T", "xmt_txt", "XMT_TXT"] {
            assert_eq!(Format::from_extension(extension), None);
            assert_eq!(Format::read_only_extension(extension), Some(Format::Xt));
        }
        assert_eq!(Format::Xt.output_extensions(), &["x_b", "xmt_bin"]);
    }

    #[cfg(feature = "step")]
    #[test]
    fn the_extensions_of_a_step_package_are_read_only() {
        for extension in ["stpZ", "stpA"] {
            assert_eq!(Format::from_extension(extension), None);
            assert_eq!(Format::read_only_extension(extension), Some(Format::Step));
        }
        assert_eq!(Format::Step.output_extensions(), &["step", "stp"]);
    }
}
