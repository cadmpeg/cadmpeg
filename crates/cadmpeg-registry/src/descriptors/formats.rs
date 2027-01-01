// SPDX-License-Identifier: Apache-2.0
//! Written by `scripts/format_manifests.py` from each codec's `format.toml`.

#[cfg(feature = "3dxml")]
reader!(
    THREE_DXML,
    cadmpeg_ir::format_id!("3dxml"),
    &["3dxml", "3dxc"],
    || Box::new(cadmpeg_codec_3dxml::ThreeDxmlCodec)
);
#[cfg(feature = "3mf")]
writable!(
    THREE_MF,
    THREE_MF_OUTPUT,
    cadmpeg_ir::format_id!("3mf"),
    &["3mf"],
    || Box::new(cadmpeg_codec_3mf::ThreeMfCodec),
    &["3mf"],
    super::OutputPhysics::Binary,
    || Box::new(cadmpeg_codec_3mf::ThreeMfCodec)
);
#[cfg(feature = "alibre")]
reader!(
    ALIBRE,
    cadmpeg_ir::format_id!("alibre"),
    &["ad_prt", "ad_asm", "ad_drw"],
    || Box::new(cadmpeg_codec_alibre::AlibreCodec)
);
#[cfg(feature = "brlcad")]
reader!(BRLCAD, cadmpeg_ir::format_id!("brlcad"), &["g"], || {
    Box::new(cadmpeg_codec_brlcad::BrlcadCodec)
});
#[cfg(feature = "c3d")]
reader!(C3D, cadmpeg_ir::format_id!("c3d"), &["c3d"], || Box::new(
    cadmpeg_codec_c3d::C3dCodec
));
#[cfg(feature = "catia")]
reader!(
    CATIA,
    cadmpeg_ir::format_id!("catia"),
    &["catpart", "catproduct", "catdrawing"],
    || Box::new(cadmpeg_codec_catia::CatiaCodec)
);
#[cfg(feature = "catiav4")]
reader!(
    CATIAV4,
    cadmpeg_ir::format_id!("catiav4"),
    &["model", "exp"],
    || Box::new(cadmpeg_codec_catiav4::CatiaV4Codec)
);
#[cfg(feature = "cgr")]
reader!(CGR, cadmpeg_ir::format_id!("cgr"), &["cgr"], || Box::new(
    cadmpeg_codec_cgr::CgrCodec
));
#[cfg(feature = "ckd")]
reader!(CKD, cadmpeg_ir::format_id!("ckd"), &["ckd"], || Box::new(
    cadmpeg_codec_ckd::CkdCodec
));
#[cfg(feature = "cocreate")]
reader!(
    COCREATE,
    cadmpeg_ir::format_id!("cocreate"),
    &["pkg", "bdl", "sdpc", "sdac"],
    || Box::new(cadmpeg_codec_cocreate::CoCreateCodec)
);
#[cfg(feature = "creo")]
reader!(
    CREO,
    cadmpeg_ir::format_id!("creo"),
    &["prt", "asm", "drw"],
    || Box::new(cadmpeg_codec_creo::CreoCodec)
);
#[cfg(feature = "dae")]
reader!(DAE, cadmpeg_ir::format_id!("dae"), &["dae"], || Box::new(
    cadmpeg_codec_dae::ColladaCodec
));
#[cfg(feature = "dgn")]
reader!(DGN, cadmpeg_ir::format_id!("dgn"), &["dgn"], || Box::new(
    cadmpeg_codec_dgn::DgnCodec
));
#[cfg(feature = "dwf")]
reader!(DWF, cadmpeg_ir::format_id!("dwf"), &["dwf", "dwfx"], || {
    Box::new(cadmpeg_codec_dwf::DwfCodec)
});
#[cfg(feature = "dwg")]
reader!(DWG, cadmpeg_ir::format_id!("dwg"), &["dwg"], || Box::new(
    cadmpeg_codec_dwg::DwgCodec
));
#[cfg(feature = "dxf")]
reader!(DXF, cadmpeg_ir::format_id!("dxf"), &["dxf"], || Box::new(
    cadmpeg_codec_dxf::DxfCodec
));
#[cfg(feature = "edrawings")]
reader!(
    EDRAWINGS,
    cadmpeg_ir::format_id!("edrawings"),
    &["easm", "edrw", "eprt"],
    || Box::new(cadmpeg_codec_edrawings::EdrawingsCodec)
);
#[cfg(feature = "f3d")]
writable!(
    F3D,
    F3D_OUTPUT,
    cadmpeg_ir::format_id!("f3d"),
    &["f3d", "f3z"],
    || Box::new(cadmpeg_codec_f3d::F3dCodec),
    &["f3d"],
    super::OutputPhysics::Binary,
    || Box::new(cadmpeg_codec_f3d::F3dCodec)
);
#[cfg(feature = "fbx")]
reader!(FBX, cadmpeg_ir::format_id!("fbx"), &["fbx"], || Box::new(
    cadmpeg_codec_fbx::FbxCodec
));
#[cfg(feature = "fcstd")]
writable!(
    FCSTD,
    FCSTD_OUTPUT,
    cadmpeg_ir::format_id!("fcstd"),
    &["fcstd"],
    || Box::new(cadmpeg_codec_freecad::FcstdCodec),
    &["fcstd"],
    super::OutputPhysics::Binary,
    || Box::new(cadmpeg_codec_freecad::FcstdCodec)
);
#[cfg(feature = "gltf")]
reader!(
    GLTF,
    cadmpeg_ir::format_id!("gltf"),
    &["gltf", "glb"],
    || Box::new(cadmpeg_codec_gltf::GltfCodec)
);
#[cfg(feature = "idf")]
reader!(IDF, cadmpeg_ir::format_id!("idf"), &["emn", "emp"], || {
    Box::new(cadmpeg_codec_idf::IdfCodec)
});
#[cfg(feature = "idx")]
reader!(IDX, cadmpeg_ir::format_id!("idx"), &["idx"], || Box::new(
    cadmpeg_codec_idx::IdxCodec
));
#[cfg(feature = "ifc")]
reader!(
    IFC,
    cadmpeg_ir::format_id!("ifc"),
    &["ifc", "ifczip"],
    || Box::new(cadmpeg_codec_ifc::IfcCodec)
);
#[cfg(feature = "iges")]
writable!(
    IGES,
    IGES_OUTPUT,
    cadmpeg_ir::format_id!("iges"),
    &["iges", "igs"],
    || Box::new(cadmpeg_codec_iges::IgesCodec),
    &["iges", "igs"],
    super::OutputPhysics::Text,
    || Box::new(cadmpeg_codec_iges::IgesCodec)
);
#[cfg(feature = "inventor")]
reader!(
    INVENTOR,
    cadmpeg_ir::format_id!("inventor"),
    &["ipt", "iam", "idw", "ipn"],
    || Box::new(cadmpeg_codec_inventor::InventorCodec)
);
#[cfg(feature = "ironcad")]
reader!(
    IRONCAD,
    cadmpeg_ir::format_id!("ironcad"),
    &["ics", "icd"],
    || Box::new(cadmpeg_codec_ironcad::IronCadCodec)
);
#[cfg(feature = "jt")]
reader!(JT, cadmpeg_ir::format_id!("jt"), &["jt"], || Box::new(
    cadmpeg_codec_jt::JtCodec
));
#[cfg(feature = "kompas")]
reader!(
    KOMPAS,
    cadmpeg_ir::format_id!("kompas"),
    &["m3d", "a3d", "cdw"],
    || Box::new(cadmpeg_codec_kompas::KompasCodec)
);
#[cfg(feature = "mjcf")]
writable!(
    MJCF,
    MJCF_OUTPUT,
    cadmpeg_ir::format_id!("mjcf"),
    &["mjcf", "xml"],
    || Box::new(cadmpeg_codec_mjcf::MjcfCodec),
    &["mjcf", "xml"],
    super::OutputPhysics::Text,
    || Box::new(cadmpeg_codec_mjcf::MjcfCodec)
);
#[cfg(feature = "nwd")]
reader!(NWD, cadmpeg_ir::format_id!("nwd"), &["nwd", "nwc"], || {
    Box::new(cadmpeg_codec_nwd::NwdCodec)
});
#[cfg(feature = "nx")]
reader!(NX, cadmpeg_ir::format_id!("nx"), &["prt"], || Box::new(
    cadmpeg_codec_nx::NxCodec
));
#[cfg(feature = "obj")]
writable!(
    OBJ,
    OBJ_OUTPUT,
    cadmpeg_ir::format_id!("obj"),
    &["obj"],
    || Box::new(cadmpeg_codec_obj::ObjCodec),
    &["obj"],
    super::OutputPhysics::Text,
    || Box::new(cadmpeg_codec_obj::ObjCodec)
);
#[cfg(feature = "off")]
writable!(
    OFF,
    OFF_OUTPUT,
    cadmpeg_ir::format_id!("off"),
    &["off"],
    || Box::new(cadmpeg_codec_off::OffCodec),
    &["off"],
    super::OutputPhysics::Text,
    || Box::new(cadmpeg_codec_off::OffCodec)
);
#[cfg(feature = "openscad")]
reader!(
    OPENSCAD,
    cadmpeg_ir::format_id!("openscad"),
    &["csg", "scad"],
    || Box::new(cadmpeg_codec_openscad::OpenScadCodec)
);
#[cfg(feature = "plasticity")]
reader!(
    PLASTICITY,
    cadmpeg_ir::format_id!("plasticity"),
    &["plasticity"],
    || Box::new(cadmpeg_codec_plasticity::PlasticityCodec)
);
#[cfg(feature = "pln")]
reader!(PLN, cadmpeg_ir::format_id!("pln"), &["pln", "pla"], || {
    Box::new(cadmpeg_codec_pln::PlnCodec)
});
#[cfg(feature = "ply")]
writable!(
    PLY,
    PLY_OUTPUT,
    cadmpeg_ir::format_id!("ply"),
    &["ply"],
    || Box::new(cadmpeg_codec_ply::PlyCodec),
    &["ply"],
    super::OutputPhysics::Binary,
    || Box::new(cadmpeg_codec_ply::PlyCodec)
);
#[cfg(feature = "prc")]
reader!(PRC, cadmpeg_ir::format_id!("prc"), &["prc", "pdf"], || {
    Box::new(cadmpeg_codec_prc::PrcCodec)
});
#[cfg(feature = "pvz")]
reader!(PVZ, cadmpeg_ir::format_id!("pvz"), &["pvz"], || Box::new(
    cadmpeg_codec_pvz::PvzCodec
));
#[cfg(feature = "qif")]
writable!(
    QIF,
    QIF_OUTPUT,
    cadmpeg_ir::format_id!("qif"),
    &["qif"],
    || Box::new(cadmpeg_codec_qif::QifCodec),
    &["qif"],
    super::OutputPhysics::Text,
    || Box::new(cadmpeg_codec_qif::QifCodec)
);
#[cfg(feature = "rhino")]
writable!(
    RHINO,
    RHINO_OUTPUT,
    cadmpeg_ir::format_id!("rhino"),
    &["3dm"],
    || Box::new(cadmpeg_codec_rhino::RhinoCodec),
    &["3dm"],
    super::OutputPhysics::Binary,
    || Box::new(cadmpeg_codec_rhino::RhinoCodec)
);
#[cfg(feature = "rvt")]
reader!(RVT, cadmpeg_ir::format_id!("rvt"), &["rvt", "rfa"], || {
    Box::new(cadmpeg_codec_rvt::RvtCodec)
});
#[cfg(feature = "sat")]
reader!(
    SAT,
    cadmpeg_ir::format_id!("sat"),
    &["sat", "sab", "smt", "smb"],
    || Box::new(cadmpeg_codec_sat::SatCodec)
);
#[cfg(feature = "scdoc")]
reader!(
    SCDOC,
    cadmpeg_ir::format_id!("scdoc"),
    &["scdoc", "scdocx", "dsco"],
    || Box::new(cadmpeg_codec_scdoc::ScdocCodec)
);
#[cfg(feature = "shapr3d")]
reader!(
    SHAPR3D,
    cadmpeg_ir::format_id!("shapr3d"),
    &["shapr"],
    || Box::new(cadmpeg_codec_shapr3d::Shapr3dCodec)
);
#[cfg(feature = "skp")]
reader!(SKP, cadmpeg_ir::format_id!("skp"), &["skp", "skb"], || {
    Box::new(cadmpeg_codec_skp::SkpCodec)
});
#[cfg(feature = "sldprt")]
writable!(
    SLDPRT,
    SLDPRT_OUTPUT,
    cadmpeg_ir::format_id!("sldprt"),
    &["sldprt", "sldasm", "slddrw"],
    || Box::new(cadmpeg_codec_sldprt::SldprtCodec),
    &["sldprt", "sldasm"],
    super::OutputPhysics::Binary,
    || Box::new(cadmpeg_codec_sldprt::SldprtCodec)
);
#[cfg(feature = "slvs")]
reader!(
    SLVS,
    cadmpeg_ir::format_id!("slvs"),
    &["slvs"],
    || Box::new(cadmpeg_codec_slvs::SlvsCodec)
);
#[cfg(feature = "solidedge")]
reader!(
    SOLIDEDGE,
    cadmpeg_ir::format_id!("solidedge"),
    &["par", "psm", "asm", "dft"],
    || Box::new(cadmpeg_codec_solidedge::SolidEdgeCodec)
);
#[cfg(feature = "stl")]
writable!(
    STL,
    STL_OUTPUT,
    cadmpeg_ir::format_id!("stl"),
    &["stl"],
    || Box::new(cadmpeg_codec_stl::StlCodec),
    &["stl"],
    super::OutputPhysics::Binary,
    || Box::new(cadmpeg_codec_stl::StlCodec)
);
#[cfg(feature = "svg")]
reader!(SVG, cadmpeg_ir::format_id!("svg"), &["svg"], || Box::new(
    cadmpeg_codec_svg::SvgCodec
));
#[cfg(feature = "topsolid")]
reader!(
    TOPSOLID,
    cadmpeg_ir::format_id!("topsolid"),
    &["topprt", "topasm", "top"],
    || Box::new(cadmpeg_codec_topsolid::TopSolidCodec)
);
#[cfg(feature = "u3d")]
reader!(U3D, cadmpeg_ir::format_id!("u3d"), &["u3d", "pdf"], || {
    Box::new(cadmpeg_codec_u3d::U3dCodec)
});
#[cfg(feature = "urdf")]
writable!(
    URDF,
    URDF_OUTPUT,
    cadmpeg_ir::format_id!("urdf"),
    &["urdf"],
    || Box::new(cadmpeg_codec_urdf::UrdfCodec),
    &["urdf"],
    super::OutputPhysics::Text,
    || Box::new(cadmpeg_codec_urdf::UrdfCodec)
);
#[cfg(feature = "vda")]
reader!(VDA, cadmpeg_ir::format_id!("vda"), &["vda"], || Box::new(
    cadmpeg_codec_vda::VdaCodec
));
#[cfg(feature = "vwx")]
reader!(VWX, cadmpeg_ir::format_id!("vwx"), &["vwx"], || Box::new(
    cadmpeg_codec_vwx::VwxCodec
));
#[cfg(feature = "wire")]
reader!(
    WIRE,
    cadmpeg_ir::format_id!("wire"),
    &["wire"],
    || Box::new(cadmpeg_codec_wire::WireCodec)
);
#[cfg(feature = "xt")]
writable!(
    XT,
    XT_OUTPUT,
    cadmpeg_ir::format_id!("xt"),
    &["x_b", "x_t", "xmt_bin", "xmt_txt"],
    || Box::new(cadmpeg_codec_xt::XtCodec),
    &["x_b", "xmt_bin"],
    super::OutputPhysics::Binary,
    || Box::new(cadmpeg_codec_xt::XtCodec)
);
#[cfg(feature = "zw3d")]
reader!(
    ZW3D,
    cadmpeg_ir::format_id!("zw3d"),
    &["z3", "z3prt", "z3asm"],
    || Box::new(cadmpeg_codec_zw3d::Zw3dCodec)
);

