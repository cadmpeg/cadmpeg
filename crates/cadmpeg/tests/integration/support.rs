// SPDX-License-Identifier: Apache-2.0
//! Fixture builders shared by the CLI test groups.

use std::collections::BTreeSet;
use std::fs;
#[cfg(feature = "fcstd")]
use std::io::Write;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::configuration::{DesignConfiguration, Overrides};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId};
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::ids::ProductDefinitionId;

/// The path of a committed corpus file, from its path below `corpus/`.
#[cfg(any(
    feature = "fcstd",
    feature = "alibre",
    feature = "sldprt",
    feature = "step"
))]
pub(crate) fn corpus(relative: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus")
        .join(relative)
}

/// Writes the unit cube to `name` under `dir`.
pub(crate) fn cube_fixture(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    fixture(
        dir,
        name,
        &unit_cube().expect("unit cube fixture is admitted"),
    )
}

/// A unit cube whose first face names a surface that the document lacks.
pub(crate) fn invalid_cube() -> cadmpeg_ir::CadIr {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    ir.geometry.faces[0].surface = cadmpeg_ir::ids::SurfaceId::mint("test:model:surface#missing")
        .expect("valid identity for an absent surface");
    ir
}

/// A configuration of `scope` named `name` that overrides nothing.
pub(crate) fn configuration(
    id: ConfigurationId,
    scope: &ProductDefinitionId,
    name: &str,
) -> DesignConfiguration {
    DesignConfiguration {
        id,
        scope: scope.clone(),
        name: NonBlankString::new(name.to_owned()),
        position: None,
        parent: None,
        comment: None,
        overrides: Overrides::default(),
        active_arrangements: BTreeSet::new(),
        materials: Vec::new(),
        unstated: None,
        native_ref: None,
    }
}

/// A feature with a name and an operation and no other stated property.
pub(crate) fn bare_feature(id: FeatureId, name: &str, operation: FeatureOperation) -> Feature {
    Feature {
        name: Some(name.to_owned()),
        ..cadmpeg_test_support::design::bare_feature(id, operation)
    }
}

pub(crate) fn fixture(
    dir: &std::path::Path,
    name: &str,
    ir: &cadmpeg_ir::CadIr,
) -> std::path::PathBuf {
    let path = dir.join(name);
    fs::write(&path, ir.to_canonical_json().unwrap()).unwrap();
    path
}

#[cfg(feature = "fcstd")]
pub(crate) fn minimal_fcstd(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    let path = dir.join(name);
    let file = fs::File::create(&path).unwrap();
    let mut zip = zip::ZipWriter::new(file);
    zip.start_file(
        "Document.xml",
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
    )
    .unwrap();
    zip.write_all(
        b"<Document SchemaVersion=\"4\" FileVersion=\"1\" ProgramVersion=\"1.0\"><Object/></Document>",
    )
    .unwrap();
    zip.finish().unwrap();
    path
}

#[cfg(feature = "creo")]
pub(crate) fn geometryless_creo(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    let path = dir.join(name);
    fs::write(
        &path,
        b"#UGC:2 P test\n#-END_OF_UGC_HEADER\n#UGC_TOC\n#END_OF_TOC_HEADER\n#\n#VisibGeom\n\0",
    )
    .unwrap();
    path
}

#[cfg(feature = "rhino")]
pub(crate) fn rhino_header(version: &str) -> Vec<u8> {
    let mut bytes = b"3D Geometry File Format ".to_vec();
    let mut version_field = [b' '; 8];
    let start = version_field.len() - version.len();
    version_field[start..].copy_from_slice(version.as_bytes());
    bytes.extend(version_field);
    assert_eq!(bytes.len(), 32);
    bytes
}

#[cfg(feature = "rhino")]
fn rhino_long_chunk(version: u64, typecode: u32, body: &[u8]) -> Vec<u8> {
    let mut bytes = typecode.to_le_bytes().to_vec();
    if version >= 50 {
        bytes.extend(
            i64::try_from(body.len())
                .expect("test chunk length fits i64")
                .to_le_bytes(),
        );
    } else {
        bytes.extend(
            i32::try_from(body.len())
                .expect("test chunk length fits i32")
                .to_le_bytes(),
        );
    }
    bytes.extend(body);
    bytes
}

#[cfg(feature = "rhino")]
fn rhino_short_chunk(version: u64, typecode: u32, value: i64) -> Vec<u8> {
    let mut bytes = typecode.to_le_bytes().to_vec();
    if version >= 50 {
        bytes.extend(value.to_le_bytes());
    } else {
        bytes.extend(
            i32::try_from(value)
                .expect("test short chunk value fits i32")
                .to_le_bytes(),
        );
    }
    bytes
}

#[cfg(feature = "rhino")]
fn rhino_crc_chunk(version: u64, typecode: u32, body: &[u8]) -> Vec<u8> {
    let mut payload = body.to_vec();
    payload.extend(crc32fast::hash(body).to_le_bytes());
    rhino_long_chunk(version, typecode, &payload)
}

#[cfg(feature = "rhino")]
fn rhino_table(version: u64, typecode: u32) -> Vec<u8> {
    let end = rhino_short_chunk(version, 0xffff_ffff, 0);
    rhino_long_chunk(version, typecode, &end)
}

