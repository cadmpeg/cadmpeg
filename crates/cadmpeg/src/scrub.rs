// SPDX-License-Identifier: Apache-2.0
use std::io::Cursor;
use std::path::PathBuf;
use std::process::ExitCode;

use cadmpeg_codec_sldprt::SldprtCodec;
use cadmpeg_core::serde_erase::json::to_value;
use cadmpeg_ir::{Codec, DecodeOptions};
use clap::Args;

use crate::application::artifact_store::{
    check_distinct_output_paths, read_bounded, FileDestination,
};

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
    #[command(flatten)]
    limits: crate::LimitArgs,
}

pub(crate) fn run(args: &ScrubArgs) -> anyhow::Result<ExitCode> {
    let output_dest = FileDestination::new(args.output.clone(), false);
    let report_dest = FileDestination::new(args.report.clone(), false);
    output_dest.check(&args.file)?;
    report_dest.check(&args.file)?;
    check_distinct_output_paths(&args.output, "output", &args.report, "report")?;
    let limits = args.limits.resource_limits();
    let options = DecodeOptions {
        policy: cadmpeg_core::decode::DecodePolicy { limits },
        ..DecodeOptions::default()
    };
    let source = read_bounded(&args.file, limits)?;
    let (output, report) =
        cadmpeg_codec_sldprt::scrub::scrub_with_policy(&source, &options.policy)?;
    let before = SldprtCodec.decode(&mut Cursor::new(&source), &options)?;
    let after = SldprtCodec.decode(&mut Cursor::new(&output), &options)?;
    let geometry_equal = to_value(&before.ir().geometry)? == to_value(&after.ir().geometry)?;
    let history_equal = to_value(&before.ir().design)? == to_value(&after.ir().design)?;
    finish_scrub(args, &output, &report, geometry_equal, history_equal)?;
    Ok(ExitCode::from(u8::from(!report.clean)))
}

fn finish_scrub(
    args: &ScrubArgs,
    output: &[u8],
    report: &impl serde::Serialize,
    geometry_equal: bool,
    history_equal: bool,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        geometry_equal && history_equal,
        "decoded geometry or design changed; copy refused"
    );
    let scrub = to_value(report)?;
    let audit = cadmpeg_core::json!({
        "scrub": scrub,
        "round_trip": {
            "compared": 1,
            "geometry_equal": geometry_equal,
            "design_equal": history_equal
        }
    });
    let output_dest = FileDestination::new(args.output.clone(), false);
    let report_dest = FileDestination::new(args.report.clone(), false);
    output_dest.write(&args.file, output)?;
    if let Err(err) = report_dest.write_with(&args.file, |writer| {
        serde_json::to_writer_pretty(&mut *writer, &audit)?;
        writer.write_all(b"\n")?;
        Ok(())
    }) {
        if let Err(remove_err) = std::fs::remove_file(&args.output) {
            return Err(err.context(format!(
                "also failed to remove {} after report write failed: {remove_err}",
                args.output.display()
            )));
        }
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{finish_scrub, run, ScrubArgs};

    fn default_limits() -> crate::LimitArgs {
        crate::LimitArgs {
            profile: crate::LimitProfile::Desktop,
            max_input_bytes: None,
        }
    }

    #[test]
    fn scrub_rejects_aliased_paths_before_reading() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("input.sldprt");
        let aliased_input = dir.path().join(".").join("input.sldprt");
        let report = dir.path().join("report.json");
        let out = dir.path().join("out.sldprt");
        let aliased_out = dir.path().join(".").join("out.sldprt");
        std::fs::write(&input, b"not-a-compound-file").unwrap();

        let err = run(&ScrubArgs {
            file: input.clone(),
            output: aliased_input,
            report: report.clone(),
            limits: default_limits(),
        })
        .unwrap_err();
        assert!(
            err.to_string().contains("refusing to overwrite input"),
            "{err:#}"
        );

        let err = run(&ScrubArgs {
            file: input.clone(),
            output: aliased_out,
            report: out.clone(),
            limits: default_limits(),
        })
        .unwrap_err();
        assert!(
            err.to_string().contains("resolve to the same path"),
            "{err:#}"
        );
        assert!(!out.exists());

        std::fs::write(&out, b"existing").unwrap();
        let err = run(&ScrubArgs {
            file: input,
            output: out.clone(),
            report,
            limits: default_limits(),
        })
        .unwrap_err();
        assert!(err.to_string().contains("exists"), "{err:#}");
        assert_eq!(std::fs::read(&out).unwrap(), b"existing");
    }

    #[test]
    fn scrub_honors_configured_input_limit() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("input.sldprt");
        let output = dir.path().join("out.sldprt");
        let report = dir.path().join("report.json");
        std::fs::write(&input, b"not-a-compound-file").unwrap();

        let err = run(&ScrubArgs {
            file: input,
            output: output.clone(),
            report: report.clone(),
            limits: crate::LimitArgs {
                profile: crate::LimitProfile::Service,
                max_input_bytes: Some(4),
            },
        })
        .unwrap_err();
        let limit = err
            .downcast_ref::<cadmpeg_core::CodecError>()
            .expect("typed CodecError");
        assert!(
            matches!(
                limit,
                cadmpeg_core::CodecError::ResourceLimit(info)
                    if info.dimension == cadmpeg_core::decode::ResourceDimension::InputBytes
                        && info.limit == 4
            ),
            "{err:#}"
        );
        assert!(!output.exists());
        assert!(!report.exists());
    }

    #[test]
    fn scrub_failed_report_write_removes_output_file() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("input.sldprt");
        let output = dir.path().join("out.sldprt");
        let report = dir.path().join("missing").join("report.json");
        std::fs::write(&input, b"source").unwrap();
        let args = ScrubArgs {
            file: input,
            output: output.clone(),
            report: report.clone(),
            limits: default_limits(),
        };
        let err =
            finish_scrub(&args, b"scrubbed", &cadmpeg_core::json!({}), true, true).unwrap_err();
        assert!(format!("{err:#}").contains("cannot be opened"), "{err:#}");
        assert!(!output.exists());
        assert!(!report.exists());
    }

    #[test]
    fn scrub_failed_round_trip_writes_neither_file() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("input.sldprt");
        let output = dir.path().join("out.sldprt");
        let report = dir.path().join("report.json");
        std::fs::write(&input, b"source").unwrap();
        let args = ScrubArgs {
            file: input,
            output: output.clone(),
            report: report.clone(),
            limits: default_limits(),
        };
        let err =
            finish_scrub(&args, b"scrubbed", &cadmpeg_core::json!({}), false, true).unwrap_err();
        assert!(err.to_string().contains("copy refused"), "{err:#}");
        assert!(!output.exists());
        assert!(!report.exists());
    }
}