/// The compiled formats by id, then CADIR.
pub(crate) static FORMAT_DESCRIPTORS: &[&super::FormatDescriptor] = &[
    #[cfg(feature = "3dxml")]
    &THREE_DXML,
    #[cfg(feature = "3mf")]
    &THREE_MF,
    #[cfg(feature = "alibre")]
    &ALIBRE,
    #[cfg(feature = "brep")]
    &super::BREP,
    #[cfg(feature = "brlcad")]
    &BRLCAD,
    #[cfg(feature = "c3d")]
    &C3D,
    #[cfg(feature = "catia")]
    &CATIA,
    #[cfg(feature = "catiav4")]
    &CATIAV4,
    #[cfg(feature = "cgr")]
    &CGR,
    #[cfg(feature = "ckd")]
    &CKD,
    #[cfg(feature = "cocreate")]
    &COCREATE,
    #[cfg(feature = "creo")]
    &CREO,
    #[cfg(feature = "dae")]
    &DAE,
    #[cfg(feature = "dgn")]
    &DGN,
    #[cfg(feature = "dwf")]
    &DWF,
    #[cfg(feature = "dwg")]
    &DWG,
    #[cfg(feature = "dxf")]
    &DXF,
    #[cfg(feature = "edrawings")]
    &EDRAWINGS,
    #[cfg(feature = "f3d")]
    &F3D,
    #[cfg(feature = "fbx")]
    &FBX,
    #[cfg(feature = "fcstd")]
    &FCSTD,
    #[cfg(feature = "gltf")]
    &GLTF,
    #[cfg(feature = "idf")]
    &IDF,
    #[cfg(feature = "idx")]
    &IDX,
    #[cfg(feature = "ifc")]
    &IFC,
    #[cfg(feature = "iges")]
    &IGES,
    #[cfg(feature = "inventor")]
    &INVENTOR,
    #[cfg(feature = "ironcad")]
    &IRONCAD,
    #[cfg(feature = "jt")]
    &JT,
    #[cfg(feature = "kompas")]
    &KOMPAS,
    #[cfg(feature = "mjcf")]
    &MJCF,
    #[cfg(feature = "nwd")]
    &NWD,
    #[cfg(feature = "nx")]
    &NX,
    #[cfg(feature = "obj")]
    &OBJ,
    #[cfg(feature = "off")]
    &OFF,
    #[cfg(feature = "onshape")]
    &super::ONSHAPE,
    #[cfg(feature = "openscad")]
    &OPENSCAD,
    #[cfg(feature = "plasticity")]
    &PLASTICITY,
    #[cfg(feature = "pln")]
    &PLN,
    #[cfg(feature = "ply")]
    &PLY,
    #[cfg(feature = "prc")]
    &PRC,
    #[cfg(feature = "pvz")]
    &PVZ,
    #[cfg(feature = "qif")]
    &QIF,
    #[cfg(feature = "rhino")]
    &RHINO,
    #[cfg(feature = "rvt")]
    &RVT,
    #[cfg(feature = "sat")]
    &SAT,
    #[cfg(feature = "scdoc")]
    &SCDOC,
    #[cfg(feature = "shapr3d")]
    &SHAPR3D,
    #[cfg(feature = "skp")]
    &SKP,
    #[cfg(feature = "sldprt")]
    &SLDPRT,
    #[cfg(feature = "slvs")]
    &SLVS,
    #[cfg(feature = "solidcraft")]
    &super::SOLIDCRAFT,
    #[cfg(feature = "solidedge")]
    &SOLIDEDGE,
    #[cfg(feature = "step")]
    &super::STEP,
    #[cfg(feature = "stl")]
    &STL,
    #[cfg(feature = "svg")]
    &SVG,
    #[cfg(feature = "topsolid")]
    &TOPSOLID,
    #[cfg(feature = "u3d")]
    &U3D,
    #[cfg(feature = "urdf")]
    &URDF,
    #[cfg(feature = "usd")]
    &super::USD,
    #[cfg(feature = "vda")]
    &VDA,
    #[cfg(feature = "vwx")]
    &VWX,
    #[cfg(feature = "wire")]
    &WIRE,
    #[cfg(feature = "xt")]
    &XT,
    #[cfg(feature = "zw3d")]
    &ZW3D,
    &super::CADIR,
];
