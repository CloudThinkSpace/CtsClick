//! Entry point for the CtsClick FinderSync extension.
//!
//! A FinderSync extension must be a Mach‑O *executable* (`MH_EXECUTE`); a
//! dylib is rejected by the extension subsystem. The extension process is
//! launched by the system, which resolves `NSExtensionMain` from
//! `libextension` at runtime: it reads `NSExtensionPrincipalClass` from the
//! bundle's `Info.plist` and instantiates that class.
//!
//! Objective‑C classes defined with objc2's `define_class!` are registered
//! *lazily* (on the first `ClassType::class()` call), so we register ours
//! explicitly before handing control to `NSExtensionMain()` — otherwise the
//! runtime would not be able to find `CtsClickFinderSync` by name.

use objc2::MainThreadMarker;

// Provided by `libextension` (re-exported by Foundation). At process launch
// the system runs the extension host here: it loads the extension bundle,
// looks up the principal class and drives it.
extern "C" {
    fn NSExtensionMain();
}

fn main() {
    // Log panics to a stable location we can read afterward. The sandboxed
    // extension's stderr goes to the unified log; writing a file is easier.
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = format!("[ctsclick] PANIC: {info}\n");
        eprintln!("{msg}");
        let _ = std::fs::write(
            "/tmp/ctsclick-extension.log",
            std::fs::read_to_string("/tmp/ctsclick-extension.log").unwrap_or_default() + &msg,
        );
        hook(info);
    }));

    // Timestamp process start (and every thread as it appears) in the same
    // log the extension writes, so a right-click delay can be attributed to
    // process launch / thread wake-up rather than menu building.
    {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        ctsclick_finder_extension::diag(&format!("main: process start wall={t:.3} pid={}", std::process::id()));
        std::thread::spawn(|| {
            let t = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs_f64())
                .unwrap_or(0.0);
            ctsclick_finder_extension::diag(&format!("main: spawned thread ran wall={t:.3}"));
        });
    }

    // Register the principal class *before* NSExtensionMain asks for it.
    ctsclick_finder_extension::register_class();

    // Verify the class is actually reachable by name from the runtime —
    // this is exactly what the extension host does next.
    let found = objc2::runtime::AnyClass::get(c"CtsClickFinderSync");
    eprintln!(
        "CtsClickFinderSync registered: {}",
        found.map_or("NO", |_| "YES")
    );

    // The extension host drives the process; it does not return until the
    // system terminates us. If it does return (unexpected), fall through to
    // the AppKit run loop below so the process stays responsive.
    unsafe { NSExtensionMain() };

    let mtm = MainThreadMarker::new()
        .expect("NSApplication must run on the main thread");
    let app = objc2_app_kit::NSApplication::sharedApplication(mtm);
    app.run();
}
