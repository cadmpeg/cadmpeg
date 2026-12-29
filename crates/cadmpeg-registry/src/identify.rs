// SPDX-License-Identifier: Apache-2.0
//! "What is this file?", answered at inspection depth.

use std::io::SeekFrom;

use cadmpeg_container::compound::read_detection_prefix;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, InspectOptions, View};
use cadmpeg_core::{CodecError, ReadSeek};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::ContainerSummary;

use crate::{ForcedInput, InputCatalog, ResolveSourceError, ResolvedSource, Selection};

/// Leading byte window offered to prefix detection.
///
/// The same window the CLI reads before it loads a file: detection that saw
/// less than the loader does could name a different codec than the loader
/// then picks.
pub const DETECTION_PREFIX_LEN: usize = 128 * 1024;

/// A successfully inspected source: the selected codec's format, how it was
/// selected, and its complete summary.
#[derive(Debug)]
#[non_exhaustive]
pub struct Inspected {
    /// Stable format id of the selected codec.
    pub format: FormatId,
    /// How the codec was chosen.
    pub selection: Selection,
    /// The codec's complete container summary.
    pub summary: ContainerSummary,
}

/// Why [`resolve_and_inspect_with`] produced no summary.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum InspectError {
    /// Typed failure acquiring or probing input before codec selection.
    #[error(transparent)]
    Detection(#[from] CodecError),
    /// Reading or repositioning the source failed.
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// The source could not be resolved to one codec.
    #[error(transparent)]
    Unresolved(#[from] ResolveSourceError),
    /// The source begins as CADIR JSON, which has no native container.
    #[error("CADIR JSON has no native container to inspect")]
    Cadir,
    /// No registered codec recognized the source.
    #[error("no registered codec recognized the input")]
    Unrecognized,
    /// The selected codec recognized the prefix but its inspection failed.
    #[error("{format} inspection failed: {error}")]
    Codec {
        /// Stable format id of the selected codec.
        format: FormatId,
        /// How the codec was chosen.
        selection: Selection,
        /// The codec's typed failure.
        error: CodecError,
    },
}

/// Reads up to [`DETECTION_PREFIX_LEN`] bytes from `source` and resolves the
/// source against `catalog`.
///
/// Leaves `source` positioned after the detection prefix; callers that need
/// to re-read from the beginning seek to `0`.
pub fn read_and_resolve_seekable_source<'a>(
    catalog: &'a InputCatalog,
    ctx: &DecodeContext<'_>,
    source: &mut dyn ReadSeek,
    forced: Option<ForcedInput>,
) -> Result<(Vec<u8>, ResolvedSource<'a>), ResolveSourceError> {
    let prefix = read_detection_prefix(ctx, source, DETECTION_PREFIX_LEN)?;
    let resolved =
        catalog.resolve_seekable_source(ctx, View::over_retained(&prefix), source, forced)?;
    Ok((prefix, resolved))
}

/// Resolves and inspects exactly one source against a caller-held catalog.
///
/// Equal-confidence ambiguity is a resolution error, and an explicit
/// [`ForcedInput`] is accepted. Every way of not producing a
/// summary is one [`InspectError`] variant; a selected codec's failure keeps
/// the format identity and selection it established.
pub fn resolve_and_inspect_with(
    catalog: &InputCatalog,
    source: &mut dyn ReadSeek,
    forced: Option<ForcedInput>,
    options: &InspectOptions,
) -> Result<Inspected, InspectError> {
    let arena = DecodeArena::new();
    let policy = DecodePolicy {
        limits: options.limits,
    };
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy)?;
    source.seek(SeekFrom::Start(0))?;
    let resolved = read_and_resolve_seekable_source(catalog, &ctx, source, forced);
    ctx.finish_session()?;
    let (_prefix, resolved) = resolved?;
    match resolved {
        ResolvedSource::Native { codec, selection } => {
            match inspect_codec(codec, source, options)? {
                Ok(summary) => Ok(Inspected {
                    format: codec.id(),
                    selection,
                    summary,
                }),
                Err(error) => Err(InspectError::Codec {
                    format: codec.id(),
                    selection,
                    error,
                }),
            }
        }
        ResolvedSource::Cadir => Err(InspectError::Cadir),
        ResolvedSource::Unrecognized => Err(InspectError::Unrecognized),
    }
}

