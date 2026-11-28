//! pawtrail: runs a tool's tests in a sandbox (bubblewrap) while recording every external operation (file writes,
//! connections, processes) with strace and a JS hook, and checks them against the pawtrail annotations in its source and
//! the policy in pawtrail.json. See README.md and docs/design.md.
//!
//!   lint    check the pawtrail annotations of the sources (no sandbox)
//!   run     lint, run the tests in the sandbox while recording, then verify
//!   verify  verify the records of an earlier run again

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
pub mod patterns;
pub mod report;
pub mod run;
pub mod stack;
pub mod strace;
pub mod symbolize;
pub mod util;
pub mod verify;
