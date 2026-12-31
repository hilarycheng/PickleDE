---
name: verify-greeter
description: Execute PickleDE login acceptance for source changes or release checks. Keep all unapproved tests on the private Wayland seat.
---
Run `scripts/verify-greeter --fixture --all` from the project root for every greeter review.
Read the generated report and link its evidence. Never infer a pass from a screenshot or a previous run.
Use `scripts/verify-greeter --native --all` only with separate physical acceptance approval.
Report missing measurements as UNKNOWN. Never promote a fixture candidate or change a display manager.