fn inspect_codec(
    codec: &dyn cadmpeg_ir::codec::Codec,
    source: &mut dyn ReadSeek,
    options: &InspectOptions,
) -> std::io::Result<Result<ContainerSummary, CodecError>> {
    source.seek(SeekFrom::Start(0))?;
    Ok(codec.inspect(source, options))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use cadmpeg_core::decode::{InspectOptions, ResourceLimits};
    #[cfg(feature = "nx")]
    use cadmpeg_test_support::bytes::{put_u16, put_u32};
    #[cfg(feature = "nx")]
    use cadmpeg_test_support::compound::directory_entry;

    use super::{resolve_and_inspect_with, InspectError, Inspected};
    use crate::InputCatalog;

    fn inspection() -> InspectOptions {
        InspectOptions {
            limits: ResourceLimits::desktop(),
        }
    }

    fn run(bytes: &[u8], options: &InspectOptions) -> Result<Inspected, InspectError> {
        let catalog = InputCatalog::with_builtins();
        let mut reader = Cursor::new(bytes.to_vec());
        resolve_and_inspect_with(&catalog, &mut reader, None, options)
    }

    #[cfg(feature = "nx")]
    #[test]
    fn compound_detection_under_a_small_cap_keeps_prefix_candidates() {
        use crate::ResolveSourceError;

        let mut bytes = nx_compound_prefix();
        let cap = bytes.len();
        bytes.resize(cap + 1024, 0x5a);
        let options = InspectOptions {
            limits: ResourceLimits {
                max_input_bytes: cadmpeg_core::decode::u64_from_index(cap),
                ..ResourceLimits::desktop()
            },
        };
        let found = run(&bytes, &options);

        assert!(match found {
            Ok(Inspected { format, .. }) | Err(InspectError::Codec { format, .. }) => {
                format == cadmpeg_ir::format_id!("nx")
            }
            Err(InspectError::Unresolved(ResolveSourceError::Ambiguous(tie))) => {
                tie.candidates().contains(&cadmpeg_ir::format_id!("nx"))
            }
            _ => false,
        });
    }

    #[cfg(feature = "nx")]
    fn nx_compound_prefix() -> Vec<u8> {
        const SECTOR: usize = 512;
        const END: u32 = 0xffff_fffe;
        const FREE: u32 = 0xffff_ffff;
        const FAT: u32 = 0xffff_fffd;
        let mut file = vec![0_u8; SECTOR * 3];
        file[..8].copy_from_slice(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]);
        put_u16(&mut file, 24, 0x003e);
        put_u16(&mut file, 26, 3);
        put_u16(&mut file, 28, 0xfffe);
        put_u16(&mut file, 30, 9);
        put_u16(&mut file, 32, 6);
        put_u32(&mut file, 44, 1);
        put_u32(&mut file, 48, 0);
        put_u32(&mut file, 56, 4096);
        put_u32(&mut file, 60, END);
        put_u32(&mut file, 68, END);
        for index in 0..109 {
            put_u32(&mut file, 76 + index * 4, FREE);
        }
        put_u32(&mut file, 76, 1);

        directory_entry(
            &mut file[SECTOR..SECTOR * 2],
            0,
            "Root Entry",
            5,
            1,
            FREE,
            0,
        );
        directory_entry(&mut file[SECTOR..SECTOR * 2], 1, "UG_PART", 1, 2, FREE, 0);
        directory_entry(&mut file[SECTOR..SECTOR * 2], 2, "UG_PART", 2, FREE, END, 0);
        file[SECTOR * 2..].fill(0xff);
        put_u32(&mut file, SECTOR * 2, END);
        put_u32(&mut file, SECTOR * 2 + 4, FAT);
        file
    }

    #[cfg(any(
        feature = "rhino",
        feature = "iges",
        feature = "step",
        feature = "f3d",
        feature = "fcstd",
        feature = "sldprt",
        feature = "catia",
        feature = "creo",
    ))]
    mod declared {
        use cadmpeg_core::dialect::DialectId;

        use super::{inspection, run, InputCatalog, Inspected};
        use crate::Selection;

        struct Case {
            bytes: &'static [u8],
            format: &'static str,
            dialect: &'static str,
        }

        fn cases() -> Vec<Case> {
            vec![
                #[cfg(feature = "rhino")]
                Case {
                    bytes: include_bytes!(
                        "../../cadmpeg-codec-rhino/tests/golden/fixtures/arc.3dm"
                    ),
                    format: "rhino",
                    dialect: "rhino:archive-50",
                },
                #[cfg(feature = "iges")]
                Case {
                    bytes: include_bytes!(
                        "../../cadmpeg-codec-iges/tests/golden/fixtures/analytic_cone_surface.igs"
                    ),
                    format: "iges",
                    dialect: "iges:5.3-fixed-ascii",
                },
                #[cfg(feature = "step")]
                Case {
                    bytes: include_bytes!(
                        "../../cadmpeg-codec-step/tests/fixtures/ap203_sheet.p21"
                    ),
                    format: "step",
                    dialect: "step:ap203-e1",
                },
                #[cfg(feature = "f3d")]
                Case {
                    bytes: include_bytes!(
                        "../../cadmpeg-codec-f3d/tests/golden/fixtures/attributes.f3d"
                    ),
                    format: "f3d",
                    dialect: "f3d:manifest-3-2-0-0",
                },
                #[cfg(feature = "fcstd")]
                Case {
                    bytes: include_bytes!(
                        "../../../corpus/freecad_fcstd/fixtures/application_payloads.FCStd"
                    ),
                    format: "fcstd",
                    dialect: "fcstd:schema-4",
                },
                #[cfg(feature = "sldprt")]
                Case {
                    bytes: include_bytes!(
                        "../../cadmpeg-codec-sldprt/tests/golden/fixtures/analytic_cylinder.sldprt"
                    ),
                    format: "sldprt",
                    dialect: "sldprt:unknown",
                },
                #[cfg(feature = "catia")]
                Case {
                    bytes: include_bytes!(
                    "../../cadmpeg-codec-catia/tests/golden/fixtures/fbb_only_fallthrough.catpart"
                    ),
                    format: "catia",
                    dialect: "catia:fbb-only",
                },
                #[cfg(feature = "creo")]
                Case {
                    bytes: include_bytes!(
                        "../../cadmpeg-codec-creo/tests/golden/fixtures/depdb_recipe_history.prt"
                    ),
                    format: "creo",
                    dialect: "creo:depdb",
                },
            ]
        }

        #[test]
        fn a_fixture_of_each_format_identifies_to_its_codec_dialect() {
            let cases = cases();
            assert!(
                !cases.is_empty(),
                "the feature gate on this test must match the table it walks"
            );
            for case in cases {
                let found = run(case.bytes, &inspection());
                let Ok(Inspected {
                    format,
                    selection: Selection::Detected { confidence },
                    summary,
                }) = &found
                else {
                    panic!("{}: no native candidate: {found:?}", case.format);
                };
                assert_eq!(format.as_str(), case.format, "{found:?}");
                let catalog = InputCatalog::with_builtins();
                let arena = cadmpeg_core::decode::DecodeArena::new();
                let (ctx, root) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
                    case.bytes,
                    &arena,
                    &cadmpeg_core::decode::DecodePolicy::default(),
                )
                .expect("root");
                let resolved = catalog
                    .resolve_source(&ctx, root, None)
                    .unwrap_or_else(|error| panic!("{}: {error}", case.format));
                let crate::ResolvedSource::Native { codec, selection } = resolved else {
                    panic!("{}: resolver did not select a native codec", case.format);
                };
                assert_eq!(*format, codec.id(), "{}: resolver winner", case.format);
                assert_eq!(
                    Selection::Detected {
                        confidence: *confidence
                    },
                    selection,
                    "{}: resolver confidence",
                    case.format
                );
                assert_eq!(
                    summary
                        .dialects()
                        .map(cadmpeg_core::dialect::DialectLayers::primary)
                        .map(cadmpeg_core::dialect::DialectMatch::dialect)
                        .map(DialectId::as_str),
                    Some(case.dialect),
                    "{}: dialect",
                    case.format
                );
            }
        }
    }

    /// A ZIP with no format marker is several formats at once, and the answer
    /// says so instead of picking one.
    ///
    /// Every ZIP-based codec reports [`cadmpeg_ir::codec::Confidence::Low`] for it.
    /// Candidate detection retains the equal-confidence ambiguity, so no container is
    /// opened and no dialect is claimed.
    #[cfg(all(feature = "fcstd", feature = "f3d"))]
    #[test]
    fn a_markerless_zip_identifies_as_several_formats_with_no_dialect() {
        use crate::ResolveSourceError;
        use cadmpeg_ir::codec::Confidence;

        let found = run(b"PK\x03\x04 markerless", &inspection());
        let Err(InspectError::Unresolved(ResolveSourceError::Ambiguous(tie))) = &found else {
            panic!("expected ambiguity: {found:?}");
        };

        assert_eq!(tie.confidence(), Confidence::Low);
        let formats = tie
            .candidates()
            .iter()
            .map(|format| format.as_str())
            .collect::<Vec<_>>();
        assert!(
            formats.contains(&"fcstd") && formats.contains(&"f3d"),
            "{formats:?}"
        );
    }

    #[cfg(feature = "rhino")]
    #[test]
    fn an_exhausted_budget_keeps_the_format_and_reports_the_failure() {
        use crate::Selection;
        use cadmpeg_core::CodecError;
        use cadmpeg_ir::codec::Confidence;

        let bytes = include_bytes!("../../cadmpeg-codec-rhino/tests/golden/fixtures/arc.3dm");
        let starved = InspectOptions {
            limits: ResourceLimits {
                max_input_bytes: 64,
                ..ResourceLimits::desktop()
            },
        };
        assert!(bytes.len() > 64);

        let found = run(bytes, &starved);
        let Err(InspectError::Codec {
            format,
            selection: Selection::Detected { confidence },
            error,
        }) = &found
        else {
            panic!("expected a typed inspection failure: {found:?}");
        };
        assert_eq!(*format, cadmpeg_ir::format_id!("rhino"));
        assert_eq!(*confidence, Confidence::High);
        assert!(matches!(error, CodecError::ResourceLimit(_)), "{error}");

        assert!(run(bytes, &inspection()).is_ok());
    }

    #[test]
    fn cadir_json_is_identified_without_container_inspection() {
        for bytes in [
            b" \n{\"ir_version\": 1}".as_slice(),
            b"\xef\xbb\xbf\t{\"ir_version\": 1}".as_slice(),
        ] {
            let found = run(bytes, &inspection());
            assert!(matches!(found, Err(InspectError::Cadir)));
        }
    }

    #[test]
    fn an_unrecognized_prefix_names_nothing() {
        assert!(matches!(
            run(b"not a CAD file at all\n", &inspection()),
            Err(InspectError::Unrecognized)
        ));
    }

    #[cfg(feature = "alibre")]
    #[test]
    fn alibre_ad_drw_extension_and_compound_container_resolve_unambiguously() {
        use cadmpeg_test_support::bytes::{put_u16, put_u32};
        use cadmpeg_test_support::compound::directory_entry;

        let catalog = InputCatalog::with_builtins();
        let alibre = catalog
            .descriptors()
            .find(|descriptor| descriptor.format_id() == cadmpeg_ir::format_id!("alibre"))
            .expect("alibre descriptor registered");
        assert!(
            alibre.extensions().contains(&"ad_drw"),
            "alibre extensions: {:?}",
            alibre.extensions()
        );

        // Minimal MS-CFB v3 with Root Entry -> DRAWING_DATA + VERSION (both regular 4096-byte streams).
        let mut file = vec![0_u8; 512 * 19];
        file[..8].copy_from_slice(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]);
        put_u16(&mut file, 24, 0x003e);
        put_u16(&mut file, 26, 3);
        put_u16(&mut file, 28, 0xfffe);
        put_u16(&mut file, 30, 9);
        put_u16(&mut file, 32, 6);
        put_u32(&mut file, 44, 1);
        put_u32(&mut file, 48, 0);
        put_u32(&mut file, 56, 4096);
        put_u32(&mut file, 60, 0xffff_fffe);
        put_u32(&mut file, 68, 0xffff_fffe);
        for i in 0..109 {
            put_u32(&mut file, 76 + i * 4, 0xffff_ffff);
        }
        put_u32(&mut file, 76, 17);

        let dir = &mut file[512..1024];
        for entry in dir.chunks_exact_mut(128) {
            entry[68..80].fill(0xff);
        }
        // "VERSION" (len 7) < "DRAWING_DATA" (len 12) in MS-CFB length-first order.
        directory_entry(dir, 0, "Root Entry", 5, 1, 0xffff_fffe, 0);
        directory_entry(dir, 1, "VERSION", 2, 0xffff_ffff, 1, 4096);
        put_u32(&mut dir[128..256], 72, 2); // VERSION.right = DRAWING_DATA
        directory_entry(dir, 2, "DRAWING_DATA", 2, 0xffff_ffff, 9, 4096);

        let fat = &mut file[18 * 512..19 * 512];
        fat.fill(0xff);
        put_u32(fat, 0, 0xffff_fffe);
        for s in 1..8 {
            put_u32(fat, s * 4, u32::try_from(s + 1).unwrap());
        }
        put_u32(fat, 8 * 4, 0xffff_fffe);
        for s in 9..16 {
            put_u32(fat, s * 4, u32::try_from(s + 1).unwrap());
        }
        put_u32(fat, 16 * 4, 0xffff_fffe);
        put_u32(fat, 17 * 4, 0xffff_fffd);

        let inspected = run(&file, &inspection()).expect("alibre drawing inspects unambiguously");
        assert_eq!(inspected.format, cadmpeg_ir::format_id!("alibre"));
        assert_eq!(
            inspected
                .summary
                .dialects()
                .expect("dialects")
                .primary()
                .dialect()
                .as_str(),
            "alibre:ad-drw"
        );
    }
}
