// SPDX-License-Identifier: Apache-2.0
//! Options of a written ZIP member.

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, System};

/// The options of a member of `method` whose header is the same on each machine.
///
/// The `zip` crate takes the made-by system from the host, and the time from
/// the clock where it can. Here the system is Unix and the time is the first
/// one that ZIP can state.
pub fn member_options(method: CompressionMethod) -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(method)
        .last_modified_time(DateTime::default())
        .system(System::Unix)
}
