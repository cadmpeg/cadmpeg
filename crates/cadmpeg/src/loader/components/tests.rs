// SPDX-License-Identifier: Apache-2.0

use super::{
    documents, find, find_creo, qualified, unplaced_factories, CatiaDocument, DocumentLink,
    NOT_FOUND,
};

#[test]
fn a_component_is_found_by_the_last_parts_of_its_stored_path() {
    let directory = tempfile::tempdir().expect("directory");
    let assembly = directory.path().join("job/assembly");
    let parts = assembly.join("Parts");
    std::fs::create_dir_all(&parts).expect("folders");
    std::fs::write(parts.join("pin.sldprt"), b"near").expect("pin");
    std::fs::write(assembly.join("Plate.SLDPRT"), b"beside").expect("plate");
    std::fs::write(directory.path().join("job/Nut.SLDPRT"), b"above").expect("nut");
    std::fs::write(directory.path().join("Far.SLDPRT"), b"far").expect("far");
    let read = |stored: &str| find(&assembly, stored).map(|file| std::fs::read(file).unwrap());
    assert_eq!(
        read(r"C:\work\parts\Pin.SLDPRT").as_deref(),
        Some(&b"near"[..])
    );
    assert_eq!(
        read(r"C:\elsewhere\Plate.SLDPRT").as_deref(),
        Some(&b"beside"[..])
    );
    assert_eq!(read("../Nut.SLDPRT").as_deref(), Some(&b"above"[..]));
    assert_eq!(read("../../Far.SLDPRT"), None);
    assert_eq!(read(r"C:\work\Pin.SLDPRT").as_deref(), Some(&b"near"[..]));
    assert_eq!(read(r"C:\work\Bolt.SLDPRT"), None);
    assert_eq!(read(r"C:\work\Parts"), None);
    let far = directory.path().join("Far.SLDPRT");
    assert_eq!(read(&far.to_string_lossy()), None);
}

#[test]
fn a_nested_component_keeps_its_own_key_below_that_of_its_assembly() {
    assert_eq!(
        qualified("sldprt:brep:face#1", "c0").as_deref(),
        Some("sldprt:c0@brep:face#1")
    );
    assert_eq!(
        qualified("sldprt:c0@brep:face#1", "c2").as_deref(),
        Some("sldprt:c2/c0@brep:face#1")
    );
    assert_eq!(
        qualified("sldprt:xref:product-definition#c1", "c0").as_deref(),
        Some("sldprt:c0@xref:product-definition#c0/c1")
    );
    assert_eq!(qualified("Contents/Config-0", "c0"), None);
}

#[test]
fn a_catia_component_is_found_by_its_identity_and_the_time_of_its_link() {
    let file = |name: &str, identities: &[[u8; 16]], saved: Option<u32>| CatiaDocument {
        file: name.into(),
        identities: identities.to_vec(),
        saved,
    };
    let files = [
        file("First.CATPart", &[[7; 16]], Some(100)),
        file("Copy.CATPart", &[[5; 16], [7; 16]], Some(200)),
        file("Undated.CATPart", &[[7; 16]], None),
        file("Other.CATPart", &[[9; 16]], None),
        file("One.CATPart", &[[3; 16]], Some(100)),
        file("Two.CATPart", &[[3; 16]], Some(100)),
    ];
    let found = |time: u32, identity: [u8; 16]| {
        DocumentLink {
            document: identity,
            time,
        }
        .file(&files)
        .map(|file| file.to_string_lossy().into_owned())
    };
    assert_eq!(found(100, [7; 16]).as_deref(), Ok("First.CATPart"));
    assert_eq!(found(199, [7; 16]).as_deref(), Ok("First.CATPart"));
    assert_eq!(found(200, [7; 16]).as_deref(), Ok("Copy.CATPart"));
    assert_eq!(found(1, [9; 16]).as_deref(), Ok("Other.CATPart"));
    assert!(found(99, [7; 16]).is_err());
    assert!(found(100, [3; 16]).is_err());
    assert_eq!(found(100, [8; 16]), Err(NOT_FOUND));

    let link = DocumentLink::read("07070707070707070707070707070707-68df2467").expect("a link");
    assert_eq!((link.document, link.time), ([7; 16], 0x68df_2467));
    assert!(DocumentLink::read("7-68df2467").is_none());
}

#[test]
fn bytes_outside_a_container_declaration_state_no_catia_identity() {
    let directory = tempfile::tempdir().expect("directory");
    let mut bytes = b"V5_CFV2\0".to_vec();
    bytes.extend([0x03, 0x00, 0xf7, 0x00, 0x03, 0x00, 0x00, 0x00]);
    bytes.extend([7; 16]);
    std::fs::write(directory.path().join("Part.CATPart"), bytes).expect("file");
    assert!(documents(directory.path()).is_empty());
}

#[test]
fn a_creo_component_is_found_by_its_model_name_in_its_latest_version() {
    let directory = tempfile::tempdir().expect("directory");
    for name in [
        "base.prt.2",
        "base.prt.10",
        "base_2.prt.11",
        "frame.asm.1",
        "Pin.prt",
    ] {
        std::fs::write(directory.path().join(name), b"model").expect("file");
    }
    let found = |model: &str| {
        find_creo(directory.path(), model)
            .map(|file| file.file_name().unwrap().to_string_lossy().into_owned())
    };
    assert_eq!(found("BASE").as_deref(), Some("base.prt.10"));
    assert_eq!(found("FRAME").as_deref(), Some("frame.asm.1"));
    assert_eq!(found("PIN").as_deref(), Some("Pin.prt"));
    assert_eq!(found("NUT"), None);
}

#[test]
fn the_factory_of_a_member_is_a_component_only_where_it_is_placed() {
    use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
    use cadmpeg_ir::products::{GeneratedFrom, Occurrence, ProductDefinition, Storage};
    use cadmpeg_ir::{CadIr, ExternalDocument};

    let id = |key: &str| ProductDefinitionId::mint(format!("test:model:definition#{key}")).unwrap();
    let member = ProductDefinition {
        generated_from: Some(GeneratedFrom {
            definition: Some(id("family")),
            ..GeneratedFrom::new()
        }),
        ..ProductDefinition::root(id("member"), ExternalDocument::default())
    };
    let family = ProductDefinition::new(
        id("family"),
        Storage::External(ExternalDocument::path("family.prt")),
    );
    let mut ir = CadIr::empty();
    ir.model.product_definitions.extend([member, family]);
    let factory = id("family");
    assert_eq!(unplaced_factories(&ir), [&factory].into());
    ir.model.occurrences.push(Occurrence::new(
        OccurrenceId::mint("test:model:occurrence#1").unwrap(),
        id("family"),
        None,
    ));
    assert!(unplaced_factories(&ir).is_empty());
}
