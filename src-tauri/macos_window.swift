import Cocoa
import Security
import WebKit

func clipboardImagePayload(from pasteboard: NSPasteboard) -> [String: Any] {
    let maxBytes = 5 * 1024 * 1024
    var images = [[String: String]]()
    for item in pasteboard.pasteboardItems ?? [] {
        var data: Data?
        var mime = "image/png"
        var name = "clipboard.png"
        if let urlString = item.string(forType: .fileURL),
           let url = URL(string: urlString),
           url.isFileURL {
            let ext = url.pathExtension.lowercased()
            let types = [
                "png": "image/png",
                "jpg": "image/jpeg",
                "jpeg": "image/jpeg",
                "gif": "image/gif",
                "webp": "image/webp"
            ]
            guard types[ext] != nil || ["tif", "tiff", "heic"].contains(ext) else { continue }
            let size = (try? url.resourceValues(forKeys: [.fileSizeKey]))?.fileSize ?? 0
            guard size > 0, size <= maxBytes else {
                return ["error": "画像は1枚5MB以下にしてください"]
            }
            data = try? Data(contentsOf: url)
            name = url.lastPathComponent
            if let fileMime = types[ext] {
                mime = fileMime
            } else if let raw = data, let bitmap = NSBitmapImageRep(data: raw) {
                data = bitmap.representation(using: .png, properties: [:])
                name = url.deletingPathExtension().lastPathComponent + ".png"
            } else {
                data = nil
            }
        } else if let png = item.data(forType: .png) {
            data = png
        } else if let tiff = item.data(forType: .tiff),
                  let bitmap = NSBitmapImageRep(data: tiff) {
            data = bitmap.representation(using: .png, properties: [:])
        }
        guard let imgData = data else { continue }
        guard !imgData.isEmpty, imgData.count <= maxBytes else {
            return ["error": "画像は1枚5MB以下にしてください"]
        }
        images.append(["name": name, "dataUrl": "data:\(mime);base64,\(imgData.base64EncodedString())"])
        if images.count > 5 {
            return ["error": "画像は一度に5枚まで添付できます"]
        }
    }
    return ["images": images]
}

func isDevPreviewEnvironment() -> Bool {
    return ProcessInfo.processInfo.environment["CHIASMA_DEV_PREVIEW"]?
        .trimmingCharacters(in: .whitespacesAndNewlines) == "1"
}

func devRepoRootUrl() -> URL? {
    guard let raw = ProcessInfo.processInfo.environment["CHIASMA_DEV_REPO_ROOT"]?
        .trimmingCharacters(in: .whitespacesAndNewlines),
          !raw.isEmpty else {
        return nil
    }
    let url = URL(fileURLWithPath: raw).resolvingSymlinksInPath()
    if FileManager.default.fileExists(atPath: url.appendingPathComponent("Cargo.toml").path) ||
       FileManager.default.fileExists(atPath: url.appendingPathComponent("dist/bundle.js").path) {
        return url
    }
    return nil
}

func resolveRepoRoot() -> URL {
    if let devRoot = devRepoRootUrl() {
        return devRoot
    }
    let fm = FileManager.default
    if let builtSource = Bundle.main.object(forInfoDictionaryKey: "ChiasmaSourceRoot") as? String {
        let url = URL(fileURLWithPath: builtSource).resolvingSymlinksInPath()
        if fm.fileExists(atPath: url.appendingPathComponent("src/main.tsx").path) {
            return url
        }
    }
    let execPath = Bundle.main.executablePath ?? CommandLine.arguments[0]
    let execUrl = URL(fileURLWithPath: execPath).resolvingSymlinksInPath()
    var dir = execUrl.deletingLastPathComponent()
    for _ in 0..<8 {
        if fm.fileExists(atPath: dir.appendingPathComponent("Cargo.toml").path) ||
           fm.fileExists(atPath: dir.appendingPathComponent(".git").path) {
            return dir
        }
        dir = dir.deletingLastPathComponent()
    }
    var cwdUrl = URL(fileURLWithPath: fm.currentDirectoryPath).resolvingSymlinksInPath()
    for _ in 0..<5 {
        if fm.fileExists(atPath: cwdUrl.appendingPathComponent("Cargo.toml").path) ||
           fm.fileExists(atPath: cwdUrl.appendingPathComponent(".git").path) {
            return cwdUrl
        }
        cwdUrl = cwdUrl.deletingLastPathComponent()
    }
    if let resUrl = Bundle.main.resourceURL {
        if fm.fileExists(atPath: resUrl.appendingPathComponent("dist/bundle.js").path) {
            return resUrl
        }
    }
    return URL(fileURLWithPath: fm.currentDirectoryPath)
}

func resolveDistDir(repoRoot: URL) -> URL {
    let fm = FileManager.default
    if let explicitDist = ProcessInfo.processInfo.environment["CHIASMA_DIST_DIR"]?
        .trimmingCharacters(in: .whitespacesAndNewlines), !explicitDist.isEmpty {
        return URL(fileURLWithPath: explicitDist).resolvingSymlinksInPath()
    }
    let repoDist = repoRoot.appendingPathComponent("dist")
    let hasPackagedSourceRoot = Bundle.main.object(forInfoDictionaryKey: "ChiasmaSourceRoot") != nil
    if hasPackagedSourceRoot {
        let liveDist = repoRoot.appendingPathComponent("target/chiasma-ui")
        if ["index.html", "bundle.js", "bundle.css"].allSatisfy({
            fm.fileExists(atPath: liveDist.appendingPathComponent($0).path)
        }) {
            return liveDist
        }
    }
    if !hasPackagedSourceRoot, fm.fileExists(atPath: repoRoot.appendingPathComponent("Cargo.toml").path),
       fm.fileExists(atPath: repoDist.appendingPathComponent("bundle.js").path) {
        return repoDist
    }
    if let resUrl = Bundle.main.resourceURL {
        let bundledDist = resUrl.appendingPathComponent("dist")
        if fm.fileExists(atPath: bundledDist.appendingPathComponent("bundle.js").path) {
            return bundledDist
        }
    }
    return repoDist
}

func resolveWorkspaceRoot(sourceRoot: URL) -> URL {
    let fm = FileManager.default
    if let raw = ProcessInfo.processInfo.environment["CHIASMA_WORKSPACE_ROOT"]?
        .trimmingCharacters(in: .whitespacesAndNewlines),
       !raw.isEmpty {
        let envUrl = URL(fileURLWithPath: raw).resolvingSymlinksInPath()
        var isDir: ObjCBool = false
        if fm.fileExists(atPath: envUrl.path, isDirectory: &isDir), isDir.boolValue {
            return envUrl
        }
    }
    let normalizedPath = sourceRoot.resolvingSymlinksInPath().path
    if let range = normalizedPath.range(of: "/.worktrees/") {
        let parentPath = String(normalizedPath[..<range.lowerBound])
        let parentUrl = URL(fileURLWithPath: parentPath)
        if fm.fileExists(atPath: parentUrl.appendingPathComponent(".git").path) ||
           fm.fileExists(atPath: parentUrl.appendingPathComponent("Cargo.toml").path) {
            return parentUrl
        }
    }
    return sourceRoot
}

func isPackagedApp() -> Bool {
    Bundle.main.bundleURL.pathExtension == "app"
}

func resolveBackendBinary(repoRoot: URL) -> URL? {
    let fm = FileManager.default
    let profileSubpaths = ["debug/agent-kanban-desktop", "release/agent-kanban-desktop"]
    var builtCandidates: [URL] = []
    if let rawTarget = ProcessInfo.processInfo.environment["CARGO_TARGET_DIR"]?
        .trimmingCharacters(in: .whitespacesAndNewlines),
       !rawTarget.isEmpty {
        let targetUrl = URL(fileURLWithPath: rawTarget)
        for sub in profileSubpaths {
            builtCandidates.append(targetUrl.appendingPathComponent(sub))
        }
    }
    if let devRoot = devRepoRootUrl() {
        for sub in profileSubpaths {
            builtCandidates.append(devRoot.appendingPathComponent("target/\(sub)"))
        }
    }
    for sub in profileSubpaths {
        builtCandidates.append(repoRoot.appendingPathComponent("target/\(sub)"))
    }
    let wsRoot = resolveWorkspaceRoot(sourceRoot: repoRoot)
    if wsRoot.path != repoRoot.path {
        for sub in profileSubpaths {
            builtCandidates.append(wsRoot.appendingPathComponent("target/\(sub)"))
        }
    }
    builtCandidates.append(repoRoot.appendingPathComponent("target/debug/chiasma"))

    let bundled = Bundle.main.executableURL?
        .deletingLastPathComponent()
        .appendingPathComponent("agent-kanban-desktop")
    let validBundled = bundled.flatMap { fm.isExecutableFile(atPath: $0.path) ? $0 : nil }

    if isPackagedApp() {
        let hasPackagedSourceRoot = Bundle.main.object(forInfoDictionaryKey: "ChiasmaSourceRoot") != nil
        if hasPackagedSourceRoot {
            let debugCandidates = builtCandidates.filter {
                $0.path.hasSuffix("/debug/agent-kanban-desktop") && fm.isExecutableFile(atPath: $0.path)
            }
            let modDate: (URL) -> Date = { url in
                (try? fm.attributesOfItem(atPath: url.path)[.modificationDate] as? Date) ?? .distantPast
            }
            if let newestBuilt = debugCandidates.max(by: { modDate($0) < modDate($1) }) {
                if let validBundled {
                    if modDate(newestBuilt) > modDate(validBundled) {
                        return newestBuilt
                    }
                } else {
                    return newestBuilt
                }
            }
        }
        return validBundled
    }

    return builtCandidates.first { fm.isExecutableFile(atPath: $0.path) } ?? validBundled
}

func generateHexToken(byteCount: Int = 24) -> String {
    if let envTok = ProcessInfo.processInfo.environment["CHIASMA_AUTH_TOKEN"]?.trimmingCharacters(in: .whitespacesAndNewlines),
       envTok.count >= 16 {
        return envTok
    }
    var bytes = [UInt8](repeating: 0, count: byteCount)
    let rc = SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes)
    if rc == errSecSuccess {
        return bytes.map { String(format: "%02x", $0) }.joined()
    }
    return UUID().uuidString.replacingOccurrences(of: "-", with: "").lowercased()
}

func jsonStringLiteral(_ value: Any) -> String {
    if let s = value as? String {
        if let data = try? JSONSerialization.data(withJSONObject: [s], options: []),
           let arr = String(data: data, encoding: .utf8),
           arr.count >= 2 {
            return String(arr.dropFirst().dropLast())
        }
        return "\"\""
    }
    if JSONSerialization.isValidJSONObject(value),
       let data = try? JSONSerialization.data(withJSONObject: value, options: []),
       let str = String(data: data, encoding: .utf8) {
        return str
    }
    return "null"
}

func chiasmaSupportDir() -> URL {
    URL(fileURLWithPath: NSHomeDirectory()).appendingPathComponent(".chiasma")
}

private let debugLogLock = NSLock()
private let debugLogDateFormatter = ISO8601DateFormatter()

func appendDebugLog(_ msg: String) {
    debugLogLock.lock()
    defer { debugLogLock.unlock() }
    let logsDir = chiasmaSupportDir().appendingPathComponent("logs")
    try? FileManager.default.createDirectory(at: logsDir, withIntermediateDirectories: true)
    let logUrl = logsDir.appendingPathComponent("window-debug.log")
    if let attrs = try? FileManager.default.attributesOfItem(atPath: logUrl.path),
       let sz = attrs[.size] as? UInt64, sz > 1_048_576 {
        let rotated = logsDir.appendingPathComponent("window-debug.log.1")
        try? FileManager.default.removeItem(at: rotated)
        try? FileManager.default.moveItem(at: logUrl, to: rotated)
    }
    let line = "[\(debugLogDateFormatter.string(from: Date()))] \(msg)\n"
    if let data = line.data(using: .utf8) {
        if FileManager.default.fileExists(atPath: logUrl.path) {
            if let handle = try? FileHandle(forWritingTo: logUrl) {
                handle.seekToEndOfFile()
                handle.write(data)
                try? handle.close()
            }
        } else {
            try? data.write(to: logUrl)
        }
    }
}

