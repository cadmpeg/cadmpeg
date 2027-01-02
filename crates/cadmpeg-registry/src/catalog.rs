// SPDX-License-Identifier: Apache-2.0
//! The codec registry: which input formats this build carries, and which of
//! them a byte prefix names.
//!
//! Prefix detection is the cheap candidate stage. It is legitimately
//! ambiguous — a ZIP with no format marker is `Low` for every ZIP-based
//! format at once — and it settles nothing about a dialect.
//! [`crate::resolve_and_inspect_with`] opens the resolved container.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::descriptors::ForcedInput;
use cadmpeg_core::decode::{DecodeContext, View, WholeInput};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence};
use cadmpeg_ir::ids::FormatId;

enum InputKind {
    Neutral {
        descriptor: &'static crate::descriptors::FormatDescriptor,
    },
    Native {
        native: &'static crate::descriptors::NativeDescriptor,
        codec: Box<dyn Codec>,
    },
}

/// One registered input format.
pub struct InputDescriptor {
    kind: InputKind,
}

impl InputDescriptor {
    /// Stable format identifier derived from the native codec or neutral
    /// descriptor.
    pub fn format_id(&self) -> FormatId {
        match &self.kind {
            InputKind::Neutral { descriptor } => descriptor.id(),
            InputKind::Native { codec, .. } => codec.id(),
        }
    }

    /// Recognized lowercase filename extensions.
    pub fn extensions(&self) -> &'static [&'static str] {
        match &self.kind {
            InputKind::Neutral { descriptor } => descriptor.input_extensions(),
            InputKind::Native { native, .. } => native.input_extensions(),
        }
    }

    pub(crate) fn scan(
        &self,
        input: View<'_>,
        budget: &cadmpeg_core::scan::ScanBudget<'_>,
    ) -> cadmpeg_core::scan::DesignScan {
        if let InputKind::Native { native, .. } = &self.kind {
            return native.scan_with_budget(input, budget);
        }
        crate::descriptors::no_design_scan(self.format_id().as_str(), budget)
    }

    /// Decoder and inspector implementation for a native format.
    pub fn codec(&self) -> Option<&dyn Codec> {
        match &self.kind {
            InputKind::Neutral { .. } => None,
            InputKind::Native { codec, .. } => Some(codec.as_ref()),
        }
    }
}

/// A strongest-confidence tie between at least two candidate formats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AmbiguousDetection {
    confidence: Confidence,
    candidates: Vec<FormatId>,
}

impl AmbiguousDetection {
    fn from_tie(
        confidence: Confidence,
        first: FormatId,
        second: FormatId,
        rest: impl Iterator<Item = FormatId>,
    ) -> Self {
        Self {
            confidence,
            candidates: [first, second].into_iter().chain(rest).collect(),
        }
    }

    /// Returns the confidence shared by the candidates.
    pub const fn confidence(&self) -> Confidence {
        self.confidence
    }

    /// Returns candidate format ids in catalog order.
    pub fn candidates(&self) -> &[FormatId] {
        &self.candidates
    }
}

/// Result of content-based detection.
///
/// A detected candidate carries its codec directly: only descriptors that
/// have one take part in detection, so a detection without a codec cannot
/// be expressed.
pub enum DetectionOutcome<'a> {
    /// No decoder recognized the prefix.
    None,
    /// One codec won by confidence.
    Detected {
        /// Winning codec.
        codec: &'a dyn Codec,
        /// Winning confidence.
        confidence: Confidence,
    },
    /// Multiple codecs tied at the strongest confidence.
    Ambiguous(AmbiguousDetection),
}

impl<'a> DetectionOutcome<'a> {
    /// The source that this outcome selects, or `none` where it selects none.
    fn resolved_or(
        self,
        none: Result<ResolvedSource<'a>, ResolveSourceError>,
    ) -> Result<ResolvedSource<'a>, ResolveSourceError> {
        match self {
            Self::None => none,
            Self::Detected { codec, confidence } => Ok(ResolvedSource::Native {
                codec,
                selection: Selection::Detected { confidence },
            }),
            Self::Ambiguous(tie) => Err(ResolveSourceError::Ambiguous(tie)),
        }
    }
}

/// How a native codec was selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selection {
    /// Content detection named the codec at this confidence.
    Detected {
        /// Detection confidence of the byte prefix.
        confidence: Confidence,
    },
    /// The caller forced the codec; no detection ran.
    Forced,
}

/// Resolved input after forced selection or content detection.
pub enum ResolvedSource<'a> {
    /// A native codec will decode or inspect the file.
    Native {
        /// Selected codec.
        codec: &'a dyn Codec,
        /// How the codec was selected.
        selection: Selection,
    },
    /// No native codec selected; the caller may parse CADIR JSON.
    Cadir,
    /// No native codec recognized the bytes, and they do not begin as CADIR.
    Unrecognized,
}

/// Failure resolving an input source.
///
/// Each message states the fact and nothing else. The remedy is the caller's:
/// a CLI names its own override flag, and an embedder has no flag to name.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ResolveSourceError {
    /// Detection resource or codec refusal.
    #[error(transparent)]
    Codec(#[from] CodecError),
    /// The forced native descriptor is absent from this catalog.
    #[error("forced input format {0} is not in this catalog")]
    Unregistered(FormatId),
    /// Multiple codecs tied at the strongest confidence.
    #[error(
        "ambiguous {confidence}-confidence input format: {names}",
        confidence = .0.confidence(),
        names = .0.candidates().iter().map(|id| id.as_str()).collect::<Vec<_>>().join(", "),
    )]
    Ambiguous(AmbiguousDetection),
}

const fn every_descriptor_states_an_extension() -> bool {
    let descriptors = crate::descriptors::FORMAT_DESCRIPTORS;
    let mut index = 0_usize;
    while index < descriptors.len() {
        if descriptors[index].input_extensions().is_empty() {
            return false;
        }
        let Some(next) = index.checked_add(1_usize) else {
            return false;
        };
        index = next;
    }
    true
}

const _: () = assert!(every_descriptor_states_an_extension());

/// Source detection and codec lookup.
pub struct InputCatalog {
    descriptors: Vec<InputDescriptor>,
}

impl InputCatalog {
    /// Creates a catalog containing every input format shipped with the CLI.
    pub fn with_builtins() -> Self {
        Self {
            descriptors: crate::descriptors::FORMAT_DESCRIPTORS
                .iter()
                .map(|descriptor| InputDescriptor {
                    kind: match &descriptor.kind {
                        crate::descriptors::FormatKind::Neutral { .. } => {
                            InputKind::Neutral { descriptor }
                        }
                        #[cfg(feature = "_codec")]
                        crate::descriptors::FormatKind::Native(native) => InputKind::Native {
                            native,
                            codec: (native.decoder)(),
                        },
                    },
                })
                .collect(),
        }
    }

    fn ranked(
        &self,
        judge: impl Fn(&dyn Codec) -> Result<Confidence, CodecError>,
    ) -> Result<Vec<(&dyn Codec, Confidence)>, CodecError> {
        let mut matches = Vec::new();
        for descriptor in &self.descriptors {
            let Some(codec) = descriptor.codec() else {
                continue;
            };
            let confidence = match judge(codec) {
                Ok(confidence) => confidence,
                Err(error @ (CodecError::Io(_) | CodecError::ResourceLimit(_))) => {
                    return Err(error)
                }
                Err(_) => Confidence::No,
            };
            if confidence > Confidence::No {
                matches.push((codec, confidence));
            }
        }
        matches.sort_by(|(_, left), (_, right)| right.cmp(left));
        Ok(matches)
    }

    /// Every descriptor whose codec gives `prefix` more than
    /// [`Confidence::No`], strongest first and in catalog order within a tier.
    ///
    /// The whole candidate set, not the winner. `detect` keeps only the
    /// strongest candidate or tied candidates because loading and inspection
    /// need one resolution tier. The detected outcome retains a strongest-tier
    /// ambiguity.
    pub fn candidates(
        &self,
        ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Vec<(&dyn Codec, Confidence)>, CodecError> {
        self.ranked(|codec| codec.detect(ctx, prefix))
    }

    /// Detects a format without hiding equal-confidence ambiguity.
    pub fn detect(
        &self,
        ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<DetectionOutcome<'_>, CodecError> {
        Ok(outcome(self.candidates(ctx, prefix)?))
    }

    /// Detects a format from a whole source, with the same ranking and tie
    /// rules as [`InputCatalog::detect`].
    pub fn detect_whole(
        &self,
        ctx: &DecodeContext<'_>,
        input: WholeInput<'_>,
    ) -> Result<DetectionOutcome<'_>, CodecError> {
        Ok(outcome(
            self.ranked(|codec| codec.detect_whole(ctx, input))?,
        ))
    }

