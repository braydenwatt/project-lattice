#!/usr/bin/env bash
set -euo pipefail

experiment=$(cd "$(dirname "$0")" && pwd -P)
project=$(cd "$experiment/../.." && pwd -P)
if [[ -x "$project/.toolchain/cargo/bin/cargo" ]]; then
  export RUSTUP_HOME="$project/.toolchain/rustup"
  export CARGO_HOME="$project/.toolchain/cargo"
  export PATH="$CARGO_HOME/bin:$PATH"
fi

cargo run --locked --release --manifest-path "$experiment/Cargo.toml" -- \
  --assets "$project/public/world/forever" "$@"
