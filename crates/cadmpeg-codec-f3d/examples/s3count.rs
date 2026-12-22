//! Temporary: evaluations and unread-state losses of each archive.
use cadmpeg_ir::{Codec, DecodeOptions};
use std::io::Cursor;

fn main() {
    for file in std::env::args().skip(1) {
        let tag: String = file.rsplit('/').next().unwrap().chars().take(10).collect();
        let bytes = std::fs::read(&file).unwrap();
        let start = std::time::Instant::now();
        match cadmpeg_codec_f3d::F3dCodec
            .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        {
            Ok(full) => {
                let count = |code: &str| {
                    full.report()
                        .losses
                        .iter()
                        .filter(|loss| loss.code.local_code() == code)
                        .count()
                };
                let unfit = full
                    .report()
                    .losses
                    .iter()
                    .filter(|loss| loss.message.contains("does not fit the decode"))
                    .count();
                println!(
                    "{tag} evals={} features={} states_unread={} state_unread={} unfit={unfit} t={:.2}",
                    full.ir().design.evaluations.len(),
                    full.ir().design.features.len(),
                    count("history.states-unread"),
                    count("history.state-unread"),
                    start.elapsed().as_secs_f64()
                );
            }
            Err(error) => println!(
                "{tag} FAILED {}",
                format!("{error}").chars().take(200).collect::<String>()
            ),
        }
    }
}
