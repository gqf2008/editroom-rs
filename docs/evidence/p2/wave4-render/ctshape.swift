import CoreText
import Foundation

// CoreText shaping reference: prints glyph ids, positions, advances and
// source character indices for a string shaped with the first face of a
// font file (same face index our loader uses).
let args = CommandLine.arguments
guard args.count >= 4 else { fputs("usage: ctshape <font-path> <px-size> <text>\n", stderr); exit(2) }
let fontPath = args[1]
let size = CGFloat(Double(args[2])!)
let text = args[3]
let url = URL(fileURLWithPath: fontPath) as CFURL
guard let provider = CGDataProvider(url: url), let cg = CGFont(provider) else { exit(3) }
let ctFont = CTFontCreateWithGraphicsFont(cg, size, nil, nil)
let attr = NSAttributedString(string: text, attributes: [NSAttributedString.Key(kCTFontAttributeName as String): ctFont])
let line = CTLineCreateWithAttributedString(attr)
let runs = CTLineGetGlyphRuns(line) as! [CTRun]
var out: [[String: Any]] = []
for run in runs {
    let count = CTRunGetGlyphCount(run)
    var glyphs = [CGGlyph](repeating: 0, count: count)
    var positions = [CGPoint](repeating: .zero, count: count)
    var advances = [CGSize](repeating: .zero, count: count)
    var indices = [CFIndex](repeating: 0, count: count)
    CTRunGetGlyphs(run, CFRange(location: 0, length: 0), &glyphs)
    CTRunGetPositions(run, CFRange(location: 0, length: 0), &positions)
    CTRunGetAdvances(run, CFRange(location: 0, length: 0), &advances)
    CTRunGetStringIndices(run, CFRange(location: 0, length: 0), &indices)
    let attrs = CTRunGetAttributes(run) as NSDictionary
    let runFont = attrs[kCTFontAttributeName as String] as! CTFont
    out.append([
        "font": CTFontCopyPostScriptName(runFont) as String,
        "glyphs": glyphs.map { Int($0) },
        "x": positions.map { Double($0.x) },
        "y": positions.map { Double($0.y) },
        "advance": advances.map { Double($0.width) },
        "indices": indices.map { Int($0) },
    ])
}
let width = CTLineGetTypographicBounds(line, nil, nil, nil)
let json = try JSONSerialization.data(withJSONObject: ["text": text, "width": width, "runs": out], options: [])
print(String(data: json, encoding: .utf8)!)
