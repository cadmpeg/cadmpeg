// SPDX-License-Identifier: Apache-2.0
//! The codec registry: which input formats this build carries, and which of
//! them a byte prefix names.
//!
//! Prefix detection is the cheap candidate stage. It is legitimately
//! ambiguous — a ZIP with no format marker is `Low` for every ZIP-based
//! format at once — and it settles nothing about a dialect.
//! [`crate::resolve_and_inspect_with`] opens the resolved container.

use cadmpeg_core::decode::{DecodeContext, View, WholeInput};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, FormatId};

/// Explicit input selection that bypasses content detection.
#[derive(Debug, Clone, Copy)]
pub enum ForcedInput {
    /// Force the registered native codec witnessed by this descriptor.
    Codec(&'static crate::descriptors::NativeDescriptor),
    /// Force CADIR JSON parsing.
    Cadir,
}

impl PartialEq for ForcedInput {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Codec(left), Self::Codec(right)) => std::ptr::eq(*left, *right),
            (Self::Cadir, Self::Cadir) => true,
            (Self::Codec(_), Self::Cadir) | (Self::Cadir, Self::Codec(_)) => false,
        }
    }
}

impl Eq for ForcedInput {}

/// A built input descriptor's neutral or native capability.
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

    pub(crate) fn scan_zip_match(&self, name: &str) -> bool {
        match &self.kind {
            InputKind::Native { native, .. } => {
                native.zip_scan_probe.is_some_and(|probe| probe(name))
            }
            InputKind::Neutral { .. } => false,
        }
    }

    pub(crate) fn scan_compound_match(
        &self,
        entries: &[cadmpeg_container::compound::scan::ScanCompoundEntry],
        budget: &cadmpeg_core::scan::ScanBudget<'_>,
    ) -> Result<bool, cadmpeg_core::scan::StopReason> {
        if let InputKind::Native { native, .. } = &self.kind {
            if let Some(probe) = native.compound_scan_probe {
                return probe(entries, budget);
            }
        }
        Ok(false)
    }

    pub(crate) fn scan(
        &self,
        input: View<'_>,
        budget: &cadmpeg_core::scan::ScanBudget<'_>,
    ) -> cadmpeg_core::scan::DesignScan {
        if let InputKind::Native { native, .. } = &self.kind {
            if let Some(scan) = native.scanner {
                return scan(input, budget);
            }
        }
        let mut scan = cadmpeg_core::scan::DesignScan::new(Some(self.format_id().as_str()));
        scan.finish(
            budget,
            Err(cadmpeg_core::scan::StopReason::Unsupported(
                "reader has no design scan".into(),
            )),
        );
        scan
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

/// States that every registered format descriptor declares one input extension
/// or more. `InputDescriptor::extensions` reads the same list, so the built-in
/// catalog carries no descriptor without an extension.
const fn every_descriptor_states_an_extension() -> bool {
    let descriptors = crate::descriptors::FORMAT_DESCRIPTORS;
    let mut index = 0;
    while index < descriptors.len() {
        if descriptors[index].input_extensions().is_empty() {
            return false;
        }
        index += 1;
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
                        #[cfg(any(
                            feature = "fcstd",
                            feature = "f3d",
                            feature = "solidedge",
                            feature = "ironcad",
                            feature = "inventor",
                            feature = "sldprt",
                            feature = "catia",
                            feature = "creo",
                            feature = "nx",
                            feature = "rhino",
                            feature = "step",
                            feature = "iges",
                            feature = "sat",
                            feature = "xt",
                            feature = "pvz",
                            feature = "edrawings",
                            feature = "alibre",
                            feature = "usd",
                            feature = "onshape",
                            feature = "solidcraft"
                        ))]
                        crate::descriptors::FormatKind::Native(native) => InputKind::Native {
                            native,
                            codec: (native.decoder)(),
                        },
                    },
                })
                .collect(),
        }
    }

    /// Every codec's judgement, strongest first. A codec whose judgement
    /// fails other than on I/O or a resource ceiling does not apply.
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
    /// ZIP directory evidence is acquired without reading member payloads. The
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
        match self.detect_whole(ctx, whole)? {
            DetectionOutcome::None => resolved,
            DetectionOutcome::Detected { codec, confidence } => Ok(ResolvedSource::Native {
                codec,
                selection: Selection::Detected { confidence },
            }),
            DetectionOutcome::Ambiguous(tie) => Err(ResolveSourceError::Ambiguous(tie)),
        }
    }

    fn resolve_with_archive_probe<'a>(
        &'a self,
        ctx: &DecodeContext<'_>,
        prefix: View<'_>,
        source: &mut dyn cadmpeg_core::ReadSeek,
        forced: Option<ForcedInput>,
    ) -> Result<ResolvedSource<'a>, ResolveSourceError> {
        let initial = self.resolve_source(ctx, prefix, forced);
        let probe = forced.is_none()
            && match &initial {
                Ok(ResolvedSource::Unrecognized) => true,
                Ok(ResolvedSource::Native {
                    selection: Selection::Detected { confidence },
                    ..
                }) => *confidence == Confidence::Low,
                Err(ResolveSourceError::Ambiguous(tie)) => tie.confidence() == Confidence::Low,
                _ => false,
            };
        if !probe {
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
        match self.resolve_source(ctx, View::over_retained(&image), None) {
            Ok(ResolvedSource::Unrecognized) => initial,
            resolved => resolved,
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
            None => match self.detect(ctx, prefix)? {
                DetectionOutcome::None if is_cadir_prefix(prefix.window()) => {
                    Ok(ResolvedSource::Cadir)
                }
                DetectionOutcome::None => Ok(ResolvedSource::Unrecognized),
                DetectionOutcome::Detected { codec, confidence } => Ok(ResolvedSource::Native {
                    codec,
                    selection: Selection::Detected { confidence },
                }),
                DetectionOutcome::Ambiguous(tie) => Err(ResolveSourceError::Ambiguous(tie)),
            },
        }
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
    use super::{ForcedInput, InputCatalog, ResolvedSource};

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

    /// The rendered format rows retain the input catalog's readable formats
    /// and extension data while adding write capability.
    #[test]
    fn format_rows_preserve_the_readable_input_catalog() {
        let catalog = InputCatalog::with_builtins();
        let rows = crate::views::format_rows(&catalog);
        assert_eq!(rows.len(), catalog.descriptors().count());
        assert!(!rows.is_empty());
        assert!(rows.iter().all(|row| !row.extensions.is_empty()));
        for row in rows {
            let input = catalog
                .descriptors()
                .find(|descriptor| descriptor.format_id() == row.id)
                .expect("each format row comes from an input descriptor");
            assert_eq!(row.extensions, input.extensions());
        }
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
        use cadmpeg_ir::codec::{Confidence, FormatId};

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
            [(FormatId::new("f3d"), Confidence::High)]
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

    #[cfg(feature = "step")]
    #[test]
    fn step_is_registered_as_a_reader() {
        assert!(InputCatalog::with_builtins()
            .descriptors()
            .any(|descriptor| descriptor.format_id().as_str() == "step"
                && descriptor.codec().is_some()));
    }

    #[cfg(feature = "solidedge")]
    #[test]
    fn solid_edge_is_registered_as_a_read_only_family_codec() {
        let catalog = InputCatalog::with_builtins();
        let descriptor = catalog
            .descriptors()
            .find(|descriptor| descriptor.format_id().as_str() == "solidedge")
            .expect("Solid Edge descriptor exists");
        assert_eq!(descriptor.extensions(), ["par", "psm", "asm", "dft"]);
        assert!(descriptor.codec().is_some());
        assert!(crate::Format::from_name("solidedge")
            .expect("registry loads")
            .is_none());
    }

    #[cfg(feature = "ironcad")]
    #[test]
    fn ironcad_is_registered_as_a_read_only_family_codec() {
        let catalog = InputCatalog::with_builtins();
        let descriptor = catalog
            .descriptors()
            .find(|descriptor| descriptor.format_id().as_str() == "ironcad")
            .expect("IronCAD descriptor exists");
        assert_eq!(descriptor.extensions(), ["ics"]);
        assert!(descriptor.codec().is_some());
        assert!(crate::Format::from_name("ironcad")
            .expect("registry loads")
            .is_none());
    }

    #[cfg(feature = "inventor")]
    #[test]
    fn inventor_is_registered_as_a_read_only_family_codec() {
        use cadmpeg_ir::codec::FormatId;

        let catalog = InputCatalog::with_builtins();
        let descriptor = catalog
            .descriptors()
            .find(|descriptor| descriptor.format_id().as_str() == "inventor")
            .expect("Inventor descriptor exists");
        assert_eq!(descriptor.extensions(), ["ipt", "iam"]);
        assert!(descriptor.codec().is_some());
        assert_eq!(descriptor.format_id(), FormatId::new("inventor"));
    }

    #[cfg(feature = "iges")]
    #[test]
    fn iges_is_registered_as_a_reader() {
        assert!(InputCatalog::with_builtins()
            .descriptors()
            .any(|descriptor| descriptor.format_id().as_str() == "iges"
                && descriptor.codec().is_some()));
    }

    /// A package whose leading member is an `eModel` stream that opens with
    /// the HSF comment resolves to the read-only eDrawings codec at high
    /// confidence.
    #[cfg(feature = "edrawings")]
    #[test]
    fn an_edrawings_package_resolves_to_the_read_only_edrawings_codec() {
        use super::Selection;
        use cadmpeg_ir::codec::Confidence;
        use cadmpeg_test_support::zip_fixture::{archive, RawEntry};

        let catalog = InputCatalog::with_builtins();
        let descriptor = catalog
            .descriptors()
            .find(|descriptor| descriptor.format_id().as_str() == "edrawings")
            .expect("eDrawings descriptor exists");
        assert_eq!(descriptor.extensions(), ["easm", "eprt"]);

        let package = archive(&[
            RawEntry::stored(
                "eModel",
                b";; HSF V19.10\x20
synthetic",
            ),
            RawEntry::stored("scene.xml", b"<SceneData/>"),
        ]);
        let ResolvedSource::Native { codec, selection } =
            resolve(&catalog, &package, None).expect("detection")
        else {
            panic!("an eDrawings package resolves to a native codec");
        };
        assert_eq!(codec.id().as_str(), "edrawings");
        assert_eq!(
            selection,
            Selection::Detected {
                confidence: Confidence::High
            }
        );
    }

    /// A package whose leading member is a signed `.pvs` member resolves to
    /// the read-only PVZ codec at high confidence.
    #[cfg(feature = "pvz")]
    #[test]
    fn a_signed_pvz_package_resolves_to_the_read_only_pvz_codec() {
        use super::Selection;
        use cadmpeg_ir::codec::Confidence;
        use cadmpeg_test_support::zip_fixture::{archive, RawEntry};

        let catalog = InputCatalog::with_builtins();
        let descriptor = catalog
            .descriptors()
            .find(|descriptor| descriptor.format_id().as_str() == "pvz")
            .expect("PVZ descriptor exists");
        assert_eq!(descriptor.extensions(), ["pvz"]);
        assert_eq!(
            crate::Format::from_name("pvz").expect("embedded registry loads"),
            None
        );

        let package = archive(&[
            RawEntry::stored("model.pvs", b"PV-PVS0304\0structure"),
            RawEntry::stored("model.ol", b"DIV-OL09BL\0geometry"),
        ]);
        let ResolvedSource::Native { codec, selection } =
            resolve(&catalog, &package, None).expect("detection")
        else {
            panic!("a signed package resolves to a native codec");
        };
        assert_eq!(codec.id().as_str(), "pvz");
        assert_eq!(
            selection,
            Selection::Detected {
                confidence: Confidence::High
            }
        );
    }

    /// A USDA layer resolves to the USD codec at high confidence, and `usd`
    /// names a writable format.
    #[cfg(feature = "usd")]
    #[test]
    fn a_usda_layer_resolves_to_the_usd_codec() {
        use super::Selection;
        use cadmpeg_ir::codec::Confidence;

        let catalog = InputCatalog::with_builtins();
        let descriptor = catalog
            .descriptors()
            .find(|descriptor| descriptor.format_id().as_str() == "usd")
            .expect("USD descriptor exists");
        assert_eq!(descriptor.extensions(), ["usd", "usda", "usdc", "usdz"]);
        assert_eq!(
            crate::Format::from_name("usd").expect("embedded registry loads"),
            Some(crate::Format::Usd)
        );
        let ResolvedSource::Native { codec, selection } =
            resolve(&catalog, b"#usda 1.0\ndef Xform \"A\"\n{\n}\n", None).expect("detection")
        else {
            panic!("a USDA layer resolves to a native codec");
        };
        assert_eq!(codec.id().as_str(), "usd");
        assert_eq!(
            selection,
            Selection::Detected {
                confidence: Confidence::High
            }
        );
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
            use cadmpeg_ir::codec::FormatId;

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
            assert_eq!(codec.id(), FormatId::new("step"));
            assert_eq!(selection, Selection::Forced);
        }
    }

    #[cfg(feature = "step")]
    #[test]
    fn forced_descriptor_absent_from_catalog_returns_an_error() {
        use super::ResolveSourceError;
        use cadmpeg_ir::codec::FormatId;

        let catalog = InputCatalog {
            descriptors: Vec::new(),
        };
        let forced = crate::forced_input("step")
            .expect("embedded registry loads")
            .expect("step is registered");
        assert!(matches!(resolve(&catalog, b"", Some(forced)),
            Err(ResolveSourceError::Unregistered(id)) if id == FormatId::new("step")));
    }

    #[test]
    fn resolve_source_distinguishes_cadir_from_unrecognized_bytes() {
        let catalog = InputCatalog::with_builtins();
        assert!(matches!(
            resolve(&catalog, b" \n{\"ir_version\": 1}", None).unwrap(),
            ResolvedSource::Cadir
        ));
        assert!(matches!(
            resolve(&catalog, b"\xef\xbb\xbf\t{\"ir_version\": 1}", None).unwrap(),
            ResolvedSource::Cadir
        ));
        assert!(matches!(
            resolve(&catalog, b"not CAD or JSON", None).unwrap(),
            ResolvedSource::Unrecognized
        ));
    }
}
