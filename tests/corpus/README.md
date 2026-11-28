# The TypeScript implementation of pawtrail, frozen as test input

pawtrail was first written in TypeScript and then rewritten in Rust; for a while both ran side by side, and their outputs were compared on every change (the lint and the classification on hundreds of files, whole sandbox runs, the reports). Once they agreed everywhere, the TypeScript implementation was retired.

Its source is kept here, unchanged, as input for the Rust tests:

- `tests/golden/lint.json`: the sinks, annotations and problems the TypeScript lint found in these files (and in `tests/fixtures/`)
- `tests/golden/classify.json`: how the TypeScript classification rated code ranges of these files (every function and block of the syntax tree as code that never ran, every line and every 3-line window as an exclusion)

Both were written by `gen-golden.mts` with the TypeScript implementation, before it was retired. The Rust tests (`tests/golden.rs`) check that the Rust implementation still gives the same results. Nothing here is built or run any more.
