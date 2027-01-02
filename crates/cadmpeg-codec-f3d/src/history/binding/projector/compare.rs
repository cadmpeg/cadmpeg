// SPDX-License-Identifier: Apache-2.0
//! Compare the transitions of the binding with those of the engine's rows, on
//! every history of the file that `F3D_HISTORY_FILE` names.

use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};

use cadmpeg_asm::history::{DeltaStateView, ExecutionAuthority};
use cadmpeg_core::decode::WorkBudget;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::history_records::{AsmDeltaState, AsmHistoricalTransition};
use serde_json::Value;

use super::{transitions, Stream};
use crate::archive_pool::{ArchiveIdentity, PooledArchiveOutcome, RawBufferKey};
use crate::container::{self, KernelFraming};
use crate::history::BindingBudget;
use crate::test_support::with_decode_context;
use crate::test_support::zip_fixture::with_scan;

#[derive(Default)]
struct Tally {
    histories: usize,
    states: usize,
    equal: usize,
    causes: BTreeMap<String, (usize, String)>,
}

impl Tally {
    fn note(&mut self, cause: impl Into<String>, example: impl FnOnce() -> String) {
        let entry = self.causes.entry(cause.into()).or_default();
        if entry.0 == 0 {
            entry.1 = example();
        }
        entry.0 += 1;
    }
}

fn clip(value: &Value) -> String {
    value.to_string().chars().take(300).collect()
}

fn compare_states(
    tally: &mut Tally,
    place: &str,
    binding: Option<&AsmHistoricalTransition>,
    engine: Option<&AsmHistoricalTransition>,
) {
    tally.states += 1;
    let (binding, engine) = match (binding, engine) {
        (Some(binding), Some(engine)) => (binding, engine),
        (None, None) => {
            tally.equal += 1;
            return;
        }
        (None, Some(_)) => {
            return tally.note("only the engine gives a transition", || place.into())
        }
        (Some(_), None) => {
            return tally.note("only the binding gives a transition", || place.into())
        }
    };
    let mut equal = true;
    if binding.geometry_unchanged != engine.geometry_unchanged {
        equal = false;
        tally.note("geometry_unchanged", || {
            format!("{place} binding={}", binding.geometry_unchanged)
        });
    }
    let binding = cadmpeg_core::serde_erase::json::to_value(binding).expect("binding transition");
    let engine = cadmpeg_core::serde_erase::json::to_value(engine).expect("engine transition");
    let keys = |value: &Value, other: &Value| {
        value
            .as_object()
            .into_iter()
            .chain(other.as_object())
            .flat_map(|map| map.keys().cloned())
            .collect::<std::collections::BTreeSet<_>>()
    };
    for key in keys(&binding, &engine) {
        let (left, right) = (&binding[&key], &engine[&key]);
        if left == right {
            continue;
        }
        equal = false;
        if !matches!(key.as_str(), "topology" | "rows") {
            tally.note(key.clone(), || {
                format!("{place} binding={} engine={}", clip(left), clip(right))
            });
            continue;
        }
        for inner in keys(left, right) {
            let (left, right) = (&left[&inner], &right[&inner]);
            if left != right {
                tally.note(format!("{key}.{inner}"), || {
                    format!("{place} binding={} engine={}", clip(left), clip(right))
                });
            }
        }
    }
    if equal {
        tally.equal += 1;
    }
}

fn compare_document(tally: &mut Tally, bytes: &[u8]) {
    with_scan(bytes, |scan| {
        for brep in container::history_breps(scan) {
            let width = brep
                .kernel
                .as_ref()
                .and_then(KernelFraming::asm_header)
                .map_or(cadmpeg_asm::kernel_header::RefWidth::Eight, |header| {
                    header.width
                });
            let boundary = brep.history_boundary.unwrap_or(0);
            scan.with_entry_bytes(&brep.name, |stream| {
                with_decode_context(|ctx| {
                    compare_history(tally, ctx, scan, (&brep.name, stream), width, boundary);
                });
                Ok(())
            })
            .expect("history entry");
        }
    });
}

