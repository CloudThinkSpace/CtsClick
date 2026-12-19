// Render an SF Symbol to a PNG so it can become the app icon.
//
// Usage: swift scripts/render-symbol.swift <symbol-name> <out.png> <size> [color]
//
// The symbol is drawn white on a transparent background, scaled to fill
// roughly 62% of the canvas (Apple's guidance for glyphs in a rounded
// square). Colour is an r,g,b triple in 0–255.

import AppKit
import Foundation

let args = CommandLine.arguments
guard args.count >= 4 else {
    fputs("usage: render-symbol.swift <symbol> <out.png> <size> [r,g,b]\n", stderr)
    exit(2)
}
let symbolName = args[1]
let outPath = args[2]
let size = Int(args[3]) ?? 1024
var color = NSColor.white
if args.count >= 5 {
    let parts = args[4].split(separator: ",").compactMap { Double($0) }
    if parts.count == 3 {
        color = NSColor(
            calibratedRed: parts[0] / 255,
            green: parts[1] / 255,
            blue: parts[2] / 255,
            alpha: 1
        )
    }
}

guard let symbol = NSImage(
    systemSymbolName: symbolName,
    accessibilityDescription: nil
) else {
    fputs("unknown symbol: \(symbolName)\n", stderr)
    exit(1)
}

let side = CGFloat(size)
let image = NSImage(size: NSSize(width: side, height: side))
image.lockFocus()
NSColor.clear.setFill()
NSRect(x: 0, y: 0, width: side, height: side).fill()

// Scale the glyph so its height is ~62% of the canvas.
let ratio: CGFloat = 0.62
let glyphHeight = side * ratio
var target = NSRect(x: 0, y: 0, width: glyphHeight, height: glyphHeight)
let aspect = symbol.size.width / symbol.size.height
if aspect >= 1 {
    target.size.width = glyphHeight * aspect
    target.size.height = glyphHeight
} else {
    target.size.height = glyphHeight
    target.size.width = glyphHeight * aspect
}
target.origin.x = (side - target.size.width) / 2
target.origin.y = (side - target.size.height) / 2

let config = NSImage.SymbolConfiguration(pointSize: glyphHeight, weight: .regular)
let tinted = symbol.withSymbolConfiguration(config) ?? symbol

color.set()
tinted.draw(in: target, from: .zero, operation: .sourceOver, fraction: 1.0)
NSRect(x: target.origin.x, y: target.origin.y, width: target.size.width, height: target.size.height)
    .fill(using: .sourceAtop)

image.unlockFocus()

guard
    let tiff = image.tiffRepresentation,
    let rep = NSBitmapImageRep(data: tiff),
    let png = rep.representation(using: .png, properties: [:])
else {
    fputs("could not encode PNG\n", stderr)
    exit(1)
}
try png.write(to: URL(fileURLWithPath: outPath))
print("wrote \(outPath)")
