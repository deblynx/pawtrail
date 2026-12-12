# Security policy

## Supported versions

pawtrail has no releases yet. Security fixes go to `main`.

## Reporting a vulnerability

Please do not report a vulnerability in a public issue or pull request.

Use GitHub's private vulnerability reporting: open the repository's **Security** tab and choose **Report a vulnerability** (<https://github.com/deblynx/pawtrail/security/advisories/new>). Include the version (the commit), the platform (distribution, kernel, bubblewrap and strace versions), what you did, and what happened. We will acknowledge the report, work on a fix, and credit you in the changelog and in the published advisory unless you prefer not to be named.

## What pawtrail is for, and what it is not

pawtrail finds **unintended** external operations of your own code: writes, connections and started processes that its snapshot (`pawtrail.snap`) and its policy do not allow. It runs the tests of a tool in a sandbox (bubblewrap), records them with strace and, for Node.js, a JavaScript hook, and checks the records against the snapshot.

It is **not an isolation environment for untrusted code**. Inside the sandbox:

- The tests can read the whole file system, including the home directory.
- The tests inherit the environment variables of the process that started pawtrail.
- What the sandbox stops is writing outside the allowed directories and connecting to the network outside the loopback. It does not stop the tests from putting what they read on standard output or standard error (which CI keeps in its logs), into the allowed directories, or to a server on the loopback.
- The JavaScript hook can be bypassed by the code it records. pawtrail compares its records with strace's and fails on operations that only strace saw, but the comparison is approximate (see "Limitations" in the README).

So do not run pawtrail on untrusted code on a machine or in a CI job that holds secrets (cloud credentials, SSH keys, tokens).

What counts as a vulnerability here, for example:

- An operation that the sandbox should have stopped (a write outside the writable directories, a connection outside the loopback) succeeds.
- The code under audit can change strace's record, the exit status or the location of the temporary directory, so that pawtrail reports no failure.
- An operation is reported as allowed although no entry of the snapshot and no setting allows it.
- `run` deletes something other than its own output directory and its own previous temporary directory.
- A secret that the redaction rules cover (see "Recording the arguments" in `docs/reference.md`) is left in a report.

The limitations listed in the README and in `docs/design.md` are known and not vulnerabilities.

## Ubuntu 24.04 and user namespaces

bubblewrap needs unprivileged user namespaces. Ubuntu 24.04 restricts them with AppArmor, and the README explains how to lift that restriction. Lifting it for the whole machine (`kernel.apparmor_restrict_unprivileged_userns=0`) also gives every other program on it user namespaces back, which widens what an exploit of a kernel bug can reach. Prefer an AppArmor profile that allows only `bwrap`, or do it on a disposable machine (a CI runner).
