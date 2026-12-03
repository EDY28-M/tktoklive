// Valentina Companion — the 3D presenter as a floating macOS app.
//
// The character is not embedded in any web page: this borderless, transparent, always-on-top panel loads the same
// WebGL stage the browser uses (/stage?companion=1) from the local orchestrator, so it speaks and moves anywhere on
// the desktop while the billing demo runs in a separate real Chrome window. No page is overlaid on top of Chrome.
//
// Build: companion/build.sh   Run: open "companion/build/Valentina Companion.app"
import Cocoa
import WebKit

private let defaultStageURL = "http://127.0.0.1:7878/stage?companion=1&transparent=1&frame=medium"
private let configurationURL = "http://127.0.0.1:7878/config"
private let focusChromeURL = "http://127.0.0.1:7879/focus"

private let sizePresets: [(String, CGFloat)] = [
    ("Pequeño", 240),
    ("Mediano", 320),
    ("Grande", 420),
]

final class CompanionPanel: NSPanel {
    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }
}

/// The whole character surface is a drag handle: the avatar has no controls of its own, so dragging anywhere moves
/// the floating app. A click without dragging does nothing (audio is unlocked by the app configuration itself).
final class DragView: NSView {
    override var acceptsFirstResponder: Bool { true }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    override func mouseDown(with event: NSEvent) {
        window?.performDrag(with: event)
    }
}

final class CompanionController: NSObject, NSApplicationDelegate, WKNavigationDelegate, WKScriptMessageHandler {
    private var panel: CompanionPanel!
    private var webView: WKWebView!
    private var statusItem: NSStatusItem!
    private var voiceButton: NSButton!
    private var voiceMenu: NSMenuItem!
    private var voiceMuted = false
    private var reloadTimer: Timer?
    private var audioTimer: Timer?
    private var stageURL = defaultStageURL

    func applicationDidFinishLaunching(_ notification: Notification) {
        let identifier = Bundle.main.bundleIdentifier ?? "online.sistemavirtual.valentina.companion"
        let other = NSRunningApplication.runningApplications(withBundleIdentifier: identifier)
            .first { $0 != NSRunningApplication.current }
        if let other = other {
            other.activate(options: [.activateAllWindows])
            NSApp.terminate(nil)
            return
        }

        if let urlArgument = argumentValue("--url"), URL(string: urlArgument) != nil {
            stageURL = urlArgument
        }
        setupStatusItem()
        setupPanel()
        loadStage()
        // WebKit can throttle the page's JavaScript when the app is not active. Keep asking the stage to resume its
        // AudioContext from the native side so the voice never stays silent after the operator clicks in Chrome.
        audioTimer = Timer.scheduledTimer(withTimeInterval: 8.0, repeats: true) { [weak self] _ in
            self?.resumeAudioQuietly()
        }
        NSLog("valentina-companion ready: %@", stageURL)
    }

    func applicationWillTerminate(_ notification: Notification) {
        reloadTimer?.invalidate()
        audioTimer?.invalidate()
    }

    /// A second launch (the desk button, a second `open`, or the orchestrator after a restart) activates this instance:
    /// bring the floating panel back even if it had been hidden from the menu bar.
    func applicationDidBecomeActive(_ notification: Notification) {
        panel?.orderFrontRegardless()
        resumeAudio()
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        panel?.orderFrontRegardless()
        return true
    }

    // MARK: - panel

