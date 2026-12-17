import CFolioTrail
import Foundation

/// Main-actor safe Swift wrapper around the Rust `FtEngine` C-ABI handle.
@MainActor
final class EngineBridge {
    private var handle: OpaquePointer?
    private let decoder = JSONDecoder()
    private var darkTokensCache: ThemeTokensDTO?
    private var lightTokensCache: ThemeTokensDTO?

    var onUpdate: ((ViewModelDTO, ThemeTokensDTO) -> Void)?

    init(leftPath: String? = nil, rightPath: String? = nil) {
        let context = Unmanaged.passUnretained(self).toOpaque()
        let callback: FtInvalidateCallback = { rawCtx in
            guard let rawCtx else { return }
            let bridge = Unmanaged<EngineBridge>.fromOpaque(rawCtx).takeUnretainedValue()
            DispatchQueue.main.async {
                bridge.refreshSnapshot()
            }
        }

        self.handle = leftPath.withOptionalCString { leftPtr in
            rightPath.withOptionalCString { rightPtr in
                ft_engine_new(leftPtr, rightPtr, callback, context)
            }
        }
        self.darkTokensCache = Self.loadTokens(dark: true, decoder: decoder)
        self.lightTokensCache = Self.loadTokens(dark: false, decoder: decoder)
    }

    deinit {
        if let h = handle {
            ft_engine_free(h)
        }
    }

    func dispatch(_ payload: [String: Any]) {
        guard let handle else { return }
        guard let data = try? JSONSerialization.data(withJSONObject: payload),
              let json = String(data: data, encoding: .utf8)
        else {
            return
        }
        json.withCString { ptr in
            _ = ft_engine_dispatch_json(handle, ptr)
        }
        refreshSnapshot()
    }

    func refreshSnapshot() {
        guard let handle else { return }
        guard let cStr = ft_engine_view_model_json(handle) else { return }
        defer { ft_string_free(cStr) }
        let jsonString = String(cString: cStr)
        guard let data = jsonString.data(using: .utf8),
              let vm = try? decoder.decode(ViewModelDTO.self, from: data)
        else {
            return
        }
        let tokens = themeTokens(dark: vm.dark_mode)
        onUpdate?(vm, tokens)
    }

    func themeTokens(dark: Bool) -> ThemeTokensDTO {
        if dark, let cached = darkTokensCache { return cached }
        if !dark, let cached = lightTokensCache { return cached }
        if let loaded = Self.loadTokens(dark: dark, decoder: decoder) {
            if dark { darkTokensCache = loaded } else { lightTokensCache = loaded }
            return loaded
        }
        fatalError("Rust ui-tokens FFI failed to serialize ThemeTokens")
    }

    private static func loadTokens(dark: Bool, decoder: JSONDecoder) -> ThemeTokensDTO? {
        guard let cStr = ft_engine_theme_tokens_json(dark) else { return nil }
        defer { ft_string_free(cStr) }
        let jsonString = String(cString: cStr)
        guard let data = jsonString.data(using: .utf8) else { return nil }
        return try? decoder.decode(ThemeTokensDTO.self, from: data)
    }
}

private extension Optional where Wrapped == String {
    func withOptionalCString<R>(_ body: (UnsafePointer<CChar>?) -> R) -> R {
        switch self {
        case .some(let value):
            return value.withCString { body($0) }
        case .none:
            return body(nil)
        }
    }
}
