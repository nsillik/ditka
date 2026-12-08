// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Ditka contributors
import Foundation

@main
enum BridgeTests {
    static func main() throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let file = directory.appendingPathComponent("Preview.md")
        for (input, expected) in [("", "</html>"), ("\u{feff}# Héllo 👋", "<h1>Héllo 👋</h1>"), ("\0", "�")] {
            try Data(input.utf8).write(to: file)
            let output = String(decoding: try PreviewProvider.previewData(at: file), as: UTF8.self)
            precondition(output.contains(expected), "Preview did not preserve input")
        }
        for invalid in [Data([255]), Data(repeating: 120, count: Int(DITKA_QUICKLOOK_MAX_BYTES) + 1)] {
            try invalid.write(to: file)
            do {
                _ = try PreviewProvider.previewData(at: file)
                preconditionFailure("Invalid or oversized input was accepted")
            } catch {
                precondition((error as NSError).domain == "xyz.novelt.ditka.quicklook")
            }
        }
        try FileManager.default.removeItem(at: file)
        do {
            _ = try PreviewProvider.previewData(at: file)
            preconditionFailure("Missing file was accepted")
        } catch {}
        print("Quick Look Swift/Rust bridge tests passed")
    }
}
