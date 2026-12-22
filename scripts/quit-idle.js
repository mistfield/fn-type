// Execute with osascript -l JavaScript. Check only FnType window layers,
// without needing Accessibility permission or reading any window contents.
ObjC.import('AppKit')
ObjC.import('CoreGraphics')

function run(argv) {
    const apps = $.NSRunningApplication.runningApplicationsWithBundleIdentifier('dev.mist.FnType')
    for (let i = 0; i < apps.count; ++i) {
        const app = apps.objectAtIndex(i)
        if (ObjC.unwrap(app.bundleURL.path) !== argv[0]) continue
        const windows = ObjC.deepUnwrap(ObjC.castRefToObject($.CGWindowListCopyWindowInfo(1, 0)))
        // The dictation panel floats above normal windows, including the setup window.
        if (windows.some(w => w.kCGWindowOwnerPID === app.processIdentifier && w.kCGWindowLayer > 0)) {
            throw Error('Сейчас открыта панель диктовки. Повторите после её закрытия.')
        }
        if (!app.terminate) throw Error('Не удалось завершить FnType.')
    }
}
