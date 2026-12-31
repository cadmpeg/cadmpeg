// SPDX-License-Identifier: Apache-2.0
//! Registry extension lookup, headline preservation, and OLE2 CFB
//! disambiguation for Inventor `.idw` and `.ipn` alongside `SolidWorks` and
//! Solid Edge.

use cadmpeg_container::compound::CompoundClassId;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_test_support::bytes::{put_u16, put_u32};
use cadmpeg_test_support::compound::directory_entry;

use crate::{forced_input, headline_level, DetectionOutcome, Format, InputCatalog};

const CFB_MAGIC: [u8; 8] = [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];
const SECTOR_SIZE: usize = 512;
const FREE_SECTOR: u32 = 0xffff_ffff;
const END_OF_CHAIN: u32 = 0xffff_fffe;
const FAT_SECTOR: u32 = 0xffff_fffd;
const NO_STREAM: u32 = 0xffff_ffff;

fn simple_cfb(root_class: CompoundClassId, child_storage: &str, grand_child: &str) -> Vec<u8> {
    let mut file = vec![0_u8; SECTOR_SIZE * 3];
    file[..8].copy_from_slice(&CFB_MAGIC);
    put_u16(&mut file, 24, 0x003e);
    put_u16(&mut file, 26, 3);
    put_u16(&mut file, 28, 0xfffe);
    put_u16(&mut file, 30, 9);
    put_u16(&mut file, 32, 6);
    put_u32(&mut file, 44, 1);
    put_u32(&mut file, 48, 0);
    put_u32(&mut file, 56, 4096);
    put_u32(&mut file, 60, END_OF_CHAIN);
    put_u32(&mut file, 68, END_OF_CHAIN);
    for i in 0..109 {
        put_u32(&mut file, 76 + i * 4, FREE_SECTOR);
    }
    put_u32(&mut file, 76, 1);
    let directory = &mut file[SECTOR_SIZE..SECTOR_SIZE * 2];
    for entry in directory.chunks_exact_mut(128) {
        entry[68..80].fill(0xff);
    }
    directory_entry(directory, 0, "Root Entry", 5, 1, END_OF_CHAIN, 0);
    directory[80..96].copy_from_slice(&root_class.to_bytes());
    directory_entry(directory, 1, child_storage, 1, 2, END_OF_CHAIN, 0);
    directory_entry(directory, 2, grand_child, 2, NO_STREAM, END_OF_CHAIN, 0);
    let fat = &mut file[SECTOR_SIZE * 2..SECTOR_SIZE * 3];
    fat.fill(0xff);
    put_u32(fat, 0, END_OF_CHAIN);
    put_u32(fat, 4, FAT_SECTOR);
    file
}

#[test]
fn registry_maps_idw_and_ipn_extensions_and_disambiguates_ole2_containers() {
    assert_eq!(headline_level("inventor").expect("registry loads"), Some(3));

    let catalog = InputCatalog::with_builtins();
    let inventor = catalog
        .descriptors()
        .find(|d| d.format_id().as_str() == "inventor")
        .expect("inventor descriptor registered");
    assert_eq!(inventor.extensions(), &["ipt", "iam", "idw", "ipn"]);

    for alias in ["inventor", "ipt", "iam", "idw", "ipn"] {
        assert!(
            Format::is_known_name(alias).expect("registry loads"),
            "alias {alias} must be a known format word"
        );
        let input = forced_input(alias)
            .expect("registry loads")
            .unwrap_or_else(|| panic!("alias {alias} must resolve"));
        assert_eq!(input.name(), "inventor", "alias {alias}");
    }

    let drawing_clsid = CompoundClassId::from_guid(
        0xbbf9_fdf1,
        0x52dc,
        0x11d0,
        [0x8c, 0x04, 0x08, 0x00, 0x09, 0x0b, 0xe8, 0xec],
    );
    let presentation_clsid = CompoundClassId::from_guid(
        0x7628_3a80,
        0x50dd,
        0x11d3,
        [0xa7, 0xe3, 0x00, 0xc0, 0x4f, 0x79, 0xd7, 0xbc],
    );
    let idw_cfb = simple_cfb(drawing_clsid, "RSeStorage", "DLDoc");
    let ipn_cfb = simple_cfb(presentation_clsid, "RSeStorage", "Presentation");

    let detect_format = |bytes: &[u8]| -> String {
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).expect("ctx");
        match catalog.detect(&ctx, root).expect("detect") {
            DetectionOutcome::Detected { codec, .. } => codec.id().as_str().to_owned(),
            DetectionOutcome::None => {
                panic!("expected unique DetectionOutcome::Detected, got None")
            }
            DetectionOutcome::Ambiguous(ambiguous) => {
                panic!("expected unique DetectionOutcome::Detected, got ambiguous {ambiguous:?}")
            }
        }
    };

    assert_eq!(detect_format(&idw_cfb), "inventor");
    assert_eq!(detect_format(&ipn_cfb), "inventor");

    // SolidWorks CFB still detects uniquely as sldprt, not inventor.
    let zero_clsid = CompoundClassId::from_guid(0, 0, 0, [0; 8]);
    let slddrw_cfb = simple_cfb(zero_clsid, "DWG", "DWG_HEADER");
    assert_eq!(detect_format(&slddrw_cfb), "sldprt");
}
