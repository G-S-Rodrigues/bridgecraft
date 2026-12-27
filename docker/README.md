# Building BridgeCraft in a container

For this fork only: `docker/` is not meant to be offered to upstream. Nothing needs Rust on
Windows or WSL, only Docker.

Run from WSL, in the main checkout or in a worktree:

| Command | Does |
|---|---|
| `docker/run.sh image` | builds the image if it is missing |
| `docker/run.sh gate` | Clippy, tests and `cargo deny check` on the whole workspace |
| `docker/run.sh cargo <args>` | any cargo command, such as `cargo test --locked -p bridgecraft` |
| `docker/run.sh windows` | a release and a debug `.exe` and the release test programs, in `target/windows/` |

The Windows programs are built with MinGW. They have no icon or version text.

- `CARGO_BUILD_JOBS` is 8, or 4 when less than 6 GB of memory is available. Set it to choose.
- The image runs as the calling user, who has to be user 1000 to write to the volumes.
- Downloads and build output are kept in two volumes. To remove them:
  `docker volume rm bridgecraft-registry bridgecraft-target`
