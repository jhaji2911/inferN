// aetherion-ocr: on-device text recognition for images and scanned PDFs using
// the macOS Vision framework. No network, no model download.
//   aetherion-ocr <file>      prints the recognised text to stdout
import Foundation
import Vision
import PDFKit
import AppKit

func recognise(_ image: CGImage) throws -> String {
    let request = VNRecognizeTextRequest()
    request.recognitionLevel = .accurate
    request.usesLanguageCorrection = true
    if #available(macOS 13.0, *) { request.automaticallyDetectsLanguage = true }
    try VNImageRequestHandler(cgImage: image, options: [:]).perform([request])
    let lines = (request.results ?? []).compactMap { $0.topCandidates(1).first?.string }
    return lines.joined(separator: "\n")
}

func render(_ page: PDFPage) -> CGImage? {
    let box = page.bounds(for: .mediaBox)
    // About 200 dpi: legible for OCR without exhausting memory on large pages.
    let scale = min(200.0 / 72.0, 4096.0 / max(box.width, box.height))
    let size = NSSize(width: box.width * scale, height: box.height * scale)
    let image = page.thumbnail(of: size, for: .mediaBox)
    return image.cgImage(forProposedRect: nil, context: nil, hints: nil)
}

guard CommandLine.arguments.count == 2 else {
    FileHandle.standardError.write(Data("usage: aetherion-ocr <file>\n".utf8))
    exit(2)
}
let url = URL(fileURLWithPath: CommandLine.arguments[1])
do {
    let isPDF = (try? Data(contentsOf: url, options: .mappedIfSafe).prefix(5)) == Data("%PDF-".utf8)
    if isPDF, let document = PDFDocument(url: url) {
        var pages: [String] = []
        for index in 0..<document.pageCount {
            guard let page = document.page(at: index), let image = render(page) else { continue }
            let text = try recognise(image)
            if !text.isEmpty { pages.append(text) }
        }
        print(pages.joined(separator: "\n\n"))
    } else if let source = CGImageSourceCreateWithURL(url as CFURL, nil),
              let image = CGImageSourceCreateImageAtIndex(source, 0, nil) {
        print(try recognise(image))
    } else {
        FileHandle.standardError.write(Data("unreadable image or document\n".utf8))
        exit(3)
    }
} catch {
    FileHandle.standardError.write(Data("\(error)\n".utf8))
    exit(1)
}