#[cfg(feature = "rhino")]
fn rhino_object_record(version: u64, class_uuid: [u8; 16], payload: &[u8]) -> Vec<u8> {
    let object_type = rhino_short_chunk(version, 0x8200_0071, 1);
    let mut uuid_body = class_uuid.to_vec();
    uuid_body.extend(crc32fast::hash(&class_uuid).to_le_bytes());
    let uuid = rhino_long_chunk(version, 0x0002_fffb, &uuid_body);
    let class_data = rhino_crc_chunk(version, 0x0002_fffc, payload);
    let class_end = rhino_short_chunk(version, 0x8002_7fff, 0);
    let class = rhino_long_chunk(
        version,
        0x0002_7ffa,
        &[uuid, class_data, class_end].concat(),
    );
    let object_end = rhino_short_chunk(version, 0x8200_007f, 0);
    rhino_crc_chunk(
        version,
        0x2000_8070,
        &[object_type, class, object_end].concat(),
    )
}

#[cfg(feature = "rhino")]
pub(crate) fn synthetic_rhino_point(
    dir: &std::path::Path,
    name: &str,
    point: [f64; 3],
) -> std::path::PathBuf {
    let mut payload = vec![0x10];
    for coordinate in point {
        payload.extend(coordinate.to_le_bytes());
    }
    rhino_point_archive(dir, name, &payload)
}

/// A Rhino archive whose one point object record frames a payload that holds
/// only the point's first coordinate, so its decoder gives the record up.
#[cfg(feature = "rhino")]
pub(crate) fn rhino_archive_with_unreadable_point(
    dir: &std::path::Path,
    name: &str,
) -> std::path::PathBuf {
    let mut payload = vec![0x10];
    payload.extend(1.0_f64.to_le_bytes());
    rhino_point_archive(dir, name, &payload)
}

#[cfg(feature = "rhino")]
fn rhino_point_archive(dir: &std::path::Path, name: &str, payload: &[u8]) -> std::path::PathBuf {
    let version = 50;
    let point_class = [
        0x1d, 0x1a, 0x10, 0xc3, 0x57, 0xf1, 0xd3, 0x11, 0xbf, 0xe7, 0x00, 0x10, 0x83, 0x01, 0x22,
        0xf0,
    ];
    let object = rhino_object_record(version, point_class, payload);
    let end = rhino_short_chunk(version, 0xffff_ffff, 0);
    let object_table = rhino_long_chunk(version, 0x1000_0013, &[object, end].concat());

    let mut units = 100_i32.to_le_bytes().to_vec();
    units.extend(2_i32.to_le_bytes());
    units.extend(0.01_f64.to_le_bytes());
    units.extend(0.1_f64.to_le_bytes());
    units.extend(0.001_f64.to_le_bytes());
    let units = rhino_crc_chunk(version, 0x2000_8031, &units);
    let settings_table = rhino_long_chunk(
        version,
        0x1000_0015,
        &[units, rhino_short_chunk(version, 0xffff_ffff, 0)].concat(),
    );

    let mut bytes = rhino_header("50");
    bytes.extend(rhino_long_chunk(version, 1, b"cadmpeg CLI geometry"));
    bytes.extend(rhino_table(version, 0x1000_0014));
    bytes.extend(settings_table);
    bytes.extend(object_table);
    let eof_offset = bytes.len();
    bytes.extend(rhino_long_chunk(version, 0x0000_7fff, &[0; 8]));
    let eof = rhino_long_chunk(
        version,
        0x0000_7fff,
        &cadmpeg_core::decode::u64_from_index(bytes.len()).to_le_bytes(),
    );
    bytes[eof_offset..].copy_from_slice(&eof);

    let path = dir.join(name);
    fs::write(&path, bytes).unwrap();
    path
}

#[cfg(feature = "rhino")]
pub(crate) fn minimal_rhino_archive(
    dir: &std::path::Path,
    name: &str,
    version_text: &str,
) -> std::path::PathBuf {
    minimal_rhino_archive_with_comment(dir, name, version_text, b"cadmpeg test")
}

#[cfg(feature = "rhino")]
fn minimal_rhino_archive_with_comment(
    dir: &std::path::Path,
    name: &str,
    version_text: &str,
    comment: &[u8],
) -> std::path::PathBuf {
    let version = version_text.parse::<u64>().unwrap();
    let mut bytes = rhino_header(version_text);
    bytes.extend(rhino_long_chunk(version, 0x0000_0001, comment));
    bytes.extend(rhino_table(version, 0x1000_0014));
    bytes.extend(rhino_table(version, 0x1000_0015));
    bytes.extend(rhino_table(version, 0x1000_0013));

    let eof_offset = bytes.len();
    let width = if version >= 50 { 8 } else { 4 };
    bytes.extend(rhino_long_chunk(version, 0x0000_7fff, &vec![0; width]));
    let file_size = bytes.len();
    let eof_body = if version >= 50 {
        cadmpeg_core::decode::u64_from_index(file_size)
            .to_le_bytes()
            .to_vec()
    } else {
        u32::try_from(file_size)
            .expect("test archive size fits u32")
            .to_le_bytes()
            .to_vec()
    };
    let eof = rhino_long_chunk(version, 0x0000_7fff, &eof_body);
    bytes[eof_offset..].copy_from_slice(&eof);

    let path = dir.join(name);
    fs::write(&path, bytes).unwrap();
    path
}

/// A cube carrying source metadata with the given attributes.
pub(crate) fn cube_with_source(attributes: &[(&str, &str)]) -> cadmpeg_ir::CadIr {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    ir.source = Some(cadmpeg_ir::SourceMeta::classified(
        cadmpeg_core::dialect::DialectLayers::of(cadmpeg_core::dialect::DialectMatch::admitted(
            cadmpeg_core::dialect_id!("synthetic:test"),
        )),
        cadmpeg_core::text::named_entries(
            "the fixture document",
            attributes
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned())),
        )
        .expect("the fixture states named attributes"),
    ));
    ir
}
