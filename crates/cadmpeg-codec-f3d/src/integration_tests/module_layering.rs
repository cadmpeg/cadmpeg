// SPDX-License-Identifier: Apache-2.0
//! Regression checks asserting an acyclic production module graph in `cadmpeg-codec-f3d`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

const TEST_ONLY_TOP_LEVEL: &[&str] = &["golden_tests", "integration_tests", "test_support"];

const BOTTOM_DATA_MODULES: &[&str] = &[
    "bytes",
    "clock",
    "dialect",
    "history_records",
    "ids",
    "layout",
    "loss",
    "manifest",
    "metastream",
    "paramesh",
    "record_ids",
    "records",
    "scoped",
    "zip_write",
];

const HIGHER_THAN_BOTTOM: &[&str] = &[
    "act",
    "brep",
    "cam",
    "container",
    "decode",
    "design",
    "design_v11",
    "f3z",
    "f3z_observer",
    "geometry_admission",
    "history",
    "materials",
    "native",
    "report",
    "repro",
    "scan",
    "scene",
    "tree",
    "tsm",
    "validate",
    "writer",
    "xref",
    "xref_compose",
];

#[test]
fn production_top_level_modules_form_an_acyclic_layered_dag() {
    let src_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let prod_files = collect_production_files(&src_root);
    let known_mods: BTreeSet<Vec<String>> = prod_files
        .iter()
        .map(|file| file.mod_path.clone())
        .filter(|path| !path.is_empty())
        .collect();

    let mut edges: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut nodes: BTreeSet<String> = BTreeSet::new();

    for file in &prod_files {
        let Some(source_top) = file.mod_path.first().cloned() else {
            continue;
        };
        nodes.insert(source_top.clone());
        let masked = mask_comments_and_strings(&file.source);
        let prod_only = strip_cfg_test_items(&masked);
        for resolved in extract_module_paths(&prod_only, &file.mod_path) {
            if let Some(target_top) = resolve_top_module(&resolved, &known_mods) {
                if target_top != source_top {
                    nodes.insert(target_top.clone());
                    edges
                        .entry(source_top.clone())
                        .or_default()
                        .insert(target_top);
                }
            }
        }
    }

    let cycles: Vec<Vec<String>> = tarjan_scc(&nodes, &edges)
        .into_iter()
        .filter(|component| component.len() > 1)
        .collect();
    assert!(
        cycles.is_empty(),
        "production top-level dependency cycles detected: {cycles:?}"
    );

    assert_no_edges(&edges, "ids", HIGHER_THAN_BOTTOM, &[]);
    assert_no_edges(
        &edges,
        "ids",
        &["records", "history_records", "record_ids"],
        &[],
    );
    for module in BOTTOM_DATA_MODULES {
        assert_no_edges(&edges, module, HIGHER_THAN_BOTTOM, &[]);
    }
    assert_no_edges(&edges, "records", &["history_records", "record_ids"], &[]);
    assert_no_edges(&edges, "native", HIGHER_THAN_BOTTOM, &["native"]);
    assert_no_edges(
        &edges,
        "container",
        &[
            "design",
            "design_v11",
            "decode",
            "f3z",
            "history",
            "materials",
            "native",
            "scene",
            "tree",
            "validate",
            "writer",
            "xref",
            "xref_compose",
        ],
        &[],
    );
    assert_no_edges(
        &edges,
        "design",
        &[
            "decode",
            "design_v11",
            "f3z",
            "history",
            "scene",
            "validate",
            "writer",
            "xref_compose",
        ],
        &[],
    );
    assert_no_edges(
        &edges,
        "history",
        &["decode", "design_v11", "f3z", "validate", "writer"],
        &[],
    );
    assert_no_edges(&edges, "design_v11", &["decode", "f3z", "writer"], &[]);
    assert_no_edges(&edges, "decode", &["f3z", "writer"], &[]);
    assert_no_edges(&edges, "f3z", &["writer"], &[]);
}