class AppDelegate: NSObject, NSApplicationDelegate, WKUIDelegate, WKNavigationDelegate, WKScriptMessageHandler, WKScriptMessageHandlerWithReply, WKURLSchemeHandler {
    var window: NSWindow!
    var webView: WKWebView!
    var browserWebView: WKWebView!
    let repoRoot: URL
    let workspaceRoot: URL
    let distRoot: URL
    var authToken: String
    let kvStoreUrl: URL
    var lastLoadedBrowserUrl: String = ""
    var backendProcess: Process?
    var backendPort: Int = 43110
    private var intentionalBackendStop: Bool = false
    private var applicationIsTerminating = false
    private var consecutiveBackendFailures: Int = 0
    private var backendRespawnDisabled: Bool = false
    private let maxConsecutiveBackendFailures: Int = 5
    let backendLock = NSLock()
    let backendQueue = DispatchQueue(label: "chiasma.backend.supervisor", qos: .userInitiated)
    private let signalQueue = DispatchQueue(label: "chiasma.signal.handler", qos: .userInitiated)
    private var signalSources: [DispatchSourceSignal] = []
    private let backendURLSession: URLSession = {
        let config = URLSessionConfiguration.ephemeral
        config.httpMaximumConnectionsPerHost = 32
        config.requestCachePolicy = .reloadIgnoringLocalCacheData
        config.urlCache = nil
        return URLSession(configuration: config)
    }()
    private var nextSchemeTaskToken: UInt64 = 0
    private var activeSchemeTokens = [ObjectIdentifier: UInt64]()
    private var activeSchemeTasks = [UInt64: WKURLSchemeTask]()
    private var forwardedRequests = [UInt64: URLSessionDataTask]()
    let tasksLock = NSLock()

    // Hot-Reload & Daemon Supervisor State
    let watcherQueue = DispatchQueue(label: "chiasma.hotreload.watcher", qos: .utility)
    var watcherTimer: DispatchSourceTimer?
    var lastCssMtime: TimeInterval = 0
    var lastTsxMtime: TimeInterval = 0
    var lastBundleJsMtime: TimeInterval = 0
    var lastRustMtime: TimeInterval = 0
    var isBuildingRust: Bool = false
    var pendingRustSwap: Bool = false
    var lastHotReloadBanner: String? = nil
    var mainBootScript: WKUserScript?
    private var nextWebViewReloadToken: UInt64 = 0
    private var pendingWebViewReload: (token: UInt64, reason: String)?
    private var webViewReloadPreparing = false

    // Bundle.main caches its Info.plist. Read the installed plist separately to
    // notice an atomic bundle replacement while the old process is still alive.
    private let launchedBuild = Bundle.main.infoDictionary
    private var restartingForUpdate = false
    var restartDraft: [String: Any]?

