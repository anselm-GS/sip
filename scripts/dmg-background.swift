// [INPUT]: 输出 @1x/@2x PNG 路径（argv[1], argv[2]）。
// [OUTPUT]: 渲染 Sip macOS DMG 拖拽安装背景图（660×420 pt，温暖纸白 + 品牌橙 #E8772E）。
// [POS]: 由 scripts/release-macos.sh 调用，经 tiffutil -cathidpicheck 合成 HiDPI TIFF 供 dmgbuild 使用。
// [PROTOCOL]: Update this header on change, then check AGENTS.md
import AppKit

guard CommandLine.arguments.count >= 3 else {
    fputs("usage: swift scripts/dmg-background.swift <out-1x.png> <out-2x.png>\n", stderr)
    exit(1)
}

func resolveFont(_ names: [String], size: CGFloat, fallbackWeight: NSFont.Weight) -> NSFont {
    for name in names {
        if let f = NSFont(name: name, size: size) {
            return f
        }
    }
    return .systemFont(ofSize: size, weight: fallbackWeight)
}

func drawCenteredText(
    _ text: String,
    font: NSFont,
    color: NSColor,
    rect: NSRect
) {
    let para = NSMutableParagraphStyle()
    para.alignment = .center
    para.lineBreakMode = .byTruncatingTail
    let attrs: [NSAttributedString.Key: Any] = [
        .font: font,
        .foregroundColor: color,
        .paragraphStyle: para,
    ]
    NSAttributedString(string: text, attributes: attrs).draw(in: rect)
}