    private func setupPanel() {
        let visible = NSScreen.main?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let savedWidth = UserDefaults.standard.double(forKey: "companion.width")
        let width = CGFloat(savedWidth > 1 ? savedWidth : 320)
        let height = (width * 16 / 9).rounded()
        let initial = NSRect(x: visible.maxX - width - 28, y: visible.minY + 28, width: width, height: height)

        panel = CompanionPanel(contentRect: initial, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        panel.level = .floating
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = false
        panel.hidesOnDeactivate = false
        panel.isReleasedWhenClosed = false
        if !panel.setFrameAutosaveName("ValentinaCompanionFrame") {
            panel.setFrame(initial, display: false)
        }

        let configuration = WKWebViewConfiguration()
        configuration.mediaTypesRequiringUserActionForPlayback = []
        configuration.defaultWebpagePreferences.allowsContentJavaScript = true
        configuration.userContentController.add(self, name: "companion")

        webView = WKWebView(frame: panel.contentView?.bounds ?? initial, configuration: configuration)
        webView.autoresizingMask = [NSView.AutoresizingMask.width, .height]
        webView.navigationDelegate = self
        webView.setValue(false, forKey: "drawsBackground")
        if #available(macOS 12.0, *) {
            webView.underPageBackgroundColor = .clear
        }

        let container = NSView(frame: panel.contentView?.bounds ?? initial)
        container.autoresizingMask = [NSView.AutoresizingMask.width, .height]
        webView.frame = container.bounds
        container.addSubview(webView)
        let drag = DragView(frame: container.bounds)
        drag.autoresizingMask = [NSView.AutoresizingMask.width, .height]
        container.addSubview(drag)

        // Native voice button: it sits above the drag handle, so it is clickable while the rest of the character
        // surface remains a drag area. It toggles the same server state as the desk and the menu bar.
        let button = NSButton(frame: NSRect(x: max(8, container.bounds.width - 36), y: max(8, container.bounds.height - 36), width: 28, height: 28))
        button.bezelStyle = .inline
        button.isBordered = false
        button.image = NSImage(systemSymbolName: "speaker.wave.2.fill", accessibilityDescription: "Silenciar voz")
        button.imagePosition = .imageOnly
        button.contentTintColor = .white
        button.toolTip = "Silenciar la voz de Valentina"
        button.target = self
        button.action = #selector(toggleVoice)
        button.autoresizingMask = [.minXMargin, .minYMargin]
        button.wantsLayer = true
        button.layer?.backgroundColor = NSColor.black.withAlphaComponent(0.28).cgColor
        button.layer?.cornerRadius = 14
        container.addSubview(button)
        voiceButton = button

        panel.contentView = container
        panel.orderFrontRegardless()
    }

