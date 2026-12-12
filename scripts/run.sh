#!/bin/sh
# Runs the app for development, through Blaze when it is installed, otherwise plain Cargo.
if command -v blaze >/dev/null 2>&1 && [ "${RIZZY_NO_BLAZE:-}" != "1" ]; then
    exec blaze run -- "$@"
fi
exec cargo run -- "$@"