func render(scale: CGFloat, to path: String) {
    let w: CGFloat = 660
    let h: CGFloat = 420
    let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil,
        pixelsWide: Int(w * scale),
        pixelsHigh: Int(h * scale),
        bitsPerSample: 8,
        samplesPerPixel: 4,
        hasAlpha: true,
        isPlanar: false,
        colorSpaceName: .deviceRGB,
        bytesPerRow: 0,
        bitsPerPixel: 0
    )!
    rep.size = NSSize(width: w, height: h)

    NSGraphicsContext.saveGraphicsState()
    let cg = NSGraphicsContext(bitmapImageRep: rep)!.cgContext
    // Flip so coordinates match Finder's top-left origin icon layout while keeping text upright.
    cg.translateBy(x: 0, y: h)
    cg.scaleBy(x: 1, y: -1)
    NSGraphicsContext.current = NSGraphicsContext(cgContext: cg, flipped: true)

    let rgb = CGColorSpaceCreateDeviceRGB()

    // 1. Warm paper gradient background (#FCFBF8 -> #F4F1EA).
    let bgColors = [
        NSColor(srgbRed: 0.988, green: 0.984, blue: 0.973, alpha: 1).cgColor,
        NSColor(srgbRed: 0.957, green: 0.945, blue: 0.918, alpha: 1).cgColor,
    ] as CFArray
    if let grad = CGGradient(colorsSpace: rgb, colors: bgColors, locations: [0.0, 1.0]) {
        cg.drawLinearGradient(
            grad,
            start: CGPoint(x: 0, y: 0),
            end: CGPoint(x: 0, y: h),
            options: [.drawsBeforeStartLocation, .drawsAfterEndLocation]
        )
    }

    // 2. Subtle warm dot grid texture.
    NSColor(srgbRed: 0.078, green: 0.086, blue: 0.102, alpha: 0.045).setFill()
    for x in stride(from: CGFloat(14), to: w, by: 22) {
        for y in stride(from: CGFloat(14), to: h, by: 22) {
            NSBezierPath(ovalIn: NSRect(x: x - 0.75, y: y - 0.75, width: 1.5, height: 1.5)).fill()
        }
    }

    let accent = NSColor(srgbRed: 232.0 / 255.0, green: 119.0 / 255.0, blue: 46.0 / 255.0, alpha: 1)
    let ink = NSColor(srgbRed: 20.0 / 255.0, green: 22.0 / 255.0, blue: 26.0 / 255.0, alpha: 1)
    let subInk = NSColor(srgbRed: 96.0 / 255.0, green: 94.0 / 255.0, blue: 89.0 / 255.0, alpha: 1)
    let mutedInk = NSColor(srgbRed: 132.0 / 255.0, green: 129.0 / 255.0, blue: 122.0 / 255.0, alpha: 1)

    // 3. Top title with brand dot.
    let titleFont = resolveFont(
        ["PingFangSC-Semibold", "HiraginoSans-W6"],
        size: 16,
        fallbackWeight: .semibold
    )
    let titleText = "Sip · 细品"
    let titleAttrs: [NSAttributedString.Key: Any] = [.font: titleFont, .foregroundColor: ink]
    let titleAttrStr = NSAttributedString(string: titleText, attributes: titleAttrs)
    let titleSize = titleAttrStr.size()
    let dotSize: CGFloat = 8
    let dotGap: CGFloat = 8
    let groupW = dotSize + dotGap + titleSize.width
    let groupX = (w - groupW) / 2
    let titleTop: CGFloat = 26

    accent.setFill()
    NSBezierPath(
        ovalIn: NSRect(
            x: groupX,
            y: titleTop + (titleSize.height - dotSize) / 2 + 0.5,
            width: dotSize,
            height: dotSize
        )
    ).fill()
    titleAttrStr.draw(at: NSPoint(x: groupX + dotSize + dotGap, y: titleTop))

    // Instruction lines.
    let guideFont = resolveFont(
        ["PingFangSC-Medium", "HiraginoSans-W5"],
        size: 14,
        fallbackWeight: .medium
    )
    let enFont = resolveFont(
        ["SFProText-Regular", "HelveticaNeue", "Helvetica"],
        size: 11.5,
        fallbackWeight: .regular
    )
    drawCenteredText(
        "拖到右侧「应用程序」即可完成安装",
        font: guideFont,
        color: subInk,
        rect: NSRect(x: 40, y: 58, width: w - 80, height: 24)
    )
    drawCenteredText(
        "Drag Sip into Applications to install",
        font: enFont,
        color: mutedInk,
        rect: NSRect(x: 40, y: 82, width: w - 80, height: 18)
    )

    // 4. Left & right icon drop cards (172×172 pt centered at (180, 204) and (480, 204)).
    let cardW: CGFloat = 172
    let cardH: CGFloat = 172
    let cardY: CGFloat = 118
    let cardRadius: CGFloat = 22

    // Left card: Sip.app (soft white card with subtle shadow and border).
    let leftRect = NSRect(x: 180 - cardW / 2, y: cardY, width: cardW, height: cardH)
    let leftPath = NSBezierPath(roundedRect: leftRect, xRadius: cardRadius, yRadius: cardRadius)
    cg.saveGState()
    cg.setShadow(
        offset: CGSize(width: 0, height: -4),
        blur: 14,
        color: NSColor(srgbRed: 0.08, green: 0.07, blue: 0.05, alpha: 0.065).cgColor
    )
    NSColor(srgbRed: 1, green: 1, blue: 1, alpha: 0.96).setFill()
    leftPath.fill()
    cg.restoreGState()
    leftPath.lineWidth = 1.0
    NSColor(srgbRed: 0.08, green: 0.08, blue: 0.07, alpha: 0.09).setStroke()
    leftPath.stroke()

    // Right card: Applications target zone (warm tinted drop well with dashed orange border).
    let rightRect = NSRect(x: 480 - cardW / 2, y: cardY, width: cardW, height: cardH)
    let rightPath = NSBezierPath(roundedRect: rightRect, xRadius: cardRadius, yRadius: cardRadius)
    NSColor(srgbRed: 232.0 / 255.0, green: 119.0 / 255.0, blue: 46.0 / 255.0, alpha: 0.045).setFill()
    rightPath.fill()
    rightPath.lineWidth = 1.5
    rightPath.setLineDash([6, 5], count: 2, phase: 0)
    NSColor(srgbRed: 232.0 / 255.0, green: 119.0 / 255.0, blue: 46.0 / 255.0, alpha: 0.45).setStroke()
    rightPath.stroke()

    // 5. Center drag arrow between cards (x: 280 -> 380, y: 188).
    let arrowY: CGFloat = 188
    // Leading subtle progression dots.
    accent.withAlphaComponent(0.32).setFill()
    NSBezierPath(ovalIn: NSRect(x: 282 - 2.5, y: arrowY - 2.5, width: 5, height: 5)).fill()
    accent.withAlphaComponent(0.56).setFill()
    NSBezierPath(ovalIn: NSRect(x: 294 - 3, y: arrowY - 3, width: 6, height: 6)).fill()

    // Dashed warm-orange shaft.
    let shaft = NSBezierPath()
    shaft.move(to: NSPoint(x: 306, y: arrowY))
    shaft.line(to: NSPoint(x: 369, y: arrowY))
    shaft.lineWidth = 2.6
    shaft.lineCapStyle = .round
    shaft.setLineDash([6, 5], count: 2, phase: 0)
    accent.withAlphaComponent(0.85).setStroke()
    shaft.stroke()

    // Crisp rounded arrowhead pointing right toward Applications.
    let head = NSBezierPath()
    head.move(to: NSPoint(x: 362, y: arrowY - 8.5))
    head.line(to: NSPoint(x: 376, y: arrowY))
    head.line(to: NSPoint(x: 362, y: arrowY + 8.5))
    head.lineWidth = 2.8
    head.lineCapStyle = .round
    head.lineJoinStyle = .round
    accent.setStroke()
    head.stroke()

    // 6. Calm bottom footer hint.
    let footerFont = resolveFont(
        ["PingFangSC-Regular", "HiraginoSans-W3"],
        size: 11.5,
        fallbackWeight: .regular
    )
    drawCenteredText(
        "安装后从「应用程序」打开，即可自动检查更新并推出安装磁盘",
        font: footerFont,
        color: mutedInk,
        rect: NSRect(x: 36, y: 318, width: w - 72, height: 22)
    )

    NSGraphicsContext.restoreGraphicsState()
    guard let data = rep.representation(using: .png, properties: [:]) else {
        fputs("failed to encode PNG\n", stderr)
        exit(1)
    }
    try! data.write(to: URL(fileURLWithPath: path))
}

render(scale: 1, to: CommandLine.arguments[1])
render(scale: 2, to: CommandLine.arguments[2])