    private func installedUpdate() -> String? {
        let plist = Bundle.main.bundleURL.appendingPathComponent("Contents/Info.plist")
        guard let data = try? Data(contentsOf: plist),
              let info = (try? PropertyListSerialization.propertyList(from: data, format: nil)) as? [String: Any],
              let launched = launchedBuild,
              let identifier = launched["CFBundleIdentifier"] as? String,
              info["CFBundleIdentifier"] as? String == identifier,
              let version = info["CFBundleShortVersionString"] as? String,
              let build = info["CFBundleVersion"] as? String else { return nil }
        if version != launched["CFBundleShortVersionString"] as? String ||
           build != launched["CFBundleVersion"] as? String { return version }
        guard let id = info["ChiasmaBuildID"] as? String,
              id != launched["ChiasmaBuildID"] as? String else { return nil }
        return version
    }

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage,
                               replyHandler: @escaping (Any?, String?) -> Void) {
        guard message.name == "chiasmaUpdate", message.webView === webView, message.frameInfo.isMainFrame,
              message.frameInfo.request.url?.scheme == "chiasma", message.frameInfo.request.url?.host == "app",
              let request = message.body as? [String: Any], let action = request["action"] as? String,
              action == "check" || action == "restart" else {
            replyHandler(nil, "更新のリクエストを確認できませんでした"); return
        }
        guard let version = installedUpdate() else { replyHandler(["state": "current"], nil); return }
        Task { @MainActor in
            let status = await updateStatusJSON("/api/hot-reload/status")
            let blocked = await restartBlocked(status)
            guard self.installedUpdate() != nil else { replyHandler(["state": "current"], nil); return }
            if action == "restart", blocked == false, !self.restartingForUpdate {
                do {
                    try self.launchReplacement(draft: request["draft"] as? [String: Any] ?? [:],
                                                workspace: status?["workspace"] as? String)
                    self.restartingForUpdate = true
                    replyHandler(["state": "restarting"], nil)
                    NSApp.terminate(nil)
                } catch {
                    replyHandler(nil, "更新版を起動できませんでした")
                }
            } else {
                let state = self.restartingForUpdate ? "restarting" :
                    blocked.map { $0 ? "busy" : "ready" } ?? "unavailable"
                var result = ["state": state]
                if version != self.launchedBuild?["CFBundleShortVersionString"] as? String {
                    result["version"] = version
                }
                replyHandler(result, nil)
            }
        }
    }

    private func currentBackendConnection() -> (port: Int, token: String) {
        backendLock.lock()
        let port = backendPort
        let token = authToken
        backendLock.unlock()
        return (port, token)
    }

    private func currentBackendPid() -> Int32 {
        backendLock.lock()
        let pid = backendProcess?.processIdentifier ?? 0
        backendLock.unlock()
        return pid
    }

    private func updateStatusJSON(_ path: String) async -> [String: Any]? {
        let (port, token) = currentBackendConnection()
        guard let url = URL(string: "http://127.0.0.1:\(port)" + path) else { return nil }
        var request = URLRequest(url: url, timeoutInterval: 3)
        request.setValue(token, forHTTPHeaderField: "X-Chiasma-Token")
        guard let (data, response) = try? await backendURLSession.data(for: request),
              (response as? HTTPURLResponse)?.statusCode == 200 else { return nil }
        return (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
    }

    private func restartBlocked(_ status: [String: Any]?) async -> Bool? {
        if let blocked = status?["restartBlocked"] as? Bool { return blocked }
        // Older bridges report CLI processes only. Also check managed work
        // that is between two processes before allowing a relaunch.
        guard let count = status?["runningSessionCount"] as? Int else { return nil }
        if count > 0 { return true }
        for (path, key) in [("/api/orchestrator", "runs"), ("/api/goals", "goals")] {
            let payload = await updateStatusJSON(path)
            guard let runs = payload?[key] as? [[String: Any]] else { return nil }
            if runs.contains(where: { !["complete", "paused", "needs_input"].contains($0["status"] as? String ?? "") }) {
                return true
            }
        }
        return false
    }

    private func launchReplacement(draft: [String: Any], workspace: String?) throws {
        guard let executable = Bundle.main.executableURL, let file = tmpfile() else {
            throw CocoaError(.fileWriteUnknown)
        }
        defer { fclose(file) }
        // An anonymous file carries even image drafts across the process boundary
        // without exposing them in process arguments or leaving files on disk.
        let input = FileHandle(fileDescriptor: fileno(file), closeOnDealloc: false)
        try input.write(contentsOf: JSONSerialization.data(withJSONObject: draft))
        try input.seek(toOffset: 0)
        let next = Process()
        next.executableURL = executable
        next.arguments = ["--after-update", String(getpid())]
        next.standardInput = input
        var environment = ProcessInfo.processInfo.environment
        if let workspace = workspace { environment["CHIASMA_WORKSPACE_ROOT"] = workspace }
        next.environment = environment
        try next.run()
    }

    override init() {
        let root = resolveRepoRoot()
        self.repoRoot = root
        self.workspaceRoot = resolveWorkspaceRoot(sourceRoot: root)
        self.distRoot = resolveDistDir(repoRoot: root)
        self.authToken = generateHexToken()
        if let envPort = ProcessInfo.processInfo.environment["CHIASMA_PORT"]?.trimmingCharacters(in: .whitespacesAndNewlines),
           let parsedPort = Int(envPort), parsedPort > 0 && parsedPort < 65536 {
            self.backendPort = parsedPort
        }
        let kvFileName = isDevPreviewEnvironment() ? "kv-store-dev.json" : "kv-store.json"
        self.kvStoreUrl = chiasmaSupportDir().appendingPathComponent(kvFileName)
        super.init()
    }

    func fileMtime(_ url: URL) -> TimeInterval {
        guard let attrs = try? FileManager.default.attributesOfItem(atPath: url.path),
              let modDate = attrs[.modificationDate] as? Date else {
            return 0
        }
        return modDate.timeIntervalSince1970
    }

    func maxDirectoryMtime(_ dirUrl: URL, extensions: Set<String>) -> TimeInterval {
        var maxTime: TimeInterval = 0
        guard let enumerator = FileManager.default.enumerator(
            at: dirUrl,
            includingPropertiesForKeys: [.contentModificationDateKey, .isRegularFileKey],
            options: [.skipsHiddenFiles, .skipsPackageDescendants]
        ) else {
            return 0
        }
        for case let fileURL as URL in enumerator {
            let pathStr = fileURL.path
            let relPath = pathStr.hasPrefix(dirUrl.path) ? String(pathStr.dropFirst(dirUrl.path.count)) : pathStr
            if relPath.contains("/target/") || relPath.contains("/node_modules/") || relPath.contains("/.worktrees/") {
                enumerator.skipDescendants()
                continue
            }
            if extensions.contains(fileURL.pathExtension) || extensions.contains(fileURL.lastPathComponent) {
                let m = fileMtime(fileURL)
                if m > maxTime {
                    maxTime = m
                }
            }
        }
        return maxTime
    }

    func emitHotReloadEvent(kind: String, message: String, extra: [String: Any] = [:]) {
        var payload: [String: Any] = [
            "kind": kind,
            "message": message,
            "timestamp": Int64(Date().timeIntervalSince1970 * 1000)
        ]
        for (k, v) in extra {
            payload[k] = v
        }
        let payloadLiteral = jsonStringLiteral(payload)
        let js = "window.__onChiasmaHotReloadEvent && window.__onChiasmaHotReloadEvent(\(payloadLiteral));"
        DispatchQueue.main.async { [weak self] in
            self?.webView?.evaluateJavaScript(js, completionHandler: nil)
        }
    }

    func isPortAvailable(_ port: Int) -> Bool {
        guard port > 0 && port < 65536 else { return false }
        let sock = Darwin.socket(AF_INET, SOCK_STREAM, 0)
        if sock < 0 { return false }
        defer { Darwin.close(sock) }
        var reuse: Int32 = 1
        setsockopt(sock, SOL_SOCKET, SO_REUSEADDR, &reuse, socklen_t(MemoryLayout<Int32>.size))
        var addr = sockaddr_in()
        addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        addr.sin_family = sa_family_t(AF_INET)
        addr.sin_port = in_port_t(UInt16(port).bigEndian)
        addr.sin_addr = in_addr(s_addr: inet_addr("127.0.0.1"))
        let bindRc = withUnsafePointer(to: &addr) { ptr -> Int32 in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { saPtr in
                Darwin.bind(sock, saPtr, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        return bindRc == 0
    }

    func findAvailablePort(preferred: Int = 43110) -> Int? {
        for candidate in preferred...(preferred + 15) {
            if isPortAvailable(candidate) {
                return candidate
            }
        }
        return nil
    }

    func probeExistingBackend(token: String, port: Int? = nil) -> Bool {
        let targetPort = port ?? currentBackendConnection().port
        guard let url = URL(string: "http://127.0.0.1:\(targetPort)/api/toolchains") else { return false }
        var req = URLRequest(url: url, timeoutInterval: 0.35)
        req.httpMethod = "GET"
        req.setValue(token, forHTTPHeaderField: "X-Chiasma-Token")
        let sem = DispatchSemaphore(value: 0)
        var healthy = false
        let task = backendURLSession.dataTask(with: req) { _, resp, err in
            if err == nil, let http = resp as? HTTPURLResponse, http.statusCode == 200 {
                healthy = true
            }
            sem.signal()
        }
        task.resume()
        _ = sem.wait(timeout: .now() + 0.5)
        return healthy
    }

    private func terminateOwnedBackendServer(reason: String, markTerminating: Bool) {
        backendLock.lock()
        if markTerminating {
            applicationIsTerminating = true
        }
        intentionalBackendStop = true
        let proc = backendProcess
        backendProcess = nil
        backendLock.unlock()

        if let proc = proc, proc.isRunning {
            let pid = proc.processIdentifier
            appendDebugLog("Terminating backend server PID=\(pid) (\(reason))")
            proc.terminate()
            let deadline = Date().addingTimeInterval(1.5)
            while proc.isRunning && Date() < deadline {
                Thread.sleep(forTimeInterval: 0.05)
            }
            if proc.isRunning {
                kill(pid, SIGKILL)
            }
            proc.waitUntilExit()
        }
    }

    private func installSignalHandlers() {
        guard signalSources.isEmpty else { return }
        for sig in [SIGTERM, SIGINT] {
            Darwin.signal(sig, SIG_IGN)
            let source = DispatchSource.makeSignalSource(signal: sig, queue: signalQueue)
            source.setEventHandler { [weak self] in
                guard let self = self else {
                    Darwin.signal(sig, SIG_DFL)
                    Darwin.raise(sig)
                    return
                }
                appendDebugLog("Received signal \(sig), shutting down owned backend server...")
                self.watcherTimer?.cancel()
                self.watcherTimer = nil
                self.terminateOwnedBackendServer(reason: "signal \(sig)", markTerminating: true)
                Darwin.signal(sig, SIG_DFL)
                Darwin.raise(sig)
            }
            source.resume()
            signalSources.append(source)
        }
    }

    func ensureBackendServerRunning() {
        backendLock.lock()
        if applicationIsTerminating || backendRespawnDisabled {
            backendLock.unlock()
            return
        }
        if let existing = backendProcess, existing.isRunning {
            backendLock.unlock()
            return
        }
        intentionalBackendStop = false
        let currentPort = self.backendPort
        backendLock.unlock()

        let explicitEnvPort: Int? = {
            guard let s = ProcessInfo.processInfo.environment["CHIASMA_PORT"]?.trimmingCharacters(in: .whitespacesAndNewlines),
                  let parsed = Int(s), parsed > 0, parsed < 65536 else { return nil }
            return parsed
        }()
        let tokFile = chiasmaSupportDir().appendingPathComponent("bridge-token")
        let portFile = chiasmaSupportDir().appendingPathComponent("bridge-port")
        let filePort: Int? = {
            guard let s = (try? String(contentsOf: portFile, encoding: .utf8))?.trimmingCharacters(in: .whitespacesAndNewlines) else { return nil }
            return Int(s)
        }()
        let candidatePort = explicitEnvPort ?? filePort ?? currentPort

        if !isPackagedApp(), !isDevPreviewEnvironment(),
           let diskTok = (try? String(contentsOf: tokFile, encoding: .utf8))?.trimmingCharacters(in: .whitespacesAndNewlines),
           !diskTok.isEmpty,
           probeExistingBackend(token: diskTok, port: candidatePort) {
            backendLock.lock()
            if !applicationIsTerminating && backendProcess == nil {
                self.authToken = diskTok
                self.backendPort = candidatePort
            }
            backendLock.unlock()
            appendDebugLog("Adopted healthy external backend on 127.0.0.1:\(candidatePort)")
            return
        }
        guard let serverBin = resolveBackendBinary(repoRoot: repoRoot) else {
            appendDebugLog("Server binary not found (bundle or repoRoot=\(repoRoot.path))")
            return
        }

        let chosenPort: Int
        if let exp = explicitEnvPort {
            if !isPortAvailable(exp) {
                backendLock.lock()
                self.consecutiveBackendFailures += 1
                let failures = self.consecutiveBackendFailures
                if failures >= self.maxConsecutiveBackendFailures {
                    self.backendRespawnDisabled = true
                }
                let shouldRetry = !self.applicationIsTerminating && !self.backendRespawnDisabled
                backendLock.unlock()
                appendDebugLog("Configured CHIASMA_PORT=\(exp) is already in use (attempt=\(failures))")
                if shouldRetry {
                    let delay = min(8.0, 0.5 * pow(2.0, Double(max(0, failures - 1))))
                    self.backendQueue.asyncAfter(deadline: .now() + delay) { [weak self] in
                        self?.ensureBackendServerRunning()
                    }
                } else {
                    self.emitHotReloadEvent(
                        kind: "backend_error",
                        message: "ポート \(exp) が使用中のためバックエンドを起動できませんでした"
                    )
                }
                return
            }
            chosenPort = exp
        } else if isDevPreviewEnvironment() {
            guard let port = findAvailablePort(preferred: 43115) else {
                appendDebugLog("No available port in 43115...43130")
                self.emitHotReloadEvent(kind: "backend_error", message: "利用可能なポートが見つかりません")
                return
            }
            chosenPort = port
        } else {
            guard let port = findAvailablePort(preferred: 43110) else {
                appendDebugLog("No available port in 43110...43125")
                self.emitHotReloadEvent(kind: "backend_error", message: "利用可能なポートが見つかりません")
                return
            }
            chosenPort = port
        }

        backendLock.lock()
        if applicationIsTerminating || backendRespawnDisabled {
            backendLock.unlock()
            return
        }
        if let existing = backendProcess, existing.isRunning {
            backendLock.unlock()
            return
        }
        self.backendPort = chosenPort
        let tokenForChild = self.authToken
        backendLock.unlock()

        let proc = Process()
        proc.executableURL = serverBin
        proc.arguments = ["--server-only"]
        proc.currentDirectoryURL = workspaceRoot
        var env = ProcessInfo.processInfo.environment
        let extraPaths = "/opt/homebrew/bin:/usr/local/bin:\(NSHomeDirectory())/.local/bin:\(NSHomeDirectory())/.cargo/bin"
        env["PATH"] = "\(extraPaths):\(env["PATH"] ?? "/usr/bin:/bin:/usr/sbin:/sbin")"
        env["CHIASMA_AUTH_TOKEN"] = tokenForChild
        env["CHIASMA_DIST_DIR"] = self.distRoot.path
        env["CHIASMA_PORT"] = String(chosenPort)
        proc.environment = env
        proc.standardOutput = FileHandle.nullDevice

        let stderrPipe = Pipe()
        let stderrLock = NSLock()
        var stderrTail = Data()
        stderrPipe.fileHandleForReading.readabilityHandler = { handle in
            let chunk = handle.availableData
            if chunk.isEmpty {
                handle.readabilityHandler = nil
                return
            }
            stderrLock.lock()
            stderrTail.append(chunk)
            if stderrTail.count > 4096 {
                stderrTail.removeFirst(stderrTail.count - 4096)
            }
            stderrLock.unlock()
        }
        proc.standardError = stderrPipe

        let spawnedAt = Date()
        proc.terminationHandler = { [weak self] terminated in
            stderrPipe.fileHandleForReading.readabilityHandler = nil
            guard let self = self else { return }
            let uptime = Date().timeIntervalSince(spawnedAt)
            stderrLock.lock()
            let stderrStr = String(decoding: stderrTail, as: UTF8.self)
            stderrLock.unlock()

            let isAddrInUse = stderrStr.contains("Address already in use") ||
                stderrStr.contains("AddrInUse") ||
                stderrStr.contains("Failed to bind")

            self.backendLock.lock()
            let wasIntentional = self.intentionalBackendStop || self.applicationIsTerminating
            if self.backendProcess === terminated {
                self.backendProcess = nil
            }
            guard !wasIntentional else {
                self.backendLock.unlock()
                return
            }
            if uptime >= 5.0 {
                self.consecutiveBackendFailures = 0
            } else {
                self.consecutiveBackendFailures += 1
            }
            let failures = self.consecutiveBackendFailures
            let immediateAddrInUse = isAddrInUse && uptime < 2.0 && explicitEnvPort != nil
            if immediateAddrInUse || failures > self.maxConsecutiveBackendFailures {
                self.backendRespawnDisabled = true
            }
            let disabled = self.backendRespawnDisabled
            self.backendLock.unlock()

            let reasonSuffix = stderrStr.trimmingCharacters(in: .whitespacesAndNewlines)
            appendDebugLog("Backend process exited unexpectedly (status=\(terminated.terminationStatus), uptime=\(String(format: "%.2f", uptime))s, failures=\(failures), addrInUse=\(isAddrInUse)): \(reasonSuffix)")

            if disabled {
                appendDebugLog("Halting automatic backend respawn (failures=\(failures), immediateAddrInUse=\(immediateAddrInUse))")
                self.emitHotReloadEvent(
                    kind: "backend_error",
                    message: isAddrInUse
                        ? "ポート \(chosenPort) が競合しているためバックエンドを起動できませんでした"
                        : "バックエンドが繰り返し終了したため自動再起動を停止しました"
                )
                return
            }

            let backoffDelay = uptime >= 5.0 ? 0.5 : min(8.0, 0.5 * pow(2.0, Double(max(0, failures - 1))))
            self.backendQueue.asyncAfter(deadline: .now() + backoffDelay) { [weak self] in
                guard let self = self else { return }
                self.ensureBackendServerRunning()
                if self.currentBackendPid() > 0 {
                    self.emitHotReloadEvent(
                        kind: "backend_recovered",
                        message: "バックエンドを再起動しました"
                    )
                }
            }
        }
        do {
            backendLock.lock()
            if applicationIsTerminating || backendRespawnDisabled {
                backendLock.unlock()
                stderrPipe.fileHandleForReading.readabilityHandler = nil
                return
            }
            try proc.run()
            self.backendProcess = proc
            backendLock.unlock()
            appendDebugLog("Spawned backend server \(serverBin.path) PID=\(proc.processIdentifier) port=\(chosenPort)")
        } catch {
            stderrPipe.fileHandleForReading.readabilityHandler = nil
            appendDebugLog("Failed to spawn backend server: \(error)")
        }
    }

    func restartBackendServer(reason: String, completion: ((Int32) -> Void)? = nil) {
        backendQueue.async { [weak self] in
            guard let self = self else {
                completion?(0)
                return
            }
            self.backendLock.lock()
            let terminating = self.applicationIsTerminating
            if !terminating {
                self.backendRespawnDisabled = false
                self.consecutiveBackendFailures = 0
            }
            self.backendLock.unlock()
            guard !terminating else {
                completion?(0)
                return
            }
            self.terminateOwnedBackendServer(reason: "hot-swap: \(reason)", markTerminating: false)
            Thread.sleep(forTimeInterval: 0.1)
            self.ensureBackendServerRunning()
            let newPid = self.currentBackendPid()
            appendDebugLog("Hot-swapped backend server to PID=\(newPid) (\(reason))")
            self.emitHotReloadEvent(
                kind: "rust_swapped",
                message: "Rust バックエンドをホットスワップしました (PID \(newPid))",
                extra: ["pid": newPid]
            )
            completion?(newPid)
        }
    }

    func queryRunningSessionCount() -> Int {
        let (port, token) = currentBackendConnection()
        guard let url = URL(string: "http://127.0.0.1:\(port)/api/hot-reload/status") else {
            return 0
        }
        var req = URLRequest(url: url, timeoutInterval: 0.6)
        req.httpMethod = "GET"
        req.setValue(token, forHTTPHeaderField: "X-Chiasma-Token")
        let sem = DispatchSemaphore(value: 0)
        var count = 0
        let task = backendURLSession.dataTask(with: req) { data, _, err in
            if err == nil,
               let data = data,
               let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
               let running = obj["runningSessionCount"] as? Int {
                count = running
            }
            sem.signal()
        }
        task.resume()
        _ = sem.wait(timeout: .now() + 0.8)
        return count
    }

    func rebuildFrontendBundle() -> (Bool, Int) {
        let start = Date()
        var env = ProcessInfo.processInfo.environment
        let inheritedPaths = env["PATH"] ?? "/usr/bin:/bin:/usr/sbin:/sbin"
        let additionalPaths = "\(NSHomeDirectory())/.bun/bin:/opt/homebrew/bin:/usr/local/bin"
        let searchPaths = inheritedPaths + ":" + additionalPaths
        guard let bun = searchPaths.split(separator: ":")
            .filter({ $0.hasPrefix("/") })
            .map({ URL(fileURLWithPath: String($0)).appendingPathComponent("bun") })
            .first(where: { FileManager.default.isExecutableFile(atPath: $0.path) }) else {
            appendDebugLog("Frontend hot-reload build failed: bun executable not found")
            return (false, 0)
        }

        let proc = Process()
        proc.executableURL = bun
        proc.currentDirectoryURL = repoRoot
        proc.arguments = ["run", "--bun", "desktop:build"]
        env["PATH"] = searchPaths
        env["CHIASMA_DIST_DIR"] = distRoot.path
        proc.environment = env
        let buildErrors = Pipe()
        proc.standardOutput = FileHandle.nullDevice
        proc.standardError = buildErrors
        do {
            try proc.run()
            let diagnostics = buildErrors.fileHandleForReading.readDataToEndOfFile()
            proc.waitUntilExit()
            let ok = proc.terminationStatus == 0
            if !ok {
                appendDebugLog("Frontend hot-reload build failed (exit \(proc.terminationStatus)): \(String(decoding: diagnostics, as: UTF8.self))")
            }
            let elapsedMs = Int(Date().timeIntervalSince(start) * 1000.0)
            return (ok, elapsedMs)
        } catch {
            appendDebugLog("Frontend hot-reload build could not start: \(error)")
            return (false, 0)
        }
    }

    func rebuildRustBackend() -> Bool {
        guard !isPackagedApp() else { return false }
        let proc = Process()
        let cargoCandidates = [
            URL(fileURLWithPath: "\(NSHomeDirectory())/.cargo/bin/cargo"),
            URL(fileURLWithPath: "/opt/homebrew/bin/cargo"),
            URL(fileURLWithPath: "/usr/local/bin/cargo")
        ]
        guard let cargoBin = cargoCandidates.first(where: { FileManager.default.isExecutableFile(atPath: $0.path) }) else {
            return false
        }
        proc.executableURL = cargoBin
        proc.currentDirectoryURL = repoRoot
        proc.arguments = ["build", "-p", "agent-kanban-desktop"]
        var env = ProcessInfo.processInfo.environment
        let extraPaths = "/opt/homebrew/bin:/usr/local/bin:\(NSHomeDirectory())/.local/bin:\(NSHomeDirectory())/.cargo/bin"
        env["PATH"] = "\(extraPaths):\(env["PATH"] ?? "/usr/bin:/bin:/usr/sbin:/sbin")"
        proc.environment = env
        proc.standardOutput = FileHandle.nullDevice
        proc.standardError = FileHandle.nullDevice
        do {
            try proc.run()
            proc.waitUntilExit()
            return proc.terminationStatus == 0
        } catch {
            appendDebugLog("cargo build hot-reload error: \(error)")
            return false
        }
    }

    func triggerStatePreservingWebViewReload(reason: String) {
        DispatchQueue.main.async { [weak self] in
            guard let self = self else { return }
            self.nextWebViewReloadToken &+= 1
            self.pendingWebViewReload = (token: self.nextWebViewReloadToken, reason: reason)
            self.attemptWebViewReload()
        }
    }

    private func attemptWebViewReload() {
        guard let wv = webView, let bootScript = mainBootScript,
              let capturedPending = pendingWebViewReload, !webViewReloadPreparing,
              lastHotReloadBanner == nil, !applicationIsTerminating, !restartingForUpdate else { return }
        let capturedToken = capturedPending.token
        webViewReloadPreparing = true
        wv.callAsyncJavaScript(
            """
            const preparation = window.__prepareChiasmaHotReload?.();
            // Older bundles return just the draft synchronously, without saving.
            return typeof preparation?.then === "function" ? await preparation : null;
            """,
            arguments: [:],
            in: nil,
            in: .page
        ) { [weak self] result in
            guard let self = self else { return }
            guard let latestPending = self.pendingWebViewReload,
                  !self.applicationIsTerminating, !self.restartingForUpdate else {
                self.webViewReloadPreparing = false
                return
            }
            guard let state = try? result.get() as? [String: Any],
                  state["repoPath"] is String else {
                appendDebugLog("Hot-Reload: waiting for workspace save before reloading WebView")
                self.emitHotReloadEvent(kind: "frontend_pending", message: "保存の完了を待って UI を更新します")
                DispatchQueue.main.asyncAfter(deadline: .now() + 5) { [weak self] in
                    guard let self = self else { return }
                    self.webViewReloadPreparing = false
                    self.attemptWebViewReload()
                }
                return
            }
            self.webViewReloadPreparing = false
            if latestPending.token == capturedToken {
                self.pendingWebViewReload = nil
            }
            let controller = wv.configuration.userContentController
            controller.removeAllUserScripts()
            controller.addUserScript(bootScript)
            controller.addUserScript(WKUserScript(
                source: "window.__chiasmaReloadComposer = \(jsonStringLiteral(state));",
                injectionTime: .atDocumentStart,
                forMainFrameOnly: true
            ))
            self.lastHotReloadBanner = capturedPending.reason
            wv.reloadFromOrigin()
        }
    }

    private func syncFrontendMtimesOnWatcherQueue() {
        let srcDir = repoRoot.appendingPathComponent("src")
        let bundleJsFile = distRoot.appendingPathComponent("bundle.js")
        lastCssMtime = maxDirectoryMtime(srcDir, extensions: ["css"])
        lastTsxMtime = maxDirectoryMtime(srcDir, extensions: ["ts", "tsx"])
        lastBundleJsMtime = fileMtime(bundleJsFile)
    }

    private func syncRustMtimesOnWatcherQueue() {
        let coreSrcDir = repoRoot.appendingPathComponent("crates/agent-kanban-core/src")
        let tauriSrcDir = repoRoot.appendingPathComponent("src-tauri/src")
        lastRustMtime = max(
            maxDirectoryMtime(coreSrcDir, extensions: ["rs"]),
            maxDirectoryMtime(tauriSrcDir, extensions: ["rs"])
        )
    }

    private func performFrontendRebuildOnWatcherQueue() -> (Bool, Int) {
        syncFrontendMtimesOnWatcherQueue()
        let (ok, ms) = rebuildFrontendBundle()
        let bundleJsFile = distRoot.appendingPathComponent("bundle.js")
        lastBundleJsMtime = max(lastBundleJsMtime, fileMtime(bundleJsFile))
        return (ok, ms)
    }

    private func performRustRebuildOnWatcherQueue() -> Bool {
        guard !isBuildingRust else { return false }
        isBuildingRust = true
        syncRustMtimesOnWatcherQueue()
        let ok = rebuildRustBackend()
        isBuildingRust = false
        return ok
    }

    private func performFullHotReloadOnWatcherQueue() {
        if isPackagedApp() {
            emitHotReloadEvent(kind: "frontend_building", message: "UI バンドルを更新中 (esbuild)...")
            let (ok, ms) = performFrontendRebuildOnWatcherQueue()
            if ok {
                triggerStatePreservingWebViewReload(reason: "UI を更新しました (\(ms)ms)。Rust の変更にはアプリの再ビルドと再起動が必要です")
            } else {
                emitHotReloadEvent(kind: "frontend_error", message: "UI バンドルを更新できませんでした")
            }
            return
        }
        emitHotReloadEvent(kind: "rust_building", message: "UI バンドル + Rust デーモンを再ビルド中 (⌘⇧R)...")
        let (feOk, feMs) = performFrontendRebuildOnWatcherQueue()
        if !feOk {
            emitHotReloadEvent(kind: "frontend_error", message: "UI バンドルを更新できませんでした")
        }
        let rsOk = performRustRebuildOnWatcherQueue()
        if rsOk {
            pendingRustSwap = false
            restartBackendServer(reason: "⌘⇧R Full Hot-Reload") { [weak self] newPid in
                guard let self = self, feOk else { return }
                self.triggerStatePreservingWebViewReload(reason: "フル・ホットリロード完了 (UI \(feMs)ms + Rust PID \(newPid))")
            }
        } else {
            emitHotReloadEvent(kind: "rust_error", message: "Rust ビルドエラー（既存デーモンを維持中）")
            if feOk {
                triggerStatePreservingWebViewReload(reason: "UI ホットリロード完了 (\(feMs)ms)（Rust ビルド失敗）")
            }
        }
    }

    func startHotReloadWatcher() {
        let envHotReload = ProcessInfo.processInfo.environment["CHIASMA_DEV_HOT_RELOAD"]?
            .trimmingCharacters(in: .whitespacesAndNewlines)
        if envHotReload == "0" {
            appendDebugLog("Hot-reload watcher disabled by CHIASMA_DEV_HOT_RELOAD=0")
            return
        }
        let srcDir = repoRoot.appendingPathComponent("src")
        guard FileManager.default.fileExists(atPath: srcDir.appendingPathComponent("main.tsx").path) else {
            appendDebugLog("Hot-reload watcher skipped (no source tree at \(srcDir.path))")
            return
        }
        let bundledDist = Bundle.main.resourceURL?.appendingPathComponent("dist").resolvingSymlinksInPath().path
        guard distRoot.resolvingSymlinksInPath().path != bundledDist else {
            appendDebugLog("Hot-reload watcher skipped (using bundled assets at \(distRoot.path))")
            return
        }
        let rustHotReloadEnabled = !isPackagedApp() && (
            envHotReload == "1" ||
            ProcessInfo.processInfo.environment["CHIASMA_DEV_RUST_HOT_RELOAD"]?
                .trimmingCharacters(in: .whitespacesAndNewlines) == "1"
        )
        let bundleJsFile = distRoot.appendingPathComponent("bundle.js")
        let coreSrcDir = repoRoot.appendingPathComponent("crates/agent-kanban-core/src")
        let tauriSrcDir = repoRoot.appendingPathComponent("src-tauri/src")

        lastBundleJsMtime = fileMtime(bundleJsFile)
        lastCssMtime = min(
            maxDirectoryMtime(srcDir, extensions: ["css"]),
            fileMtime(distRoot.appendingPathComponent("bundle.css"))
        )
        lastTsxMtime = min(maxDirectoryMtime(srcDir, extensions: ["ts", "tsx"]), lastBundleJsMtime)
        lastRustMtime = max(
            maxDirectoryMtime(coreSrcDir, extensions: ["rs"]),
            maxDirectoryMtime(tauriSrcDir, extensions: ["rs"])
        )
        appendDebugLog("Hot-reload watcher enabled (UI=true, Rust=\(rustHotReloadEnabled), repo=\(repoRoot.path))")

        let timer = DispatchSource.makeTimerSource(queue: watcherQueue)
        timer.schedule(deadline: .now() + 1.0, repeating: 0.75)
        timer.setEventHandler { [weak self] in
            guard let self = self else { return }

            let currentCssMtime = self.maxDirectoryMtime(srcDir, extensions: ["css"])
            let currentTsxMtime = self.maxDirectoryMtime(srcDir, extensions: ["ts", "tsx"])
            let cssChanged = currentCssMtime != self.lastCssMtime
            let tsxChanged = currentTsxMtime != self.lastTsxMtime
            if cssChanged || tsxChanged {
                self.lastCssMtime = currentCssMtime
                self.lastTsxMtime = currentTsxMtime
                if tsxChanged {
                    self.emitHotReloadEvent(kind: "frontend_building", message: "UI バンドルを更新中 (esbuild)...")
                }
                let (ok, ms) = self.rebuildFrontendBundle()
                guard ok else {
                    self.emitHotReloadEvent(kind: "frontend_error", message: "UI バンドルを更新できませんでした")
                    return
                }
                self.lastBundleJsMtime = self.fileMtime(bundleJsFile)
                if tsxChanged {
                    appendDebugLog("Hot-Reload: esbuild succeeded in \(ms)ms -> requesting WebView reload")
                    self.triggerStatePreservingWebViewReload(reason: "UI ホットリロード完了 (\(ms)ms)")
                } else {
                    // Reload the compiled stylesheet, including the CSS imported by dependencies.
                    appendDebugLog("Hot-Reload: CSS updated (\(ms)ms) -> live injecting stylesheet")
                    let js = """
                    (() => {
                        const revision = Date.now();
                        const link = document.querySelector('link[rel="stylesheet"][href*="bundle.css"]');
                        if (link) link.href = link.href.split('?')[0] + '?t=' + revision;
                    })();
                    """
                    DispatchQueue.main.async {
                        self.webView?.evaluateJavaScript(js, completionHandler: nil)
                    }
                    self.emitHotReloadEvent(kind: "css_reloaded", message: "CSS ライブ反映完了 (\(ms)ms)")
                }
                return
            }

            // An external build can replace the bundle without editing this source tree.
            let currentBundleMtime = self.fileMtime(bundleJsFile)
            if currentBundleMtime > 0 && currentBundleMtime != self.lastBundleJsMtime {
                self.lastBundleJsMtime = currentBundleMtime
                appendDebugLog("Hot-Reload: external dist/bundle.js update detected -> requesting WebView reload")
                self.triggerStatePreservingWebViewReload(reason: "更新された UI バンドルを読み込みました")
                return
            }

            // 3. Rust Backend Auto-Compile & Daemon Hot-Swap (opt-in via CHIASMA_DEV_RUST_HOT_RELOAD=1)
            guard rustHotReloadEnabled else { return }
            let currentRustMtime = max(
                self.maxDirectoryMtime(coreSrcDir, extensions: ["rs"]),
                self.maxDirectoryMtime(tauriSrcDir, extensions: ["rs"])
            )
            if currentRustMtime > self.lastRustMtime + 0.05 && !self.isBuildingRust {
                self.isBuildingRust = true
                self.lastRustMtime = currentRustMtime
                self.emitHotReloadEvent(kind: "rust_building", message: "Rust バックエンドを差分ビルド中...")
                let ok = self.rebuildRustBackend()
                self.isBuildingRust = false
                if ok {
                    let runningCount = self.queryRunningSessionCount()
                    if runningCount == 0 {
                        self.restartBackendServer(reason: "Rust Auto-Build")
                    } else {
                        self.pendingRustSwap = true
                        self.emitHotReloadEvent(
                            kind: "rust_swap_pending",
                            message: "Rust ビルド完了（実行中セッション \(runningCount) 件の完了後に自動スワップ）",
                            extra: ["runningCount": runningCount]
                        )
                    }
                } else {
                    self.emitHotReloadEvent(kind: "rust_error", message: "Rust ビルドエラー（既存デーモンを維持中）")
                }
            } else if self.pendingRustSwap && !self.isBuildingRust {
                let runningCount = self.queryRunningSessionCount()
                if runningCount == 0 {
                    self.pendingRustSwap = false
                    self.restartBackendServer(reason: "Deferred Session Drain")
                }
            }
        }
        timer.resume()
        self.watcherTimer = timer
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        // Single-instance check when launched as a bundled .app
        if !isDevPreviewEnvironment(),
           let bundleId = Bundle.main.bundleIdentifier, !bundleId.isEmpty {
            let myPid = ProcessInfo.processInfo.processIdentifier
            let others = NSRunningApplication.runningApplications(withBundleIdentifier: bundleId)
                .filter { $0.processIdentifier != myPid }
            if let existing = others.first {
                existing.activate(options: [.activateAllWindows])
                NSApp.terminate(nil)
                return
            }
        }

        appendDebugLog("applicationDidFinishLaunching repoRoot=\(repoRoot.path) workspaceRoot=\(workspaceRoot.path) distRoot=\(distRoot.path)")
        installSignalHandlers()
        ensureBackendServerRunning()
        NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.didWakeNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            guard let self = self else { return }
            self.backendQueue.async {
                let (port, token) = self.currentBackendConnection()
                if !self.probeExistingBackend(token: token, port: port) {
                    appendDebugLog("System woke from sleep and backend probe failed; respawning backend")
                    self.ensureBackendServerRunning()
                }
            }
        }
        setupMainMenu()

        let screenRect = NSScreen.main?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1520, height: 940)
        let winWidth: CGFloat = min(1520, screenRect.width * 0.95)
        let winHeight: CGFloat = min(940, screenRect.height * 0.93)
        let originX = screenRect.origin.x + (screenRect.width - winWidth) / 2
        let originY = screenRect.origin.y + (screenRect.height - winHeight) / 2

        let (initialPort, initialToken) = currentBackendConnection()
        window = NSWindow(
            contentRect: NSRect(x: originX, y: originY, width: winWidth, height: winHeight),
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        window.title = isDevPreviewEnvironment()
            ? "Chiasma [Dev :\(initialPort)]"
            : "Chiasma"
        window.titlebarAppearsTransparent = true
        window.titleVisibility = .hidden
        window.isMovableByWindowBackground = false
        window.appearance = NSAppearance(named: .darkAqua)
        window.backgroundColor = NSColor(calibratedRed: 0.08, green: 0.082, blue: 0.098, alpha: 1.0)
        window.minSize = NSSize(width: 1080, height: 680)
        window.isReleasedWhenClosed = false
        window.setFrameAutosaveName("ChiasmaMainWindow")

        // Load persistent KV fallback JSON (used if custom-scheme localStorage is unavailable or empty)
        let initialKvStr: String = {
            guard let data = try? Data(contentsOf: kvStoreUrl),
                  let obj = try? JSONSerialization.jsonObject(with: data) as? [String: String] else {
                return "{}"
            }
            return jsonStringLiteral(obj)
        }()

        // 1. Main Chiasma Workspace UI WebView (Served via in-process `chiasma://app/` scheme)
        let mainConfig = WKWebViewConfiguration()
        mainConfig.preferences.setValue(true, forKey: "developerExtrasEnabled")
        mainConfig.setURLSchemeHandler(self, forURLScheme: "chiasma")

        let mainContentController = WKUserContentController()
        let bootScriptSource = """
        window.__AGENT_KANBAN_NATIVE_MULTIWEBVIEW__ = true;
        window.__CHIASMA_NATIVE_DESKTOP__ = true;
        window.__CHIASMA_AUTH_TOKEN__ = \(jsonStringLiteral(initialToken));
        window.__CHIASMA_BRIDGE_BASE_URL__ = \(jsonStringLiteral("http://127.0.0.1:\(initialPort)"));
        (() => {
            const diskStore = \(initialKvStr);
            const flushDisk = () => {
                try {
                    window.webkit?.messageHandlers?.agentKanbanNativeBrowser?.postMessage({
                        action: 'kvPersist',
                        data: diskStore
                    });
                } catch (_) {}
            };
            let nativeOk = false;
            try {
                window.localStorage.setItem('__chiasma_probe__', '1');
                window.localStorage.removeItem('__chiasma_probe__');
                nativeOk = true;
            } catch (_) {}
            if (!nativeOk) {
                Object.defineProperty(window, 'localStorage', {
                    configurable: true,
                    value: {
                        getItem: (k) => (Object.prototype.hasOwnProperty.call(diskStore, k) ? diskStore[k] : null),
                        setItem: (k, v) => { diskStore[k] = String(v); flushDisk(); },
                        removeItem: (k) => { delete diskStore[k]; flushDisk(); },
                        clear: () => { for (const k of Object.keys(diskStore)) delete diskStore[k]; flushDisk(); }
                    }
                });
            }
        })();
        const __origFetch = window.fetch.bind(window);
        const __bridgeOrigin = window.__CHIASMA_BRIDGE_BASE_URL__ || 'http://127.0.0.1:43110';
        window.fetch = (input, init) => {
            if (typeof input === 'string') {
                if (input.startsWith(__bridgeOrigin)) {
                    input = 'chiasma://app' + input.slice(__bridgeOrigin.length);
                } else if (input.startsWith('http://127.0.0.1:43110')) {
                    input = input.replace('http://127.0.0.1:43110', 'chiasma://app');
                }
            }
            return __origFetch(input, init);
        };
        window.addEventListener('error', (ev) => {
            try {
                window.webkit.messageHandlers.agentKanbanNativeBrowser.postMessage({
                    action: 'jsError',
                    message: String(ev.message || ev.error || 'Unknown JS error') + ' at ' + String(ev.filename || '') + ':' + String(ev.lineno || 0)
                });
            } catch (_) {}
        });
        window.addEventListener('mousedown', (e) => {
            if (e.button !== 0) return;
            const dragEl = e.target && e.target.closest ? e.target.closest('[data-chiasma-drag-region="true"], .left-top-WindowBar, .center-header, .codex-right-tabbar') : null;
            if (!dragEl) return;
            const interactive = e.target.closest('button, input, textarea, select, a, [role="button"], [contenteditable="true"], .codex-right-tab');
            if (interactive) return;
            try {
                window.webkit.messageHandlers.agentKanbanNativeBrowser.postMessage({ action: 'startWindowDrag' });
            } catch (_) {}
        }, true);
        """
        let bootScript = WKUserScript(
            source: bootScriptSource,
            injectionTime: .atDocumentStart,
            forMainFrameOnly: true
        )
        mainContentController.addUserScript(bootScript)
        mainBootScript = bootScript
        if let draft = restartDraft {
            mainContentController.addUserScript(WKUserScript(
                source: "window.__chiasmaReloadComposer = " + jsonStringLiteral(draft),
                injectionTime: .atDocumentStart, forMainFrameOnly: true
            ))
        }
        mainContentController.addScriptMessageHandler(self, contentWorld: .page, name: "chiasmaUpdate")
        mainContentController.add(self, name: "agentKanbanNativeBrowser")
        mainConfig.userContentController = mainContentController

        webView = WKWebView(frame: window.contentView!.bounds, configuration: mainConfig)
        webView.autoresizingMask = [.width, .height]
        webView.uiDelegate = self
        webView.navigationDelegate = self

        // 2. Child Native Browser WebView (Persistent DataStore so cookies/auth persist across launches)
        let browserConfig = WKWebViewConfiguration()
        browserConfig.websiteDataStore = WKWebsiteDataStore.default()
        browserConfig.preferences.setValue(true, forKey: "developerExtrasEnabled")
        let childController = WKUserContentController()
        let helperJs = """
        window.__agentKanbanAutofill = function(username, password, otp) {
            const setNativeValue = (el, val) => {
                if (!el || !val) return false;
                const setter = Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, 'value')?.set;
                if (setter) setter.call(el, val);
                else el.value = val;
                el.dispatchEvent(new Event('input', { bubbles: true }));
                el.dispatchEvent(new Event('change', { bubbles: true }));
                return true;
            };
            const userInputs = Array.from(document.querySelectorAll('input[type="email"], input[autocomplete="username"], input[name*="user"], input[name*="login"], input[name*="email"], input[type="text"]'));
            const passInputs = Array.from(document.querySelectorAll('input[type="password"]'));
            const otpInputs = Array.from(document.querySelectorAll('input[autocomplete="one-time-code"], input[name*="otp"], input[name*="totp"], input[name*="code"]'));
            if (username && userInputs[0]) setNativeValue(userInputs[0], username);
            if (password && passInputs[0]) setNativeValue(passInputs[0], password);
            if (otp && otpInputs[0]) setNativeValue(otpInputs[0], otp);
            return true;
        };
        """
        childController.addUserScript(
            WKUserScript(source: helperJs, injectionTime: .atDocumentEnd, forMainFrameOnly: false)
        )
        let designModeJs = """
        (() => {
            if (window.__chiasmaDesignModeInit) return;
            window.__chiasmaDesignModeInit = true;
            let active = false, box = null, label = null;
            const ensureOverlay = () => {
                if (!box) {
                    box = document.createElement('div');
                    box.style.cssText = 'position:fixed;pointer-events:none;z-index:2147483646;border:1.5px solid #60a5fa;background:rgba(96,165,250,0.14);border-radius:3px;display:none;box-sizing:border-box;';
                    document.documentElement.appendChild(box);
                }
                if (!label) {
                    label = document.createElement('div');
                    label.style.cssText = 'position:fixed;pointer-events:none;z-index:2147483647;background:#111318;color:#f4f4f6;border:1px solid rgba(96,165,250,0.6);border-radius:4px;padding:2px 6px;font:11px/1.3 -apple-system,monospace;display:none;white-space:nowrap;';
                    document.documentElement.appendChild(label);
                }
            };
            const buildSelector = (el) => {
                if (!el || el.nodeType !== 1) return '';
                if (el.id) return '#' + CSS.escape(el.id);
                const parts = [];
                let cur = el;
                while (cur && cur.nodeType === 1 && cur.tagName !== 'HTML' && parts.length < 4) {
                    let part = cur.tagName.toLowerCase();
                    if (cur.id) { parts.unshift('#' + CSS.escape(cur.id)); break; }
                    const cls = typeof cur.className === 'string' ? cur.className.trim().split(/\\s+/).filter(Boolean).slice(0, 2) : [];
                    if (cls.length) part += '.' + cls.map(c => CSS.escape(c)).join('.');
                    parts.unshift(part);
                    cur = cur.parentElement;
                }
                return parts.join(' > ');
            };
            document.addEventListener('mousemove', (ev) => {
                if (!active) return;
                const el = document.elementFromPoint(ev.clientX, ev.clientY);
                if (!el || el === box || el === label) return;
                ensureOverlay();
                const r = el.getBoundingClientRect();
                box.style.display = 'block'; box.style.left = r.left + 'px'; box.style.top = r.top + 'px';
                box.style.width = Math.max(2, r.width) + 'px'; box.style.height = Math.max(2, r.height) + 'px';
                label.textContent = buildSelector(el) + ' (' + Math.round(r.width) + 'x' + Math.round(r.height) + ')';
                label.style.display = 'block';
                label.style.left = Math.max(4, Math.min(window.innerWidth - 220, r.left)) + 'px';
                label.style.top = (r.top > 24 ? r.top - 22 : r.bottom + 4) + 'px';
            }, true);
            document.addEventListener('click', (ev) => {
                if (!active) return;
                ev.preventDefault(); ev.stopPropagation();
                const el = document.elementFromPoint(ev.clientX, ev.clientY);
                if (!el || el === box || el === label) return;
                const r = el.getBoundingClientRect();
                const cs = window.getComputedStyle(el);
                const keys = ['display','position','flexDirection','justifyContent','alignItems','gap','width','height','padding','margin','color','backgroundColor','border','borderRadius','fontSize','fontWeight'];
                const computedStyles = {};
                for (const k of keys) { if (cs[k]) computedStyles[k] = cs[k]; }
                const payload = {
                    selector: buildSelector(el),
                    tagName: el.tagName.toLowerCase(),
                    rect: { x: Math.round(r.left), y: Math.round(r.top), width: Math.round(r.width), height: Math.round(r.height) },
                    outerHtml: (el.outerHTML || '').slice(0, 1200),
                    innerText: (el.innerText || '').trim().slice(0, 160),
                    computedStyles,
                    url: window.location.href
                };
                window.__chiasmaSetDesignMode(false);
                window.webkit?.messageHandlers?.agentKanbanChildBrowser?.postMessage({ action: 'elementPicked', payload });
            }, true);
            window.__chiasmaSetDesignMode = (enabled) => {
                active = Boolean(enabled);
                document.documentElement.style.cursor = active ? 'crosshair' : '';
                if (!active) { if (box) box.style.display = 'none'; if (label) label.style.display = 'none'; }
            };
        })();
        """
        childController.addUserScript(
            WKUserScript(source: designModeJs, injectionTime: .atDocumentEnd, forMainFrameOnly: true)
        )
        childController.add(self, name: "agentKanbanChildBrowser")
        browserConfig.userContentController = childController

        browserWebView = WKWebView(frame: .zero, configuration: browserConfig)
        browserWebView.uiDelegate = self
        browserWebView.navigationDelegate = self
        browserWebView.isHidden = true
        browserWebView.customUserAgent = "Mozilla/5.0 (Macintosh; Intel Mac OS X 14_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15"

        window.contentView?.addSubview(webView)
        window.contentView?.addSubview(browserWebView, positioned: .above, relativeTo: webView)
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)

        if let startUrl = URL(string: "chiasma://app/index.html") {
            appendDebugLog("Loading chiasma://app/index.html")
            webView.load(URLRequest(url: startUrl))
            startHotReloadWatcher()
        }
    }

    // MARK: - WKURLSchemeHandler (`chiasma://app/...`)
    private func buildBackendURL(from reqUrl: URL, port: Int) -> URL? {
        if var comps = URLComponents(url: reqUrl, resolvingAgainstBaseURL: false) {
            comps.scheme = "http"
            comps.host = "127.0.0.1"
            comps.port = port
            comps.fragment = nil
            if comps.percentEncodedPath.isEmpty || comps.percentEncodedPath == "/" {
                comps.percentEncodedPath = "/index.html"
            }
            if let url = comps.url {
                return url
            }
        }
        var fallback = URLComponents()
        fallback.scheme = "http"
        fallback.host = "127.0.0.1"
        fallback.port = port
        fallback.path = reqUrl.path.isEmpty || reqUrl.path == "/" ? "/index.html" : reqUrl.path
        fallback.query = reqUrl.query
        return fallback.url
    }

    private func isSchemeTaskActive(token: UInt64) -> Bool {
        tasksLock.lock()
        let active = activeSchemeTasks[token] != nil
        tasksLock.unlock()
        return active
    }

    private func forwardSchemeRequest(
        token: UInt64,
        reqUrl: URL,
        method: String,
        contentType: String?,
        bodyData: Data,
        attempt: Int,
        maxAttempts: Int
    ) {
        guard isSchemeTaskActive(token: token) else { return }

        let (port, tokenHeader) = currentBackendConnection()
        guard let httpUrl = buildBackendURL(from: reqUrl, port: port) else {
            let errJson = Data("{\"status\":\"error\",\"error\":\"Invalid backend request URL\"}".utf8)
            finishSchemeTask(token: token, url: reqUrl, status: 503, mime: "application/json; charset=utf-8", data: errJson)
            return
        }

        var req = URLRequest(url: httpUrl, timeoutInterval: 45.0)
        req.httpMethod = method
        req.setValue(tokenHeader, forHTTPHeaderField: "X-Chiasma-Token")
        if !bodyData.isEmpty {
            req.httpBody = bodyData
            req.setValue(contentType ?? "application/json", forHTTPHeaderField: "Content-Type")
        }

        let dataTask = backendURLSession.dataTask(with: req) { [weak self] data, response, error in
            guard let self = self else { return }
            self.tasksLock.lock()
            self.forwardedRequests.removeValue(forKey: token)
            let stillActive = self.activeSchemeTasks[token] != nil
            self.tasksLock.unlock()
            guard stillActive else { return }

            if error == nil, let data = data {
                var respStatus = 200
                var respMime = "application/json; charset=utf-8"
                if let hr = response as? HTTPURLResponse {
                    respStatus = hr.statusCode
                    respMime = hr.value(forHTTPHeaderField: "Content-Type") ?? respMime
                }
                self.finishSchemeTask(token: token, url: reqUrl, status: respStatus, mime: respMime, data: data)
                return
            }

            if let urlErr = error as? URLError, urlErr.code == .cancelled {
                return
            }

            if attempt + 1 < maxAttempts {
                self.backendQueue.async { [weak self] in
                    guard let self = self, self.isSchemeTaskActive(token: token) else { return }
                    self.ensureBackendServerRunning()
                    self.backendQueue.asyncAfter(deadline: .now() + 0.2) { [weak self] in
                        guard let self = self, self.isSchemeTaskActive(token: token) else { return }
                        self.forwardSchemeRequest(
                            token: token,
                            reqUrl: reqUrl,
                            method: method,
                            contentType: contentType,
                            bodyData: bodyData,
                            attempt: attempt + 1,
                            maxAttempts: maxAttempts
                        )
                    }
                }
                return
            }

            let errJson = Data("{\"status\":\"error\",\"error\":\"Chiasma backend daemon is unavailable\"}".utf8)
            self.finishSchemeTask(
                token: token,
                url: reqUrl,
                status: 503,
                mime: "application/json; charset=utf-8",
                data: errJson
            )
        }

        tasksLock.lock()
        let canStart = activeSchemeTasks[token] != nil
        if canStart {
            forwardedRequests[token] = dataTask
        }
        tasksLock.unlock()

        if canStart {
            dataTask.resume()
        } else {
            dataTask.cancel()
        }
    }

    func webView(_ webView: WKWebView, start urlSchemeTask: WKURLSchemeTask) {
        let taskObjId = ObjectIdentifier(urlSchemeTask)
        tasksLock.lock()
        nextSchemeTaskToken &+= 1
        let token = nextSchemeTaskToken
        let supersededToken = activeSchemeTokens[taskObjId]
        let supersededRequest = supersededToken.flatMap { forwardedRequests.removeValue(forKey: $0) }
        if let oldTok = supersededToken {
            activeSchemeTasks.removeValue(forKey: oldTok)
        }
        activeSchemeTokens[taskObjId] = token
        activeSchemeTasks[token] = urlSchemeTask
        tasksLock.unlock()
        supersededRequest?.cancel()

        guard let reqUrl = urlSchemeTask.request.url else {
            tasksLock.lock()
            if activeSchemeTokens[taskObjId] == token {
                activeSchemeTokens.removeValue(forKey: taskObjId)
            }
            activeSchemeTasks.removeValue(forKey: token)
            tasksLock.unlock()
            return
        }

        let path = reqUrl.path.isEmpty || reqUrl.path == "/" ? "/index.html" : reqUrl.path
        let method = urlSchemeTask.request.httpMethod ?? "GET"
        let bodyData = urlSchemeTask.request.httpBody ?? Data()

        // 1. Static UI Assets from `distRoot` (bundle Resources/dist or repo dist/)
        if path == "/index.html" || path == "/bundle.js" || path == "/bundle.css" {
            let fileName = String(path.dropFirst())
            let fileUrl = distRoot.appendingPathComponent(fileName)
            let fallbackUrl = repoRoot.appendingPathComponent(fileName)
            let data = (try? Data(contentsOf: fileUrl)) ?? (try? Data(contentsOf: fallbackUrl)) ?? Data()
            let mime: String
            if path.hasSuffix(".html") {
                mime = "text/html; charset=utf-8"
            } else if path.hasSuffix(".js") {
                mime = "application/javascript; charset=utf-8"
            } else {
                mime = "text/css; charset=utf-8"
            }
            let status = data.isEmpty ? 404 : 200
            appendDebugLog("Served static \(path) (\(data.count) bytes, status=\(status))")
            finishSchemeTask(token: token, url: reqUrl, status: status, mime: mime, data: data)
            return
        }

        // 2. Backend `/api/...` or `/mcp` requests: forward to persistent 127.0.0.1:43110 daemon with X-Chiasma-Token
        if path == "/api/browser/action", !bodyData.isEmpty,
           let jsonObj = try? JSONSerialization.jsonObject(with: bodyData) as? [String: Any] {
            let actType = jsonObj["action_type"] as? String ?? ""
            let targetLit = jsonStringLiteral(jsonObj["target"] as? String ?? jsonObj["selector"] as? String ?? "body")
            let valLit = jsonStringLiteral(jsonObj["value"] as? String ?? "")
            DispatchQueue.main.async { [weak self] in
                guard let self = self, let bwv = self.browserWebView else { return }
                if actType == "click" {
                    let js = """
                    (() => {
                        const target = \(targetLit);
                        const el = document.querySelector(target) || Array.from(document.querySelectorAll('button, a, [role="button"], input[type="submit"]')).find(e => (e.textContent || '').includes(target));
                        if (el) { el.click(); return true; }
                        return false;
                    })();
                    """
                    bwv.evaluateJavaScript(js, completionHandler: nil)
                } else if actType == "fill" || actType == "type" {
                    let js = """
                    (() => {
                        const target = \(targetLit);
                        const val = \(valLit);
                        const el = document.querySelector(target) || document.querySelector('input, textarea');
                        if (el) {
                            el.focus();
                            el.value = val;
                            el.dispatchEvent(new Event('input', { bubbles: true }));
                            el.dispatchEvent(new Event('change', { bubbles: true }));
                            return true;
                        }
                        return false;
                    })();
                    """
                    bwv.evaluateJavaScript(js, completionHandler: nil)
                } else if actType == "navigate", let uStr = jsonObj["url"] as? String, let u = URL(string: uStr),
                          u.scheme == "http" || u.scheme == "https" {
                    self.lastLoadedBrowserUrl = uStr
                    bwv.load(URLRequest(url: u))
                }
            }
        }

        let maxAttempts = method == "GET" || method == "HEAD" ? 3 : 1
        let contentType = urlSchemeTask.request.value(forHTTPHeaderField: "Content-Type")
        forwardSchemeRequest(
            token: token,
            reqUrl: reqUrl,
            method: method,
            contentType: contentType,
            bodyData: bodyData,
            attempt: 0,
            maxAttempts: maxAttempts
        )
    }

    func webView(_ webView: WKWebView, stop urlSchemeTask: WKURLSchemeTask) {
        let taskObjId = ObjectIdentifier(urlSchemeTask)
        tasksLock.lock()
        let token = activeSchemeTokens.removeValue(forKey: taskObjId)
        if let token = token {
            activeSchemeTasks.removeValue(forKey: token)
        }
        let forwarded = token.flatMap { forwardedRequests.removeValue(forKey: $0) }
        tasksLock.unlock()
        forwarded?.cancel()
    }

    func finishSchemeTask(token: UInt64, url: URL, status: Int, mime: String, data: Data) {
        let completeOnMain = { [weak self] in
            guard let self = self else { return }
            self.tasksLock.lock()
            guard let task = self.activeSchemeTasks.removeValue(forKey: token) else {
                self.tasksLock.unlock()
                return
            }
            let objId = ObjectIdentifier(task)
            if self.activeSchemeTokens[objId] == token {
                self.activeSchemeTokens.removeValue(forKey: objId)
            }
            self.forwardedRequests.removeValue(forKey: token)
            self.tasksLock.unlock()

            let headers: [String: String] = [
                "Content-Type": mime,
                "Content-Length": "\(data.count)",
                "Access-Control-Allow-Origin": "*",
                "Cache-Control": "no-store"
            ]
            if let resp = HTTPURLResponse(url: url, statusCode: status, httpVersion: "HTTP/1.1", headerFields: headers) {
                task.didReceive(resp)
                task.didReceive(data)
                task.didFinish()
            }
        }
        if Thread.isMainThread {
            completeOnMain()
        } else {
            DispatchQueue.main.async(execute: completeOnMain)
        }
    }

    func setupMainMenu() {
        let mainMenu = NSMenu()

        let appMenuItem = NSMenuItem()
        mainMenu.addItem(appMenuItem)
        let appMenu = NSMenu(title: "Chiasma")
        appMenuItem.submenu = appMenu

        appMenu.addItem(withTitle: "Chiasma について", action: #selector(NSApplication.orderFrontStandardAboutPanel(_:)), keyEquivalent: "")
        appMenu.addItem(NSMenuItem.separator())
        let prefsItem = NSMenuItem(title: "設定...", action: #selector(triggerSettingsMenu), keyEquivalent: ",")
        prefsItem.target = self
        appMenu.addItem(prefsItem)
        appMenu.addItem(NSMenuItem.separator())
        appMenu.addItem(withTitle: "Chiasma を隠す", action: #selector(NSApplication.hide(_:)), keyEquivalent: "h")
        let hideOthers = appMenu.addItem(withTitle: "ほかを隠す", action: #selector(NSApplication.hideOtherApplications(_:)), keyEquivalent: "h")
        hideOthers.keyEquivalentModifierMask = [.command, .option]
        appMenu.addItem(withTitle: "すべてを表示", action: #selector(NSApplication.unhideAllApplications(_:)), keyEquivalent: "")
        appMenu.addItem(NSMenuItem.separator())
        appMenu.addItem(withTitle: "Chiasma を終了", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")

        let fileMenuItem = NSMenuItem()
        mainMenu.addItem(fileMenuItem)
        let fileMenu = NSMenu(title: "ワークスペース")
        fileMenuItem.submenu = fileMenu

        let newSessionItem = NSMenuItem(title: "新規エージェントセッション", action: #selector(triggerNewSessionMenu), keyEquivalent: "n")
        newSessionItem.target = self
        fileMenu.addItem(newSessionItem)

        let cmdPaletteItem = NSMenuItem(title: "コマンドパレット...", action: #selector(triggerCommandPaletteMenu), keyEquivalent: "k")
        cmdPaletteItem.target = self
        fileMenu.addItem(cmdPaletteItem)

        let newBrowserTabItem = NSMenuItem(title: "新しいブラウザタブ", action: #selector(triggerNewBrowserTabMenu), keyEquivalent: "t")
        newBrowserTabItem.target = self
        fileMenu.addItem(newBrowserTabItem)

        fileMenu.addItem(NSMenuItem.separator())
        fileMenu.addItem(withTitle: "ウィンドウを閉じる", action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")

        let editMenuItem = NSMenuItem()
        mainMenu.addItem(editMenuItem)
        let editMenu = NSMenu(title: "編集")
        editMenuItem.submenu = editMenu

        editMenu.addItem(withTitle: "取り消す", action: Selector(("undo:")), keyEquivalent: "z")
        editMenu.addItem(withTitle: "やり直す", action: Selector(("redo:")), keyEquivalent: "Z")
        editMenu.addItem(NSMenuItem.separator())
        editMenu.addItem(withTitle: "カット", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        editMenu.addItem(withTitle: "コピー", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        let pasteItem = editMenu.addItem(withTitle: "ペースト", action: #selector(triggerPasteMenu), keyEquivalent: "v")
        pasteItem.target = self
        editMenu.addItem(withTitle: "すべてを選択", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")

        let viewMenuItem = NSMenuItem()
        mainMenu.addItem(viewMenuItem)
        let viewMenu = NSMenu(title: "表示・ブラウザー")
        viewMenuItem.submenu = viewMenu

        let toggleLeftItem = NSMenuItem(title: "左サイドバーの表示切替", action: #selector(triggerToggleLeftMenu), keyEquivalent: "b")
        toggleLeftItem.target = self
        viewMenu.addItem(toggleLeftItem)

        let toggleRightItem = NSMenuItem(title: "右ワークスペースドックの表示切替", action: #selector(triggerToggleRightMenu), keyEquivalent: "j")
        toggleRightItem.target = self
        viewMenu.addItem(toggleRightItem)

        viewMenu.addItem(NSMenuItem.separator())

        let autofillItem = NSMenuItem(title: "1Password 自動入力 (Touch ID / OTP)", action: #selector(triggerOnePasswordAutofillMenu), keyEquivalent: "\\")
        autofillItem.target = self
        viewMenu.addItem(autofillItem)

        let reloadItem = NSMenuItem(title: "再読み込み (UI ホットリロード)", action: #selector(triggerReloadMenu), keyEquivalent: "r")
        reloadItem.target = self
        viewMenu.addItem(reloadItem)

        let fullHotReloadItem = NSMenuItem(title: "フル・ホットリロード (UI + Rust デーモン再起動)", action: #selector(triggerFullHotReloadMenu), keyEquivalent: "R")
        fullHotReloadItem.target = self
        viewMenu.addItem(fullHotReloadItem)

        NSApp.mainMenu = mainMenu
    }

    @objc func triggerSettingsMenu() {
        webView.evaluateJavaScript("window.__chiasmaMenuAction && window.__chiasmaMenuAction('settings');", completionHandler: nil)
    }

    @objc func triggerNewSessionMenu() {
        webView.evaluateJavaScript("window.__chiasmaMenuAction && window.__chiasmaMenuAction('new_session');", completionHandler: nil)
    }

    @objc func triggerCommandPaletteMenu() {
        webView.evaluateJavaScript("window.__chiasmaMenuAction && window.__chiasmaMenuAction('command_palette');", completionHandler: nil)
    }

    @objc func triggerNewBrowserTabMenu() {
        webView.evaluateJavaScript("window.__chiasmaMenuAction && window.__chiasmaMenuAction('new_browser_tab');", completionHandler: nil)
    }

    @objc func triggerToggleLeftMenu() {
        webView.evaluateJavaScript("window.__chiasmaMenuAction && window.__chiasmaMenuAction('toggle_left_sidebar');", completionHandler: nil)
    }

    @objc func triggerToggleRightMenu() {
        webView.evaluateJavaScript("window.__chiasmaMenuAction && window.__chiasmaMenuAction('toggle_right_dock');", completionHandler: nil)
    }

    @objc func triggerOnePasswordAutofillMenu() {
        webView.evaluateJavaScript("window.__chiasmaMenuAction && window.__chiasmaMenuAction('onepassword_autofill');", completionHandler: nil)
    }

    @objc func triggerReloadMenu() {
        if !browserWebView.isHidden {
            browserWebView.reload()
        } else {
            triggerStatePreservingWebViewReload(reason: "UI 手動リロード (⌘R)")
        }
    }

    @objc func triggerFullHotReloadMenu() {
        watcherQueue.async { [weak self] in
            self?.performFullHotReloadOnWatcherQueue()
        }
    }

    @objc func triggerPasteMenu() {
        pasteClipboardImages(fallbackToText: true)
    }

    func pasteClipboardImages(fallbackToText: Bool) {
        let pasteText = {
            if fallbackToText {
                NSApp.sendAction(#selector(NSText.paste(_:)), to: nil, from: nil)
            }
        }
        // Never read or send the clipboard to the embedded browser or non-composer inputs.
        guard let responder = window.firstResponder as? NSView,
              responder === webView || responder.isDescendant(of: webView) else {
            pasteText()
            return
        }
        webView.evaluateJavaScript("!!document.activeElement?.matches('.codex-prompt-input:not(:disabled)')") { [weak self] focused, _ in
            guard let self = self, focused as? Bool == true else {
                pasteText()
                return
            }
            let payload = clipboardImagePayload(from: .general)
            guard payload["error"] != nil || !(payload["images"] as? [[String: String]] ?? []).isEmpty,
                  let data = try? JSONSerialization.data(withJSONObject: payload),
                  let json = String(data: data, encoding: .utf8) else {
                pasteText()
                return
            }
            self.webView.evaluateJavaScript("""
                (() => {
                    const input = document.activeElement;
                    if (!input?.matches('.codex-prompt-input:not(:disabled)')) return false;
                    input.dispatchEvent(new CustomEvent('chiasma-clipboard-images', { bubbles: true, detail: \(json) }));
                    return true;
                })()
                """, completionHandler: nil)
        }
    }

    func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
        if message.name == "agentKanbanNativeBrowser", let dict = message.body as? [String: Any] {
            let action = dict["action"] as? String ?? ""
            switch action {
            case "pasteClipboardImages":
                if message.webView === webView && message.frameInfo.isMainFrame {
                    DispatchQueue.main.async { [weak self] in
                        self?.pasteClipboardImages(fallbackToText: false)
                    }
                }
            case "jsError":
                let errMsg = dict["message"] as? String ?? "unknown"
                appendDebugLog("JS ERROR: \(errMsg)")
            case "startWindowDrag":
                if let currentEvent = NSApp.currentEvent {
                    window.performDrag(with: currentEvent)
                }
            case "kvPersist":
                if let kv = dict["data"] as? [String: String],
                   let encoded = try? JSONSerialization.data(withJSONObject: kv, options: []) {
                    let targetUrl = self.kvStoreUrl
                    watcherQueue.async {
                        try? FileManager.default.createDirectory(
                            at: targetUrl.deletingLastPathComponent(),
                            withIntermediateDirectories: true
                        )
                        try? encoded.write(to: targetUrl, options: .atomic)
                    }
                }
            case "takeSnapshot":
                let snapConfig = WKSnapshotConfiguration()
                browserWebView.takeSnapshot(with: snapConfig) { [weak self] image, err in
                    guard let self = self else { return }
                    var dataUrl = ""
                    if let img = image,
                       let tiff = img.tiffRepresentation,
                       let rep = NSBitmapImageRep(data: tiff),
                       let jpeg = rep.representation(using: .jpeg, properties: [.compressionFactor: 0.78]) {
                        dataUrl = "data:image/jpeg;base64," + jpeg.base64EncodedString()
                    }
                    let payload: [String: Any] = [
                        "dataUrl": dataUrl,
                        "url": self.browserWebView.url?.absoluteString ?? "",
                        "title": self.browserWebView.title ?? "",
                        "error": err?.localizedDescription ?? ""
                    ]
                    let lit = jsonStringLiteral(payload)
                    DispatchQueue.main.async {
                        self.webView?.evaluateJavaScript(
                            "window.__onNativeBrowserSnapshot && window.__onNativeBrowserSnapshot(\(lit));",
                            completionHandler: nil
                        )
                    }
                }
            case "triggerHotReload":
                let target = dict["target"] as? String ?? "all"
                watcherQueue.async { [weak self] in
                    guard let self = self else { return }
                    if target == "frontend" {
                        self.emitHotReloadEvent(kind: "frontend_building", message: "UI バンドルを更新中 (esbuild)...")
                        let (ok, ms) = self.performFrontendRebuildOnWatcherQueue()
                        if ok {
                            self.triggerStatePreservingWebViewReload(reason: "UI ホットリロード完了 (\(ms)ms)")
                        } else {
                            self.emitHotReloadEvent(kind: "frontend_error", message: "UI バンドルを更新できませんでした")
                        }
                    } else if target == "rust" {
                        guard !isPackagedApp() else {
                            self.emitHotReloadEvent(kind: "rust_error", message: "Rust の変更にはアプリの再ビルドと再起動が必要です")
                            return
                        }
                        self.emitHotReloadEvent(kind: "rust_building", message: "Rust バックエンドを再ビルド＆ホットスワップ中...")
                        if self.performRustRebuildOnWatcherQueue() {
                            self.pendingRustSwap = false
                            self.restartBackendServer(reason: "UI Triggered Rust Swap")
                        } else {
                            self.emitHotReloadEvent(kind: "rust_error", message: "Rust ビルドエラー")
                        }
                    } else {
                        self.performFullHotReloadOnWatcherQueue()
                    }
                }
            case "restartBackendDaemon":
                restartBackendServer(reason: "UI Manual Daemon Swap")
            case "syncBounds":
                let visible = dict["visible"] as? Bool ?? false
                if !visible {
                    browserWebView.isHidden = true
                    return
                }
                guard let contentView = window.contentView else { return }
                let cssX = CGFloat(dict["x"] as? Double ?? 0)
                let cssY = CGFloat(dict["y"] as? Double ?? 0)
                let cssW = CGFloat(dict["width"] as? Double ?? 0)
                let cssH = CGFloat(dict["height"] as? Double ?? 0)
                if cssW < 50 || cssH < 50 {
                    browserWebView.isHidden = true
                    return
                }
                let flippedY = contentView.bounds.height - cssY - cssH
                let newFrame = NSRect(x: cssX, y: max(0, flippedY), width: cssW, height: cssH)
                if browserWebView.frame != newFrame {
                    browserWebView.frame = newFrame
                }
                if browserWebView.isHidden {
                    browserWebView.isHidden = false
                }
                if let urlStr = dict["url"] as? String, !urlStr.isEmpty, urlStr != lastLoadedBrowserUrl {
                    if let u = URL(string: urlStr), u.scheme == "http" || u.scheme == "https" {
                        lastLoadedBrowserUrl = urlStr
                        browserWebView.load(URLRequest(url: u))
                    }
                }
            case "navigate":
                if let urlStr = dict["url"] as? String, let u = URL(string: urlStr),
                   u.scheme == "http" || u.scheme == "https" {
                    lastLoadedBrowserUrl = urlStr
                    browserWebView.load(URLRequest(url: u))
                }
            case "reload":
                browserWebView.reload()
            case "back":
                if browserWebView.canGoBack {
                    browserWebView.goBack()
                }
            case "forward":
                if browserWebView.canGoForward {
                    browserWebView.goForward()
                }
            case "zoom":
                let z = CGFloat(dict["zoom"] as? Double ?? 100.0)
                browserWebView.pageZoom = max(0.5, min(2.5, z / 100.0))
            case "find":
                if let q = dict["query"] as? String, !q.isEmpty {
                    let qLit = jsonStringLiteral(q)
                    browserWebView.evaluateJavaScript("window.find(\(qLit), false, false, true)", completionHandler: nil)
                }
            case "autofill":
                let uLit = jsonStringLiteral(dict["username"] as? String ?? "")
                let pLit = jsonStringLiteral(dict["password"] as? String ?? "")
                let otpLit = jsonStringLiteral(dict["otp"] as? String ?? "")
                browserWebView.evaluateJavaScript("window.__agentKanbanAutofill && window.__agentKanbanAutofill(\(uLit), \(pLit), \(otpLit))", completionHandler: nil)
            case "clearData":
                let types = WKWebsiteDataStore.allWebsiteDataTypes()
                browserWebView.configuration.websiteDataStore.removeData(ofTypes: types, modifiedSince: Date(timeIntervalSince1970: 0)) {}
            case "setDesignMode":
                let enabled = dict["enabled"] as? Bool ?? false
                browserWebView.evaluateJavaScript("window.__chiasmaSetDesignMode && window.__chiasmaSetDesignMode(\(enabled));", completionHandler: nil)
            default:
                break
            }
        } else if message.name == "agentKanbanChildBrowser", let dict = message.body as? [String: Any] {
            let action = dict["action"] as? String ?? ""
            if action == "elementPicked", var payload = dict["payload"] as? [String: Any] {
                let snapConfig = WKSnapshotConfiguration()
                if let rect = payload["rect"] as? [String: Any],
                   let rx = rect["x"] as? Double, let ry = rect["y"] as? Double,
                   let rw = rect["width"] as? Double, let rh = rect["height"] as? Double,
                   rw >= 8, rh >= 8 {
                    let bounds = browserWebView.bounds
                    let clampedX = max(0, min(bounds.width - 8, CGFloat(rx)))
                    let clampedY = max(0, min(bounds.height - 8, CGFloat(ry)))
                    let clampedW = min(bounds.width - clampedX, max(8, CGFloat(rw)))
                    let clampedH = min(bounds.height - clampedY, max(8, CGFloat(rh)))
                    snapConfig.rect = CGRect(x: clampedX, y: clampedY, width: clampedW, height: clampedH)
                }
                browserWebView.takeSnapshot(with: snapConfig) { [weak self] image, _ in
                    guard let self = self else { return }
                    if let img = image,
                       let tiff = img.tiffRepresentation,
                       let rep = NSBitmapImageRep(data: tiff),
                       let jpeg = rep.representation(using: .jpeg, properties: [.compressionFactor: 0.8]) {
                        payload["screenshotDataUrl"] = "data:image/jpeg;base64," + jpeg.base64EncodedString()
                    }
                    let lit = jsonStringLiteral(payload)
                    DispatchQueue.main.async {
                        self.webView?.evaluateJavaScript(
                            "window.__onChiasmaElementPicked && window.__onChiasmaElementPicked(\(lit));",
                            completionHandler: nil
                        )
                    }
                }
            }
        }
    }

    func webView(_ webView: WKWebView, decidePolicyFor navigationAction: WKNavigationAction, decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
        guard let url = navigationAction.request.url else {
            decisionHandler(.allow)
            return
        }
        let scheme = (url.scheme ?? "").lowercased()
        if webView == self.webView {
            if scheme == "chiasma" || scheme == "about" {
                decisionHandler(.allow)
                return
            }
            if scheme == "http" || scheme == "https" {
                NSWorkspace.shared.open(url)
            }
            decisionHandler(.cancel)
            return
        }
        // Child browserWebView: permit web protocols only
        if scheme == "http" || scheme == "https" || scheme == "about" || scheme == "blob" {
            decisionHandler(.allow)
            return
        }
        decisionHandler(.cancel)
    }

    func webView(_ webView: WKWebView, runJavaScriptAlertPanelWithMessage message: String, initiatedByFrame frame: WKFrameInfo, completionHandler: @escaping () -> Void) {
        let alert = NSAlert()
        alert.messageText = "Chiasma"
        alert.informativeText = message
        alert.addButton(withTitle: "OK")
        alert.runModal()
        completionHandler()
    }

    func webView(_ webView: WKWebView, runJavaScriptConfirmPanelWithMessage message: String, initiatedByFrame frame: WKFrameInfo, completionHandler: @escaping (Bool) -> Void) {
        let alert = NSAlert()
        alert.messageText = "Chiasma"
        alert.informativeText = message
        alert.addButton(withTitle: "OK")
        alert.addButton(withTitle: "キャンセル")
        completionHandler(alert.runModal() == .alertFirstButtonReturn)
    }

    func webView(_ webView: WKWebView, runOpenPanelWith parameters: WKOpenPanelParameters, initiatedByFrame frame: WKFrameInfo, completionHandler: @escaping ([URL]?) -> Void) {
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = parameters.allowsMultipleSelection
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.beginSheetModal(for: self.window) { response in
            completionHandler(response == .OK ? panel.urls : nil)
        }
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        if webView == self.webView {
            appendDebugLog("Main WebView didFinish navigation url=\(webView.url?.absoluteString ?? "")")
            webView.evaluateJavaScript("document.getElementById('root')?.innerHTML.length || 0") { res, err in
                appendDebugLog("React #root innerHTML length = \(res ?? "nil") err=\(String(describing: err))")
            }
            if restartDraft != nil || lastHotReloadBanner != nil, let bootScript = mainBootScript {
                restartDraft = nil
                let controller = webView.configuration.userContentController
                controller.removeAllUserScripts()
                controller.addUserScript(bootScript)
            }
            if let banner = self.lastHotReloadBanner {
                self.lastHotReloadBanner = nil
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.18) { [weak self] in
                    self?.emitHotReloadEvent(
                        kind: "frontend_reloaded",
                        message: banner,
                        extra: ["pid": self?.currentBackendPid() ?? 0]
                    )
                }
            }
            attemptWebViewReload()
        } else if webView == browserWebView {
            let currentUrl = browserWebView.url?.absoluteString ?? ""
            let currentTitle = browserWebView.title ?? ""
            if !currentUrl.isEmpty {
                lastLoadedBrowserUrl = currentUrl
            }
            let lit = jsonStringLiteral(["url": currentUrl, "title": currentTitle])
            let js = "window.__onNativeBrowserStateUpdate && window.__onNativeBrowserStateUpdate(\(lit));"
            self.webView.evaluateJavaScript(js, completionHandler: nil)
        }
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        appendDebugLog("didFailProvisionalNavigation webView=\(webView == self.webView ? "main" : "browser") error=\(error.localizedDescription)")
        if webView == self.webView {
            self.lastHotReloadBanner = nil
            self.attemptWebViewReload()
        }
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        appendDebugLog("didFail navigation webView=\(webView == self.webView ? "main" : "browser") error=\(error.localizedDescription)")
        if webView == self.webView {
            self.lastHotReloadBanner = nil
            self.attemptWebViewReload()
        }
    }

    func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration, for navigationAction: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? {
        if navigationAction.targetFrame == nil, let url = navigationAction.request.url,
           let s = url.scheme?.lowercased(), s == "http" || s == "https" {
            webView.load(URLRequest(url: url))
        }
        return nil
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard let webView = webView else { return .terminateNow }
        var replied = false
        let finish = {
            guard !replied else { return }
            replied = true
            sender.reply(toApplicationShouldTerminate: true)
        }
        webView.callAsyncJavaScript(
            "await window.__flushChiasmaWorkspace?.(); return true;",
            arguments: [:],
            in: nil,
            in: .page
        ) { _ in finish() }
        DispatchQueue.main.asyncAfter(deadline: .now() + 3, execute: finish)
        return .terminateLater
    }

    func applicationWillTerminate(_ notification: Notification) {
        watcherTimer?.cancel()
        watcherTimer = nil
        terminateOwnedBackendServer(reason: "applicationWillTerminate", markTerminating: true)
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        return false
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        if !flag {
            window.makeKeyAndOrderFront(nil)
        }
        return true
    }
}

var updateDraft: [String: Any]?
if CommandLine.arguments.count == 3, CommandLine.arguments[1] == "--after-update",
   let parent = Int32(CommandLine.arguments[2]), parent > 1 {
    let data = FileHandle.standardInput.readDataToEndOfFile()
    updateDraft = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
    // The prior shell owns the bridge and must finish its normal quit sequence.
    while getppid() == parent { usleep(100_000) }
}

let app = NSApplication.shared
app.setActivationPolicy(.regular)
let delegate = AppDelegate()
delegate.restartDraft = updateDraft
updateDraft = nil
app.delegate = delegate
app.run()
