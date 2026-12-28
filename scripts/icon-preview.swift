// Saves the icon of an app as this Mac shows it, and fails if it is not ours:
//
//   swift scripts/icon-preview.swift path/to/Glimt.app preview.png
import AppKit

let icon = NSWorkspace.shared.icon(forFile: CommandLine.arguments[1])
let sheet = NSBitmapImageRep(
    bitmapDataPlanes: nil, pixelsWide: 1084, pixelsHigh: 512, bitsPerSample: 8,
    samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
    colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: sheet)
var x = 0
for side in [512, 256, 128, 64, 32, 16] {
    icon.draw(in: NSRect(x: x, y: 0, width: side, height: side))
    x += side + 12
}
NSGraphicsContext.current!.flushGraphics()
try sheet.representation(using: .png, properties: [:])!
    .write(to: URL(fileURLWithPath: CommandLine.arguments[2]))

// The sheet is blue in the middle, in light and dark. The icon of an app
// without one is white and grey there.
let middle = sheet.colorAt(x: 256, y: 256)!
print("middle of the icon: \(middle)")
if middle.alphaComponent < 0.9 || middle.blueComponent < middle.redComponent + 0.2 {
    print("this is not Glimt's icon")
    exit(1)
}
