// SPDX-License-Identifier: Apache-2.0
//! The compiled format registry.

use cadmpeg_ir::codec::write::{CadirEncoder, Encoder};
use cadmpeg_ir::codec::{Codec, FormatId};

use crate::{ForcedInput, Format};

type DecoderConstructor = fn() -> Box<dyn Codec>;
type EncoderConstructor = fn() -> Box<dyn Encoder>;
type ScanConstructor = fn(
    cadmpeg_core::decode::View<'_>,
    &cadmpeg_core::scan::ScanBudget<'_>,
) -> cadmpeg_core::scan::DesignScan;

#[cfg(any(
    feature = "fcstd",
    feature = "f3d",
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
    feature = "mesh",
    feature = "pvz",
    feature = "usd",
    feature = "solidedge",
    feature = "ironcad",
    feature = "edrawings",
    feature = "alibre",
    feature = "onshape",
    feature = "solidcraft",
    feature = "shapr3d",
    feature = "vwx",
    feature = "3dxml",
    feature = "skp",
    feature = "prc",
    feature = "rvt",
    feature = "jt",
    feature = "dwg",
    feature = "zw3d"
))]
macro_rules! scan_backend {
    (F3D) => {
        Some(cadmpeg_codec_f3d::F3dCodec::scan_design_with_budget)
    };
    ($name:ident) => {
        None
    };
}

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
        crate::scan::no_design_scan(self.id.as_str(), budget)
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum FormatKind {
    Neutral {
        id: FormatId,
        input_extensions: &'static [&'static str],
    },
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
        feature = "mesh",
        feature = "pvz",
        feature = "edrawings",
        feature = "alibre",
        feature = "usd",
        feature = "onshape",
        feature = "solidcraft",
        feature = "shapr3d",
        feature = "vwx",
        feature = "3dxml",
        feature = "skp",
        feature = "prc",
        feature = "rvt",
        feature = "jt",
        feature = "dwg",
        feature = "zw3d"
    ))]
    Native(NativeDescriptor),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OutputPhysics {
    Text,
    #[cfg(any(
        feature = "fcstd",
        feature = "f3d",
        feature = "sldprt",
        feature = "rhino",
        feature = "solidcraft",
        feature = "xt",
        feature = "mesh"
    ))]
    Binary,
}

impl OutputPhysics {
    pub(crate) const fn is_binary(self) -> bool {
        match self {
            Self::Text => false,
            #[cfg(any(
                feature = "fcstd",
                feature = "f3d",
                feature = "sldprt",
                feature = "rhino",
                feature = "solidcraft",
                feature = "xt",
                feature = "mesh"
            ))]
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
                feature = "mesh",
                feature = "pvz",
                feature = "edrawings",
                feature = "alibre",
                feature = "usd",
                feature = "onshape",
                feature = "solidcraft",
                feature = "shapr3d",
                feature = "vwx",
                feature = "3dxml",
                feature = "skp",
                feature = "prc",
                feature = "rvt",
                feature = "jt",
                feature = "dwg",
                feature = "zw3d"
            ))]
            FormatKind::Native(native) => native.id,
        }
    }

    pub(crate) const fn input_extensions(&self) -> &'static [&'static str] {
        match &self.kind {
            FormatKind::Neutral {
                input_extensions, ..
            } => input_extensions,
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
                feature = "mesh",
                feature = "pvz",
                feature = "edrawings",
                feature = "alibre",
                feature = "usd",
                feature = "onshape",
                feature = "solidcraft",
                feature = "shapr3d",
                feature = "vwx",
                feature = "3dxml",
                feature = "skp",
                feature = "prc",
                feature = "rvt",
                feature = "jt",
                feature = "dwg",
                feature = "zw3d"
            ))]
            FormatKind::Native(native) => native.input_extensions,
        }
    }

    fn forced_input(&'static self) -> ForcedInput {
        match &self.kind {
            FormatKind::Neutral { .. } => ForcedInput::Cadir,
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
                feature = "mesh",
                feature = "pvz",
                feature = "edrawings",
                feature = "alibre",
                feature = "usd",
                feature = "onshape",
                feature = "solidcraft",
                feature = "shapr3d",
                feature = "vwx",
                feature = "3dxml",
                feature = "skp",
                feature = "prc",
                feature = "rvt",
                feature = "jt",
                feature = "dwg",
                feature = "zw3d"
            ))]
            FormatKind::Native(native) => ForcedInput::Codec(native),
        }
    }
}

