// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, EntityForm};
use std::{collections::BTreeMap, path::Path};

fn walk(path: &Path, files: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(path) else {
        return;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            walk(&path, files);
        } else if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("sldprt"))
        {
            files.push(path);
        }
    }
}

/// Counts of native sketch entities by native kind over the directories in
/// `SLDPRT_INVENTORY_DIRS` (colon-separated; default: the corpus). Prints
/// counts only.
#[test]
#[ignore = "corpus measurement"]
fn native_sketch_inventory() {
    let mut files = Vec::new();
    match std::env::var("SLDPRT_INVENTORY_DIRS") {
        Ok(dirs) => dirs
            .split(':')
            .filter(|dir| !dir.is_empty())
            .for_each(|dir| walk(Path::new(dir), &mut files)),
        Err(_) => {
            for directory in ["../../corpus/sldprt", "../../corpus/nist-pmi/sldprt"] {
                walk(
                    &Path::new(env!("CARGO_MANIFEST_DIR")).join(directory),
                    &mut files,
                );
            }
        }
    }
    files.sort();
    let mut planar = BTreeMap::<String, usize>::new();
    let mut spatial = BTreeMap::<String, usize>::new();
    let mut planar_defined = 0usize;
    let mut spatial_defined = 0usize;
    let mut decoded = 0usize;
    for path in &files {
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        let Ok(result) = std::panic::catch_unwind(|| super::decode(bytes)) else {
            continue;
        };
        decoded += 1;
        let design = &result.ir().design;
        for entity in &design.sketch_entities {
            planar_defined += 1;
            if let EntityDefinition::Defined { form, .. } = &entity.definition {
                if let EntityForm::Native(kind) = form.as_ref() {
                    *planar.entry(kind.to_string()).or_default() += 1;
                }
            }
        }
        for entity in &design.spatial_sketch_entities {
            spatial_defined += 1;
            if let EntityDefinition::Defined { form, .. } = &entity.definition {
                if let EntityForm::Native(kind) = form.as_ref() {
                    *spatial.entry(kind.to_string()).or_default() += 1;
                }
            }
        }
    }
    println!("NATIVE FILES {} DECODED {decoded}", files.len());
    println!("NATIVE PLANAR ENTITIES {planar_defined} BY KIND {planar:?}");
    println!("NATIVE SPATIAL ENTITIES {spatial_defined} BY KIND {spatial:?}");
}