fn assert_no_edges(
    edges: &BTreeMap<String, BTreeSet<String>>,
    source: &str,
    forbidden: &[&str],
    allow: &[&str],
) {
    let Some(targets) = edges.get(source) else {
        return;
    };
    let forbidden_hits: Vec<&String> = targets
        .iter()
        .filter(|target| forbidden.contains(&target.as_str()) && !allow.contains(&target.as_str()))
        .collect();
    assert!(
        forbidden_hits.is_empty(),
        "module `{source}` has forbidden upward production edges to {forbidden_hits:?}"
    );
}

struct ProductionFile {
    mod_path: Vec<String>,
    source: String,
}

fn collect_production_files(src_root: &Path) -> Vec<ProductionFile> {
    let mut rs_files = Vec::new();
    collect_rs_recursive(src_root, &mut rs_files);
    rs_files.sort();
    rs_files
        .into_iter()
        .filter_map(|path| {
            let Ok(rel) = path.strip_prefix(src_root) else {
                panic!("source file is not under src_root: {}", path.display());
            };
            if is_test_path(rel) {
                return None;
            }
            let mod_path = file_to_mod_path(rel);
            let Ok(source) = fs::read_to_string(&path) else {
                panic!("failed to read {}", path.display());
            };
            Some(ProductionFile { mod_path, source })
        })
        .collect()
}

