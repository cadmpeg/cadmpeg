// SPDX-License-Identifier: Apache-2.0
//! The index file of a `.stpA` archive, which names its root files.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

/// Name of the index, in the root folder of the archive.
pub(super) const NAME: &str = "stpa.ini";

pub(super) fn is_index(name: &str) -> bool {
    name.eq_ignore_ascii_case(NAME)
}

/// Parsed root declarations from `stpa.ini`.
pub(super) struct DeclaredRoots {
    /// Unique root names in first-seen declaration order.
    pub(super) names: Vec<String>,
    /// Repeated root names in order of each duplicate occurrence.
    pub(super) duplicates: Vec<String>,
}

/// Parses `[root files] Names` from `stpa.ini`, preserving declaration order
/// and separating duplicate entries.
pub(super) fn declared_roots(text: &str) -> DeclaredRoots {
    let mut seen = std::collections::HashSet::new();
    let mut names = Vec::new();
    let mut duplicates = Vec::new();
    for name in root_files(text) {
        if seen.insert(name.clone()) {
            names.push(name);
        } else {
            duplicates.push(name);
        }
    }
    DeclaredRoots { names, duplicates }
}

/// The values of the key `Names` of the section `[root files]`: each quoted
/// string, or the whole value where it holds no quote. A semicolon outside a
/// quoted string starts a comment.
pub(super) fn root_files(text: &str) -> Vec<String> {
    let mut in_section = false;
    let mut names = Vec::new();
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if let Some(section) = line.strip_prefix('[') {
            in_section = section
                .split(']')
                .next()
                .is_some_and(|section| section.trim().eq_ignore_ascii_case("root files"));
            continue;
        }
        let Some((_, value)) = line
            .split_once('=')
            .filter(|(key, _)| in_section && key.trim().eq_ignore_ascii_case("names"))
        else {
            continue;
        };
        let mut quoted = false;
        let comment = value.find(|character| {
            quoted ^= character == '"';
            character == ';' && !quoted
        });
        let value = comment.and_then(|pos| value.get(..pos)).unwrap_or(value);
        if value.contains('"') {
            names.extend(value.split('"').skip(1).step_by(2).map(str::to_owned));
        } else if !value.trim().is_empty() {
            names.push(value.trim().to_owned());
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use super::root_files;

    #[test]
    fn root_files_come_from_the_names_key_of_the_root_files_section() {
        let cases: [(&str, &[&str]); 11] = [
            (
                "; root file of the STEP archive\n[root files]\nNames = \"root_assy.stp\"\n;\n",
                &["root_assy.stp"],
            ),
            (
                "[root files]\r\nNames = \"a.stpx\" \"b.stpx\" \"directory/c.stpx\"\r\n",
                &["a.stpx", "b.stpx", "directory/c.stpx"],
            ),
            (
                "[root files]\nNames = \"root.stp\"\n[scenegraph]\nNames = \"other.stp\"\nFile = \"scene.json\"\n",
                &["root.stp"],
            ),
            (
                "\u{feff}[ Root Files ]\nnames=\"my part.stp\" ; comment",
                &["my part.stp"],
            ),
            ("[root files]\nNames = my part.stp\n", &["my part.stp"]),
            (
                "[root files]\nNames = \"a.stp\" ; the \"main\" file\n",
                &["a.stp"],
            ),
            ("[root files]\nNames = \"a;b.stp\"\n", &["a;b.stp"]),
            ("[root files]\nNames = my part.stp ; main\n", &["my part.stp"]),
            ("[root files]\n;Names = \"a.stp\"\n#Names = \"b.stp\"\n", &[]),
            ("Names = \"a.stp\"\n", &[]),
            ("[root files]\nNames =\n", &[]),
        ];
        for (text, expected) in cases {
            assert_eq!(root_files(text), expected, "{text:?}");
        }
    }

    #[test]
    fn declared_roots_separates_duplicates_in_declaration_order() {
        let declared = super::declared_roots(
            "[root files]\nNames = \"a.stp\" \"sub/b.stp\" \"a.stp\" \"sub/b.stp\"\n",
        );
        assert_eq!(declared.names, ["a.stp", "sub/b.stp"]);
        assert_eq!(declared.duplicates, ["a.stp", "sub/b.stp"]);

        let across_lines =
            super::declared_roots("[root files]\nNames = \"a.stp\"\nNames = \"b.stp\" \"a.stp\"\n");
        assert_eq!(across_lines.names, ["a.stp", "b.stp"]);
        assert_eq!(across_lines.duplicates, ["a.stp"]);
    }
}