#[cfg(any(
    feature = "solidedge",
    feature = "ironcad",
    feature = "inventor",
    feature = "catia",
    feature = "creo",
    feature = "nx",
    feature = "sat",
    feature = "pvz",
    feature = "edrawings",
    feature = "alibre",
    feature = "onshape",
    feature = "shapr3d",
    feature = "vwx",
    feature = "3dxml",
    feature = "skp",
    feature = "prc",
    feature = "rvt",
    feature = "jt",
    feature = "dwg",
    feature = "mesh",
    feature = "zw3d"
))]
macro_rules! reader {
    ($name:ident, $id:expr, $input_exts:expr, $decoder:expr) => {
        static $name: FormatDescriptor = FormatDescriptor {
            kind: FormatKind::Native(NativeDescriptor {
                id: $id,
                input_extensions: $input_exts,
                decoder: $decoder,
                scanner: scan_backend!($name),
            }),
        };
    };
}

#[cfg(any(
    feature = "fcstd",
    feature = "f3d",
    feature = "sldprt",
    feature = "rhino",
    feature = "step",
    feature = "iges",
    feature = "usd",
    feature = "solidcraft",
    feature = "xt",
    feature = "mesh"
))]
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
        static $output: OutputDescriptor = OutputDescriptor {
            extensions: $output_exts,
            extension_dialects: $extension_dialects,
            physics: $physics,
            encoder: $encoder,
        };
        static $name: FormatDescriptor = FormatDescriptor {
            kind: FormatKind::Native(NativeDescriptor {
                id: $id,
                input_extensions: $input_exts,
                decoder: $decoder,
                scanner: scan_backend!($name),
            }),
        };
    };
}