fn collect_rs_recursive(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        panic!("failed to read directory {}", dir.display());
    };
    for entry in entries {
        let Ok(entry) = entry else {
            panic!("failed to read dir entry under {}", dir.display());
        };
        let path = entry.path();
        if path.is_dir() {
            collect_rs_recursive(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

fn is_test_path(rel: &Path) -> bool {
    let mut components: Vec<&str> = rel
        .components()
        .filter_map(|component| component.as_os_str().to_str())
        .collect();
    if let Some(last) = components.last_mut() {
        *last = last.strip_suffix(".rs").unwrap_or(last);
    }
    if components
        .first()
        .is_some_and(|first| TEST_ONLY_TOP_LEVEL.contains(first))
    {
        return true;
    }
    components
        .iter()
        .any(|part| *part == "tests" || part.ends_with("_tests"))
}

fn file_to_mod_path(rel: &Path) -> Vec<String> {
    if rel == Path::new("lib.rs") {
        return Vec::new();
    }
    let mut parts: Vec<String> = rel
        .components()
        .filter_map(|component| component.as_os_str().to_str())
        .map(ToOwned::to_owned)
        .collect();
    if let Some(last) = parts.last_mut() {
        if let Some(stem) = last.strip_suffix(".rs") {
            *last = stem.to_owned();
        }
    }
    if parts.last().is_some_and(|last| last == "mod") {
        parts.pop();
    }
    parts
}

fn mask_comments_and_strings(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = bytes.to_vec();
    let n = bytes.len();
    let mut i = 0;

    while i < n {
        if (i == 0 || !is_ident_byte(bytes[i - 1])) && try_skip_raw_string(bytes, &mut out, &mut i)
        {
            continue;
        }
        let ch = bytes[i];
        let next = bytes.get(i + 1).copied();
        if ch == b'/' && next == Some(b'/') {
            while i < n && bytes[i] != b'\n' {
                out[i] = b' ';
                i += 1;
            }
            continue;
        }
        if ch == b'/' && next == Some(b'*') {
            blank_span(&mut out, i, i + 2);
            i += 2;
            let mut depth = 1usize;
            while i < n && depth > 0 {
                if bytes[i] == b'/' && bytes.get(i + 1).copied() == Some(b'*') {
                    depth += 1;
                    blank_span(&mut out, i, i + 2);
                    i += 2;
                } else if bytes[i] == b'*' && bytes.get(i + 1).copied() == Some(b'/') {
                    depth -= 1;
                    blank_span(&mut out, i, i + 2);
                    i += 2;
                } else {
                    if bytes[i] != b'\n' {
                        out[i] = b' ';
                    }
                    i += 1;
                }
            }
            continue;
        }
        if (ch == b'b' || ch == b'c')
            && next == Some(b'"')
            && (i == 0 || !is_ident_byte(bytes[i - 1]))
        {
            let body_start = i + 2;
            blank_quoted_string(bytes, &mut out, &mut i, body_start);
            continue;
        }
        if ch == b'"' {
            let body_start = i + 1;
            blank_quoted_string(bytes, &mut out, &mut i, body_start);
            continue;
        }
        if ch == b'\'' && try_skip_char_literal(bytes, &mut out, &mut i) {
            continue;
        }
        i += 1;
    }

    String::from_utf8(out).unwrap_or_else(|error| {
        panic!("masked source lost UTF-8 validity: {error}");
    })
}

fn try_skip_raw_string(bytes: &[u8], out: &mut [u8], i: &mut usize) -> bool {
    let mut j = *i;
    if bytes
        .get(j)
        .copied()
        .is_some_and(|b| b == b'b' || b == b'c')
    {
        j += 1;
    }
    if bytes.get(j).copied() != Some(b'r') {
        return false;
    }
    j += 1;
    let mut hashes = 0usize;
    while bytes.get(j).copied() == Some(b'#') {
        hashes += 1;
        j += 1;
    }
    if bytes.get(j).copied() != Some(b'"') {
        return false;
    }
    j += 1;
    while j < bytes.len() {
        if bytes[j] == b'"'
            && bytes
                .get(j + 1..j + 1 + hashes)
                .is_some_and(|slice| slice.iter().all(|b| *b == b'#'))
        {
            j += 1 + hashes;
            break;
        }
        j += 1;
    }
    blank_span(out, *i, j.min(bytes.len()));
    *i = j;
    true
}

fn blank_quoted_string(bytes: &[u8], out: &mut [u8], start: &mut usize, mut j: usize) {
    while j < bytes.len() {
        if bytes[j] == b'\\' {
            j += 2;
        } else if bytes[j] == b'"' {
            j += 1;
            break;
        } else {
            j += 1;
        }
    }
    blank_span(out, *start, j.min(bytes.len()));
    *start = j;
}

fn try_skip_char_literal(bytes: &[u8], out: &mut [u8], i: &mut usize) -> bool {
    let start = *i;
    if bytes.get(start + 1).copied() == Some(b'\\') {
        let mut j = start + 2;
        while j < bytes.len() && j < start + 10 {
            if bytes[j] == b'\'' {
                blank_span(out, start, j + 1);
                *i = j + 1;
                return true;
            }
            if bytes[j] == b'\n' {
                break;
            }
            j += 1;
        }
        return false;
    }
    if let Some(after) = bytes.get(start + 1..) {
        let text = std::str::from_utf8(after).unwrap_or("");
        if let Some(ch) = text.chars().next() {
            let next_idx = start + 1 + ch.len_utf8();
            if bytes.get(next_idx).copied() == Some(b'\'') {
                blank_span(out, start, next_idx + 1);
                *i = next_idx + 1;
                return true;
            }
        }
    }
    false
}

fn blank_span(out: &mut [u8], from: usize, to: usize) {
    for byte in out.get_mut(from..to).into_iter().flatten() {
        if *byte != b'\n' {
            *byte = b' ';
        }
    }
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn strip_cfg_test_items(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = bytes.to_vec();
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'#' {
            if let Some(after_attr) = parse_cfg_test_attribute(text, i) {
                let mut cursor = after_attr;
                while cursor < bytes.len() {
                    while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                        cursor += 1;
                    }
                    if bytes.get(cursor).copied() == Some(b'#') {
                        if let Some(end_bracket) = skip_balanced(bytes, cursor + 1, b'[', b']') {
                            cursor = end_bracket;
                            continue;
                        }
                    }
                    break;
                }
                while cursor < bytes.len() && bytes[cursor] != b'{' && bytes[cursor] != b';' {
                    cursor += 1;
                }
                if cursor < bytes.len() {
                    if bytes[cursor] == b'{' {
                        cursor = skip_balanced(bytes, cursor, b'{', b'}').unwrap_or(bytes.len());
                    } else {
                        cursor += 1;
                    }
                }
                blank_span(&mut out, i, cursor);
                i = cursor;
                continue;
            }
        }
        i += 1;
    }

    String::from_utf8(out).unwrap_or_else(|error| {
        panic!("cfg(test) stripping lost UTF-8 validity: {error}");
    })
}

fn parse_cfg_test_attribute(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut j = start + 1;
    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    if bytes.get(j).copied() != Some(b'[') {
        return None;
    }
    let end = skip_balanced(bytes, j, b'[', b']')?;
    let inner = text[j + 1..end - 1].trim();
    if is_cfg_test_expr(inner) {
        Some(end)
    } else {
        None
    }
}

fn is_cfg_test_expr(inner: &str) -> bool {
    let compact: String = inner.chars().filter(|ch| !ch.is_whitespace()).collect();
    compact == "cfg(test)" || compact.starts_with("cfg_attr(test,")
}

fn skip_balanced(bytes: &[u8], open_at: usize, open: u8, close: u8) -> Option<usize> {
    let mut i = open_at;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if bytes.get(i).copied() != Some(open) {
        return None;
    }
    let mut depth = 0usize;
    while i < bytes.len() {
        if bytes[i] == open {
            depth += 1;
        } else if bytes[i] == close {
            depth -= 1;
            if depth == 0 {
                return Some(i + 1);
            }
        }
        i += 1;
    }
    None
}

fn extract_module_paths(text: &str, mod_path: &[String]) -> Vec<Vec<String>> {
    let mut results = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if !is_ident_byte(bytes[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && is_ident_byte(bytes[i]) {
            i += 1;
        }
        let word = &text[start..i];
        let prev = start
            .checked_sub(1)
            .and_then(|pos| bytes.get(pos).copied())
            .unwrap_or(b' ');

        if word == "use" && !is_ident_byte(prev) && prev != b':' {
            let mut end = i;
            let mut brace_depth = 0usize;
            while end < bytes.len() {
                match bytes[end] {
                    b'{' => brace_depth += 1,
                    b'}' => {
                        let Some(next) = brace_depth.checked_sub(1) else {
                            break;
                        };
                        brace_depth = next;
                    }
                    b';' if brace_depth == 0 => {
                        end += 1;
                        break;
                    }
                    _ => {}
                }
                end += 1;
            }
            let stmt = text[i..end].trim_end_matches(';');
            let mut raw_paths = Vec::new();
            expand_use_tree(stmt, &[], &mut raw_paths);
            for raw in raw_paths {
                if let Some(resolved) = resolve_anchored_path(&raw, mod_path) {
                    results.push(resolved);
                }
            }
            i = end;
            continue;
        }

        if matches!(word, "crate" | "super" | "self") && !is_ident_byte(prev) && prev != b':' {
            let after = text[i..].trim_start();
            if after.starts_with("::") {
                let mut raw = vec![word.to_owned()];
                let mut cursor = text.len() - after.len();
                while text
                    .get(cursor..)
                    .is_some_and(|rest| rest.starts_with("::"))
                {
                    cursor += 2;
                    while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                        cursor += 1;
                    }
                    let seg_start = cursor;
                    while cursor < bytes.len() && is_ident_byte(bytes[cursor]) {
                        cursor += 1;
                    }
                    if cursor == seg_start {
                        break;
                    }
                    raw.push(text[seg_start..cursor].to_owned());
                    while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                        cursor += 1;
                    }
                }
                if let Some(resolved) = resolve_anchored_path(&raw, mod_path) {
                    results.push(resolved);
                }
                i = cursor;
            }
        }
    }

    results
}

fn expand_use_tree(tree: &str, prefix: &[String], out: &mut Vec<Vec<String>>) {
    for part in split_top_level_commas(tree) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some(open) = part.find('{') {
            let head = part[..open].trim().trim_end_matches("::");
            let mut next_prefix = prefix.to_vec();
            for seg in head.split("::").map(str::trim).filter(|s| !s.is_empty()) {
                next_prefix.push(seg.to_owned());
            }
            if let Some(close) = part.rfind('}') {
                let inner = &part[open + 1..close];
                expand_use_tree(inner, &next_prefix, out);
            }
        } else {
            let without_alias = part.split(" as ").next().unwrap_or(part).trim();
            let mut full = prefix.to_vec();
            for seg in without_alias
                .split("::")
                .map(str::trim)
                .filter(|s| !s.is_empty() && *s != "self" && *s != "*")
            {
                full.push(seg.to_owned());
            }
            if !full.is_empty() {
                out.push(full);
            }
        }
    }
}

