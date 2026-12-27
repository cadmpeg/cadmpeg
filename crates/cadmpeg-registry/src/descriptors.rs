// SPDX-License-Identifier: Apache-2.0
//! The compiled format registry.

use cadmpeg_core::scan::{DesignScan, ScanBudget, StopReason};
use cadmpeg_ir::codec::write::{CadirEncoder, Encoder};
use cadmpeg_ir::codec::{Codec, FormatId};

use crate::Format;

type DecoderConstructor = fn() -> Box<dyn Codec>;
type EncoderConstructor = fn() -> Box<dyn Encoder>;
type ScanConstructor = fn(
    cadmpeg_core::decode::View<'_>,
    &cadmpeg_core::scan::ScanBudget<'_>,
) -> cadmpeg_core::scan::DesignScan;

#[cfg(feature = "_codec")]
macro_rules! scan_backend {
    (F3D) => {
        Some(cadmpeg_codec_f3d::F3dCodec::scan_design_with_budget)
    };
    ($name:ident) => {
        None
    };
}

/// Explicit input selection that bypasses content detection.
#[derive(Debug, Clone, Copy)]
pub enum ForcedInput {
    /// Force the registered native codec witnessed by this descriptor.
    Codec(&'static NativeDescriptor),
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

/// Opaque witness that a compiled format has a native decoder.
#[derive(Debug, Clone, Copy)]
pub struct NativeDescriptor {
    id: FormatId,
    input_extensions: &'static [&'static str],
    pub(crate) decoder: DecoderConstructor,
    pub(crate) scanner: Option<ScanConstructor>,
}

impl NativeDescriptor {
    pub(crate) const fn id(&self) -> FormatId {
        self.id
    }

    pub(crate) const fn input_extensions(&self) -> &'static [&'static str] {
        self.input_extensions
    }

    pub(crate) fn scan_with_budget(
        &self,
        input: cadmpeg_core::decode::View<'_>,
        budget: &cadmpeg_core::scan::ScanBudget<'_>,
    ) -> cadmpeg_core::scan::DesignScan {
        if let Some(scan) = self.scanner {
            return scan(input, budget);
        }
        no_design_scan(self.id.as_str(), budget)
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum FormatKind {
    Neutral {
        id: FormatId,
        input_extensions: &'static [&'static str],
    },
    #[cfg(feature = "_codec")]
    Native(NativeDescriptor),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OutputPhysics {
    Text,
    #[cfg(feature = "_binary")]
    Binary,
}

impl OutputPhysics {
    pub(crate) const fn is_binary(self) -> bool {
        match self {
            Self::Text => false,
            #[cfg(feature = "_binary")]
            Self::Binary => true,
        }
    }
}

#[derive(Debug)]
pub(crate) struct OutputDescriptor {
    pub(crate) extensions: &'static [&'static str],
    pub(crate) extension_dialects:
        &'static [(&'static str, cadmpeg_core::dialect::StaticDialectId)],
    pub(crate) physics: OutputPhysics,
    pub(crate) encoder: EncoderConstructor,
}

#[derive(Debug)]
pub(crate) struct FormatDescriptor {
    pub(crate) kind: FormatKind,
}

impl FormatDescriptor {
    pub(crate) const fn id(&self) -> FormatId {
        match &self.kind {
            FormatKind::Neutral { id, .. } => *id,
            #[cfg(feature = "_codec")]
            FormatKind::Native(native) => native.id,
        }
    }

    pub(crate) const fn input_extensions(&self) -> &'static [&'static str] {
        match &self.kind {
            FormatKind::Neutral {
                input_extensions, ..
            } => input_extensions,
            #[cfg(feature = "_codec")]
            FormatKind::Native(native) => native.input_extensions,
        }
    }

    fn forced_input(&'static self) -> ForcedInput {
        match &self.kind {
            FormatKind::Neutral { .. } => ForcedInput::Cadir,
            #[cfg(feature = "_codec")]
            FormatKind::Native(native) => ForcedInput::Codec(native),
        }
    }
}

#[cfg(feature = "_reader")]
macro_rules! reader {
    ($name:ident, $id:expr, $input_exts:expr, $decoder:expr) => {
        pub(super) static $name: $crate::descriptors::FormatDescriptor =
            $crate::descriptors::FormatDescriptor {
                kind: $crate::descriptors::FormatKind::Native(
                    $crate::descriptors::NativeDescriptor {
                        id: $id,
                        input_extensions: $input_exts,
                        decoder: $decoder,
                        scanner: scan_backend!($name),
                    },
                ),
            };
    };
}

