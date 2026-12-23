// SPDX-License-Identifier: AGPL-3.0-or-later

//! Jobs off the interface thread (ADR 0029): the same job gives the same
//! output, also after the trip through the bytes of the browser worker.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ricuci_formats::Format;
use ricuci_formats::batch::{Options, Target};
use ricuci_jobs::{
    Cancel, Job, JobOutput, decode_job, decode_output, encode_job, encode_output, run,
};

fn convert_job() -> Job {
    Job::Convert {
        bytes: b"non e un ricamo".to_vec(),
        name: "rotto.pes".into(),
        targets: vec![Target::Format(Format::Dst)],
        options: Options::default(),
    }
}

#[test]
fn a_cancelled_job_stops() {
    let cancel = Cancel::new();
    cancel.cancel();
    assert_eq!(run(&convert_job(), &cancel), JobOutput::Cancelled);
}

#[test]
#[ignore = "P9 J"]
fn a_job_and_its_output_survive_the_bytes() {
    let job = convert_job();
    assert_eq!(decode_job(&encode_job(&job)).unwrap(), job);
    let output = run(&job, &Cancel::new());
    assert_eq!(decode_output(&encode_output(&output)).unwrap(), output);
    assert_eq!(run(&job, &Cancel::new()), output, "deterministic");
}

#[test]
#[ignore = "P9 J"]
fn malformed_bytes_are_refused_without_panic() {
    assert!(decode_job(&[]).is_err());
    assert!(decode_job(&[0xFF; 64]).is_err());
    assert!(decode_output(b"nonsense").is_err());
    let mut bytes = encode_job(&convert_job());
    bytes.truncate(bytes.len() / 2);
    assert!(decode_job(&bytes).is_err());
}