    /// Every registered input format, in catalog order.
    pub fn descriptors(&self) -> impl Iterator<Item = &InputDescriptor> {
        self.descriptors.iter()
    }

    /// Resolves seekable source evidence beyond the leading window when needed.
    /// ZIP directory evidence is acquired without reading member payloads. Where
    /// the directory settles no format, the first bytes of each member can. The
    /// original source position and prefix remain available for input completion.
    /// When nothing is recognized and the prefix holds the whole source, every
    /// codec judges the whole source once more.
    pub fn resolve_seekable_source<'a>(
        &'a self,
        ctx: &DecodeContext<'_>,
        prefix: View<'_>,
        source: &mut dyn cadmpeg_core::ReadSeek,
        forced: Option<ForcedInput>,
    ) -> Result<ResolvedSource<'a>, ResolveSourceError> {
        let resolved = self.resolve_with_archive_probe(ctx, prefix, source, forced);
        if forced.is_some() || !matches!(resolved, Ok(ResolvedSource::Unrecognized)) {
            return resolved;
        }
        let Some(whole) = WholeInput::of_source(prefix, source)? else {
            return resolved;
        };
        self.detect_whole(ctx, whole)?.resolved_or(resolved)
    }

    fn resolve_with_archive_probe<'a>(
        &'a self,
        ctx: &DecodeContext<'_>,
        prefix: View<'_>,
        source: &mut dyn cadmpeg_core::ReadSeek,
        forced: Option<ForcedInput>,
    ) -> Result<ResolvedSource<'a>, ResolveSourceError> {
        let initial = self.resolve_source(ctx, prefix, forced);
        if forced.is_some() || is_proven(&initial) {
            return initial;
        }
        let image = match cadmpeg_container::ArchiveSnapshot::detection_image(ctx, source) {
            Ok(image) => image,
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error.into()),
            Err(_) => return initial,
        };
        let Some(image) = image else {
            return initial;
        };
        let resolved = match self.resolve_source(ctx, View::over_retained(&image), None) {
            Ok(ResolvedSource::Unrecognized) => initial,
            resolved => resolved,
        };
        if is_proven(&resolved) {
            return resolved;
        }
        let mut claims = Vec::new();
        let searched =
            cadmpeg_container::ArchiveSnapshot::source_has_member(ctx, source, |name, start| {
                claims.extend(
                    self.descriptors
                        .iter()
                        .filter_map(InputDescriptor::codec)
                        .filter(|codec| codec.is_package_member(name, start))
                        .map(|codec| (codec, Confidence::Medium)),
                );
                !claims.is_empty()
            });
        match searched {
            Err(error @ CodecError::ResourceLimit(_)) => Err(error.into()),
            Err(_) => resolved,
            Ok(_) => outcome(claims).resolved_or(resolved),
        }
    }

    /// Resolves a forced format or content detection into a source selection.
    ///
    /// Resolves the shared inspect/load source selection. CADIR is selected only
    /// when the prefix begins as a JSON object; unmatched non-JSON stays unrecognized.
    pub fn resolve_source<'a>(
        &'a self,
        ctx: &DecodeContext<'_>,
        prefix: View<'_>,
        forced: Option<ForcedInput>,
    ) -> Result<ResolvedSource<'a>, ResolveSourceError> {
        match forced {
            Some(ForcedInput::Codec(native)) => {
                let codec = self
                    .descriptors
                    .iter()
                    .find_map(|input| match &input.kind {
                        InputKind::Native {
                            native: candidate,
                            codec,
                        } if std::ptr::eq(*candidate, native) => Some(codec.as_ref()),
                        InputKind::Neutral { .. } | InputKind::Native { .. } => None,
                    })
                    .ok_or(ResolveSourceError::Unregistered(native.id()))?;
                Ok(ResolvedSource::Native {
                    codec,
                    selection: Selection::Forced,
                })
            }
            Some(ForcedInput::Cadir) => Ok(ResolvedSource::Cadir),
            None => {
                self.detect(ctx, prefix)?
                    .resolved_or(Ok(if is_cadir_prefix(prefix.window()) {
                        ResolvedSource::Cadir
                    } else {
                        ResolvedSource::Unrecognized
                    }))
            }
        }
    }
}

/// Whether evidence stronger than a bare container signature settled `resolved`.
fn is_proven(resolved: &Result<ResolvedSource<'_>, ResolveSourceError>) -> bool {
    match resolved {
        Ok(ResolvedSource::Unrecognized) => false,
        Ok(ResolvedSource::Native {
            selection: Selection::Detected { confidence },
            ..
        }) => *confidence > Confidence::Low,
        Err(ResolveSourceError::Ambiguous(tie)) => tie.confidence() > Confidence::Low,
        _ => true,
    }
}

fn outcome(mut matches: Vec<(&dyn Codec, Confidence)>) -> DetectionOutcome<'_> {
    let Some(best_confidence) = matches.iter().map(|(_, confidence)| *confidence).max() else {
        return DetectionOutcome::None;
    };
    matches.retain(|(_, confidence)| *confidence == best_confidence);
    match matches.as_slice() {
        [] => DetectionOutcome::None,
        [(codec, _)] => DetectionOutcome::Detected {
            codec: *codec,
            confidence: best_confidence,
        },
        [(first, _), (second, _), rest @ ..] => {
            DetectionOutcome::Ambiguous(AmbiguousDetection::from_tie(
                best_confidence,
                first.id(),
                second.id(),
                rest.iter().map(|(codec, _)| codec.id()),
            ))
        }
    }
}

/// Whether a byte prefix begins as a CADIR JSON object.
///
/// Accepts UTF-8 BOM and ASCII whitespace before the opening object delimiter.
pub(crate) fn is_cadir_prefix(prefix: &[u8]) -> bool {
    let prefix = prefix.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(prefix);
    prefix.iter().find(|byte| !byte.is_ascii_whitespace()) == Some(&b'{')
}

#[cfg(test)]
mod tests {
    mod seekable;
    use super::{InputCatalog, ResolvedSource};
    use crate::descriptors::ForcedInput;

