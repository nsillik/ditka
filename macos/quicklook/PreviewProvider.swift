// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Ditka contributors
import Foundation
import QuickLookUI
import UniformTypeIdentifiers

final class PreviewProvider: QLPreviewProvider, QLPreviewingController {
    func providePreview(for request: QLFilePreviewRequest,
                        completionHandler handler: @escaping (QLPreviewReply?, Error?) -> Void) {
        let url = request.fileURL
        // Quick Look runs the data-creation block off the request path. No app
        // process or web view is launched by the extension.
        let reply = QLPreviewReply(dataOfContentType: .html,
                                  contentSize: CGSize(width: 760, height: 800)) { reply in
            reply.stringEncoding = .utf8
            reply.title = url.lastPathComponent
            return try Self.previewData(at: url)
        }
        handler(reply, nil)
    }

    static func previewData(at url: URL) throws -> Data {
        let scoped = url.startAccessingSecurityScopedResource()
        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
        let file = try FileHandle(forReadingFrom: url)
        defer { try? file.close() }
        let limit = Int(DITKA_QUICKLOOK_MAX_BYTES)
        var data = Data()
        while let chunk = try file.read(upToCount: min(64 * 1024, limit + 1 - data.count)), !chunk.isEmpty {
            data.append(chunk)
            if data.count > limit {
                throw previewError("This document is too large to preview. Open it in Ditka.")
            }
        }
        // An empty Data buffer may have no base address; provide a valid pointer
        // for the zero-length Rust input as well.
        let length = data.count
        if data.isEmpty { data.append(0) }
        return try data.withUnsafeBytes { bytes in
            try url.lastPathComponent.withCString { title in
                guard let html = ditka_quicklook_render(bytes.bindMemory(to: UInt8.self).baseAddress!, length, title) else {
                    throw previewError("Could not preview this Markdown document. Ditka requires UTF-8 text.")
                }
                defer { ditka_quicklook_free(html) }
                return Data(String(cString: html).utf8)
            }
        }
    }

    private static func previewError(_ message: String) -> NSError {
        NSError(domain: "dev.novelt.ditka.quicklook", code: 1,
                userInfo: [NSLocalizedDescriptionKey: message])
    }
}
