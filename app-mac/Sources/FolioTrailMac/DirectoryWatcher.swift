import Darwin
import Foundation

/// Native macOS kernel `EVFILT_VNODE` directory watcher with 85ms coalescing debounce.
/// Zero polling, 0% idle CPU, instant automatic UI refresh when Terminal/Finder/IDEs modify files.
@MainActor
final class DirectoryWatcher {
    private var watchedPath: String?
    private var fileDescriptor: Int32 = -1
    private var source: DispatchSourceFileSystemObject?
    private var debounceWork: DispatchWorkItem?
    private let onChange: () -> Void

    init(onChange: @escaping () -> Void) {
        self.onChange = onChange
    }

    deinit {
        if let src = source {
            src.cancel()
        }
    }

    func watch(path: String?) {
        guard path != watchedPath else { return }
        stop()
        watchedPath = path

        guard let path,
              !path.isEmpty,
              !path.hasPrefix("virtual://"),
              !path.hasPrefix("archive://"),
              !path.hasPrefix("/Volumes/") // Passive refresh on removable/network volumes to never wake sleeping NAS
        else {
            return
        }

        let fd = open(path, O_EVTONLY)
        guard fd >= 0 else { return }
        self.fileDescriptor = fd

        let src = DispatchSource.makeFileSystemObjectSource(
            fileDescriptor: fd,
            eventMask: [.write, .delete, .rename, .extend, .attrib],
            queue: DispatchQueue.global(qos: .utility)
        )
        src.setEventHandler { [weak self] in
            DispatchQueue.main.async {
                self?.scheduleCoalescedRefresh()
            }
        }
        src.setCancelHandler {
            close(fd)
        }
        self.source = src
        src.resume()
    }

    func stop() {
        debounceWork?.cancel()
        debounceWork = nil
        if let src = source {
            src.cancel()
            source = nil
        }
        fileDescriptor = -1
        watchedPath = nil
    }

    private func scheduleCoalescedRefresh() {
        debounceWork?.cancel()
        let work = DispatchWorkItem { [weak self] in
            self?.onChange()
        }
        debounceWork = work
        DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(85), execute: work)
    }
}