#[cfg(feature = "_writer")]
macro_rules! writable {
    ($name:ident, $output:ident, $id:expr, $input_exts:expr, $decoder:expr, $output_exts:expr, $physics:expr, $encoder:expr) => {
        writable!(
            $name,
            $output,
            $id,
            $input_exts,
            $decoder,
            $output_exts,
            $physics,
            $encoder,
            &[]
        );
    };
    ($name:ident, $output:ident, $id:expr, $input_exts:expr, $decoder:expr, $output_exts:expr, $physics:expr, $encoder:expr, $extension_dialects:expr) => {
        pub(super) static $output: $crate::descriptors::OutputDescriptor =
            $crate::descriptors::OutputDescriptor {
                extensions: $output_exts,
                extension_dialects: $extension_dialects,
                physics: $physics,
                encoder: $encoder,
            };
        pub(super) static $name: $crate::descriptors::FormatDescriptor =
            $crate::descriptors::FormatDescriptor {
                kind: $crate::descriptors::FormatKind::Native(
                    $crate::descriptors::NativeDescriptor {
                        id: $id,
                        input_extensions: $input_exts,
                        decoder: $decoder,
                        scanner: scan_backend!($name),
                    },
                ),
            };
    };
}

#[cfg(feature = "step")]
writable!(
    STEP,
    STEP_OUTPUT,
    cadmpeg_ir::format_id!("step"),
    &["step", "stp", "stpz", "stpa", "stpx", "stpxz"],
    || Box::new(cadmpeg_codec_step::StepCodec::default()),
    &["step", "stp"],
    OutputPhysics::Text,
    || Box::new(crate::step_shells::StepWriter)
);
#[cfg(feature = "onshape")]
reader!(
    ONSHAPE,
    cadmpeg_ir::format_id!("onshape"),
    &["onshape-bundle"],
    || Box::new(cadmpeg_codec_onshape::OnshapeCodec::new(|ctx, view| {
        let step = cadmpeg_codec_step::StepCodec::default();
        let token = cadmpeg_ir::codec::Codec::native_token(&step);
        cadmpeg_ir::codec::CodecBackend::decode_impl(&step, ctx, token, view)
    }))
);
#[cfg(feature = "brep")]
writable!(
    BREP,
    BREP_OUTPUT,
    cadmpeg_ir::format_id!("brep"),
    &["brep", "brp"],
    || Box::new(cadmpeg_codec_brep::BrepCodec),
    &["brep", "brp"],
    OutputPhysics::Text,
    || Box::new(cadmpeg_codec_brep::BrepEncoder::new(
        cadmpeg_codec_freecad::plan_brep_file
    ))
);
#[cfg(feature = "usd")]
writable!(
    USD,
    USD_OUTPUT,
    cadmpeg_ir::format_id!("usd"),
    &["usd", "usda", "usdc", "usdz"],
    || Box::new(cadmpeg_codec_usd::UsdCodec),
    &["usda", "usd", "usdz", "usdc"],
    OutputPhysics::Text,
    || Box::new(cadmpeg_codec_usd::UsdCodec),
    &[
        (
            "usdz",
            cadmpeg_core::dialect::StaticDialectId::new("usd:usdz").unwrap()
        ),
        (
            "usdc",
            cadmpeg_core::dialect::StaticDialectId::new("usd:usdc-0.8.0").unwrap()
        )
    ]
);
#[cfg(all(feature = "solidcraft", feature = "step"))]
fn export_solidcraft_step(
    ir: &cadmpeg_ir::document::CadIr,
) -> Result<Vec<u8>, cadmpeg_core::CodecError> {
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::codec::write::EncodeInput;
    use cadmpeg_ir::report::{
        loss::{LossCategory, LossTaxonomy},
        Severity,
    };
    let plan = cadmpeg_codec_step::StepCodec::default()
        .plan(EncodeInput::new(ir, None))
        .map_err(|error| CodecError::NotImplemented(format!("STEP export failed: {error}")))?;
    for loss in &plan.report().losses {
        if loss.severity >= Severity::Error
            || (loss.severity >= Severity::Warning
                && (matches!(
                    loss.code.category(),
                    LossCategory::Geometry | LossCategory::Topology
                ) || matches!(
                    loss.code.taxonomy(),
                    LossTaxonomy::GeometryNotTransferred
                        | LossTaxonomy::TopologyNotTransferred
                        | LossTaxonomy::MissingGeometryStream
                        | LossTaxonomy::SourceTopologyInvalid
                        | LossTaxonomy::NoExportableSolids
                        | LossTaxonomy::HiddenBodyOmitted
                        | LossTaxonomy::BodyTransformNotApplied
                )))
        {
            return Err(CodecError::NotImplemented(format!(
                "STEP export loss: {}",
                loss.message
            )));
        }
    }
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes)
        .map_err(|error| CodecError::NotImplemented(format!("STEP export failed: {error}")))?;
    Ok(bytes)
}

