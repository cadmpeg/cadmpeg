// SPDX-License-Identifier: Apache-2.0
//! Mutates container bytes, then runs detection, inspection, and decoding with
//! the registered container codecs. The first input byte selects deterministic
//! mutation and truncation strategies. Codec errors are expected; panics are
//! failures.

#![no_main]

use std::io::Cursor;

#[cfg(feature = "alibre")]
use cadmpeg_codec_alibre::AlibreCodec;

#[cfg(feature = "3dxml")]
use cadmpeg_codec_3dxml::ThreeDxmlCodec;
#[cfg(feature = "brep")]
use cadmpeg_codec_brep::BrepCodec;
#[cfg(feature = "brlcad")]
use cadmpeg_codec_brlcad::BrlcadCodec;
#[cfg(feature = "c3d")]
use cadmpeg_codec_c3d::C3dCodec;
#[cfg(feature = "catia")]
use cadmpeg_codec_catia::CatiaCodec;
#[cfg(feature = "catiav4")]
use cadmpeg_codec_catiav4::CatiaV4Codec;
#[cfg(feature = "cgr")]
use cadmpeg_codec_cgr::CgrCodec;
#[cfg(feature = "cocreate")]
use cadmpeg_codec_cocreate::CoCreateCodec;

#[cfg(feature = "ckd")]
use cadmpeg_codec_ckd::CkdCodec;
#[cfg(feature = "creo")]
use cadmpeg_codec_creo::CreoCodec;
#[cfg(feature = "dgn")]
use cadmpeg_codec_dgn::DgnCodec;
#[cfg(feature = "dwf")]
use cadmpeg_codec_dwf::DwfCodec;
#[cfg(feature = "dwg")]
use cadmpeg_codec_dwg::DwgCodec;
#[cfg(feature = "dxf")]
use cadmpeg_codec_dxf::DxfCodec;
#[cfg(feature = "edrawings")]
use cadmpeg_codec_edrawings::EdrawingsCodec;
#[cfg(feature = "f3d")]
use cadmpeg_codec_f3d::F3dCodec;
#[cfg(feature = "fbx")]
use cadmpeg_codec_fbx::FbxCodec;
#[cfg(feature = "freecad")]
use cadmpeg_codec_freecad::FcstdCodec;
#[cfg(feature = "idf")]
use cadmpeg_codec_idf::IdfCodec;

#[cfg(feature = "idx")]
use cadmpeg_codec_idx::IdxCodec;
#[cfg(feature = "ifc")]
use cadmpeg_codec_ifc::IfcCodec;
#[cfg(feature = "iges")]
use cadmpeg_codec_iges::IgesCodec;
#[cfg(feature = "inventor")]
use cadmpeg_codec_inventor::InventorCodec;
#[cfg(feature = "ironcad")]
use cadmpeg_codec_ironcad::IronCadCodec;
#[cfg(feature = "jt")]
use cadmpeg_codec_jt::JtCodec;
#[cfg(feature = "kompas")]
use cadmpeg_codec_kompas::KompasCodec;
#[cfg(feature = "mjcf")]
use cadmpeg_codec_mjcf::MjcfCodec;
#[cfg(feature = "nwd")]
use cadmpeg_codec_nwd::NwdCodec;
#[cfg(feature = "nx")]
use cadmpeg_codec_nx::NxCodec;
#[cfg(feature = "onshape")]
use cadmpeg_codec_onshape::OnshapeCodec;
#[cfg(feature = "openscad")]
use cadmpeg_codec_openscad::OpenScadCodec;
#[cfg(feature = "plasticity")]
use cadmpeg_codec_plasticity::PlasticityCodec;
#[cfg(feature = "pln")]
use cadmpeg_codec_pln::PlnCodec;
#[cfg(feature = "prc")]
use cadmpeg_codec_prc::PrcCodec;
#[cfg(feature = "pvz")]
use cadmpeg_codec_pvz::PvzCodec;
#[cfg(feature = "qif")]
use cadmpeg_codec_qif::QifCodec;
#[cfg(feature = "rhino")]
use cadmpeg_codec_rhino::RhinoCodec;
#[cfg(feature = "rvt")]
use cadmpeg_codec_rvt::RvtCodec;
#[cfg(feature = "sat")]
use cadmpeg_codec_sat::SatCodec;
#[cfg(feature = "scdoc")]
use cadmpeg_codec_scdoc::ScdocCodec;
#[cfg(feature = "shapr3d")]
use cadmpeg_codec_shapr3d::Shapr3dCodec;
#[cfg(feature = "skp")]
use cadmpeg_codec_skp::SkpCodec;
#[cfg(feature = "sldprt")]
use cadmpeg_codec_sldprt::SldprtCodec;
#[cfg(feature = "slvs")]
use cadmpeg_codec_slvs::SlvsCodec;
#[cfg(feature = "solidcraft")]
use cadmpeg_codec_solidcraft::SolidcraftCodec;
#[cfg(feature = "solidedge")]
use cadmpeg_codec_solidedge::SolidEdgeCodec;
#[cfg(feature = "step")]
use cadmpeg_codec_step::StepCodec;
#[cfg(feature = "topsolid")]
use cadmpeg_codec_topsolid::TopSolidCodec;
#[cfg(feature = "u3d")]
use cadmpeg_codec_u3d::U3dCodec;
#[cfg(feature = "urdf")]
use cadmpeg_codec_urdf::UrdfCodec;

