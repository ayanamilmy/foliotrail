import AppKit
import Foundation
@preconcurrency import QuickLookThumbnailing

/// Viewport-prioritized, hardware-accelerated macOS Retina thumbnail cache (`MED-02`).
/// Uses `QLThumbnailGenerator` so images (PNG/JPG/HEIC/WebP/RAW/SVG), PDFs, videos,
/// PSD/AI, and Office/iWork documents decode off the main thread with zero UI jank.
@MainActor
final class ThumbnailCache {
    static let shared = ThumbnailCache()

    private let cache = NSCache<NSString, NSImage>()
    private var inFlight: [String: QLThumbnailGenerator.Request] = [:]
    private var waiters: [String: [() -> Void]] = [:]

    private init() {
        cache.countLimit = 400
        cache.totalCostLimit = 80 * 1024 * 1024
    }

    private func cacheKey(path: String, modifiedNs: Int64, size: Int) -> String {
        "\(path)#\(modifiedNs)#\(size)"
    }

    func cachedImage(path: String, modifiedNs: Int64, pixelSize: Int) -> NSImage? {
        let key = cacheKey(path: path, modifiedNs: modifiedNs, size: pixelSize) as NSString
        return cache.object(forKey: key)
    }

    func requestThumbnail(
        path: String,
        modifiedNs: Int64,
        pixelSize: Int,
        onReady: @escaping () -> Void
    ) {
        guard !path.hasPrefix("archive://"), !path.hasPrefix("virtual://") else { return }
        let key = cacheKey(path: path, modifiedNs: modifiedNs, size: pixelSize)
        if cache.object(forKey: key as NSString) != nil {
            return
        }
        if waiters[key] != nil {
            waiters[key]?.append(onReady)
            return
        }
        waiters[key] = [onReady]

        let url = URL(fileURLWithPath: path)
        let scale = NSScreen.main?.backingScaleFactor ?? 2.0
        let req = QLThumbnailGenerator.Request(
            fileAt: url,
            size: CGSize(width: pixelSize, height: pixelSize),
            scale: scale,
            representationTypes: .thumbnail
        )
        inFlight[key] = req

        QLThumbnailGenerator.shared.generateBestRepresentation(for: req) { [weak self] rep, _ in
            let image = rep?.nsImage
            DispatchQueue.main.async {
                guard let self else { return }
                self.inFlight.removeValue(forKey: key)
                let callbacks = self.waiters.removeValue(forKey: key) ?? []
                if let image {
                    let cost = Int(image.size.width * image.size.height * 4)
                    self.cache.setObject(image, forKey: key as NSString, cost: max(cost, 1024))
                    for cb in callbacks {
                        cb()
                    }
                }
            }
        }
    }

    func cancelAllPending() {
        for (_, req) in inFlight {
            QLThumbnailGenerator.shared.cancel(req)
        }
        inFlight.removeAll()
        waiters.removeAll()
    }
}
