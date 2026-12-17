#!/usr/bin/env swift
import AppKit
import CoreGraphics
import Foundation

guard CommandLine.arguments.count >= 2 else {
    fputs("Usage: generate-icon.swift <output-iconset-dir>\n", stderr)
    exit(1)
}

let iconsetDir = URL(fileURLWithPath: CommandLine.arguments[1])
try FileManager.default.createDirectory(at: iconsetDir, withIntermediateDirectories: true)

func renderIcon(size: Int) -> Data? {
    let s = CGFloat(size)
    guard let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil,
        pixelsWide: size,
        pixelsHigh: size,
        bitsPerSample: 8,
        samplesPerPixel: 4,
        hasAlpha: true,
        isPlanar: false,
        colorSpaceName: .deviceRGB,
        bytesPerRow: 0,
        bitsPerPixel: 0
    ) else { return nil }

    NSGraphicsContext.saveGraphicsState()
    guard let ctx = NSGraphicsContext(bitmapImageRep: rep) else { return nil }
    NSGraphicsContext.current = ctx
    let cg = ctx.cgContext

    let inset = s * 0.08
    let card = CGRect(x: inset, y: inset, width: s - inset * 2, height: s - inset * 2)
    let corner = s * 0.22
    let cardPath = CGPath(roundedRect: card, cornerWidth: corner, cornerHeight: corner, transform: nil)

    // Background gradient (midnight indigo -> sapphire)
    cg.saveGState()
    cg.addPath(cardPath)
    cg.clip()
    let colors = [
        CGColor(srgbRed: 0.08, green: 0.11, blue: 0.22, alpha: 1.0),
        CGColor(srgbRed: 0.14, green: 0.26, blue: 0.56, alpha: 1.0),
        CGColor(srgbRed: 0.22, green: 0.52, blue: 0.96, alpha: 1.0),
    ] as CFArray
    let space = CGColorSpaceCreateDeviceRGB()
    if let grad = CGGradient(colorsSpace: space, colors: colors, locations: [0.0, 0.58, 1.0]) {
        cg.drawLinearGradient(
            grad,
            start: CGPoint(x: card.minX, y: card.minY),
            end: CGPoint(x: card.maxX, y: card.maxY),
            options: []
        )
    }

    // Subtle top specular highlight
    let glow = CGColor(srgbRed: 0.72, green: 0.88, blue: 1.0, alpha: 0.20)
    cg.setFillColor(glow)
    cg.fillEllipse(in: CGRect(x: s * 0.12, y: s * 0.58, width: s * 0.76, height: s * 0.45))
    cg.restoreGState()

    // Crisp hairline border
    cg.addPath(cardPath)
    cg.setStrokeColor(CGColor(srgbRed: 1, green: 1, blue: 1, alpha: 0.22))
    cg.setLineWidth(max(1.0, s * 0.012))
    cg.strokePath()

    // Layered modern folder silhouette (back tab + front luminous sheet)
    let fx = s * 0.22
    let fy = s * 0.24
    let fw = s * 0.56
    let fh = s * 0.44

    let backPath = CGMutablePath()
    backPath.addRoundedRect(in: CGRect(x: fx, y: fy + fh * 0.22, width: fw * 0.44, height: fh * 0.92), cornerWidth: s * 0.04, cornerHeight: s * 0.04)
    backPath.addRoundedRect(in: CGRect(x: fx, y: fy + fh * 0.10, width: fw, height: fh * 0.86), cornerWidth: s * 0.05, cornerHeight: s * 0.05)
    cg.setFillColor(CGColor(srgbRed: 0.45, green: 0.72, blue: 1.0, alpha: 0.55))
    cg.addPath(backPath)
    cg.fillPath()

    let frontRect = CGRect(x: fx, y: fy, width: fw, height: fh * 0.80)
    let frontPath = CGPath(roundedRect: frontRect, cornerWidth: s * 0.055, cornerHeight: s * 0.055, transform: nil)
    cg.saveGState()
    cg.addPath(frontPath)
    cg.clip()
    let sheetColors = [
        CGColor(srgbRed: 0.94, green: 0.97, blue: 1.0, alpha: 0.98),
        CGColor(srgbRed: 0.78, green: 0.89, blue: 1.0, alpha: 0.95),
    ] as CFArray
    if let sGrad = CGGradient(colorsSpace: space, colors: sheetColors, locations: [0.0, 1.0]) {
        cg.drawLinearGradient(
            sGrad,
            start: CGPoint(x: frontRect.minX, y: frontRect.maxY),
            end: CGPoint(x: frontRect.maxX, y: frontRect.minY),
            options: []
        )
    }
    cg.restoreGState()

    // Precision trail chevron (`>>`) symbolizing speed & navigation
    cg.setStrokeColor(CGColor(srgbRed: 0.14, green: 0.36, blue: 0.86, alpha: 1.0))
    cg.setLineWidth(max(2.0, s * 0.042))
    cg.setLineCap(.round)
    cg.setLineJoin(.round)

    let cy = frontRect.midY
    for offset in [-0.075, 0.045] {
        let cx = frontRect.midX + s * offset
        let arm = s * 0.075
        cg.move(to: CGPoint(x: cx - arm * 0.5, y: cy + arm))
        cg.addLine(to: CGPoint(x: cx + arm * 0.65, y: cy))
        cg.addLine(to: CGPoint(x: cx - arm * 0.5, y: cy - arm))
        cg.strokePath()
    }

    NSGraphicsContext.restoreGraphicsState()
    return rep.representation(using: .png, properties: [:])
}

let specs: [(String, Int)] = [
    ("icon_16x16.png", 16),
    ("icon_16x16@2x.png", 32),
    ("icon_32x32.png", 32),
    ("icon_32x32@2x.png", 64),
    ("icon_128x128.png", 128),
    ("icon_128x128@2x.png", 256),
    ("icon_256x256.png", 256),
    ("icon_256x256@2x.png", 512),
    ("icon_512x512.png", 512),
    ("icon_512x512@2x.png", 1024),
]

for (filename, px) in specs {
    if let png = renderIcon(size: px) {
        try png.write(to: iconsetDir.appendingPathComponent(filename))
    }
}
