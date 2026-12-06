#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (c) 2026 Ditka contributors
set -eu
cd "$(dirname "$0")/.."
cargo build --release --locked
bundle="target/Ditka.app/Contents"
mkdir -p "$bundle/MacOS"
cp target/release/ditka "$bundle/MacOS/ditka"
cp assets/Info.plist "$bundle/Info.plist"
printf 'Built %s/target/Ditka.app\n' "$PWD"
