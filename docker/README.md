# Building BridgeCraft in a container

For this fork only: `docker/` is not meant to be offered to upstream. Nothing needs Rust on
Windows or WSL, only Docker.

Run from WSL, in the main checkout or in a worktree:

| Command | Does |
|---|---|
| `docker/run.sh image` | builds the image if it is missing |
| `docker/run.sh gate` | Clippy, Clippy for the Windows target, tests and `cargo deny check` on the whole workspace. The last line names the commit, and says if files differ from it |
| `docker/run.sh cargo <args>` | any cargo command, such as `cargo test --locked -p bridgecraft` |
| `docker/run.sh windows` | a release and a debug `.exe` and the release test programs, in `target/windows/` |
| `docker/run.sh web` | Clippy on the browser version (wasm32), as CI does it. Not part of `gate` |

The Windows programs are built with MinGW, with the icon and version text of the official ones.

- `CARGO_BUILD_JOBS` is 8, or 4 when less than 6 GB of memory is available. Set it to choose.
- The image runs as the calling user, who has to be user 1000 to write to the volumes.
- Downloads and build output are kept in two volumes. To remove them:
  `docker volume rm bridgecraft-registry bridgecraft-target`
- Each checkout has its own folder in `bridgecraft-target`, so a new worktree is built from the
  start. To remove the folders of checkouts that are gone, run this in any checkout that is left:

  ```sh
  keep=$(git worktree list --porcelain | sed -n 's/^worktree //p' |
    while read -r w; do printf %s "$w" | sha256sum | cut -c1-12; done | tr '\n' ' ')
  docker run --rm -v bridgecraft-target:/target "$(docker/run.sh image | tail -1)" sh -c '
    for d in /target/*; do
      name=${d##*/}
      case $name in *[!0-9a-f]*) continue ;; esac
      [ ${#name} = 12 ] || continue
      case " $1 " in *" $name "*) ;; *) echo "removing $d"; rm -rf "$d" ;; esac
    done' sh "$keep"
  ```
