#!/bin/sh
# Make sure this machine can build the admin's C for wasm32, installing clang and
# llvm from the distribution's packages (apt) if it cannot.
#
# The admin's code editor brings tree-sitter grammars, which are C. The `cc` crate
# compiles them for wasm32-unknown-unknown with `clang` (the only C compiler that
# targets wasm32), and archives them with the `llvm-ar` in clang's own programs
# dir (`clang --print-search-dirs`); without it, it falls back to `ar`, whose
# GNU archives lack the symbol index wasm-ld needs. So the check is: `clang`
# compiles C for wasm32, and `llvm-ar` is in clang's programs dir.
#
# Used by ci.yml (ubuntu-latest, which usually has both) and by release.yml and
# repro.yml (the rust:1-bookworm container, which has neither).
set -eu

ok() {
    command -v clang >/dev/null 2>&1 || return 1
    obj="$(mktemp)"
    if ! printf 'int f(void) { return 1; }\n' |
        clang --target=wasm32-unknown-unknown -c -x c - -o "$obj" 2>/dev/null; then
        rm -f "$obj"
        return 1
    fi
    rm -f "$obj"
    programs="$(clang --print-search-dirs | sed -n 's/^programs: =//p')"
    old_ifs="$IFS"
    IFS=:
    for dir in $programs; do
        if [ -x "$dir/llvm-ar" ]; then
            IFS="$old_ifs"
            echo "wasm32 C: $(command -v clang) ($(clang --version | head -n 1)), $dir/llvm-ar"
            return 0
        fi
    done
    IFS="$old_ifs"
    return 1
}

if ok; then
    exit 0
fi

echo "installing clang and llvm (the admin's code editor compiles C for wasm32)"
if [ "$(id -u)" -eq 0 ]; then
    sudo=""
else
    sudo="sudo"
fi
$sudo apt-get update -q
$sudo env DEBIAN_FRONTEND=noninteractive apt-get install -y -q --no-install-recommends clang llvm

if ! ok; then
    echo "::error::clang cannot compile C for wasm32, or has no llvm-ar in its programs dir"
    exit 1
fi
