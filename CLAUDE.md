# Instructions for Claude in this repository

## Remove the Rust build artifacts after each build

The Rust build directories `target/debug` and `target/release` grow to more than 200 GB
on this machine. Do not leave them on the disk.

This rule applies to each command that compiles Rust code: `cargo build`, `cargo test`,
`cargo clippy`, `cargo run`, `cargo bench`, and each script that starts one of them
(for example `scripts/bench.sh`, `scripts/quality.sh`, `scripts/gate.sh`,
`scripts/check_ops.sh`).

1. Do all the cargo commands that the change needs.
2. Make sure that no cargo process or rustc process is in operation: `pgrep -a "cargo|rustc"`.
3. Remove the build directories: `rm -rf target/debug target/release`.
4. Do this before you write the last reply of the task.

If a task stops before it is complete (an error, a question to the owner), remove the
build directories before you stop.

If a sub-agent or a worker compiles Rust code, put this rule in its instructions.

Do not remove the other entries in `target/` (reports, evidence files). They are small,
and scripts read them.