#[cfg(feature = "solidcraft")]
writable!(
    SOLIDCRAFT,
    SOLIDCRAFT_OUTPUT,
    cadmpeg_ir::format_id!("solidcraft"),
    &["sc", "solidcraft"],
    || Box::new(cadmpeg_codec_solidcraft::SolidcraftCodec),
    &["solidcraft", "sc"],
    OutputPhysics::Binary,
    || {
        #[cfg(feature = "step")]
        {
            Box::new(
                cadmpeg_codec_solidcraft::SolidcraftEncoder::with_step_exporter(
                    export_solidcraft_step,
                ),
            )
        }
        #[cfg(not(feature = "step"))]
        {
            Box::new(cadmpeg_codec_solidcraft::SolidcraftCodec)
        }
    }
);
mod formats;
pub(crate) use formats::FORMAT_DESCRIPTORS;

static CADIR_OUTPUT: OutputDescriptor = OutputDescriptor {
    extensions: &["cadir", "json"],
    extension_dialects: &[],
    physics: OutputPhysics::Text,
    encoder: || Box::new(CadirEncoder),
};
static CADIR: FormatDescriptor = FormatDescriptor {
    kind: FormatKind::Neutral {
        id: cadmpeg_ir::format_id!("cadir"),
        input_extensions: &["cadir", "json"],
    },
};
impl Format {
    pub(crate) fn descriptor(self) -> (&'static FormatDescriptor, &'static OutputDescriptor) {
        match self {
            Self::Cadir => (&CADIR, &CADIR_OUTPUT),
            #[cfg(feature = "step")]
            Self::Step => (&STEP, &STEP_OUTPUT),
            #[cfg(feature = "fcstd")]
            Self::Fcstd => (&formats::FCSTD, &formats::FCSTD_OUTPUT),
            #[cfg(feature = "f3d")]
            Self::F3d => (&formats::F3D, &formats::F3D_OUTPUT),
            #[cfg(feature = "sldprt")]
            Self::Sldprt => (&formats::SLDPRT, &formats::SLDPRT_OUTPUT),
            #[cfg(feature = "rhino")]
            Self::Rhino => (&formats::RHINO, &formats::RHINO_OUTPUT),
            #[cfg(feature = "iges")]
            Self::Iges => (&formats::IGES, &formats::IGES_OUTPUT),
            #[cfg(feature = "usd")]
            Self::Usd => (&USD, &USD_OUTPUT),
            #[cfg(feature = "solidcraft")]
            Self::Solidcraft => (&SOLIDCRAFT, &SOLIDCRAFT_OUTPUT),
            #[cfg(feature = "xt")]
            Self::Xt => (&formats::XT, &formats::XT_OUTPUT),
            #[cfg(feature = "brep")]
            Self::Brep => (&BREP, &BREP_OUTPUT),
            #[cfg(feature = "stl")]
            Self::Stl => (&formats::STL, &formats::STL_OUTPUT),
            #[cfg(feature = "obj")]
            Self::Obj => (&formats::OBJ, &formats::OBJ_OUTPUT),
            #[cfg(feature = "3mf")]
            Self::ThreeMf => (&formats::THREE_MF, &formats::THREE_MF_OUTPUT),
            #[cfg(feature = "ply")]
            Self::Ply => (&formats::PLY, &formats::PLY_OUTPUT),
            #[cfg(feature = "off")]
            Self::Off => (&formats::OFF, &formats::OFF_OUTPUT),
        }
    }
}