#[cfg(feature = "svg")]
use cadmpeg_codec_svg::SvgCodec;
#[cfg(feature = "usd")]
use cadmpeg_codec_usd::UsdCodec;
#[cfg(feature = "vda")]
use cadmpeg_codec_vda::VdaCodec;
#[cfg(feature = "vwx")]
use cadmpeg_codec_vwx::VwxCodec;
#[cfg(feature = "wire")]
use cadmpeg_codec_wire::WireCodec;
#[cfg(feature = "xt")]
use cadmpeg_codec_xt::XtCodec;
#[cfg(feature = "zw3d")]
use cadmpeg_codec_zw3d::Zw3dCodec;
#[cfg(feature = "onshape")]
use cadmpeg_ir::codec::CodecBackend;
use cadmpeg_ir::codec::{Codec, DecodeOptions};

use cadmpeg_core::decode::InspectOptions;
use libfuzzer_sys::fuzz_target;

fn mutate_bytes(data: &[u8], seed: u8) -> Vec<u8> {
    let mut mutated = data.to_vec();
    if mutated.is_empty() {
        return mutated;
    }

    let num_mutations = usize::from(seed % 10) + 1;
    for i in 0..num_mutations {
        let pos = (usize::from(seed).wrapping_mul(i + 1)) % mutated.len();
        match seed % 5 {
            0 => mutated[pos] = mutated[pos].wrapping_add(1),
            1 => mutated[pos] = mutated[pos].wrapping_sub(1),
            2 => mutated[pos] = 0,
            3 => mutated[pos] = 0xff,
            4 => mutated[pos] ^= 0x80,
            _ => {}
        }
    }

    if seed.is_multiple_of(3) && mutated.len() > 10 {
        let truncate_at = (usize::from(seed) % (mutated.len() - 10)) + 10;
        mutated.truncate(truncate_at);
    }

    mutated
}

