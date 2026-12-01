//! pawtrail: runs a tool's tests in a sandbox (bubblewrap) while recording every external operation (file writes,
//! connections, processes) with strace and a JS hook, and checks them against a snapshot of what the tool does
//! (pawtrail.snap: which function makes which operation on which target) and the policy in pawtrail.json. See README.md,
//! docs/design.md and docs/snapshots.md.
//!
//!   lint     list the external operation calls in the sources (no sandbox)
//!   run      lint, run the tests in the sandbox while recording, then verify
//!   verify   compare the records of an earlier run with the snapshot again
//!   review, accept, prune, snapshot import: read and change the snapshot by the numbers of the last verify

// The re! macros compile each regex once (OnceLock); clippy cannot see that
#![allow(clippy::regex_creation_in_loops)]

pub mod ast;
pub mod classify;
pub mod cli;
pub mod config;
pub mod coverage;
pub mod lang;
pub mod lint;
pub mod lint_rs;
pub mod manifest;
pub mod patterns;
pub mod report;
pub mod run;
pub mod sites;
pub mod snapshot;
pub mod stack;
pub mod strace;
pub mod symbolize;
pub mod util;
pub mod verify;
