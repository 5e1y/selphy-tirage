#!/bin/bash
# Compile en debug et n'imprime que les erreurs.
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:/Library/Developer/CommandLineTools/usr/bin:$PATH" DEVELOPER_DIR=/Library/Developer/CommandLineTools SDKROOT=/Library/Developer/CommandLineTools/SDKs/MacOSX.sdk CARGO_TARGET_DIR=$PWD/target.noindex
cargo build "$@" 2>&1 | /usr/bin/grep -E -A7 '^ *error|^warning: unused' | /usr/bin/grep -v '^--' | /usr/bin/head -90
cargo build "$@" 2>&1 | /usr/bin/tail -1