/// Resolves the CLI's forced-input vocabulary from the compiled descriptors.
pub fn forced_input(name: &str) -> Result<Option<ForcedInput>, crate::registry::RegistryLoadError> {
    let canonical = crate::registry::canonical_format_name(name)?;
    Ok(canonical.and_then(|canonical| {
        FORMAT_DESCRIPTORS
            .iter()
            .find(|descriptor| canonical == descriptor.id().as_str())
            .map(|descriptor| descriptor.forced_input())
    }))
}

/// Every forced-input spelling accepted by this build.
pub fn input_names() -> Result<Vec<&'static str>, crate::registry::RegistryLoadError> {
    let mut names = Vec::new();
    for descriptor in FORMAT_DESCRIPTORS {
        names.extend(crate::registry::format_words(descriptor.id().as_str())?);
    }
    Ok(names)
}

pub(crate) fn no_design_scan(format: &str, budget: &ScanBudget<'_>) -> DesignScan {
    let mut scan = DesignScan::new(Some(format));
    scan.finish(
        budget,
        Err(StopReason::Unsupported("reader has no design scan".into())),
    );
    scan
}

#[cfg(test)]
mod tests {
    use super::{forced_input, input_names, FORMAT_DESCRIPTORS};
    use crate::Format;
    use std::collections::BTreeSet;

    #[cfg(all(feature = "solidcraft", feature = "step"))]
    #[test]
    fn solidcraft_step_export_allows_a_construction_only_coedge_curve() {
        use cadmpeg_ir::topology::{CoedgeUseCurve, ParameterInterval};

        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let mut local = ir.geometry.curves[0].clone();
        local.id = "solidcraft:test:curve#construction".try_into().unwrap();
        ir.geometry.coedges[0].use_curve = Some(CoedgeUseCurve {
            curve: local.id.clone(),
            parameter_range: ParameterInterval::new([0.0, 1.0]).unwrap(),
        });
        ir.geometry.curves.push(local);
        let bytes = super::export_solidcraft_step(&ir).unwrap();
        assert!(bytes.starts_with(b"ISO-10303-21;"));
    }

    #[test]
    fn compiled_descriptors_have_unique_ids_and_consistent_capabilities() {
        for format in Format::all() {
            assert!(
                FORMAT_DESCRIPTORS
                    .iter()
                    .any(|descriptor| std::ptr::eq(*descriptor, format.descriptor().0)),
                "{format:?} is absent from FORMAT_DESCRIPTORS"
            );
        }
        let mut ids = BTreeSet::new();
        for descriptor in FORMAT_DESCRIPTORS {
            assert!(
                ids.insert(descriptor.id()),
                "duplicate {} descriptor",
                descriptor.id()
            );
            assert!(
                crate::registry::format_words(descriptor.id().as_str())
                    .expect("embedded registry loads")
                    .next()
                    .is_some(),
                "{} has no identity-registry format name",
                descriptor.id()
            );
            assert!(
                !descriptor.input_extensions().is_empty(),
                "{} has no input extension",
                descriptor.id()
            );
            if let Some(format) =
                Format::from_name(descriptor.id().as_str()).expect("embedded registry loads")
            {
                let output = format.descriptor().1;
                assert!(!output.extensions.is_empty());
                assert_eq!(
                    crate::registry::canonical_format_name(descriptor.id().as_str())
                        .expect("embedded registry loads"),
                    Some(descriptor.id().as_str()),
                    "{} output format is absent from crates/cadmpeg-registry/docs/dialects.toml",
                    descriptor.id()
                );
            }
        }
    }

    #[test]
    fn every_registry_word_resolves_through_its_descriptor() {
        for descriptor in FORMAT_DESCRIPTORS {
            let expected = descriptor.forced_input();
            for name in crate::registry::format_words(descriptor.id().as_str())
                .expect("embedded registry loads")
            {
                assert_eq!(
                    forced_input(name).expect("embedded registry loads"),
                    Some(expected),
                    "{name}"
                );
            }
        }
    }

    #[test]
    fn input_names_are_unique() {
        let mut names = BTreeSet::new();
        for name in input_names().expect("embedded registry loads") {
            assert!(names.insert(name), "duplicate input format word {name:?}");
        }
    }
}