    fn resolve<'a>(
        catalog: &'a InputCatalog,
        prefix: &[u8],
        forced: Option<ForcedInput>,
    ) -> Result<ResolvedSource<'a>, super::ResolveSourceError> {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, root) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            prefix,
            &arena,
            &cadmpeg_core::decode::DecodePolicy::default(),
        )
        .expect("root");
        let result = catalog.resolve_source(&ctx, root, forced);
        ctx.finish_session().expect("session");
        result
    }

    #[cfg(feature = "_codec")]
    #[allow(dead_code)] // A build can hold only codecs whose tests are elsewhere.
    #[track_caller]
    fn registered_descriptor<'a>(
        catalog: &'a InputCatalog,
        format: &str,
        extensions: &[&str],
    ) -> &'a super::InputDescriptor {
        let descriptor = catalog
            .descriptors()
            .find(|descriptor| descriptor.format_id().as_str() == format)
            .unwrap_or_else(|| panic!("the {format} descriptor exists"));
        assert_eq!(descriptor.extensions(), extensions);
        descriptor
    }

    #[cfg(feature = "_codec")]
    #[allow(dead_code)] // A build can hold only codecs whose tests are elsewhere.
    #[track_caller]
    fn assert_detected_as(catalog: &InputCatalog, source: &[u8], format: &str) {
        let ResolvedSource::Native { codec, selection } =
            resolve(catalog, source, None).expect("detection")
        else {
            panic!("a {format} source resolves to a native codec");
        };
        assert_eq!(codec.id().as_str(), format);
        assert_eq!(
            selection,
            super::Selection::Detected {
                confidence: cadmpeg_ir::codec::Confidence::High
            }
        );
    }

    #[cfg(all(feature = "fcstd", feature = "f3d"))]
    #[test]
    fn markerless_zip_is_explicitly_ambiguous() {
        use super::DetectionOutcome;
        use cadmpeg_ir::codec::Confidence;

        let catalog = InputCatalog::with_builtins();
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, root) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            b"PK\x03\x04 markerless",
            &arena,
            &cadmpeg_core::decode::DecodePolicy::default(),
        )
        .expect("root");
        let DetectionOutcome::Ambiguous(tie) = catalog.detect(&ctx, root).expect("detect") else {
            panic!("markerless ZIP must remain ambiguous");
        };
        assert_eq!(tie.confidence(), Confidence::Low);
        let mut expected = vec!["fcstd", "f3d"];
        if cfg!(feature = "step") {
            expected.push("step");
        }
        if cfg!(feature = "pvz") {
            expected.push("pvz");
        }
        if cfg!(feature = "onshape") {
            expected.push("onshape");
        }
        if cfg!(feature = "solidcraft") {
            expected.push("solidcraft");
        }
        if cfg!(feature = "shapr3d") {
            expected.push("shapr3d");
        }
        if cfg!(feature = "3dxml") {
            expected.push("3dxml");
        }
        if cfg!(feature = "scdoc") {
            expected.push("scdoc");
        }
        if cfg!(feature = "ifc") {
            expected.push("ifc");
        }
        if cfg!(feature = "dwf") {
            expected.push("dwf");
        }
        if cfg!(feature = "cocreate") {
            expected.push("cocreate");
        }
        if cfg!(feature = "kompas") {
            expected.push("kompas");
        }
        if cfg!(feature = "topsolid") {
            expected.push("topsolid");
        }
        expected.sort_unstable();
        assert_eq!(
            tie.candidates()
                .iter()
                .map(|id| id.as_str())
                .collect::<Vec<_>>(),
            expected
        );
    }

    #[cfg(all(feature = "fcstd", feature = "f3d"))]
    #[test]
    fn one_codecs_detection_error_leaves_the_other_codecs_judging() {
        use cadmpeg_core::CodecError;
        use cadmpeg_ir::codec::Confidence;

        let catalog = InputCatalog::with_builtins();
        let ranked = catalog
            .ranked(|codec| match codec.id().as_str() {
                "fcstd" => Err(CodecError::malformed("truncated archive directory")),
                "f3d" => Ok(Confidence::High),
                _ => Ok(Confidence::No),
            })
            .expect("a malformed judgement is no match");
        assert_eq!(
            ranked
                .iter()
                .map(|(codec, confidence)| (codec.id(), *confidence))
                .collect::<Vec<_>>(),
            [(cadmpeg_ir::format_id!("f3d"), Confidence::High)]
        );
    }

    #[cfg(feature = "fcstd")]
    #[test]
    fn an_io_or_resource_error_in_detection_ends_detection() {
        use cadmpeg_core::decode::{LimitScope, ResourceDimension, ResourceLimit};
        use cadmpeg_core::CodecError;

        let catalog = InputCatalog::with_builtins();
        let error = catalog
            .ranked(|_| Err(CodecError::Io(std::io::Error::other("source closed"))))
            .err()
            .expect("I/O ends detection");
        assert!(matches!(error, CodecError::Io(_)));
        let limit =
            ResourceLimit::budget_exceeded(ResourceDimension::InputBytes, 4, 4, 1, "detect")
                .with_scope(LimitScope::Session);
        let error = catalog
            .ranked(|_| Err(CodecError::ResourceLimit(limit)))
            .err()
            .expect("a resource ceiling ends detection");
        assert!(matches!(error, CodecError::ResourceLimit(found) if found == limit));
    }

    #[cfg(feature = "shapr3d")]
    #[test]
    fn shapr3d_is_registered_as_a_read_only_codec() {
        let catalog = InputCatalog::with_builtins();
        let descriptor = registered_descriptor(&catalog, "shapr3d", &["shapr"]);
        assert!(descriptor.codec().is_some());
        assert!(crate::Format::from_name("shapr3d")
            .expect("registry loads")
            .is_none());
    }

    #[cfg(feature = "vwx")]
    #[test]
    fn vwx_is_registered_as_a_read_only_codec() {
        let catalog = InputCatalog::with_builtins();
        let descriptor = registered_descriptor(&catalog, "vwx", &["vwx"]);
        assert!(descriptor.codec().is_some());
        assert!(crate::Format::from_name("vwx")
            .expect("registry loads")
            .is_none());
    }

    #[cfg(feature = "3dxml")]
    #[test]
    fn a_3dxml_source_resolves_to_the_read_only_3dxml_codec() {
        use cadmpeg_test_support::zip_fixture::{archive, RawEntry};

        let catalog = InputCatalog::with_builtins();
        registered_descriptor(&catalog, "3dxml", &["3dxml"]);
        assert!(crate::Format::from_name("3dxml")
            .expect("registry loads")
            .is_none());

        let package = archive(&[
            RawEntry::stored(
                "Manifest.xml",
                b"<?xml version=\"1.0\"?><Manifest><Root>Part.3dxml</Root></Manifest>",
            ),
            RawEntry::stored(
                "Part.3dxml",
                b"<Model_3dxml xmlns=\"http://www.3ds.com/xsd/3DXML\"/>",
            ),
        ]);
        assert_detected_as(&catalog, &package, "3dxml");

        let authored_package = archive(&[
            RawEntry::stored(
                "Manifest.xml",
                b"<?xml version=\"1.0\"?><Manifest><Root>Asm.3dxml</Root><WithAuthoringData>true</WithAuthoringData></Manifest>",
            ),
            RawEntry::stored(
                "Asm.3dxml",
                b"<Model_3dxml xmlns=\"http://www.3ds.com/xsd/3DXML\"><ProductStructure root=\"1\"><Reference3D id=\"1\" name=\"Asm\"/></ProductStructure></Model_3dxml>",
            ),
            RawEntry::stored("Part.CATPart", b"V5_CFV2\x00part"),
        ]);
        assert_detected_as(&catalog, &authored_package, "3dxml");

        assert_detected_as(
            &catalog,
            b"<?xml version=\"1.0\"?><Model_3dxml xmlns=\"http://www.3ds.com/xsd/3DXML\"/>",
            "3dxml",
        );

        #[cfg(feature = "catia")]
        {
            use cadmpeg_ir::codec::DecodeOptions;
            use std::io::Cursor;

            let word = |value: usize| u32::try_from(value).expect("fixture").to_be_bytes();
            let mut briefcase = b"V5_CFV4\0".to_vec();
            briefcase.resize(16, 0);
            let mut directory = b"CATIA_V5 CB0001\0".to_vec();
            let streams: [(&str, &[u8]); 3] = [
                ("File_1", b"not-a-catpart"),
                (
                    "Section1",
                    br#"<TOSIDENTRIES><TOSIDENTRY PLMComponentId="0" FileName="File_1"><STREAMDESCRIPTOR TypeLate="CATPart"/></TOSIDENTRY></TOSIDENTRIES>"#,
                ),
                (
                    "Section1",
                    br#"<PLMCOMPONENTS><PLMCOMPONENT PLMID="0"><ATTRIBUTE Name="PLM_ExternalID" Value="3sh-one"/></PLMCOMPONENT></PLMCOMPONENTS>"#,
                ),
            ];
            for (name, stored) in streams {
                let offset = briefcase.len();
                briefcase.extend_from_slice(stored);
                let units: Vec<u8> = name
                    .encode_utf16()
                    .chain([0])
                    .flat_map(u16::to_be_bytes)
                    .collect();
                directory
                    .extend_from_slice(&u16::try_from(units.len()).expect("fixture").to_be_bytes());
                directory.extend_from_slice(&units);
                let mut record = [0_u8; 110];
                record[..4].copy_from_slice(&word(0x6a));
                record[8..10].copy_from_slice(&2_u16.to_be_bytes());
                record[14..18].copy_from_slice(&word(stored.len()));
                record[82..86].copy_from_slice(&word(1));
                record[86..90].copy_from_slice(&word(offset));
                record[90..94].copy_from_slice(&word(stored.len()));
                directory.extend_from_slice(&record);
            }
            let offset = briefcase.len();
            briefcase[8..12].copy_from_slice(&word(offset));
            briefcase[12..16].copy_from_slice(&word(directory.len()));
            briefcase.extend_from_slice(&directory);

            let pkg = archive(&[
                RawEntry::stored(
                    "Manifest.xml",
                    b"<Manifest><Root>P.3dxml</Root><WithAuthoringData>true</WithAuthoringData></Manifest>",
                ),
                RawEntry::stored(
                    "P.3dxml",
                    br#"<?xml version="1.0"?><Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML"><ProductStructure root="1"><Reference3D id="1" name="Root"/><ReferenceRep id="2" format="TESSELLATED" associatedFile="urn:3DXML:One.3DRep"><PLM_ExternalID>3sh-one</PLM_ExternalID></ReferenceRep><InstanceRep id="3"><IsAggregatedBy>1</IsAggregatedBy><IsInstanceOf>2</IsInstanceOf></InstanceRep></ProductStructure></Model_3dxml>"#,
                ),
                RawEntry::stored("Data.PLMBriefcase", &briefcase),
            ]);
            let codec = registered_descriptor(&catalog, "3dxml", &["3dxml"])
                .codec()
                .expect("3dxml codec");
            let result = codec
                .decode(&mut Cursor::new(pkg), &DecodeOptions::default())
                .expect("decode");
            assert!(result
                .report()
                .losses
                .iter()
                .all(|note| !note.message.contains("has no CATIA reader")));
            assert!(result
                .report()
                .losses
                .iter()
                .any(|note| note.message.contains("was not decoded:")));
        }

        #[cfg(feature = "pvz")]
        {
            let pvz_package = archive(&[
                RawEntry::stored(
                    "model.pvs",
                    br#"<PV_FILE type="PVS" version="0302"><section_structure/></PV_FILE>"#,
                ),
                RawEntry::stored("model.ol", b"OL\x00synthetic"),
            ]);
            assert_detected_as(&catalog, &pvz_package, "pvz");
        }
    }

    #[cfg(feature = "dwf")]
    #[test]
    fn dwf_sources_resolve_and_disambiguate_against_other_zip_codecs() {
        use cadmpeg_test_support::zip_fixture::{archive, RawEntry};

        let catalog = InputCatalog::with_builtins();
        registered_descriptor(&catalog, "dwf", &["dwf", "dwfx"]);
        assert!(crate::Format::from_name("dwf")
            .expect("registry loads")
            .is_none());
        assert!(crate::Format::from_name("dwfx")
            .expect("registry loads")
            .is_none());

        assert_detected_as(&catalog, b"(DWF V00.55)(Title 'Plan')(EndOfDWF)", "dwf");

        let v6_unprefixed = archive(&[
            RawEntry::stored(
                "manifest.xml",
                br#"<?xml version="1.0"?><dwf:Manifest version="6.0" xmlns:dwf="http://schemas.autodesk.com/dwf/2003/manifest"><dwf:Sections/></dwf:Manifest>"#,
            ),
            RawEntry::stored(
                "com.autodesk.dwf.eModel_01/model.w3d",
                b";; HSF V10.00 \nZpayload",
            ),
        ]);
        assert_detected_as(&catalog, &v6_unprefixed, "dwf");

        let mut v6_prefixed = b"(DWF V06.00)".to_vec();
        v6_prefixed.extend_from_slice(&v6_unprefixed);
        assert_detected_as(&catalog, &v6_prefixed, "dwf");

        let dwfx = archive(&[
            RawEntry::stored(
                "[Content_Types].xml",
                br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="w3d" ContentType="application/x-w3d"/></Types>"#,
            ),
            RawEntry::stored(
                "_rels/.rels",
                br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.autodesk.com/dwfx/2007/relationships/documentsequence" Target="/dwf/documents/1/documentSequence.ds"/></Relationships>"#,
            ),
            RawEntry::stored(
                "dwf/documents/1/manifest.xml",
                br#"<dwf:Manifest version="6.01" xmlns:dwf="http://schemas.autodesk.com/dwf/2003/manifest"/>"#,
            ),
        ]);
        assert_detected_as(&catalog, &dwfx, "dwf");
    }

    #[cfg(feature = "qif")]
    #[test]
    fn a_qif_source_resolves_to_the_qif_codec() {
        let catalog = InputCatalog::with_builtins();
        registered_descriptor(&catalog, "qif", &["qif"]);
        assert_eq!(
            crate::Format::from_name("qif").expect("registry loads"),
            Some(crate::Format::Qif)
        );

        assert_detected_as(
            &catalog,
            b"<?xml version=\"1.0\" encoding=\"UTF-8\"?><QIFDocument xmlns=\"http://qifstandards.org/xsd/qif3\" versionQIF=\"3.0.0\"/>",
            "qif",
        );
        assert_detected_as(
            &catalog,
            b"\xef\xbb\xbf<!-- qif --><qif:QIFDocument xmlns:qif=\"http://qifstandards.org/xsd/qif3\" versionQIF=\"3.0.0\"/>",
            "qif",
        );
        assert!(matches!(
            resolve(
                &catalog,
                b"<?xml version=\"1.0\"?><widget xmlns=\"http://example.com/ns\"/>",
                None
            )
            .expect("non-qif xml"),
            ResolvedSource::Unrecognized
        ));
    }

    #[cfg(feature = "fbx")]
    #[test]
    fn fbx_sources_resolve_and_disambiguate_against_other_codecs() {
        let catalog = InputCatalog::with_builtins();
        registered_descriptor(&catalog, "fbx", &["fbx"]);
        assert!(crate::Format::from_name("fbx")
            .expect("registry loads")
            .is_none());

        let mut fbx_binary = b"Kaydara FBX Binary  \x00\x1a\x00".to_vec();
        fbx_binary.extend_from_slice(&7400_u32.to_le_bytes());
        fbx_binary.extend_from_slice(&[0_u8; 13]);
        assert_detected_as(&catalog, &fbx_binary, "fbx");

        let fbx_ascii = b"; FBX 7.4.0 project file\nFBXHeaderExtension: {\n\tFBXHeaderVersion: 1003\n\tFBXVersion: 7400\n}\nObjects: {\n}\n";
        assert_detected_as(&catalog, fbx_ascii, "fbx");

        #[cfg(feature = "usd")]
        {
            let usda = b"#usda 1.0\n(\n    metersPerUnit = 0.001\n)\ndef Xform \"World\" {}\n";
            assert_detected_as(&catalog, usda, "usd");
        }
    }

    #[cfg(feature = "vda")]
    #[test]
    fn vda_sources_resolve_and_disambiguate_against_other_ascii_codecs() {
        let catalog = InputCatalog::with_builtins();
        registered_descriptor(&catalog, "vda", &["vda"]);
        assert!(crate::Format::from_name("vda")
            .expect("registry loads")
            .is_none());
        assert!(crate::Format::from_name("vdafs")
            .expect("registry loads")
            .is_none());

        let vda_v1 = b"\
H1      = HEADER / 2                                                    00000010\n\
VDA-FS 1.0 REGISTRY TEST                                                00000020\n\
AUTHOR = TEST                                                           00000030\n\
P1      = POINT / 0.0, 0.0, 0.0                                         00000040\n\
END                                                                     00000050\n";
        assert_detected_as(&catalog, vda_v1, "vda");

        #[cfg(feature = "iges")]
        {
            let iges = concat!(
                "                                                                        S      1\n",
                "1H,,1H;,4Htest,8Htest.igs,4Hnone,4Hnone,32,38,6,308,15,,1.0,2,2HMM,1,   G      1\n",
                "0.01,100.0,4Hnone,4Hnone,11,0,15H20260101.000000;                       G      2\n",
                "     116       1       0       0       0       0       0       000000000D      1\n",
                "     116       0       0       1       0                               0D      2\n",
                "116,0.0,0.0,0.0,0;                                                     1P      1\n",
                "S      1G      2D      2P      1                                        T      1\n",
            );
            assert_detected_as(&catalog, iges.as_bytes(), "iges");
        }
    }

    #[cfg(feature = "skp")]
    #[test]
    fn skp_is_registered_as_a_read_only_codec() {
        let catalog = InputCatalog::with_builtins();
        let descriptor = registered_descriptor(&catalog, "skp", &["skp", "skb"]);
        assert!(descriptor.codec().is_some());
        assert!(crate::Format::from_name("skp")
            .expect("registry loads")
            .is_none());
        assert!(crate::Format::from_name("sketchup")
            .expect("registry loads")
            .is_none());
    }

    #[cfg(feature = "prc")]
    #[test]
    fn prc_is_registered_as_a_read_only_codec() {
        let catalog = InputCatalog::with_builtins();
        let descriptor = registered_descriptor(&catalog, "prc", &["prc", "pdf"]);
        assert!(descriptor.codec().is_some());
        assert!(crate::Format::from_name("prc")
            .expect("registry loads")
            .is_none());
    }

    #[cfg(feature = "jt")]
    #[test]
    fn jt_is_registered_as_a_read_only_codec() {
        let catalog = InputCatalog::with_builtins();
        let descriptor = registered_descriptor(&catalog, "jt", &["jt"]);
        assert!(descriptor.codec().is_some());
        assert!(crate::Format::from_name("jt")
            .expect("registry loads")
            .is_none());
    }

    #[cfg(feature = "dwg")]
    #[test]
    fn dwg_is_registered_as_a_read_only_codec() {
        let catalog = InputCatalog::with_builtins();
        let descriptor = registered_descriptor(&catalog, "dwg", &["dwg"]);
        assert!(descriptor.codec().is_some());
        assert!(crate::Format::from_name("dwg")
            .expect("registry loads")
            .is_none());
    }

    #[cfg(feature = "zw3d")]
    #[test]
    fn zw3d_is_registered_as_a_read_only_codec() {
        let catalog = InputCatalog::with_builtins();
        let descriptor = registered_descriptor(&catalog, "zw3d", &["z3", "z3prt", "z3asm"]);
        assert!(descriptor.codec().is_some());
        assert!(crate::Format::from_name("zw3d")
            .expect("registry loads")
            .is_none());
    }

    #[cfg(feature = "plasticity")]
    #[test]
    fn plasticity_is_registered_as_a_read_only_codec() {
        let catalog = InputCatalog::with_builtins();
        let descriptor = registered_descriptor(&catalog, "plasticity", &["plasticity"]);
        assert!(descriptor.codec().is_some());
        assert!(crate::Format::from_name("plasticity")
            .expect("registry loads")
            .is_none());
    }

    #[cfg(feature = "dgn")]
    #[test]
    fn dgn_is_registered_as_a_read_only_codec() {
        let catalog = InputCatalog::with_builtins();
        let descriptor = registered_descriptor(&catalog, "dgn", &["dgn"]);
        assert!(descriptor.codec().is_some());
        assert!(crate::Format::from_name("dgn")
            .expect("registry loads")
            .is_none());
    }

    #[cfg(feature = "edrawings")]
    #[test]
    fn an_edrawings_package_resolves_to_the_read_only_edrawings_codec() {
        use cadmpeg_test_support::zip_fixture::{archive, RawEntry};

        let catalog = InputCatalog::with_builtins();
        registered_descriptor(&catalog, "edrawings", &["easm", "edrw", "eprt"]);

        let package = archive(&[
            RawEntry::stored(
                "eModel",
                b";; HSF V19.10\x20
synthetic",
            ),
            RawEntry::stored("scene.xml", b"<SceneData/>"),
        ]);
        assert_detected_as(&catalog, &package, "edrawings");

        let mut prefixed = Vec::with_capacity(92 + package.len());
        prefixed.extend_from_slice(b"[\x01\x00\x00\x00\xbe\r2008+ archive");
        prefixed.extend_from_slice(&[0_u8; 68]);
        prefixed.extend_from_slice(&0x7fff_ffff_u32.to_le_bytes());
        prefixed.extend_from_slice(&package);
        assert_detected_as(&catalog, &prefixed, "edrawings");
        assert_detected_as(&catalog, b";; HSF V20.90 \nZ", "edrawings");
    }

    #[cfg(feature = "pvz")]
    #[test]
    fn a_signed_pvz_package_resolves_to_the_read_only_pvz_codec() {
        use cadmpeg_test_support::zip_fixture::{archive, RawEntry};

        let catalog = InputCatalog::with_builtins();
        registered_descriptor(&catalog, "pvz", &["pvz"]);
        assert_eq!(
            crate::Format::from_name("pvz").expect("embedded registry loads"),
            None
        );

        let package = archive(&[
            RawEntry::stored("model.pvs", b"PV-PVS0304\0structure"),
            RawEntry::stored("model.ol", b"DIV-OL09BL\0geometry"),
        ]);
        assert_detected_as(&catalog, &package, "pvz");
    }

    #[cfg(all(feature = "creo", feature = "solidedge"))]
    #[test]
    fn creo_and_solidedge_disambiguate_shared_asm_extension_by_content() {
        use cadmpeg_test_support::bytes::{put_u16, put_u32};
        use cadmpeg_test_support::compound::{compound_fixture, directory_entry};

        let catalog = InputCatalog::with_builtins();
        registered_descriptor(&catalog, "creo", &["prt", "asm", "drw"]);
        registered_descriptor(&catalog, "solidedge", &["par", "psm", "asm", "dft"]);

        assert_detected_as(
            &catalog,
            b"#UGC:2 ASSEMBLY 2033 1760 805\n#-END_OF_UGC_HEADER\n",
            "creo",
        );
        assert_detected_as(
            &catalog,
            b"#UGC:2 DRAWING 2033 1760 805\n#-END_OF_UGC_HEADER\n",
            "creo",
        );

        let mut se_asm = compound_fixture();
        let dir = &mut se_asm[512..1024];
        // Solid Edge assembly root CLSID {00c6bf00-483b-11ce-951a-08003601be52}.
        let clsid: [u8; 16] = [
            0x00, 0xbf, 0xc6, 0x00, 0x3b, 0x48, 0xce, 0x11, 0x95, 0x1a, 0x08, 0x00, 0x36, 0x01,
            0xbe, 0x52,
        ];
        dir[80..96].copy_from_slice(&clsid);
        directory_entry(dir, 1, "PSMroots", 2, 0xffff_ffff, 1, 4096);
        put_u32(dir, 128 + 72, 2);
        directory_entry(dir, 2, "JSitesList", 2, 0xffff_ffff, 0xffff_fffe, 0);
        put_u16(&mut se_asm, 26, 3);
        assert_detected_as(&catalog, &se_asm, "solidedge");
    }

    #[cfg(feature = "rvt")]
    #[test]
    fn rvt_is_registered_as_a_read_only_codec() {
        use cadmpeg_test_support::bytes::put_u32;
        use cadmpeg_test_support::compound::{compound_fixture, directory_entry};

        let catalog = InputCatalog::with_builtins();
        let descriptor = registered_descriptor(&catalog, "rvt", &["rvt", "rfa"]);
        assert!(descriptor.codec().is_some());
        assert!(crate::Format::from_name("rvt")
            .expect("registry loads")
            .is_none());
        assert!(crate::Format::is_known_name("revit").expect("registry loads"));
        assert!(crate::Format::is_known_name("rfa").expect("registry loads"));

        // A CFB carrying Revit root streams resolves uniquely to `rvt` without colliding
        // with other CFB codecs.
        let mut rvt_cfb = compound_fixture();
        let dir = &mut rvt_cfb[512..1024];
        directory_entry(dir, 1, "BasicFileInfo", 2, 0xffff_ffff, 1, 4096);
        put_u32(dir, 128 + 72, 2);
        directory_entry(dir, 2, "RevitPreview4.0", 2, 0xffff_ffff, 0xffff_fffe, 0);
        assert_detected_as(&catalog, &rvt_cfb, "rvt");
    }

    #[cfg(feature = "idx")]
    #[test]
    fn an_idx_document_resolves_to_the_read_only_idx_codec() {
        let catalog = InputCatalog::with_builtins();
        let descriptor = registered_descriptor(&catalog, "idx", &["idx"]);
        assert!(descriptor.codec().is_some());
        assert!(crate::Format::from_name("idx")
            .expect("registry loads")
            .is_none());
        assert_detected_as(
            &catalog,
            b"<?xml version=\"1.0\"?><foundation:EDMDDataSet xmlns:foundation=\"http://www.prostep.org/EDMD/Foundation\"><foundation:Header><foundation:Version>4.5</foundation:Version></foundation:Header></foundation:EDMDDataSet>",
            "idx",
        );
    }

    #[cfg(feature = "usd")]
    #[test]
    fn a_usda_layer_resolves_to_the_usd_codec() {
        let catalog = InputCatalog::with_builtins();
        registered_descriptor(&catalog, "usd", &["usd", "usda", "usdc", "usdz"]);
        assert_eq!(
            crate::Format::from_name("usd").expect("embedded registry loads"),
            Some(crate::Format::Usd)
        );
        assert_detected_as(&catalog, b"#usda 1.0\ndef Xform \"A\"\n{\n}\n", "usd");
    }

    #[cfg(feature = "svg")]
    #[test]
    fn an_svg_document_resolves_to_the_read_only_svg_codec() {
        let catalog = InputCatalog::with_builtins();
        registered_descriptor(&catalog, "svg", &["svg"]);
        assert!(crate::Format::from_name("svg")
            .expect("embedded registry loads")
            .is_none());
        assert_detected_as(
            &catalog,
            b"<?xml version=\"1.0\"?><svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10mm\" height=\"10mm\"/>",
            "svg",
        );
        assert!(matches!(
            resolve(
                &catalog,
                b"<?xml version=\"1.0\"?><UnknownDocument xmlns=\"urn:example:unknown\"/>",
                None
            )
            .expect("unknown xml must not match svg"),
            ResolvedSource::Unrecognized
        ));
        #[cfg(feature = "qif")]
        assert_detected_as(
            &catalog,
            b"<?xml version=\"1.0\"?><QIFDocument xmlns=\"http://qifstandards.org/xsd/qif3\"/>",
            "qif",
        );
        #[cfg(not(feature = "qif"))]
        assert!(matches!(
            resolve(
                &catalog,
                b"<?xml version=\"1.0\"?><QIFDocument xmlns=\"http://qifstandards.org/xsd/qif3\"/>",
                None
            )
            .expect("qif xml must not match svg"),
            ResolvedSource::Unrecognized
        ));
    }

    #[cfg(feature = "mjcf")]
    #[test]
    fn a_mujoco_model_resolves_to_the_mjcf_codec() {
        let catalog = InputCatalog::with_builtins();
        registered_descriptor(&catalog, "mjcf", &["mjcf", "xml"]);
        assert_eq!(
            crate::Format::from_name("mjcf").expect("registry loads"),
            Some(crate::Format::Mjcf)
        );
        assert_detected_as(&catalog, b"<mujoco model=\"arm\"/>", "mjcf");
    }

    #[cfg(feature = "urdf")]
    #[test]
    fn a_robot_model_resolves_to_the_urdf_codec() {
        let catalog = InputCatalog::with_builtins();
        registered_descriptor(&catalog, "urdf", &["urdf"]);
        assert_eq!(
            crate::Format::from_name("urdf").expect("registry loads"),
            Some(crate::Format::Urdf)
        );
        assert_detected_as(&catalog, b"<robot name=\"arm\"/>", "urdf");
    }

    #[cfg(feature = "xt")]
    #[test]
    fn parasolid_xmt_bin_and_xmt_txt_resolve_to_the_xt_codec() {
        let catalog = InputCatalog::with_builtins();
        registered_descriptor(&catalog, "xt", &["x_b", "x_t", "xmt_bin", "xmt_txt"]);
        assert_eq!(
            crate::Format::from_name("xt").expect("embedded registry loads"),
            Some(crate::Format::Xt)
        );
        assert_eq!(
            crate::Format::from_extension("xmt_bin"),
            Some(crate::Format::Xt)
        );
        assert_eq!(crate::Format::from_extension("xmt_txt"), None);
        assert_eq!(
            crate::Format::read_only_extension("xmt_txt"),
            Some(crate::Format::Xt)
        );

        let banner = concat!(
            "**ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz**************************\n",
            "**PARASOLID !\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~0123456789**************************\n",
        );
        let xmt_bin = format!(
            "{banner}**PART1;\nFORMAT=binary;GUISE=transmit;FILE=part.xmt_bin;\n\
             **PART2;\nSCH=SCH_999_13006;USFLD_SIZE=0;\n\
             **END_OF_HEADER*****************************************************************\nPS"
        );
        let xmt_txt = format!(
            "{banner}**PART1;\nFORMAT=text;GUISE=transmit;FILE=part.xmt_txt;\n\
             **PART2;\nSCH=SCH_999_13006;USFLD_SIZE=0;\n\
             **END_OF_HEADER*****************************************************************\nT"
        );
        assert_detected_as(&catalog, xmt_bin.as_bytes(), "xt");
        assert_detected_as(&catalog, xmt_txt.as_bytes(), "xt");
    }

    #[cfg(feature = "cocreate")]
    #[test]
    fn cocreate_sources_resolve_and_disambiguate_against_creo_and_zip_codecs() {
        use cadmpeg_test_support::zip_fixture::{archive, RawEntry};

        let catalog = InputCatalog::with_builtins();
        registered_descriptor(&catalog, "cocreate", &["pkg", "bdl", "sdpc", "sdac"]);
        assert!(crate::Format::from_name("cocreate")
            .expect("embedded registry loads")
            .is_none());

        assert_detected_as(
            &catalog,
            b"SD-Package 3.0\nproduct: Creo Elements/Direct Modeling 20.5\nunits: mm\n",
            "cocreate",
        );
        assert_detected_as(
            &catalog,
            b"SD-PartContent 4.2\nproduct: PESD SolidDesigner\nunits: mm\n",
            "cocreate",
        );
        assert_detected_as(
            &catalog,
            b"(SD-AssemblyContent 20.4)\n(:product \"Creo Elements/Direct Modeling\")\n",
            "cocreate",
        );

        let bundle_zip = archive(&[
            RawEntry::stored(
                "contents",
                b"contents\nproduct: Creo Elements/Direct Modeling 20.5\ntype: bundle\n",
            ),
            RawEntry::stored(
                "part.sdpc",
                b"SD-PartContent 4.2\nproduct: SolidDesigner\nunits: mm\n",
            ),
        ]);
        assert_detected_as(&catalog, &bundle_zip, "cocreate");

        #[cfg(feature = "creo")]
        {
            assert_detected_as(&catalog, b"#UGC:1 PART 100 200\n", "creo");
        }

        #[cfg(feature = "pvz")]
        {
            let pvz = archive(&[
                RawEntry::stored("model.pvs", b"PV-PVS0304\0"),
                RawEntry::stored("model.ol", b"DIV-OL09BL\0"),
            ]);
            assert_detected_as(&catalog, &pvz, "pvz");
        }

        assert!(matches!(
            resolve(&catalog, b"contents\nchapter 1: generic plain text\n", None)
                .expect("plain text must not match cocreate"),
            ResolvedSource::Unrecognized
        ));
    }

    #[test]
    fn resolve_source_shares_forced_and_detected_paths() {
        let catalog = InputCatalog::with_builtins();
        assert!(matches!(
            resolve(&catalog, b"", Some(ForcedInput::Cadir)).unwrap(),
            ResolvedSource::Cadir
        ));
        #[cfg(feature = "step")]
        {
            use super::Selection;

            let ResolvedSource::Native { codec, selection } = resolve(
                &catalog,
                b"",
                Some(
                    crate::forced_input("step")
                        .expect("embedded registry loads")
                        .expect("step is registered"),
                ),
            )
            .unwrap() else {
                panic!("forced step must resolve to native");
            };
            assert_eq!(codec.id(), cadmpeg_ir::format_id!("step"));
            assert_eq!(selection, Selection::Forced);
        }
    }

    #[cfg(feature = "step")]
    #[test]
    fn forced_descriptor_absent_from_catalog_returns_an_error() {
        use super::ResolveSourceError;

        let catalog = InputCatalog {
            descriptors: Vec::new(),
        };
        let forced = crate::forced_input("step")
            .expect("embedded registry loads")
            .expect("step is registered");
        assert!(matches!(resolve(&catalog, b"", Some(forced)),
            Err(ResolveSourceError::Unregistered(id)) if id == cadmpeg_ir::format_id!("step")));
    }

    #[cfg(feature = "nwd")]
    #[test]
    fn nwd_sources_resolve_and_disambiguate_against_other_codecs() {
        use cadmpeg_test_support::bytes::put_u32;
        use cadmpeg_test_support::compound::{compound_fixture, directory_entry};

        let catalog = InputCatalog::with_builtins();
        let descriptor = registered_descriptor(&catalog, "nwd", &["nwd", "nwc"]);
        assert!(descriptor.codec().is_some());
        assert!(crate::Format::from_name("nwd")
            .expect("registry loads")
            .is_none());
        assert!(crate::Format::is_known_name("navisworks").expect("registry loads"));
        assert!(crate::Format::is_known_name("nwc").expect("registry loads"));

        assert_detected_as(
            &catalog,
            b"#LcUStream-V1.1 binary double release C lichunk-007 navisworks:448 lizlib\nLcOpPublish\0Title=Model\0",
            "nwd",
        );
        assert_detected_as(
            &catalog,
            b"#LcUStream-V1.1 binary double release C lichunk-007 nwc:448 lizlib\nLcNwc\0SourceFile=a.rvt\0",
            "nwd",
        );
        assert_detected_as(&catalog, b"NavisWorks NWD V2024\nTitle=Labeled\0", "nwd");

        // Navisworks-specific CFB resolves to `nwd`, while Revit CFB stays `rvt`.
        let mut nwd_cfb = compound_fixture();
        let dir = &mut nwd_cfb[512..1024];
        directory_entry(dir, 1, "NwdDocument", 2, 0xffff_ffff, 1, 4096);
        assert_detected_as(&catalog, &nwd_cfb, "nwd");

        #[cfg(feature = "rvt")]
        {
            let mut rvt_cfb = compound_fixture();
            let dir = &mut rvt_cfb[512..1024];
            directory_entry(dir, 1, "BasicFileInfo", 2, 0xffff_ffff, 1, 4096);
            put_u32(dir, 128 + 72, 2);
            directory_entry(dir, 2, "RevitPreview4.0", 2, 0xffff_ffff, 0xffff_fffe, 0);
            assert_detected_as(&catalog, &rvt_cfb, "rvt");
        }

        #[cfg(feature = "dwf")]
        {
            assert_detected_as(&catalog, b"(DWF V00.55)(Title 'Sheet')(EndOfDWF)", "dwf");
        }
    }

    #[cfg(feature = "brlcad")]
    #[test]
    fn a_brlcad_source_resolves_to_the_read_only_brlcad_codec() {
        let catalog = InputCatalog::with_builtins();
        registered_descriptor(&catalog, "brlcad", &["g"]);
        assert!(crate::Format::from_name("brlcad")
            .expect("registry loads")
            .is_none());

        // Minimal BRL-CAD v5 8-byte Header Object (`v......5`).
        let v5_hdr: [u8; 8] = [0x76, 0x01, 0x00, 0x00, 0x00, 0x00, 0x01, 0x35];
        assert_detected_as(&catalog, &v5_hdr, "brlcad");

        // Minimal BRL-CAD v4 128-byte ID_IDENT granule.
        let mut v4_hdr = [0_u8; 128];
        v4_hdr[0] = b'I';
        v4_hdr[1] = 1; // mm
        v4_hdr[2..4].copy_from_slice(b"v4");
        v4_hdr[8..18].copy_from_slice(b"V4 Fixture");
        assert_detected_as(&catalog, &v4_hdr, "brlcad");

        // Unrelated bytes must not match brlcad.
        assert!(matches!(
            resolve(&catalog, b"not a brlcad database\n", None).expect("non-brlcad"),
            ResolvedSource::Unrecognized
        ));
    }

    #[cfg(feature = "ckd")]
    #[test]
    fn ckd_sources_resolve_and_disambiguate_against_other_codecs() {
        use cadmpeg_test_support::compound::{compound_fixture, directory_entry};

        let catalog = InputCatalog::with_builtins();
        let descriptor = registered_descriptor(&catalog, "ckd", &["ckd"]);
        assert!(descriptor.codec().is_some());
        assert!(crate::Format::from_name("ckd")
            .expect("registry loads")
            .is_none());
        assert!(crate::Format::is_known_name("keycreator").expect("registry loads"));
        assert!(crate::Format::is_known_name("cadkey").expect("registry loads"));
        assert!(crate::Format::is_known_name("kubotek").expect("registry loads"));

        assert_detected_as(
            &catalog,
            b"KeyCreator CKD V2024.0\nTitle=Manifold\0Units=mm\0EntityTable\0",
            "ckd",
        );
        assert_detected_as(&catalog, b"CADKEY\0CKD\x0019.0\0EntityTable\0", "ckd");

        // KeyCreator CFB resolves to `ckd`.
        let mut ckd_cfb = compound_fixture();
        let dir = &mut ckd_cfb[512..1024];
        directory_entry(dir, 1, "KeyCreator", 2, 0xffff_ffff, 1, 4096);
        assert_detected_as(&catalog, &ckd_cfb, "ckd");

        // Bare ACIS SAT/SAB resolves to `sat`, never `ckd`.
        #[cfg(feature = "sat")]
        {
            use super::Selection;
            use cadmpeg_ir::codec::Confidence;

            let mut sab = b"ACIS BinaryFile".to_vec();
            for word in [21_800_u32, 0, 1, 0] {
                sab.extend_from_slice(&word.to_le_bytes());
            }
            assert_detected_as(&catalog, &sab, "sat");
            let ResolvedSource::Native { codec, selection } = resolve(
                &catalog,
                b"700 0 1 0\n4 ACIS 3 7.0 9 Synthetic\n1 1e-6 1e-10\nEnd-of-ACIS-data\n",
                None,
            )
            .expect("bare text SAT resolves") else {
                panic!("bare text SAT must resolve to native sat codec");
            };
            assert_eq!(codec.id(), cadmpeg_ir::format_id!("sat"));
            assert_eq!(
                selection,
                Selection::Detected {
                    confidence: Confidence::Medium
                }
            );
        }

        // IronCAD CFB resolves to `ironcad`, never `ckd`.
        #[cfg(feature = "ironcad")]
        {
            use cadmpeg_test_support::bytes::put_u32;

            let mut ic_cfb = compound_fixture();
            let dir = &mut ic_cfb[512..1024];
            // IronCAD scene root CLSID {0002c52b-0000-0000-c000-000000000046}
            dir[80..96].copy_from_slice(&[
                0x2b, 0xc5, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xc0, 0x00, 0x00, 0x00, 0x00, 0x00,
                0x00, 0x46,
            ]);
            directory_entry(dir, 1, "Brep Data", 2, 0xffff_ffff, 1, 4096);
            put_u32(dir, 128 + 72, 2);
            directory_entry(dir, 2, "Shape Data", 2, 0xffff_ffff, 0xffff_fffe, 0);
            put_u32(dir, 256 + 72, 3);
            directory_entry(dir, 3, "Document Data", 2, 0xffff_ffff, 0xffff_fffe, 0);
            assert_detected_as(&catalog, &ic_cfb, "ironcad");
        }
    }

    #[cfg(feature = "kompas")]
    #[test]
    fn kompas_sources_resolve_and_disambiguate_against_other_codecs() {
        use cadmpeg_test_support::bytes::put_u32;
        use cadmpeg_test_support::compound::{compound_fixture, directory_entry};
        use cadmpeg_test_support::zip_fixture::{archive, RawEntry};

        let catalog = InputCatalog::with_builtins();
        let descriptor = registered_descriptor(&catalog, "kompas", &["m3d", "a3d", "cdw"]);
        assert!(descriptor.codec().is_some());
        assert!(crate::Format::from_name("kompas")
            .expect("registry loads")
            .is_none());
        assert!(crate::Format::is_known_name("kompas3d").expect("registry loads"));
        assert!(crate::Format::is_known_name("m3d").expect("registry loads"));
        assert!(crate::Format::is_known_name("a3d").expect("registry loads"));
        assert!(crate::Format::is_known_name("cdw").expect("registry loads"));

        // Modern KOMPAS-3D v17+ ZIP resolves to `kompas`.
        let kompas_zip = archive(&[
            RawEntry::stored(
                "MetaInfo",
                br#"<?xml version="1.0" encoding="utf-8"?><MetaInfo kompasVersion="V22.0" docType="part"/>"#,
            ),
            RawEntry::stored(
                "MetaProductInfo",
                br#"<?xml version="1.0" encoding="utf-8"?><MetaProductInfo docType="m3d" name="Bracket"/>"#,
            ),
            RawEntry::stored("Model", b"C3D\x00stub"),
        ]);
        assert_detected_as(&catalog, &kompas_zip, "kompas");

        // Legacy KOMPAS-3D OLE2 CFBF resolves to `kompas`.
        let mut kompas_cfb = compound_fixture();
        let dir = &mut kompas_cfb[512..1024];
        directory_entry(dir, 1, "MetaInfo", 2, 0xffff_ffff, 1, 4096);
        put_u32(dir, 128 + 72, 2);
        directory_entry(dir, 2, "FileHeader", 2, 0xffff_ffff, 0xffff_fffe, 0);
        assert_detected_as(&catalog, &kompas_cfb, "kompas");

        // DWF ZIP stays `dwf` when both codecs are enabled.
        #[cfg(feature = "dwf")]
        {
            let dwf_zip = archive(&[
                RawEntry::stored(
                    "manifest.xml",
                    br#"<?xml version="1.0"?><dwf:Manifest version="6.0" xmlns:dwf="http://schemas.autodesk.com/dwf/2003/manifest"/>"#,
                ),
                RawEntry::stored("com.autodesk.dwf.eModel_01/model.w3d", b";; HSF V10.00 \n"),
            ]);
            assert_detected_as(&catalog, &dwf_zip, "dwf");
        }

        // IronCAD CFB stays `ironcad` when both codecs are enabled.
        #[cfg(feature = "ironcad")]
        {
            let mut ironcad_cfb = compound_fixture();
            let dir = &mut ironcad_cfb[512..1024];
            directory_entry(dir, 1, "ICDrawing", 2, 0xffff_ffff, 1, 4096);
            put_u32(dir, 128 + 72, 2);
            directory_entry(dir, 2, "Document Data", 2, 0xffff_ffff, 0xffff_fffe, 0);
            assert_detected_as(&catalog, &ironcad_cfb, "ironcad");
        }
    }

    #[cfg(feature = "c3d")]
    #[test]
    fn c3d_sources_resolve_and_disambiguate_against_other_codecs() {
        use std::io::{Cursor, Write as _};
        use zip::write::SimpleFileOptions;
        use zip::{CompressionMethod, ZipWriter};

        let catalog = InputCatalog::with_builtins();
        let descriptor = registered_descriptor(&catalog, "c3d", &["c3d"]);
        assert!(descriptor.codec().is_some());
        assert!(crate::Format::from_name("c3d")
            .expect("registry loads")
            .is_none());
        assert!(crate::Format::is_known_name("c3dlabs").expect("registry loads"));

        // Versioned binary C3D stream (LE, mode 0x01, v2024.1.0).
        let mut binary_c3d = Vec::new();
        binary_c3d.extend_from_slice(b"C3D\0\x00\x01");
        binary_c3d.extend_from_slice(&2024_u16.to_le_bytes());
        binary_c3d.extend_from_slice(&1_u16.to_le_bytes());
        binary_c3d.extend_from_slice(&0_u16.to_le_bytes());
        binary_c3d.extend_from_slice(&0_u16.to_le_bytes());
        binary_c3d.extend_from_slice(&0_u16.to_le_bytes());
        binary_c3d.extend_from_slice(b"MbModel\0MbSolid\0");
        assert_detected_as(&catalog, &binary_c3d, "c3d");

        // ASCII labeled C3D stream.
        assert_detected_as(
            &catalog,
            b"#C3D-V2024.1 ascii double\nSECTION TOPOLOGY\nMbModel\nMbSolid\nEND_SECTION\n",
            "c3d",
        );

        // ZIP-wrapped C3D stream.
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut writer = ZipWriter::new(&mut cursor);
            writer
                .start_file(
                    "model.c3d",
                    SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
                )
                .expect("start file");
            writer.write_all(&binary_c3d).expect("write c3d");
            writer.finish().expect("finish zip");
        }
        assert_detected_as(&catalog, &cursor.into_inner(), "c3d");

        // Biomechanics `.c3d` (byte 1 == 0x50) must NOT resolve to `c3d`.
        let mut biomech = vec![0u8; 512];
        biomech[0] = 0x02;
        biomech[1] = 0x50;
        assert!(matches!(
            resolve(&catalog, &biomech, None).expect("biomech"),
            ResolvedSource::Unrecognized
        ));

        // Parasolid XT and ACIS SAT remain cleanly disambiguated.
        #[cfg(feature = "xt")]
        {
            let xt = concat!(
                "**ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz**************************\n",
                "**PARASOLID !\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~0123456789**************************\n",
                "**PART1;\nFORMAT=text;GUISE=transmit;FILE=part.x_t;\n",
                "**PART2;\nSCH=SCH_999_13006;USFLD_SIZE=0;\n",
                "**END_OF_HEADER*****************************************************************\nT",
            );
            assert_detected_as(&catalog, xt.as_bytes(), "xt");
        }

        #[cfg(feature = "sat")]
        {
            assert_detected_as(&catalog, b"ACIS BinaryFile\x00\x00\x00\x00", "sat");
            let sat_text = b"700 0 1 0\n10 test 12 ACIS 7.0 NT 24 Mon Jan 01 00:00:00 2024\n\
1 9.9999999999999995e-07 1e-10\nEnd-of-ACIS-data\n";
            match resolve(&catalog, sat_text, None).expect("sat text resolves") {
                ResolvedSource::Native { codec, .. } => {
                    assert_eq!(codec.id().as_str(), "sat");
                }
                _ => panic!("expected native sat match for text SAT"),
            }
        }
    }

    #[cfg(feature = "topsolid")]
    #[test]
    fn topsolid_sources_resolve_and_disambiguate_against_other_codecs() {
        use cadmpeg_test_support::compound::{compound_fixture, directory_entry};
        use cadmpeg_test_support::zip_fixture::{archive, RawEntry};

        let catalog = InputCatalog::with_builtins();
        let descriptor = registered_descriptor(&catalog, "topsolid", &["topprt", "topasm", "top"]);
        assert!(descriptor.codec().is_some());
        assert!(crate::Format::from_name("topsolid")
            .expect("registry loads")
            .is_none());
        assert!(crate::Format::is_known_name("topprt").expect("registry loads"));
        assert!(crate::Format::is_known_name("topasm").expect("registry loads"));

        let v7_part_zip = archive(&[
            RawEntry::stored(
                "TopSolid/manifest.xml",
                br#"<?xml version="1.0"?><TopSolidDocument Version="7.18" DocumentType="Part"><Header><Application>TopSolid 7.18</Application></Header></TopSolidDocument>"#,
            ),
            RawEntry::stored(
                "TopSolid/BrepData.x_t",
                b"**ABCDEFGHIJKLMNOPQRSTUVWXYZ**\n**PART1;SCH=SCH_3401176_13006;\n**END_OF_DATA**\n",
            ),
        ]);
        assert_detected_as(&catalog, &v7_part_zip, "topsolid");

        let v7_asm_zip = archive(&[
            RawEntry::stored(
                "TopSolid.manifest",
                br#"<?xml version="1.0"?><AssemblyDocument xmlns="http://schemas.topsolid.com/v7/assembly" Version="7.19" DocumentType="Assembly"/>"#,
            ),
            RawEntry::stored(
                "TopSolid.Cad.Assembly/AssemblyConstraints.xml",
                b"<AssemblyConstraints/>",
            ),
        ]);
        assert_detected_as(&catalog, &v7_asm_zip, "topsolid");

        assert_detected_as(
            &catalog,
            b"TopSolid 7.18 TopPrt TopSolid.Cad.Design\nTitle=Shaft\0",
            "topsolid",
        );
        assert_detected_as(
            &catalog,
            b"Missler TopSolid V6.24 Top6\nTitle=Mold\0",
            "topsolid",
        );

        let mut v6_cfb = compound_fixture();
        let dir = &mut v6_cfb[512..1024];
        directory_entry(dir, 1, "TopSolid6", 2, 0xffff_ffff, 1, 4096);
        assert_detected_as(&catalog, &v6_cfb, "topsolid");

        #[cfg(feature = "dwf")]
        {
            let dwf_zip = archive(&[
                RawEntry::stored(
                    "manifest.xml",
                    br#"<dwf:Manifest version="6.0" xmlns:dwf="http://schemas.autodesk.com/dwf/2003/manifest"/>"#,
                ),
                RawEntry::stored(
                    "com.autodesk.dwf.eModel_01/model.w3d",
                    b";; HSF V10.00 \nZpayload",
                ),
            ]);
            assert_detected_as(&catalog, &dwf_zip, "dwf");
        }

        #[cfg(feature = "ironcad")]
        {
            let mut icd_cfb = compound_fixture();
            let dir = &mut icd_cfb[512..1024];
            directory_entry(dir, 1, "ICDrawing", 2, 0xffff_ffff, 1, 4096);
            assert_detected_as(&catalog, &icd_cfb, "ironcad");
        }
    }
}
