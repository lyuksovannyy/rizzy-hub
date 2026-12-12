#!/bin/sh
# Prepares a checkout to run: npm packages, .env, app key, database and frontend assets.
# Every step skips itself when it's already done, so it's safe to run any time.
#   scripts/setup.sh          everything, so `cargo run` works afterwards
#   scripts/setup.sh --dev    skip the frontend build; `npm run dev` serves assets through Vite
set -eu
cd "$(dirname "$0")/.."

step() { printf '\033[1;34m==>\033[0m %s\n' "$1"; }
fail() { printf '\033[1;31mSetup stopped:\033[0m %s\n' "$1" >&2; exit 1; }

command -v cargo >/dev/null 2>&1 || fail "Rust isn't installed. Get it from https://rustup.rs (1.99 or newer)."
command -v npm >/dev/null 2>&1 || fail "Node isn't installed. Install Node 22 or newer."
rust_minor=$(rustc --version | sed -n 's/^rustc 1\.\([0-9]*\)\..*/\1/p')
[ "${rust_minor:-0}" -ge 99 ] || fail "Rust 1.99 or newer is needed, found $(rustc --version). Run \`rustup update stable\`."

if [ ! -f node_modules/.package-lock.json ] || [ package-lock.json -nt node_modules/.package-lock.json ]; then
    step "Installing npm packages"
    npm ci
fi

if [ ! -f .env ]; then
    step "Creating .env from .env.example (SQLite, no database server needed)"
    cp .env.example .env
fi

if [ -z "${APP_KEY:-}" ] && ! grep -q '^APP_KEY=..*' .env; then
    step "Generating the app key (the first build takes a few minutes)"
    sh scripts/run.sh key:generate
fi

step "Migrating the database"
if ! sh scripts/run.sh migrate --force; then
    fail "the database migration failed. If .env points at MariaDB and it isn't running, either start it or switch .env to SQLite:
    DB_CONNECTION=sqlite
    DATABASE_URL=sqlite://storage/app/database.sqlite?mode=rwc&journal_mode=wal"
fi

if [ "${1:-}" != "--dev" ] && [ ! -f public/build/.vite/manifest.json ] && [ ! -f public/build/manifest.json ]; then
    step "Building the frontend"
    npm run build
fi

step "Ready."
