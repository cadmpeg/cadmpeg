// SPDX-License-Identifier: Apache-2.0
//! The text of an asset path in a layer, and a layer's text without the
//! assets that a package leaves out.

pub(crate) fn without_assets(text: &str, paths: &[String]) -> String {
    let values: Vec<String> = paths.iter().map(|path| asset(path)).collect();
    let mut out = String::with_capacity(text.len());
    let mut skipping = false;
    for line in text.split_inclusive('\n') {
        if skipping {
            skipping = line.trim() != ")";
            continue;
        }
        let value = line
            .split_once(" = ")
            .map_or("", |(_, value)| value.trim_end());
        let (value, opens) = value
            .strip_suffix(" (")
            .map_or((value, false), |value| (value, true));
        if values.iter().any(|asset| asset == value) {
            skipping = opens;
            continue;
        }
        out.push_str(line);
    }
    out
}

/// An asset path in the delimiter its text admits (spec §2.8).
pub(crate) fn asset(path: &str) -> String {
    if path.contains('@') {
        format!("@@@{}@@@", path.replace("@@@", "\\@@@"))
    } else {
        format!("@{path}@")
    }
}
