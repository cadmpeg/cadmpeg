// SPDX-License-Identifier: Apache-2.0
//! Caller-accounted identity rewriting for typed fields.

pub mod typed;

use std::sync::{Mutex, MutexGuard, PoisonError};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use typed::{IdentityMap, RewriteIdentities};

/// Rewrite each marked identity while retaining ordinary owned text.
pub fn identities<T: RewriteIdentities>(
    ctx: &DecodeContext<'_>,
    value: T,
    map: impl FnMut(&str) -> Result<String, CodecError>,
) -> Result<T, CodecError> {
    let mut identities = IdentityMap::new(map);
    let rewritten = value.rewrite_identities(ctx, &mut identities);
    identities.finish()?;
    rewritten
}

/// Fewest records of one arena that worker threads rewrite.
const PARALLEL_RECORDS: usize = 256;
/// Fewest and most records that one task rewrites.
const TASK_RECORDS: [usize; 2] = [128, 2048];

/// The records of one task, before or after their rewrite.
enum Task<T> {
    Waiting(Vec<T>),
    Finished(Result<Vec<T>, CodecError>),
}

/// Rewrite the identities of every record of one arena, in arena order.
///
/// Worker threads rewrite the runs of a long arena, each with its own map
/// from `map`, so a map finds the collisions of one run only. The records
/// move through the tasks without a copy, so the result of a task stands also
/// where `ctx` does not accept its fork. A rewrite charges nesting depth only,
/// and a fork refuses a depth where `ctx` would.
pub fn arena<'m, T: RewriteIdentities + Send>(
    ctx: &DecodeContext<'_>,
    records: Vec<T>,
    map: &(dyn Fn() -> IdentityMap<'m> + Sync),
) -> Result<Vec<T>, CodecError> {
    let workers = cadmpeg_core::parallelism();
    if workers < 2 || records.len() < PARALLEL_RECORDS {
        return run(ctx, records, map());
    }
    let [fewest, most] = TASK_RECORDS;
    let size = (records.len() / workers).clamp(fewest, most);
    let mut rewritten = Vec::with_capacity(records.len());
    let mut records = records.into_iter();
    let mut tasks = Vec::with_capacity(records.len().div_ceil(size));
    while records.len() > 0 {
        tasks.push(Mutex::new(Task::Waiting(
            records.by_ref().take(size).collect(),
        )));
    }
    let forks = ctx.fork_each(workers, &tasks, |local, task| {
        let mut task = lock(task);
        if let Task::Waiting(records) = &mut *task {
            *task = Task::Finished(run(local, std::mem::take(records), map()));
        }
        Some(())
    });
    for fork in &forks {
        if !ctx.commit_fork(fork) {
            break;
        }
    }
    for task in tasks {
        rewritten.extend(
            match task.into_inner().unwrap_or_else(PoisonError::into_inner) {
                Task::Waiting(records) => run(ctx, records, map()),
                Task::Finished(result) => result,
            }?,
        );
    }
    Ok(rewritten)
}

fn run<T: RewriteIdentities>(
    ctx: &DecodeContext<'_>,
    records: Vec<T>,
    mut map: IdentityMap<'_>,
) -> Result<Vec<T>, CodecError> {
    let records = records
        .into_iter()
        .map(|record| record.rewrite_identities(ctx, &mut map))
        .collect::<Result<Vec<_>, _>>()?;
    map.finish()?;
    Ok(records)
}

fn lock<T>(task: &Mutex<T>) -> MutexGuard<'_, T> {
    task.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests;
