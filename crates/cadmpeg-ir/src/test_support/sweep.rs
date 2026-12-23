// SPDX-License-Identifier: Apache-2.0
//! The source sweep that finds Rust files and the enums they declare.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use syn::{Fields, Item};

/// Adds every Rust file under `dir` to `out`, outside the directories that
/// `skip` names.
pub(crate) fn rust_files(dir: &Path, skip: &[&str], out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            if path
                .file_name()
                .is_some_and(|name| skip.iter().all(|skipped| name != *skipped))
            {
                rust_files(&path, skip, out);
            }
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            out.push(path);
        }
    }
}

/// The unit variants of each enum in `files` that is tagged by `kind` with
/// content under `value`, by the enum's name.
pub(crate) fn adjacent_unit_variants(files: &[PathBuf]) -> BTreeMap<String, Vec<String>> {
    let mut found = BTreeMap::new();
    for file in files {
        let text = std::fs::read_to_string(file).unwrap();
        let parsed = syn::parse_file(&text).unwrap_or_else(|error| panic!("{file:?}: {error}"));
        collect(&parsed.items, &mut found);
    }
    found
}

fn serde_args(attrs: &[syn::Attribute]) -> String {
    attrs
        .iter()
        .filter(|attr| attr.path().is_ident("serde"))
        .filter_map(|attr| attr.meta.require_list().ok())
        .map(|list| list.tokens.to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

/// The wire name of a variant under `rename_all = "snake_case"`.
fn snake_case(ident: &str) -> String {
    let mut out = String::new();
    for (i, c) in ident.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            out.push('_');
        }
        out.extend(c.to_lowercase());
    }
    out
}

fn collect(items: &[Item], out: &mut BTreeMap<String, Vec<String>>) {
    for item in items {
        match item {
            Item::Enum(item) => {
                let args = serde_args(&item.attrs);
                if !args.contains("content = \"value\"") {
                    continue;
                }
                assert!(
                    args.contains("rename_all = \"snake_case\""),
                    "{} names its variants in snake case",
                    item.ident
                );
                let units: Vec<String> = item
                    .variants
                    .iter()
                    .filter(|variant| matches!(variant.fields, Fields::Unit))
                    .map(|variant| snake_case(&variant.ident.to_string()))
                    .collect();
                if !units.is_empty() {
                    out.insert(item.ident.to_string(), units);
                }
            }
            Item::Mod(module) => {
                let test_only = module.attrs.iter().any(|attr| attr.path().is_ident("cfg"));
                if let (Some((_, items)), false) = (&module.content, test_only) {
                    collect(items, out);
                }
            }
            _ => {}
        }
    }
}
