#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (c) 2026 Ditka contributors
set -eu
cd "$(dirname "$0")/.."
xcrun swiftc -parse-as-library \
    -import-objc-header macos/quicklook/Renderer.h \
    macos/quicklook/PreviewProvider.swift macos/quicklook/BridgeTests.swift \
    -L target/release -lditka_quicklook_renderer \
    -framework QuickLookUI -framework AppKit -liconv \
    -o target/quicklook-bridge-tests
target/quicklook-bridge-tests