fn compare_history(
    tally: &mut Tally,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &container::ContainerScan<'_>,
    (name, bytes): (&str, &[u8]),
    width: cadmpeg_asm::kernel_header::RefWidth,
    boundary: usize,
) {
    let index = tally.histories;
    tally.histories += 1;
    let pool = scan.history_pool();
    let mut retained = u64::MAX;
    let work = WorkBudget::new(usize::MAX);
    let binding = crate::history::decode_with_budget_from_pool(
        ctx,
        bytes,
        (scan.pool_scope(), name),
        width,
        boundary,
        pool,
        &mut BindingBudget {
            retained: &mut retained,
            work: &work,
            pool: None,
            workers: 1,
        },
    );
    let history = match binding {
        Ok(Some((history, _))) => history,
        Ok(None) => return,
        Err(failure) => {
            return tally.note("the binding refuses the history", || {
                failure.error.to_string()
            })
        }
    };
    let identity = ArchiveIdentity {
        raw: RawBufferKey::new(scan.pool_scope(), name),
        width,
        history_boundary: boundary,
    };
    let Ok(PooledArchiveOutcome::Built(pooled)) =
        pool.get_or_build(ctx, &identity, bytes, ExecutionAuthority::GlobalCoordinator)
    else {
        return tally.note(
            "no archive index: the binding reads the compact form",
            || format!("history {index}"),
        );
    };
    let lease = pooled.lease().expect("lease");
    let archive = lease.archive();
    let views: Vec<DeltaStateView<'_>> = (0..archive.state_count())
        .filter_map(|ordinal| {
            let header = archive.state_header(ordinal)?;
            Some(DeltaStateView {
                state_id: header.state_id,
                node_index: header.node_index,
                previous_ref: header.previous_ref(),
                next_ref: header.next_ref(),
                changes: archive.state_changes(ordinal).to_vec(),
                records: Vec::new(),
            })
        })
        .collect();
    let states: &[AsmDeltaState] = history.states();
    assert_eq!(views.len(), states.len());
    let subtypes = crate::archive_pool::subtype_table_from_lease(
        &lease,
        pooled.ledger(),
        ExecutionAuthority::GlobalCoordinator,
    )
    .expect("subtype table");
    let engine = transitions(
        ctx,
        &Stream {
            lease,
            ledger: pooled.ledger(),
            subtypes: &subtypes,
            header: cadmpeg_asm::asm_header::parse(bytes).map(|header| header.metadata),
        },
        &views,
        states,
    );
    let engine = match engine {
        Ok(engine) => engine,
        Err(cause) => {
            let bound = states.iter().filter(|s| s.transition.is_some()).count();
            tally.note(cause, || format!("history {index}, binding states {bound}"));
            FastMap::default()
        }
    };
    for (ordinal, state) in states.iter().enumerate() {
        compare_states(
            tally,
            &format!("history {index} state {}", state.state_id),
            state.transition.as_ref(),
            engine.get(&ordinal),
        );
    }
}

#[test]
#[ignore = "reads the file that F3D_HISTORY_FILE names"]
fn the_engine_rows_give_the_binding_transitions() {
    let path = std::env::var_os("F3D_HISTORY_FILE").expect("F3D_HISTORY_FILE names a file");
    let bytes = std::fs::read(&path).expect("read the file");
    let mut tally = Tally::default();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).expect("zip");
    let members: Vec<String> = archive
        .file_names()
        .map(|name| name.expect("member name").into_owned())
        .filter(|name| name.to_ascii_lowercase().ends_with(".f3d"))
        .collect();
    if members.is_empty() {
        compare_document(&mut tally, &bytes);
    } else {
        for member in members {
            let mut inner = Vec::new();
            archive
                .by_name(&member)
                .expect("member")
                .read_to_end(&mut inner)
                .expect("read the member");
            compare_document(&mut tally, &inner);
        }
    }
    let mut out = std::io::stdout().lock();
    writeln!(
        out,
        "COMPARE histories={} states={} equal={}",
        tally.histories, tally.states, tally.equal
    )
    .expect("stdout");
    for (cause, (count, example)) in &tally.causes {
        writeln!(out, "CAUSE {count} {cause} | {example}").expect("stdout");
    }
}
