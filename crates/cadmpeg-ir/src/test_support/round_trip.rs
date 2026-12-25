// SPDX-License-Identifier: Apache-2.0
//! The strict round trip that the design and process tests share.

use std::collections::BTreeSet;
use std::fmt::Debug;

use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::CodecError;
use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::design::read;

pub(crate) fn to_value<T: Serialize>(value: &T) -> serde_json::Value {
    json::to_value(value).unwrap()
}

pub(crate) fn read_desktop<T: DeserializeOwned>(text: &str) -> Result<T, CodecError> {
    read::from_str(text, &ResourceLimits::desktop())
}

#[track_caller]
pub(crate) fn refuses<T: DeserializeOwned + Debug>(text: &str) -> String {
    match read_desktop::<T>(text) {
        Ok(value) => panic!("{text} was read as {value:?}"),
        Err(error) => error.to_string(),
    }
}

fn rewritten<T: Serialize + DeserializeOwned>(value: &T) -> Result<(String, T), String> {
    let first = json::to_string(value).map_err(|error| error.to_string())?;
    let back: T = read_desktop(&first).map_err(|error| format!("{first}: {error}"))?;
    let second = json::to_string(&back).map_err(|error| error.to_string())?;
    if first != second {
        return Err(format!("{first} wrote back as {second}"));
    }
    Ok((first, back))
}

pub(crate) fn round_trip<T: Serialize + DeserializeOwned + PartialEq + Debug>(
    value: &T,
) -> Result<(), String> {
    let (first, back) = rewritten(value)?;
    if &back != value {
        return Err(format!("{first} read back as another value"));
    }
    Ok(())
}

pub(crate) fn round_trip_bytes<T: Serialize + DeserializeOwned>(value: &T) -> Result<(), String> {
    rewritten(value).map(drop)
}

#[derive(Default)]
pub(crate) struct Report {
    pub(crate) failures: Vec<String>,
}

impl Report {
    #[track_caller]
    pub(crate) fn check<T: Serialize + DeserializeOwned + PartialEq + Debug>(
        &mut self,
        name: &str,
        samples: Vec<T>,
    ) {
        self.collect(name, samples, round_trip);
    }

    #[track_caller]
    pub(crate) fn check_bytes<T: Serialize + DeserializeOwned>(
        &mut self,
        name: &str,
        samples: Vec<T>,
    ) {
        self.collect(name, samples, round_trip_bytes);
    }

    #[track_caller]
    fn collect<T>(&mut self, name: &str, samples: Vec<T>, trip: fn(&T) -> Result<(), String>) {
        assert!(!samples.is_empty(), "{name} has no sample");
        for sample in samples {
            if let Err(error) = trip(&sample) {
                self.failures.push(format!("{name}: {error}"));
            }
        }
    }

    /// Requires one sample per variant, told apart by the wire tag.
    pub(crate) fn variants<T: Serialize>(&mut self, name: &str, samples: &[T], expected: usize) {
        let tags = samples
            .iter()
            .map(|sample| match to_value(sample) {
                serde_json::Value::Object(mut fields) => fields.remove("kind").unwrap_or_default(),
                tag => tag,
            })
            .map(|tag| tag.to_string())
            .collect::<BTreeSet<_>>();
        if tags.len() != expected {
            self.failures.push(format!(
                "{name}: {} of {expected} variants sampled",
                tags.len()
            ));
        }
    }

    #[track_caller]
    pub(crate) fn finish(self) {
        assert!(self.failures.is_empty(), "{:#?}", self.failures);
    }
}
