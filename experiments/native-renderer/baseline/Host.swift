import AppKit
import WebKit

final class Benchmark: NSObject, NSApplicationDelegate, WKScriptMessageHandler {
    let start = DispatchTime.now().uptimeNanoseconds
    let url: URL
    let image: URL
    var window: NSWindow?
    var view: WKWebView?

    init(url: URL, image: URL) {
        self.url = url
        self.image = image
    }

    func log(_ entry: [String: Any]) {
        var data = entry
        data["host_elapsed_ms"] = Double(DispatchTime.now().uptimeNanoseconds - start) / 1e6
        if let encoded = try? JSONSerialization.data(withJSONObject: data, options: [.sortedKeys]),
           let line = String(data: encoded, encoding: .utf8) {
            print(line)
            fflush(stdout)
        }
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        log(["phase": "app_start", "pid": Int(ProcessInfo.processInfo.processIdentifier)])
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.userContentController.add(self, name: "metrics")
        let size = NSRect(x: 0, y: 0, width: 1240, height: 710)
        let window = NSWindow(contentRect: size, styleMask: [.titled, .closable], backing: .buffered, defer: false)
        window.title = "Strata · Living Hero benchmark"
        let view = WKWebView(frame: size, configuration: config)
        self.view = view
        self.window = window
        window.contentView = view
        window.center()
        window.makeKeyAndOrderFront(nil)
        NSApplication.shared.activate(ignoringOtherApps: true)
        view.load(URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData))
        DispatchQueue.main.asyncAfter(deadline: .now() + 100) { [weak self] in
            self?.log(["phase": "error", "message": "Benchmark timed out"])
            NSApplication.shared.terminate(nil)
        }
    }

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        guard let body = message.body as? [String: Any], let phase = body["phase"] as? String else { return }
        if phase == "snapshot" {
            if let payload = body["png"] as? String, let data = Data(base64Encoded: payload) {
                do { try data.write(to: image, options: .atomic) }
                catch { log(["phase": "error", "message": error.localizedDescription]) }
            }
            return
        }
        log(body)
        if phase == "close_view" {
            controller.removeScriptMessageHandler(forName: "metrics")
            window?.close()
            window?.contentView = nil
            view = nil
            window = nil
            DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) { [weak self] in
                self?.log(["phase": "after_close_1500ms"])
                NSApplication.shared.terminate(nil)
            }
        }
        if phase == "error" { NSApplication.shared.terminate(nil) }
    }
}

let args = CommandLine.arguments
guard args.count == 3, let url = URL(string: args[1]), url.host == "127.0.0.1" else {
    fatalError("Usage: LivingHeroHost http://127.0.0.1:PORT/... snapshot.png")
}
let benchmark = Benchmark(url: url, image: URL(fileURLWithPath: args[2]))
let app = NSApplication.shared
app.setActivationPolicy(.regular)
app.delegate = benchmark
app.run()
