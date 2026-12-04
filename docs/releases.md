# Releases

Each Ferropress release is a prebuilt archive on the repository's
[GitHub releases](https://github.com/joeleaver/ferropress/releases) page, so an
install downloads it rather than compiling the server, `wasm-bindgen` and three
wasm bundles itself (about ten minutes of build).

GitHub Actions builds every release from its tagged commit (`.github/workflows/release.yml`).
No release is built on a workstation.

## Assets

Each release has three assets:

| Asset                                        | What it is                                          |
| -------------------------------------------- | --------------------------------------------------- |
| `ferropress-<version>-x86_64-linux.tar.gz`   | the archive                                         |
| `ferropress-<version>-x86_64-linux.tar.gz.sha256` | its SHA-256, in `sha256sum` format             |
| `SHA256SUMS`                                 | the SHA-256 of every asset, in `sha256sum` format  |

The archive also has a signed
[build-provenance attestation](https://docs.github.com/en/actions/security-for-github-actions/using-artifact-attestations),
which records the workflow run and commit that built it.

## Archive layout

The archive unpacks to one directory:

```text
ferropress-<version>-x86_64-linux/
├── ferropress-server        the server binary
├── islands/                 public-site islands bundle, served at /_fp/islands
│   ├── ferropress_islands.js
│   └── ferropress_islands_bg.wasm
├── admin/                   admin SPA bundle, served at /_fp/admin
│   ├── ferropress_admin.js
│   └── ferropress_admin_bg.wasm
├── plugins/                 the reference plugins, one dir each
│   └── <name>/              plugin.toml + its wasm (e.g. wiki/ferropress_plugin_wiki.wasm)
├── LICENSE-MIT
├── LICENSE-APACHE
└── README.md
```

`xtask/src/release.rs` builds this layout, and `.github/scripts/verify-release-archive.sh` checks it.

## Reproducible builds

The archive for one commit is byte-identical wherever it is built, on the same
toolchain and wasm-bindgen CLI: in another checkout path, with another
`CARGO_HOME` path, and with other cargo target and build dirs. That holds for
everything in it: the server binary, both wasm bundles and the plugins. Its file
times come from the commit (or `SOURCE_DATE_EPOCH`), and its file modes and
ordering are fixed.

How the build keeps the machine out of its output:

- **Machine paths.** rustc writes source paths into its output (every panic
  location), absolute ones for registry and git dependencies. Every build `dist`
  runs therefore remaps `CARGO_HOME`, the checkout, and the cargo target and build
  dirs to fixed placeholders (`/cargo-home`, `/checkout`, and `/cargo-target` for
  both dirs) with `--remap-path-prefix`. The standard library's paths are already
  `/rustc/<commit hash>/...`. The flags are passed as `CARGO_ENCODED_RUSTFLAGS`,
  after any rustflags set in `RUSTFLAGS` or `CARGO_ENCODED_RUSTFLAGS`; rustflags
  from a cargo config file do not apply to these builds. C code that build scripts
  compile (aws-lc) gets the same maps as `-ffile-prefix-map` in `CFLAGS` and
  `CXXFLAGS`. `xtask/src/path_remap.rs` has the details.
- **Paths a dependency bakes in itself.** A path from `env!("CARGO_MANIFEST_DIR")`
  is not one rustc remaps. One dependency of the plugin host, `witx` (through
  extism and wiggle), has one, in a function the server never calls. Without LTO
  the linker drops that function but keeps its exception-handling table (rustc
  does not tie the table's section to the function's), and the table's offsets
  depend on the length of the path, so the server binary depended on where
  `CARGO_HOME` was. The release profile therefore builds with cross-crate thin
  LTO (root `Cargo.toml`, `[profile.release]`), which removes dead functions
  before any code is generated for them. Measured on one cold release build of
  the server (on a busy 24-core machine, so the times are rough): without LTO
  161 s and 55,355,880 bytes; thin LTO 141 s and 55,744,104 bytes; fat LTO 344 s
  and 42,907,192 bytes. Both kinds of LTO remove the bytes; thin costs no build
  time, which matters as CI builds the archive twice.
- **C compiler caches.** A compiler cache installed as shims on `PATH` (kache,
  ccache, ...) rewrites source paths for the C compiler again: with kache's, aws-lc's
  `__FILE__` becomes `/kache/cc-root/...`. Every build `dist` runs takes such shim
  directories off `PATH` and compiles C with the compiler left there, as the release
  container does (`xtask/src/compiler_cache.rs`). A `CC` or `CXX` you set is used
  as it is. A rustc wrapper (`RUSTC_WRAPPER`) is kept: it does not change rustc's
  output, which the check below proves by building its second copy without one.
- **The checkout's location.** The admin SPA is built in its own workspace,
  `crates/Cargo.toml`, rooted at `crates/` so that every local crate it compiles
  is inside that workspace (the comment there says why that matters).

CI checks the whole archive on every pull request into `main`:
`cargo run --manifest-path xtask/Cargo.toml -- dist-repro-check` runs `dist` in
the checkout and again in a copy at another path, with another `CARGO_HOME` path,
its own target dir and no rustc wrapper, and fails unless the two archives are
byte-identical. If they differ, it names each file in them that does.

### Two lockfiles

The host workspace (`Cargo.lock`) and the admin workspace (`crates/Cargo.lock`)
are resolved separately, and both compile `ferropress-core` and
`ferropress-render-form`. So a crate the two share (serde, serde_json, ...) can be
locked at one version for the server and another for the admin bundle. Each
build is still reproducible, as each uses its own lockfile with `--locked`. What
it means:

- The server and the admin only exchange JSON over HTTP, so no type or layout
  crosses between the two builds, and a version difference cannot break linking.
- It can change behavior: the same `ferropress-core` code running in the admin
  runs against the admin's versions, which the host workspace's tests do not
  cover. A fix in a shared dependency reaches only the side whose lockfile has it.
- So when you update a shared dependency, update it in both lockfiles
  (`cargo update -p <crate>` and
  `cargo update --manifest-path crates/Cargo.toml -p <crate>`). Only
  `wasm-bindgen` is checked to match (`xtask wasm-bindgen-version-lint`).

## Runtime requirements

The binary is built in a `rust:1-bookworm` container (glibc 2.36), but the newest
glibc symbol version it uses is `GLIBC_2.34`, so it needs **glibc 2.34 or newer**.
The release workflow's `build` job fails if a build ever needs a newer one, so this
stays true. With the OpenSSL 3 it also needs, that means Debian 12 (bookworm),
Ubuntu 22.04, RHEL 9 (and Rocky or Alma 9), or anything newer. It also needs:

- **OpenSSL 3** (`libssl3`). One of the server's dependencies links it (rhypedb's
  embedding stack uses `native-tls`). The default embedded store never uses it, but
  the binary will not start without it.
- **The system CA certificates** (`ca-certificates`), for outbound TLS (ACME, a
  remote store over HTTPS).

On Debian bookworm, install them with
`apt-get install --no-install-recommends libssl3 ca-certificates`.
`debian:bookworm-slim` does not include `libssl3`.

The binary is not static musl, because a static musl binary can't link the
system OpenSSL.

## Pointing the server at the archive's directories

The defaults for these settings are paths inside a source checkout
(`./crates/ferropress-islands/dist` and so on), so set them when you run from the archive:

| Directory   | Flag                | Environment variable      |
| ----------- | ------------------- | ------------------------- |
| `islands/`  | `--islands-dir`     | `FERROPRESS_ISLANDS_DIR`  |
| `admin/`    | `--admin-dir`       | `FERROPRESS_ADMIN_DIR`    |
| `plugins/`  | `--plugins-dir`     | `FERROPRESS_PLUGINS_DIR`  |

Your site's own data lives outside the archive. Keep it on a volume:

| Data                      | Flag           | Environment variable    | Default          |
| ------------------------- | -------------- | ----------------------- | ---------------- |
| the embedded database     | `--data-dir`   | `FERROPRESS_DATA_DIR`   | `./data/db`      |
| media + prerendered HTML  | `--blob-dir`   | `FERROPRESS_BLOB_DIR`   | `./data/blobs`   |
| installed themes          | `--themes-dir` | `FERROPRESS_THEMES_DIR` | `./themes`       |
| ACME certificate cache    | `--acme-cache` | `FERROPRESS_ACME_CACHE` | `./data/acme`    |

`ferropress-server serve --help` lists every setting, and the secrets
(`FERROPRESS_ADMIN_SECRET`, `FERROPRESS_BOOTSTRAP_ADMIN_USER` /
`FERROPRESS_BOOTSTRAP_ADMIN_PASSWORD`) that are read only from the environment.
`ferropress-server --version` prints the version.

## Verifying a download

Download the archive and its checksum into one directory, then:

```sh
sha256sum -c ferropress-0.1.0-x86_64-linux.tar.gz.sha256
```

The output should be `ferropress-0.1.0-x86_64-linux.tar.gz: OK`. If you have
downloaded several assets, `sha256sum -c --ignore-missing SHA256SUMS` checks them
all at once.

A checksum fetched from the same place as the archive only detects a corrupted
download. To protect against a tampered release, pin the checksum in your own
config, as the Dockerfile below does. You can also check the provenance
attestation with the GitHub CLI:

```sh
gh attestation verify ferropress-0.1.0-x86_64-linux.tar.gz --repo joeleaver/ferropress
```

## Dockerfile

This Dockerfile installs a pinned release. Copy the `FERROPRESS_SHA256` value from
that release's `SHA256SUMS` once, and commit it with the version:

```dockerfile
FROM debian:bookworm-slim

ARG FERROPRESS_VERSION=0.1.0
# From SHA256SUMS of that release; the build fails if the download differs.
ARG FERROPRESS_SHA256=<sha256 of ferropress-0.1.0-x86_64-linux.tar.gz>

RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl libssl3 \
 && rm -rf /var/lib/apt/lists/*

RUN set -eux; \
    name="ferropress-${FERROPRESS_VERSION}-x86_64-linux"; \
    curl -fsSL -o /tmp/ferropress.tar.gz \
      "https://github.com/joeleaver/ferropress/releases/download/v${FERROPRESS_VERSION}/${name}.tar.gz"; \
    echo "${FERROPRESS_SHA256}  /tmp/ferropress.tar.gz" | sha256sum -c -; \
    tar -xzf /tmp/ferropress.tar.gz -C /opt; \
    mv "/opt/${name}" /opt/ferropress; \
    rm /tmp/ferropress.tar.gz; \
    useradd --system --home-dir /var/lib/ferropress --create-home ferropress

ENV FERROPRESS_ISLANDS_DIR=/opt/ferropress/islands \
    FERROPRESS_ADMIN_DIR=/opt/ferropress/admin \
    FERROPRESS_PLUGINS_DIR=/opt/ferropress/plugins \
    FERROPRESS_DATA_DIR=/var/lib/ferropress/db \
    FERROPRESS_BLOB_DIR=/var/lib/ferropress/blobs \
    FERROPRESS_THEMES_DIR=/var/lib/ferropress/themes \
    FERROPRESS_ACME_CACHE=/var/lib/ferropress/acme \
    FERROPRESS_BIND=0.0.0.0:8080

USER ferropress
WORKDIR /var/lib/ferropress
VOLUME /var/lib/ferropress
EXPOSE 8080
ENTRYPOINT ["/opt/ferropress/ferropress-server"]
CMD ["serve"]
```

Pass the secrets (`FERROPRESS_ADMIN_SECRET` and so on) at run time, not as build arguments.

## Cutting a release (maintainers)

1. **Set the version.** The release version is the workspace version in the root
   `Cargo.toml` (`[workspace.package] version`), which `ferropress-server`
   inherits. If it is not already the version you are releasing, bump it in a
   PR and land it on `main` the usual way (refresh `Cargo.lock` with
   `cargo check --workspace`).
2. **Optionally, do a dry run.** Run the `release` workflow by hand on `main`
   (Actions → release → Run workflow, or `gh workflow run release.yml --ref main`).
   It runs the full CI, builds and verifies the archive, and attaches it to the
   run as an artifact. It never publishes.
3. **Tag the commit on `main` and push the tag:**

   ```sh
   git fetch origin
   git tag -a v0.1.0 -m "Ferropress 0.1.0" origin/main
   git push origin v0.1.0
   ```

4. **The workflow does the rest.** A release is published only if every guard passes:
   - **`guards`:** the tag is `v<semver>` and equals the `ferropress-server`
     version (`cargo run --manifest-path xtask/Cargo.toml -- release-version-check <tag>`),
     and the tagged commit is reachable from `main`.
   - **`ci`:** the whole CI workflow (`ci.yml`, called with `workflow_call`)
     passes on the tagged commit: lints, clippy, the test suite, the remote
     conformance suite and the wasm crates.
   - **`build`:** `cargo run --manifest-path xtask/Cargo.toml -- dist` builds the
     archive and its checksums in a `rust:1-bookworm` container, and checks the
     binary needs no glibc newer than the 2.34 documented above.
   - **`verify`:** the archive passes its checksums, layout check,
     `--version` and a `serve` smoke test (bundles served byte for byte, every
     plugin loaded) on a stock `debian:bookworm-slim`.
   - **`publish`:** attests the archive's provenance, then runs `gh release create`
     with the three assets. Only this job gets a write token. A SemVer
     pre-release tag (`v0.2.0-rc.1`) is published as a GitHub pre-release. The
     tag must still name the commit the guards checked and `build` built: if it
     was moved meanwhile, the job fails and takes down the release it made (the
     release is created as a draft and made public only once that holds).

   If a guard fails, nothing is published. Fix the problem on `main`, delete the
   tag (`git push origin :v0.1.0` and `git tag -d v0.1.0`), and tag again.

### Building an archive locally

`cargo run --manifest-path xtask/Cargo.toml -- dist` builds the same archive into
`target/dist/`. You need the `wasm32-unknown-unknown` target, the `wasm-bindgen`
CLI at the repository's pinned version, GNU tar, gzip and `sha256sum`. The
binary links against the glibc of the machine that builds it, so to get a
bookworm-compatible binary, build in a `rust:1-bookworm` container as the
workflow does. To check the result the way `verify` does:

```sh
docker run --rm -v "$PWD/target/dist:/assets:ro" -v "$PWD/.github/scripts:/scripts:ro" \
  debian:bookworm-slim bash /scripts/verify-release-archive.sh /assets 0.1.0
```
