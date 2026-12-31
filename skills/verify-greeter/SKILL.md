---
name: verify-greeter
description: Execute PickleDE login acceptance for source changes or release checks. Keep all unapproved tests on the private Wayland seat.
---
Run `scripts/verify-greeter --fixture --all` from the project root for every greeter review.
Read the generated report and link its evidence. Never infer a pass from a screenshot or a previous run.
Use `scripts/verify-greeter --native --all` only with separate physical acceptance approval.
Report missing measurements as UNKNOWN. Never promote a fixture candidate or change a display manager.

The full verifier requires nine independent 100-cycle groups.
Check the per-group JSON for 100 completed cycles and ten resource samples.
Any missing group, failed assertion or growth above the bounds blocks candidate staging.
Report observed memory trends separately from physical playback and PAM evidence.
For a rejected login with motion enabled, require visible movement and return to the starting position. Report timing without a deadline.

Require the additional keyboard-only gate on 100 fresh seats. Reject any pointer event from its driver.
Check initial focus, forward and reverse Tab order, account entry, session choice, Radio, power cancellation and login retry.

The debconf gate requires python3-pexpect, Debconf and a dialog frontend.
It drives the real terminal selector under a temporary DPKG_ROOT with a private database.
Require the default, noninteractive, opt-in, repeated selection, upgrade, removal and local edit checks.
For packaging, run `scripts/verify-greeter --fixture --all --candidate` once.
The candidate gate reruns the dialog against extracted scripts before publishing checksums.
Include debconf.log and package-debconf.log as evidence. Never install the package during verification.
