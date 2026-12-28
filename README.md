# Packages (`aelum-package-installer`)

A package manager for the Aelum desktop: GTK4/libadwaita, one Rust crate.
Binary `aelum-package-installer`, app ID `aelum.packageinstaller.Packages`.
Seven pages over one in-memory model of pacman's on-disk state:

- **Installed** — the packages the user chose (`%REASON%`, the `-Qe` view),
  each removable with its orphaned dependencies; the confirmation shows what
  would break and what would be freed. A package with a newer version in its
  repo shows the new version and an Update button.
- **Browse** — every package in the configured sync repositories (including
  `[aelum]`, tagged), searched instantly, installed with one click.
- **Aelum** — the `[aelum]` repository's apps this system does not have yet.
- **AUR** — the Arch User Repository, searched when you type. A row says what
  that name is on this system (not installed / installed / older than the
  AUR's version); installing one brings its repository dependencies through
  the same polkit action, builds the PKGBUILD here with `makepkg`, and
  installs the result with `pacman -U` — one log dialog for the whole
  request. Nothing is fetched from the AUR unasked, so the tab has no badge.
- **Updates** — every package with a newer version in its repo, per-package
  Update and Update All. The databases are checked at start only when they are
  more than ten minutes old — the window opens straight onto what it has, and
  the header says how old those rows are — while a check that does run is quiet
  on success, a log dialog on failure, with the Refresh button spinning while it
  runs. Pressing Refresh always checks. The tab carries a badge when updates are
  waiting.
- **Settings** — the background update checker's schedule (automatic checks,
  interval in hours, local 24-hour check time), a manual **Check for updates
  now** button, **Update mirrors**, and the signing-key repair, which rebuilds
  the keyring and updates `archlinux-keyring` from the mirrors so a system
  that has gone months without updates can verify new packages. The schedule
  is stored by the `aelum-packages` service in `~/.config/aelum/packages.json`
  and takes effect immediately.

Opening a `.pkg.tar.zst` shows what it is and offers Install or Extract through
the same flow — the Extract lands the contents in a folder named after the
package, beside the file. Launching with `--open updates` (or `--updates`)
opens the manager on the Updates page; the package service's tray icon uses
that when clicked, and the tray menu's Settings item opens `--open settings`.
This crate is the GTK frontend only: the package
state comes from the `aelum-packages` session service (`dev.aelum.Packages`
over D-Bus), and every privileged operation — install, remove, refresh,
upgrade, local files, mirror rewrite, firmware write, keyring repair — runs
inside that service's own `--privileged` mode under its
`dev.aelum.packages.manage` polkit action. Its output is streamed back and
always shown: a failed operation never goes silent. An AUR build is the one
part that runs as you, in `~/.cache/aelum/package-installer/aur`, because
`makepkg` refuses to run as root.

The AUR is read over its RPC with `curl`, and `%PROVIDES%` is matched in the
service's snapshot so a dependency answered under another name is not asked
for again. Version comparison is a tested rpmvercmp in `src/vercmp.rs`.

## Distribution

Shipped through the **online `[aelum]` repository** — that is its purpose:
proving new apps can reach installed users through the repo.

```bash
sudo pacman -S aelum-package-installer   # on any Aelum install (repo is pre-trusted)
```

It is also listed in the live ISO's package list: the ISO build resolves
`[aelum]`, bakes the result into the offline mirror, and fresh installs ship it
preinstalled. Updates still come from the repo.

## Commands

```bash
cargo test                                # db parsing, vercmp, model, txn argv, AUR
cargo test -- --ignored                   # real host + real AUR: pacman -Qqe/-Qu, the
                                          # base-devel metapackage, the live RPC format
cargo clippy --all-targets                # must stay at 0 warnings
cargo run                                 # GUI (talks to dev.aelum.Packages)
./scripts/install-aelum-package-installer.sh [--debug] [--no-build]
                                          # install the binary into /usr/bin
                                          # (AELUM_BIN_DIR overrides the directory)
./scripts/build-pkg.sh [--no-sign]        # Arch package + sha256 + GPG .asc → dist/
./scripts/publish-repo.sh dist/<pkg>      # publish to [aelum]
./scripts/test-publish-repo.sh            # offline repo-publisher fixture
./scripts/bump-version.sh X.Y.Z [--changes "..."]   # release: bump, sign, publish, prune
```

The real-install checks belong to the QEMU guest (`make -C aelum-docker test-boot`,
install the package from disk) — see `AGENTS.md`.

## Release

Everything for a signed release lives in this repo — there is no sibling
repository to clone; the only local file is the gitignored `release.env`. See
[`docs/release.md`](docs/release.md) for the full runbook.

```bash
cp release.env.example release.env   # signing key + R2 credentials, see file
./scripts/bump-version.sh 0.9.0 --changes "What changed" [--changes "…"]
```

One command cuts a full GPG-signed release: bumps `Cargo.toml`, `Cargo.lock`,
`packaging/PKGBUILD` and the AppStream metainfo release list; gates on
`cargo test` and zero-warning `cargo clippy`; makes a GPG-signed release commit
and signed annotated tag `v<ver>`; pushes both; builds and GPG-signs the Arch
package and its checksum; publishes to the `[aelum]` repository with the
built-in `publish-repo.sh`; attaches the signed artifacts to the GitHub
release; and deletes the superseded package from R2 only after the new
repository database verifies.

Publishing needs a filled `release.env` (release signing key + R2 credentials),
an authenticated `gh` CLI, and `rclone`; `--no-push` and `--no-publish` are
rehearsal stops, and `--keep-old` leaves the previous package on R2.

## License

GPL-3.0-only (`LICENSE`).
