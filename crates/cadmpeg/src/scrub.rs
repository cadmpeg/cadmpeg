// SPDX-License-Identifier: Apache-2.0
use std::io::{Cursor, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use cadmpeg_codec_sldprt::SldprtCodec;
use cadmpeg_core::serde_erase::json::to_value;
use cadmpeg_ir::{Codec, DecodeOptions};
use clap::Args;

#[derive(Debug, Args)]
pub(crate) struct ScrubArgs {
    /// The `SolidWorks` file to read.
    file: PathBuf,
    /// Write the copy to this new file.
    #[arg(short, long)]
    output: PathBuf,
    /// Write a JSON report of the removed values and of the comparison of both
    /// files to this new file.
    #[arg(long)]
    report: PathBuf,
}

pub(crate) fn run(args: &ScrubArgs) -> anyhow::Result<ExitCode> {
    anyhow::ensure!(
        args.file != args.output && args.file != args.report && args.output != args.report,
        "input, output and report must be separate files"
    );
    let limits = DecodeOptions::default().policy.limits;
    let source = crate::application::artifact_store::read_bounded(&args.file, limits)?;
    let (output, report) = cadmpeg_codec_sldprt::scrub::scrub(&source)?;
    let before = SldprtCodec.decode(&mut Cursor::new(&source), &DecodeOptions::default())?;
    let after = SldprtCodec.decode(&mut Cursor::new(&output), &DecodeOptions::default())?;
    let geometry_equal = to_value(&before.ir().geometry)? == to_value(&after.ir().geometry)?;
    let history_equal = to_value(&before.ir().design)? == to_value(&after.ir().design)?;
    let scrub = to_value(&report)?;
    let audit = cadmpeg_core::json!({
        "scrub": scrub,
        "round_trip": {
            "compared": 1,
            "geometry_equal": geometry_equal,
            "design_equal": history_equal
        }
    });
    let mut report_file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&args.report)?;
    serde_json::to_writer_pretty(&mut report_file, &audit)?;
    report_file.write_all(b"\n")?;
    anyhow::ensure!(
        geometry_equal && history_equal,
        "decoded geometry or design changed; copy refused"
    );
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&args.output)?;
    file.write_all(&output)?;
    Ok(ExitCode::from(u8::from(!report.clean)))
}