fn split_top_level_commas(input: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (idx, ch) in input.char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                let Some(next) = depth.checked_sub(1) else {
                    break;
                };
                depth = next;
            }
            ',' if depth == 0 => {
                parts.push(&input[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    if start < input.len() {
        parts.push(&input[start..]);
    }
    parts
}

fn resolve_anchored_path(raw: &[String], mod_path: &[String]) -> Option<Vec<String>> {
    let first = raw.first()?.as_str();
    match first {
        "crate" => Some(raw[1..].to_vec()),
        "self" => {
            let mut out = mod_path.to_vec();
            out.extend(raw[1..].iter().cloned());
            Some(out)
        }
        "super" => {
            let mut supers = 0usize;
            while raw.get(supers).is_some_and(|seg| seg == "super") {
                supers += 1;
            }
            let keep = mod_path.len().checked_sub(supers)?;
            let mut out = mod_path[..keep].to_vec();
            out.extend(raw[supers..].iter().cloned());
            Some(out)
        }
        _ => None,
    }
}

fn resolve_top_module(resolved: &[String], known_mods: &BTreeSet<Vec<String>>) -> Option<String> {
    for len in (1..=resolved.len()).rev() {
        if known_mods.contains(&resolved[..len]) {
            return resolved.first().cloned();
        }
    }
    None
}

fn tarjan_scc(
    nodes: &BTreeSet<String>,
    edges: &BTreeMap<String, BTreeSet<String>>,
) -> Vec<Vec<String>> {
    struct State<'a> {
        edges: &'a BTreeMap<String, BTreeSet<String>>,
        next_index: usize,
        indices: BTreeMap<String, usize>,
        lowlink: BTreeMap<String, usize>,
        stack: Vec<String>,
        on_stack: BTreeSet<String>,
        sccs: Vec<Vec<String>>,
    }

    fn strongconnect(v: &str, state: &mut State<'_>) {
        let index = state.next_index;
        state.next_index += 1;
        state.indices.insert(v.to_owned(), index);
        state.lowlink.insert(v.to_owned(), index);
        state.stack.push(v.to_owned());
        state.on_stack.insert(v.to_owned());

        if let Some(neighbors) = state.edges.get(v) {
            for w in neighbors {
                if !state.indices.contains_key(w) {
                    strongconnect(w, state);
                    let w_low = state.lowlink[w];
                    let v_low = state.lowlink[v];
                    if w_low < v_low {
                        state.lowlink.insert(v.to_owned(), w_low);
                    }
                } else if state.on_stack.contains(w) {
                    let w_idx = state.indices[w];
                    let v_low = state.lowlink[v];
                    if w_idx < v_low {
                        state.lowlink.insert(v.to_owned(), w_idx);
                    }
                }
            }
        }

        if state.lowlink[v] == state.indices[v] {
            let mut component = Vec::new();
            while let Some(w) = state.stack.pop() {
                state.on_stack.remove(&w);
                let is_root = w == v;
                component.push(w);
                if is_root {
                    break;
                }
            }
            component.sort();
            state.sccs.push(component);
        }
    }

    let mut state = State {
        edges,
        next_index: 0,
        indices: BTreeMap::new(),
        lowlink: BTreeMap::new(),
        stack: Vec::new(),
        on_stack: BTreeSet::new(),
        sccs: Vec::new(),
    };
    for node in nodes {
        if !state.indices.contains_key(node) {
            strongconnect(node, &mut state);
        }
    }
    state.sccs
}
