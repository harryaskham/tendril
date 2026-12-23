// The form of form.py, for macOS.
import AppKit

final class Form: NSObject, NSApplicationDelegate, NSWindowDelegate {
    let window = NSWindow(
        contentRect: NSRect(x: 300, y: 300, width: 560, height: 420),
        styleMask: [.titled, .closable], backing: .buffered, defer: false)
    var fields: [String: NSTextField] = [:]
    let status = NSTextField(labelWithString: "Not saved")
    var oldLog: NSWindow?
    var signals: [DispatchSourceSignal] = []
    var saveButton: NSButton!

    func applicationDidFinishLaunching(_: Notification) {
        window.title = "Trail log"
        window.delegate = self
        // Select All is a menu command here, and typing over a field needs it.
        let menu = NSMenu()
        let edit = NSMenuItem(title: "Edit", action: nil, keyEquivalent: "")
        edit.submenu = NSMenu(title: "Edit")
        edit.submenu?.addItem(
            NSMenuItem(title: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a"))
        menu.addItem(NSMenuItem(title: "Form", action: nil, keyEquivalent: ""))
        menu.addItem(edit)
        NSApp.mainMenu = menu

        for (row, name) in ["Trail", "Distance", "Notes"].enumerated() {
            let y = CGFloat(360 - row * 62)
            let label = NSTextField(labelWithString: name)
            label.frame = NSRect(x: 28, y: y, width: 80, height: 22)
            let field = NSTextField(frame: NSRect(x: 112, y: y, width: 420, height: 24))
            field.setAccessibilityTitleUIElement(label)
            window.contentView?.addSubview(label)
            window.contentView?.addSubview(field)
            fields[name] = field
        }
        status.frame = NSRect(x: 28, y: 122, width: 300, height: 22)
        window.contentView?.addSubview(status)
        saveButton = add("Save", x: 28, y: 170, #selector(save))
        _ = add("Close", x: 332, y: 170, #selector(close))

        on(SIGUSR1) { [self] in
            saveButton.setFrameOrigin(NSPoint(x: 128, y: 170))
            _ = add("Discard", x: 28, y: 170, #selector(discard))
        }
        on(SIGUSR2) { [self] in _ = add("Save", x: 332, y: 122, #selector(save)) }
        on(SIGHUP) { [self] in openOldLog() }
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    func openOldLog() {
        let old = NSWindow(
            contentRect: window.contentRect(forFrameRect: window.frame),
            styleMask: [.titled], backing: .buffered, defer: false)
        old.isReleasedWhenClosed = false
        old.title = "Old log"
        let field = NSTextField(frame: NSRect(x: 112, y: 360, width: 420, height: 24))
        field.setAccessibilityLabel("Trail")
        old.contentView?.addSubview(field)
        old.makeKeyAndOrderFront(nil)
        oldLog = old
    }

    func add(_ title: String, x: CGFloat, y: CGFloat, _ action: Selector) -> NSButton {
        let button = NSButton(title: title, target: self, action: action)
        button.frame = NSRect(x: x, y: y, width: 96, height: 32)
        window.contentView?.addSubview(button)
        return button
    }

    func on(_ number: Int32, _ run: @escaping () -> Void) {
        signal(number, SIG_IGN)
        let source = DispatchSource.makeSignalSource(signal: number, queue: .main)
        source.setEventHandler(handler: run)
        source.resume()
        signals.append(source)
    }

    @objc func save() {
        // Answer late, as a program that talks to a server does.
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.35) { [self] in
            status.stringValue = "Saved \(fields["Trail"]?.stringValue ?? "")"
        }
    }

    @objc func discard(_ sender: NSButton) {
        sender.removeFromSuperview()
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) { [self] in
            _ = add("Restore", x: 232, y: 170, #selector(restore))
        }
    }

    @objc func restore(_ sender: NSButton) {
        sender.removeFromSuperview()
        status.stringValue = "Restored"
    }

    @objc func close() { window.close() }

    func windowWillClose(_: Notification) { NSApp.terminate(nil) }
}

let app = NSApplication.shared
app.setActivationPolicy(.regular)
let form = Form()
app.delegate = form
app.run()