#[cfg(feature = "fcstd")]
writable!(
    FCSTD,
    FCSTD_OUTPUT,
    cadmpeg_ir::format_id!("fcstd"),
    &["fcstd"],
    || Box::new(cadmpeg_codec_freecad::FcstdCodec),
    &["fcstd"],
    OutputPhysics::Binary,
    || Box::new(cadmpeg_codec_freecad::FcstdCodec)
);
#[cfg(feature = "f3d")]
writable!(
    F3D,
    F3D_OUTPUT,
    cadmpeg_ir::format_id!("f3d"),
    &["f3d", "f3z"],
    || Box::new(cadmpeg_codec_f3d::F3dCodec),
    &["f3d"],
    OutputPhysics::Binary,
    || Box::new(cadmpeg_codec_f3d::F3dCodec)
);
#[cfg(feature = "solidedge")]
reader!(
    SOLIDEDGE,
    cadmpeg_ir::format_id!("solidedge"),
    &["par", "psm", "asm", "dft"],
    || Box::new(cadmpeg_codec_solidedge::SolidEdgeCodec)
);
#[cfg(feature = "ironcad")]
reader!(IRONCAD, cadmpeg_ir::format_id!("ironcad"), &["ics"], || {
    Box::new(cadmpeg_codec_ironcad::IronCadCodec)
});
#[cfg(feature = "shapr3d")]
reader!(
    SHAPR3D,
    cadmpeg_ir::format_id!("shapr3d"),
    &["shapr"],
    || { Box::new(cadmpeg_codec_shapr3d::Shapr3dCodec) }
);
#[cfg(feature = "vwx")]
reader!(VWX, cadmpeg_ir::format_id!("vwx"), &["vwx"], || {
    Box::new(cadmpeg_codec_vwx::VwxCodec)
});
#[cfg(feature = "3dxml")]
reader!(
    THREE_DXML,
    cadmpeg_ir::format_id!("3dxml"),
    &["3dxml"],
    || { Box::new(cadmpeg_codec_3dxml::ThreeDxmlCodec) }
);
#[cfg(feature = "skp")]
reader!(SKP, cadmpeg_ir::format_id!("skp"), &["skp", "skb"], || {
    Box::new(cadmpeg_codec_skp::SkpCodec)
});
#[cfg(feature = "prc")]
reader!(PRC, cadmpeg_ir::format_id!("prc"), &["prc", "pdf"], || {
    Box::new(cadmpeg_codec_prc::PrcCodec)
});
#[cfg(feature = "rvt")]
reader!(RVT, cadmpeg_ir::format_id!("rvt"), &["rvt", "rfa"], || {
    Box::new(cadmpeg_codec_rvt::RvtCodec)
});
#[cfg(feature = "jt")]
reader!(JT, cadmpeg_ir::format_id!("jt"), &["jt"], || Box::new(
    cadmpeg_codec_jt::JtCodec
));
#[cfg(feature = "dwg")]
reader!(DWG, cadmpeg_ir::format_id!("dwg"), &["dwg"], || {
    Box::new(cadmpeg_codec_dwg::DwgCodec)
});
#[cfg(feature = "zw3d")]
reader!(
    ZW3D,
    cadmpeg_ir::format_id!("zw3d"),
    &["z3", "z3prt", "z3asm"],
    || Box::new(cadmpeg_codec_zw3d::Zw3dCodec)
);
#[cfg(feature = "inventor")]
reader!(
    INVENTOR,
    cadmpeg_ir::format_id!("inventor"),
    &["ipt", "iam"],
    || { Box::new(cadmpeg_codec_inventor::InventorCodec) }
);
#[cfg(feature = "sldprt")]
writable!(
    SLDPRT,
    SLDPRT_OUTPUT,
    cadmpeg_ir::format_id!("sldprt"),
    &["sldprt", "sldasm"],
    || Box::new(cadmpeg_codec_sldprt::SldprtCodec),
    &["sldprt", "sldasm"],
    OutputPhysics::Binary,
    || Box::new(cadmpeg_codec_sldprt::SldprtCodec)
);
#[cfg(feature = "catia")]
reader!(CATIA, cadmpeg_ir::format_id!("catia"), &["catpart"], || {
    Box::new(cadmpeg_codec_catia::CatiaCodec)
});
#[cfg(feature = "creo")]
reader!(CREO, cadmpeg_ir::format_id!("creo"), &["prt"], || Box::new(
    cadmpeg_codec_creo::CreoCodec
));
#[cfg(feature = "nx")]
reader!(NX, cadmpeg_ir::format_id!("nx"), &["prt"], || Box::new(
    cadmpeg_codec_nx::NxCodec
));
#[cfg(feature = "rhino")]
writable!(
    RHINO,
    RHINO_OUTPUT,
    cadmpeg_ir::format_id!("rhino"),
    &["3dm"],
    || Box::new(cadmpeg_codec_rhino::RhinoCodec),
    &["3dm"],
    OutputPhysics::Binary,
    || Box::new(cadmpeg_codec_rhino::RhinoCodec)
);
#[cfg(feature = "step")]
writable!(
    STEP,
    STEP_OUTPUT,
    cadmpeg_ir::format_id!("step"),
    &["step", "stp", "stpz", "stpa"],
    || Box::new(cadmpeg_codec_step::StepCodec::default()),
    &["step", "stp"],
    OutputPhysics::Text,
    || Box::new(crate::step_shells::StepWriter)
);
#[cfg(feature = "iges")]
writable!(
    IGES,
    IGES_OUTPUT,
    cadmpeg_ir::format_id!("iges"),
    &["iges", "igs"],
    || Box::new(cadmpeg_codec_iges::IgesCodec),
    &["iges", "igs"],
    OutputPhysics::Text,
    || Box::new(cadmpeg_codec_iges::IgesCodec)
);
#[cfg(feature = "sat")]
reader!(
    SAT,
    cadmpeg_ir::format_id!("sat"),
    &["sat", "sab", "smt", "smb"],
    || Box::new(cadmpeg_codec_sat::SatCodec)
);
#[cfg(feature = "xt")]
writable!(
    XT,
    XT_OUTPUT,
    cadmpeg_ir::format_id!("xt"),
    &["x_b", "x_t"],
    || Box::new(cadmpeg_codec_xt::XtCodec),
    &["x_b"],
    OutputPhysics::Binary,
    || Box::new(cadmpeg_codec_xt::XtCodec)
);
#[cfg(feature = "fcstd")]
writable!(
    BREP,
    BREP_OUTPUT,
    cadmpeg_ir::format_id!("brep"),
    &["brep", "brp"],
    || Box::new(cadmpeg_codec_freecad::BrepCodec),
    &["brep", "brp"],
    OutputPhysics::Text,
    || Box::new(cadmpeg_codec_freecad::BrepCodec)
);
#[cfg(feature = "mesh")]
writable!(
    STL,
    STL_OUTPUT,
    cadmpeg_ir::format_id!("stl"),
    &["stl"],
    || Box::new(cadmpeg_codec_mesh::StlCodec),
    &["stl"],
    OutputPhysics::Binary,
    || Box::new(cadmpeg_codec_mesh::StlCodec)
);
#[cfg(feature = "mesh")]
writable!(
    OBJ,
    OBJ_OUTPUT,
    cadmpeg_ir::format_id!("obj"),
    &["obj"],
    || Box::new(cadmpeg_codec_mesh::ObjCodec),
    &["obj"],
    OutputPhysics::Text,
    || Box::new(cadmpeg_codec_mesh::ObjCodec)
);
#[cfg(feature = "mesh")]
writable!(
    THREE_MF,
    THREE_MF_OUTPUT,
    cadmpeg_ir::format_id!("3mf"),
    &["3mf"],
    || Box::new(cadmpeg_codec_mesh::ThreeMfCodec),
    &["3mf"],
    OutputPhysics::Binary,
    || Box::new(cadmpeg_codec_mesh::ThreeMfCodec)
);
#[cfg(feature = "mesh")]
writable!(
    PLY,
    PLY_OUTPUT,
    cadmpeg_ir::format_id!("ply"),
    &["ply"],
    || Box::new(cadmpeg_codec_mesh::PlyCodec),
    &["ply"],
    OutputPhysics::Binary,
    || Box::new(cadmpeg_codec_mesh::PlyCodec)
);
#[cfg(feature = "mesh")]
writable!(
    OFF,
    OFF_OUTPUT,
    cadmpeg_ir::format_id!("off"),
    &["off"],
    || Box::new(cadmpeg_codec_mesh::OffCodec),
    &["off"],
    OutputPhysics::Text,
    || Box::new(cadmpeg_codec_mesh::OffCodec)
);
#[cfg(feature = "mesh")]
reader!(
    GLTF,
    cadmpeg_ir::format_id!("gltf"),
    &["gltf", "glb"],
    || Box::new(cadmpeg_codec_mesh::GltfCodec)
);
#[cfg(feature = "mesh")]
reader!(COLLADA, cadmpeg_ir::format_id!("dae"), &["dae"], || {
    Box::new(cadmpeg_codec_mesh::ColladaCodec)
});
#[cfg(feature = "pvz")]
reader!(PVZ, cadmpeg_ir::format_id!("pvz"), &["pvz"], || Box::new(
    cadmpeg_codec_pvz::PvzCodec
));
#[cfg(feature = "alibre")]
reader!(
    ALIBRE,
    cadmpeg_ir::format_id!("alibre"),
    &["ad_prt", "ad_asm"],
    || Box::new(cadmpeg_codec_alibre::AlibreCodec)
);
#[cfg(feature = "edrawings")]
reader!(
    EDRAWINGS,
    cadmpeg_ir::format_id!("edrawings"),
    &["easm", "edrw", "eprt"],
    || Box::new(cadmpeg_codec_edrawings::EdrawingsCodec)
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
pub(crate) static FORMAT_DESCRIPTORS: &[&FormatDescriptor] = &[
    #[cfg(feature = "fcstd")]
    &FCSTD,
    #[cfg(feature = "fcstd")]
    &BREP,
    #[cfg(feature = "f3d")]
    &F3D,
    #[cfg(feature = "inventor")]
    &INVENTOR,
    #[cfg(feature = "solidedge")]
    &SOLIDEDGE,
    #[cfg(feature = "ironcad")]
    &IRONCAD,
    #[cfg(feature = "sldprt")]
    &SLDPRT,
    #[cfg(feature = "catia")]
    &CATIA,
    #[cfg(feature = "creo")]
    &CREO,
    #[cfg(feature = "nx")]
    &NX,
    #[cfg(feature = "rhino")]
    &RHINO,
    #[cfg(feature = "step")]
    &STEP,
    #[cfg(feature = "iges")]
    &IGES,
    #[cfg(feature = "sat")]
    &SAT,
    #[cfg(feature = "pvz")]
    &PVZ,
    #[cfg(feature = "edrawings")]
    &EDRAWINGS,
    #[cfg(feature = "alibre")]
    &ALIBRE,
    #[cfg(feature = "usd")]
    &USD,
    #[cfg(feature = "onshape")]
    &ONSHAPE,
    #[cfg(feature = "solidcraft")]
    &SOLIDCRAFT,
    #[cfg(feature = "shapr3d")]
    &SHAPR3D,
    #[cfg(feature = "vwx")]
    &VWX,
    #[cfg(feature = "skp")]
    &SKP,
    #[cfg(feature = "prc")]
    &PRC,
    #[cfg(feature = "rvt")]
    &RVT,
    #[cfg(feature = "dwg")]
    &DWG,
    #[cfg(feature = "zw3d")]
    &ZW3D,
    #[cfg(feature = "xt")]
    &XT,
    #[cfg(feature = "3dxml")]
    &THREE_DXML,
    #[cfg(feature = "jt")]
    &JT,
    #[cfg(feature = "mesh")]
    &STL,
    #[cfg(feature = "mesh")]
    &OBJ,
    #[cfg(feature = "mesh")]
    &THREE_MF,
    #[cfg(feature = "mesh")]
    &PLY,
    #[cfg(feature = "mesh")]
    &OFF,
    #[cfg(feature = "mesh")]
    &GLTF,
    #[cfg(feature = "mesh")]
    &COLLADA,
    &CADIR,
];

impl Format {
    pub(crate) fn descriptor(self) -> (&'static FormatDescriptor, &'static OutputDescriptor) {
        match self {
            Self::Cadir => (&CADIR, &CADIR_OUTPUT),
            #[cfg(feature = "step")]
            Self::Step => (&STEP, &STEP_OUTPUT),
            #[cfg(feature = "fcstd")]
            Self::Fcstd => (&FCSTD, &FCSTD_OUTPUT),
            #[cfg(feature = "fcstd")]
            Self::Brep => (&BREP, &BREP_OUTPUT),
            #[cfg(feature = "f3d")]
            Self::F3d => (&F3D, &F3D_OUTPUT),
            #[cfg(feature = "sldprt")]
            Self::Sldprt => (&SLDPRT, &SLDPRT_OUTPUT),
            #[cfg(feature = "rhino")]
            Self::Rhino => (&RHINO, &RHINO_OUTPUT),
            #[cfg(feature = "iges")]
            Self::Iges => (&IGES, &IGES_OUTPUT),
            #[cfg(feature = "usd")]
            Self::Usd => (&USD, &USD_OUTPUT),
            #[cfg(feature = "solidcraft")]
            Self::Solidcraft => (&SOLIDCRAFT, &SOLIDCRAFT_OUTPUT),
            #[cfg(feature = "xt")]
            Self::Xt => (&XT, &XT_OUTPUT),
            #[cfg(feature = "mesh")]
            Self::Stl => (&STL, &STL_OUTPUT),
            #[cfg(feature = "mesh")]
            Self::Obj => (&OBJ, &OBJ_OUTPUT),
            #[cfg(feature = "mesh")]
            Self::ThreeMf => (&THREE_MF, &THREE_MF_OUTPUT),
            #[cfg(feature = "mesh")]
            Self::Ply => (&PLY, &PLY_OUTPUT),
            #[cfg(feature = "mesh")]
            Self::Off => (&OFF, &OFF_OUTPUT),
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
