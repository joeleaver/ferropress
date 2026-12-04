# Ferropress {version} (x86_64 Linux)

A prebuilt Ferropress release: the server binary plus the browser bundles and
reference plugins it serves. Nothing here needs compiling.

## Contents

| Path                 | What it is                                   | Point the server at it with              |
| -------------------- | -------------------------------------------- | ---------------------------------------- |
| `ferropress-server`  | the server binary (glibc 2.34+, e.g. Debian 12, Ubuntu 22.04, RHEL 9) | —               |
| `islands/`           | public-site islands bundle (`/_fp/islands`)  | `--islands-dir` / `FERROPRESS_ISLANDS_DIR` |
| `admin/`             | admin SPA bundle (`/_fp/admin`)              | `--admin-dir` / `FERROPRESS_ADMIN_DIR`     |
| `plugins/<name>/`    | reference plugins (`plugin.toml` + wasm)     | `--plugins-dir` / `FERROPRESS_PLUGINS_DIR` |
| `LICENSE-MIT`, `LICENSE-APACHE` | the licenses (MIT OR Apache-2.0)  | —                                        |
| `toolchain.txt`      | the Rust, C and wasm-bindgen versions that built this archive | —           |

The defaults of those three settings are paths inside a source checkout, so set
them when running from this archive.

## Run

The binary needs glibc 2.34 or newer, OpenSSL 3 (`libssl3`) and the system CA
certificates (`ca-certificates`): Debian 12 (bookworm), Ubuntu 22.04, RHEL 9 (and
Rocky or Alma 9), or anything newer. On Debian or Ubuntu:

```sh
apt-get install -y --no-install-recommends libssl3 ca-certificates
```

Then, from the unpacked directory:

```sh
export FERROPRESS_ISLANDS_DIR="$PWD/islands"
export FERROPRESS_ADMIN_DIR="$PWD/admin"
export FERROPRESS_PLUGINS_DIR="$PWD/plugins"
export FERROPRESS_DATA_DIR=/var/lib/ferropress/db
export FERROPRESS_BLOB_DIR=/var/lib/ferropress/blobs
./ferropress-server serve --help
```

`ferropress-server serve --help` lists every setting and the secrets (such as
`FERROPRESS_ADMIN_SECRET`) it reads. The full guide, including verifying the
download and a Dockerfile, is `docs/releases.md` in the Ferropress repository:
<https://github.com/joeleaver/ferropress/blob/v{version}/docs/releases.md>
