// SPDX-License-Identifier: Apache-2.0
//! Temporary: every walk over every record of every golden document.

use std::collections::BTreeSet;
use std::path::Path;

use serde::de::DeserializeOwned;
use serde::Serialize;

use super::visits::*;
use crate::changes::removal::{each_arena, Arenas};
use crate::design::refs::Position;
use crate::nodes::Nodes;
use crate::schema::ArenaRecord;
use crate::test_support::changes::configuration;
use crate::CadIr;

#[derive(Default)]
struct Sweep {
    records: usize,
    reading: usize,
    failed: usize,
}

impl Arenas for Sweep {
    fn arena<T: Nodes + ArenaRecord + Clone + Serialize + DeserializeOwned>(
        &mut self,
        _: &'static str,
        _: &'static str,
        records: &mut Vec<T>,
    ) {
        for record in records.iter() {
            let run = std::panic::AssertUnwindSafe(|| self.one(record));
            if std::panic::catch_unwind(run).is_err() {
                self.failed += 1;
            }
        }
    }
}

impl Sweep {
    fn one<T: Nodes + Clone + Serialize + DeserializeOwned>(&mut self, record: &T) {
        self.records += 1;
        let reads = record_reads(record);
        let gone: BTreeSet<String> = reads.all_mentions().cloned().collect();
        self.reading += usize::from(!gone.is_empty());
        let _ = targets(record);
        let empty = BTreeSet::new();
        let _ = names_deleted(record, &gone, &empty);
        let _ = names_deleted(record, &empty, &gone);
        let _ = clear_resolved(&mut record.clone(), &gone);
        let _ = clear_transformations(&mut record.clone(), &gone);
        let _ = exchange_constructions(&mut record.clone(), &configuration(1), &configuration(2));
        let _ = clear_measures(&mut record.clone(), &mut |_| true);
        let _ = clear_choices(&mut record.clone(), &gone);
        let from: Vec<Position> = reads
            .states
            .iter()
            .filter_map(|state| match state {
                StateRead::At(at) => Some(at.clone()),
                _ => None,
            })
            .collect();
        if let (Some(first), Some(last)) = (from.first(), from.last()) {
            let _ = retarget(&mut record.clone(), std::slice::from_ref(first), last);
            let _ = retarget(&mut record.clone(), &from, first);
            let _ = re_anchor(&mut record.clone(), &from);
        }
    }
}

fn documents(dir: &Path, found: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            documents(&path, found);
        } else if path.extension().is_some_and(|e| e == "json") {
            found.push(path);
        }
    }
}

#[test]
fn sweep_goldens() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut paths = Vec::new();
    for entry in std::fs::read_dir(crates).unwrap().flatten() {
        documents(&entry.path().join("tests/golden"), &mut paths);
    }
    paths.sort();
    let (mut sweep, mut read, mut refused) = (Sweep::default(), 0, 0);
    for path in &paths {
        let Ok(value) =
            serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(path).unwrap())
        else {
            continue;
        };
        let value = value.get("ir").unwrap_or(&value);
        if value.get("ir_version").is_none() {
            continue;
        }
        match CadIr::from_json(&value.to_string()) {
            Ok(mut ir) => {
                eprintln!("SWEEP {}", path.display());
                read += 1;
                each_arena(&mut ir, &mut sweep);
            }
            Err(_) => refused += 1,
        }
    }
    eprintln!(
        "SWEPT documents {read} refused {refused} records {} reading {} failed {}",
        sweep.records, sweep.reading, sweep.failed
    );
    assert_eq!(sweep.failed, 0);
}
