#!/bin/bash
# Runs the backend inside WSL. Smart App Control blocks unsigned programs built on Windows,
# but does not apply to Linux programs running in WSL.
#
# The build output and the database live in the Linux home folder: much faster than /mnt/c,
# and SQLite's WAL mode does not work reliably on Windows-mounted drives.
. "$HOME/.cargo/env"
export CARGO_TARGET_DIR="$HOME/3bplaner-target"
export DATABASE_PATH="${DATABASE_PATH:-$HOME/3bplaner-data/3bplaner.db}"
cd "$(dirname "$0")"
exec cargo run