    private func loadStage() {
        guard let url = URL(string: stageURL) else { return }
        webView.load(URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData))
    }

    private func scheduleReload() {
        guard reloadTimer == nil else { return }
        NSLog("valentina-companion: stage unavailable, retrying")
        reloadTimer = Timer.scheduledTimer(withTimeInterval: 2.0, repeats: false) { [weak self] _ in
            guard let self = self else { return }
            self.reloadTimer = nil
            self.loadStage()
        }
    }

    // MARK: - menu bar

    private func setupStatusItem() {
        statusItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        if let button = statusItem.button {
            button.image = NSImage(systemSymbolName: "sparkles", accessibilityDescription: "Valentina")
            button.image?.isTemplate = true
            button.toolTip = "Valentina"
        }
        let menu = NSMenu()

        let toggle = NSMenuItem(title: "Mostrar u ocultar a Valentina", action: #selector(togglePanel), keyEquivalent: "v")
        toggle.target = self
        menu.addItem(toggle)
        menu.addItem(.separator())

        let sizes = NSMenu()
        for (label, width) in sizePresets {
            let item = NSMenuItem(title: label, action: #selector(applySize(_:)), keyEquivalent: "")
            item.target = self
            item.representedObject = NSNumber(value: Double(width))
            sizes.addItem(item)
        }
        let sizesItem = NSMenuItem(title: "Tamaño", action: nil, keyEquivalent: "")
        sizesItem.submenu = sizes
        menu.addItem(sizesItem)

        voiceMenu = NSMenuItem(title: "Silenciar voz", action: #selector(toggleVoice), keyEquivalent: "m")
        voiceMenu.target = self
        menu.addItem(voiceMenu)

        let unlock = NSMenuItem(title: "Recuperar sonido", action: #selector(enableSound), keyEquivalent: "")
        unlock.target = self
        menu.addItem(unlock)

        let front = NSMenuItem(title: "Traer Chrome demo al frente", action: #selector(focusChrome), keyEquivalent: "")
        front.target = self
        menu.addItem(front)

        let config = NSMenuItem(title: "Abrir configuración…", action: #selector(openConfiguration), keyEquivalent: ",")
        config.target = self
        menu.addItem(config)

        let reload = NSMenuItem(title: "Recargar a Valentina", action: #selector(reloadStage), keyEquivalent: "r")
        reload.target = self
        menu.addItem(reload)
        menu.addItem(.separator())

        let quit = NSMenuItem(title: "Salir", action: #selector(quit), keyEquivalent: "q")
        quit.target = self
        menu.addItem(quit)
        statusItem.menu = menu
    }

    @objc private func togglePanel() {
        if panel.isVisible {
            panel.orderOut(nil)
        } else {
            panel.orderFrontRegardless()
        }
    }

    @objc private func applySize(_ sender: NSMenuItem) {
        guard let number = sender.representedObject as? NSNumber else { return }
        let width = CGFloat(number.doubleValue)
        let height = (width * 16 / 9).rounded()
        var frame = panel.frame
        let top = frame.maxY
        frame.size = NSSize(width: width, height: height)
        frame.origin.y = top - height
        panel.setFrame(frame, display: true)
        UserDefaults.standard.set(Double(width), forKey: "companion.width")
    }

    @objc private func enableSound() {
        resumeAudio()
    }

    private func resumeAudio() {
        webView.evaluateJavaScript("window.valentinaCompanionUnlock && window.valentinaCompanionUnlock()") { _, error in
            if let error = error {
                NSLog("valentina-companion: sound unlock failed: %@", error.localizedDescription)
            }
        }
    }

    private func resumeAudioQuietly() {
        webView.evaluateJavaScript("window.valentinaCompanionResumeAudio && window.valentinaCompanionResumeAudio()") { _, _ in }
    }

    @objc private func toggleVoice() {
        webView.evaluateJavaScript("window.valentinaCompanionToggleVoice && window.valentinaCompanionToggleVoice()") { [weak self] value, error in
            if let error = error {
                NSLog("valentina-companion: voice toggle failed: %@", error.localizedDescription)
                return
            }
            if let number = value as? NSNumber {
                self?.applyVoiceMuted(number.boolValue)
            } else if let muted = value as? Bool {
                self?.applyVoiceMuted(muted)
            }
        }
    }

    private func applyVoiceMuted(_ muted: Bool) {
        voiceMuted = muted
        let symbol = muted ? "speaker.slash.fill" : "speaker.wave.2.fill"
        voiceButton?.image = NSImage(systemSymbolName: symbol, accessibilityDescription: muted ? "Activar voz" : "Silenciar voz")
        voiceButton?.contentTintColor = muted ? .systemRed : .white
        voiceButton?.toolTip = muted ? "Activar la voz de Valentina" : "Silenciar la voz de Valentina"
        voiceMenu?.title = muted ? "Activar voz" : "Silenciar voz"
    }

    private func applyAudioState(_ state: String) {
        guard !voiceMuted else { return }
        if state == "running" {
            voiceButton?.contentTintColor = .white
            voiceButton?.toolTip = "Silenciar la voz de Valentina"
        } else {
            voiceButton?.contentTintColor = .systemYellow
            voiceButton?.toolTip = "Audio en estado «\(state)»; pulsa para reanudarlo"
        }
    }

    @objc private func focusChrome() {
        requestFocusChrome()
    }

    @objc private func openConfiguration() {
        if let url = URL(string: configurationURL) {
            NSWorkspace.shared.open(url)
        }
    }

    @objc private func reloadStage() {
        reloadTimer?.invalidate()
        reloadTimer = nil
        loadStage()
    }

    @objc private func quit() {
        NSApp.terminate(nil)
    }

    private func requestFocusChrome() {
        guard let url = URL(string: focusChromeURL) else { return }
        var request = URLRequest(url: url)
        request.httpMethod = "POST"
        URLSession.shared.dataTask(with: request) { _, _, error in
            if let error = error {
                NSLog("valentina-companion: chrome focus failed: %@", error.localizedDescription)
            }
        }.resume()
    }

    // MARK: - navigation

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        reloadTimer?.invalidate()
        reloadTimer = nil
        webView.evaluateJavaScript("window.valentinaCompanionReady = true")
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        scheduleReload()
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        scheduleReload()
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        scheduleReload()
    }

    func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
        NSLog("valentina-companion: %@", String(describing: message.body))
        if let body = message.body as? [String: Any],
           body["type"] as? String == "voice",
           let muted = body["muted"] as? Bool {
            DispatchQueue.main.async { [weak self] in self?.applyVoiceMuted(muted) }
        }
        if let body = message.body as? [String: Any],
           body["type"] as? String == "audio",
           let state = body["state"] as? String {
            DispatchQueue.main.async { [weak self] in self?.applyAudioState(state) }
        }
    }

    private func argumentValue(_ name: String) -> String? {
        let arguments = ProcessInfo.processInfo.arguments
        guard let index = arguments.firstIndex(of: name), index + 1 < arguments.count else { return nil }
        return arguments[index + 1]
    }
}

let application = NSApplication.shared
let controller = CompanionController()
application.delegate = controller
application.setActivationPolicy(.accessory)
application.run()
