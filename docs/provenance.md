# Checking a result again

English | [日本語](ja/provenance.md)

Every `run` and `verify` writes `manifest.json` next to the reports (and the same in `report.json`). It says what the
result was made from, by SHA-256, and how far to trust the run. With it, a result is tied to a commit and a build, and it
can be checked again two ways: that a result from CI is about the code you have (without running anything), and that
running the tests again gives the same result.

## What the manifest holds

| Part | What |
|---|---|
| `pawtrail` | The pawtrail that verified: version, commit, the SHA-256 of its binary and of the recording hook it embeds |
| `run` | From `run.json`, which `run` writes with the records right after the tests: the directory the tests ran in (`root`), the output and temporary directories of the run (`out`, `tmp`: the paths its records name), the pawtrail that ran them, the machine (system, kernel, strace, bwrap, Node) and the programs the tests ran (the test command itself and every `execve` that worked, by path and SHA-256). It also keeps the hashes of the records as the run left them: a later `verify` judges records that are no longer those (a log cut short, a file lost) as broken, since what they lost would not be judged. Without a whole `run.json` (missing, cut short, or without the hashes) nothing says what the run left: the records are judged broken too |
| `inputs` | `pawtrail.json`, `pawtrail.snap`, the sources and the test code, by SHA-256, with their digest; the test command, its secrets masked as in the reports, and the SHA-256 of the command as configured (what the comparison uses) |
| `records` | `strace.log`, `exit-code`, `run.json`, the hook's records, the coverage and the self-check's records, by SHA-256, with their digest |
| `result` | Whether it passed, the failures, and a digest of what does not vary from run to run, with the lines it is made of |
| `trust` | How far to trust the run (below) |

`format` is the manifest's format (1). A manifest of another format is not compared: `--manifest` stops with an error
saying to make it again with this pawtrail.

The result's digest is made from the verdicts by function, kind, `via` and entry target (the generalized pattern, not
the targets seen), the entries used, and whether the run passed: not from the counts, the temporary names or the times. Two
runs of the same code give the same digest when they do the same.

## How far to trust the run

At the top of `report.md`, in the pull request comment and in the "Trust" tab of `report.html`:

| Item | What it tells |
|---|---|
| Recording self-check | Each step of the probe run in the same sandbox under the same strace (a write, a mode, a rename, a removal, a denied write, a connection, a datagram, a started process, Node and the hook): a step not seen means the recording cannot be trusted on this machine |
| Coverage | Lines, functions and branches, how many JavaScript and TypeScript sources were measured; Rust sources are not measured |
| Where the operations came from | How many of the tool's operations were tied to a function, and how many only to `<runtime>` or `<command>`, and the stacks strace could not follow: the snapshot says less about the ones not at a function |
| Processes | How many, and how many had the JS hook (strace alone sees the others) |
| Snapshot | The entries used, and the untested external operation calls (code that may do what the tests never did) |
| Machine, programs, digests | What ran, and the digests |

## Checking a result from CI

The CI workflow keeps `manifest.json` and the records in the `pawtrail-report` artifact, and a job of its own signs
`manifest.json` with GitHub's artifact attestations (Sigstore); the job that runs the code under audit never holds that
token. The signing job runs only in a public repository, as GitHub keeps attestations for private ones only on GitHub
Enterprise Cloud; without it, the first check below is not available. In a checkout of the commit:

```bash
gh run download <run id> --name pawtrail-report --dir pawtrail-report
```

```bash
gh attestation verify pawtrail-report/manifest.json --repo deblynx/pawtrail
```

```bash
pawtrail verify --manifest pawtrail-report/manifest.json --out pawtrail-report
```

The first check says that this workflow, in this repository, on that commit, made the manifest. The second says that the
inputs of your checkout are the ones the result was made from (file by file), and that the records in the artifact are the
manifest's. The records name the files of the CI machine, and a Rust tool's stacks need its binaries, so they are not
judged again here: the result shown is the manifest's, signed. The exit code is 0 when everything is the same, 1 when not,
whatever the result is: a result with failures that is reproduced exits with 0, so a CI step that compares also checks
the result.

What the signature does not say: that the code that ran was honest. The audit job runs the code under audit; for
pawtrail's own audit that is pawtrail itself, which a pull request can change. The signature is worth most when a pinned
pawtrail audits another tool.

## Running the tests again

```bash
pawtrail run --manifest manifest.json
```

The tests run as usual, then the result is compared with the manifest's. The inputs must be the same (else another code is
compared, and the run fails saying so); the records are new, so they are not compared; the machine, the programs and the
pawtrail are shown when they differ (another machine has another Node binary, and builds are not reproducible bit for bit).
The result is compared by its digest, and the lines that differ are listed:

```
Compared with manifest.json:
  records   (a new run: not compared)
  inputs    same      4cd8c407… (4 files)
  pawtrail  same      0.1.0 (62628ccaa259, sha256 06e80bbe…)
  machine   same
  programs  same
  result    DIFFERS
            - new src/app.mts#save fs.write {home}/x
            - passed false
            + passed true
The result is not reproduced by running the tests again.
```

## Judging the records again where they were made

On the machine of the run (the same directory, as `run.json` says), `pawtrail verify --manifest manifest.json` judges the
records again and compares the records, the inputs and the result: it tells whether the reports were made by this
pawtrail from these records. A new pawtrail that judges differently shows up there first.

The records may have moved (an artifact downloaded to another directory, without the output mark and `tmpdir`): they are
judged by the paths of the run that `run.json` keeps (its output and temporary directories), which is what they name. A
plain `pawtrail verify` of records made in another directory than the checkout (another `root` in `run.json`) stops with
exit code 2 and says so: use `verify --manifest` there, as above.

The manifest compared with is never written over, or a second comparison would compare the result with itself. `verify
--manifest` on the directory that holds it (as above, the artifact) prints the result and the comparison without writing
the reports there; `--report <dir>` writes them elsewhere. `run --manifest` with a manifest in its output directory (which it
clears, whatever `--report` says) or where it would write its own stops with exit code 2 before anything is cleared:
move the manifest out of there first.

## Limits

- Hashes tie things together; they do not say where they came from. Without the signature, records and a manifest made up
  together would agree.
- The JS hook's records and the coverage are written inside the sandbox, by processes of the code under audit: their
  hashes say they are the ones the result was made from, not that they are true. The verdicts rest on strace's record.
- A test whose behavior depends on time or on the machine gives another result when run again: the lines that differ say
  which.