fuzz_target!(|data: &[u8]| {
    if data.len() < 16 {
        return;
    }

    let seed = data[0];
    let file_data = &data[1..];
    let mutated = mutate_bytes(file_data, seed);

    let codecs: Vec<Box<dyn Codec>> = vec![
        #[cfg(feature = "alibre")]
        Box::new(AlibreCodec),
        #[cfg(feature = "f3d")]
        Box::new(F3dCodec),
        #[cfg(feature = "inventor")]
        Box::new(InventorCodec),
        #[cfg(feature = "freecad")]
        Box::new(FcstdCodec),
        #[cfg(feature = "sldprt")]
        Box::new(SldprtCodec),
        #[cfg(feature = "catia")]
        Box::new(CatiaCodec),
        #[cfg(feature = "creo")]
        Box::new(CreoCodec),
        #[cfg(feature = "nx")]
        Box::new(NxCodec),
        #[cfg(feature = "rhino")]
        Box::new(RhinoCodec),
        #[cfg(feature = "iges")]
        Box::new(IgesCodec),
        #[cfg(feature = "sat")]
        Box::new(SatCodec),
        #[cfg(feature = "pvz")]
        Box::new(PvzCodec),
        #[cfg(feature = "edrawings")]
        Box::new(EdrawingsCodec),
        #[cfg(feature = "usd")]
        Box::new(UsdCodec),
        #[cfg(feature = "step")]
        Box::new(StepCodec::default()),
        #[cfg(feature = "ironcad")]
        Box::new(IronCadCodec),
        #[cfg(feature = "solidedge")]
        Box::new(SolidEdgeCodec),
        #[cfg(feature = "solidcraft")]
        Box::new(SolidcraftCodec),
        #[cfg(feature = "shapr3d")]
        Box::new(Shapr3dCodec),
        #[cfg(feature = "skp")]
        Box::new(SkpCodec),
        #[cfg(feature = "vwx")]
        Box::new(VwxCodec),
        #[cfg(feature = "prc")]
        Box::new(PrcCodec),
        #[cfg(feature = "rvt")]
        Box::new(RvtCodec),
        #[cfg(feature = "dwg")]
        Box::new(DwgCodec),
        #[cfg(feature = "dwf")]
        Box::new(DwfCodec),
        #[cfg(feature = "fbx")]
        Box::new(FbxCodec),
        #[cfg(feature = "vda")]
        Box::new(VdaCodec),
        #[cfg(feature = "mjcf")]
        Box::new(MjcfCodec),
        #[cfg(feature = "urdf")]
        Box::new(UrdfCodec),
        #[cfg(feature = "nwd")]
        Box::new(NwdCodec),
        #[cfg(feature = "ckd")]
        Box::new(CkdCodec),
        #[cfg(feature = "c3d")]
        Box::new(C3dCodec),
        #[cfg(feature = "zw3d")]
        Box::new(Zw3dCodec),
        #[cfg(feature = "plasticity")]
        Box::new(PlasticityCodec),
        #[cfg(feature = "dgn")]
        Box::new(DgnCodec),
        #[cfg(feature = "catiav4")]
        Box::new(CatiaV4Codec),
        #[cfg(feature = "wire")]
        Box::new(WireCodec),
        #[cfg(feature = "scdoc")]
        Box::new(ScdocCodec),
        #[cfg(feature = "dxf")]
        Box::new(DxfCodec),
        #[cfg(feature = "pln")]
        Box::new(PlnCodec),
        #[cfg(feature = "slvs")]
        Box::new(SlvsCodec),
        #[cfg(feature = "ifc")]
        Box::new(IfcCodec),
        #[cfg(feature = "idf")]
        Box::new(IdfCodec),
        #[cfg(feature = "idx")]
        Box::new(IdxCodec),
        #[cfg(feature = "openscad")]
        Box::new(OpenScadCodec),
        #[cfg(feature = "svg")]
        Box::new(SvgCodec),
        #[cfg(feature = "cocreate")]
        Box::new(CoCreateCodec),
        #[cfg(feature = "kompas")]
        Box::new(KompasCodec),
        #[cfg(feature = "topsolid")]
        Box::new(TopSolidCodec),
        #[cfg(feature = "cgr")]
        Box::new(CgrCodec),
        #[cfg(feature = "brep")]
        Box::new(BrepCodec),
        #[cfg(feature = "u3d")]
        Box::new(U3dCodec),
        #[cfg(feature = "qif")]
        Box::new(QifCodec),
        #[cfg(feature = "brlcad")]
        Box::new(BrlcadCodec),
        #[cfg(feature = "xt")]
        Box::new(XtCodec),
        #[cfg(feature = "jt")]
        Box::new(JtCodec),
        #[cfg(feature = "3dxml")]
        Box::new(ThreeDxmlCodec),
        #[cfg(feature = "onshape")]
        Box::new(OnshapeCodec::new(|ctx, view| {
            let step = StepCodec::default();
            let token = Codec::native_token(&step);
            CodecBackend::decode_impl(&step, ctx, token, view)
        })),
    ];

    for codec in codecs {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        if let Ok((ctx, root)) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &mutated,
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        ) {
            let _ = codec.detect(&ctx, root);
            let _ = ctx.finish_session();
        }

        let mut inspect_cur = Cursor::new(&mutated);
        let _ = codec.inspect(&mut inspect_cur, &InspectOptions::default());

        let mut decode_cur = Cursor::new(&mutated);
        let _ = codec.decode(&mut decode_cur, &DecodeOptions::default());
    }
});
