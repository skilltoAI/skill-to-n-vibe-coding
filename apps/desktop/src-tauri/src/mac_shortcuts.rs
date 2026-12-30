//! Event tap for a small set of desktop shortcuts reserved before the WebView.
//! Installed only for the foreground remote canvas. Ordinary keys pass through.

use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSWindow};
use objc2_core_foundation::{
    CFMachPort, CFRetained, CFRunLoop, CFRunLoopSource, kCFRunLoopCommonModes,
};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventTapLocation, CGEventTapOptions,
    CGEventTapPlacement, CGEventTapProxy, CGEventType,
};
use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    ptr::NonNull,
};
use tauri::WebviewWindow;

thread_local! {
    static CAPTURE: RefCell<Option<Tap>> = const { RefCell::new(None) };
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGRequestListenEventAccess() -> bool;
}

struct Context {
    window: WebviewWindow,
    token: u32,
    held: Cell<Option<(i64, bool, bool)>>,
}

struct Tap {
    port: CFRetained<CFMachPort>,
    source: CFRetained<CFRunLoopSource>,
    run_loop: CFRetained<CFRunLoop>,
    context: Box<Context>,
}

impl Drop for Tap {
    fn drop(&mut self) {
        CGEvent::tap_enable(&self.port, false);
        self.run_loop
            .remove_source(Some(&self.source), unsafe { kCFRunLoopCommonModes });
        self.port.invalidate();
    }
}

fn focused(window: &WebviewWindow) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    // SAFETY: This callback runs on the AppKit thread and the window is alive here.
    NSApplication::sharedApplication(mtm).isActive()
        && window.ns_window().ok().is_some_and(|p| {
            unsafe { p.cast::<NSWindow>().as_ref() }.is_some_and(NSWindow::isKeyWindow)
        })
}

pub(crate) fn set(window: WebviewWindow, token: u32, active: bool, request: bool) -> bool {
    CAPTURE.with_borrow_mut(|current| {
        if !active {
            if current.as_ref().is_some_and(|tap| {
                tap.context.window.label() == window.label() && tap.context.token == token
            }) {
                *current = None;
            }
            return true;
        }
        if !focused(&window) {
            return false;
        }
        if current.as_ref().is_some_and(|tap| {
            tap.context.window.label() == window.label()
                && tap.context.token == token
                && CGEvent::tap_is_enabled(&tap.port)
        }) {
            return true;
        }
        *current = None;
        let mut context = Box::new(Context {
            window,
            token,
            held: Cell::new(None),
        });
        let info = std::ptr::from_mut(&mut *context).cast::<c_void>();
        let mask = (1 << CGEventType::KeyDown.0) | (1 << CGEventType::KeyUp.0);
        let install = || unsafe {
            CGEvent::tap_create(
                CGEventTapLocation::SessionEventTap,
                CGEventTapPlacement::HeadInsertEventTap,
                CGEventTapOptions::Default,
                mask,
                Some(filter),
                info,
            )
        };
        let port = install().or_else(|| {
            if request && unsafe { CGRequestListenEventAccess() } {
                install()
            } else {
                None
            }
        });
        let Some(port) = port else { return false };
        let Some(source) = CFMachPort::new_run_loop_source(None, Some(&port), 0) else {
            return false;
        };
        let Some(run_loop) = CFRunLoop::current() else {
            return false;
        };
        run_loop.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
        CGEvent::tap_enable(&port, true);
        *current = Some(Tap {
            port,
            source,
            run_loop,
            context,
        });
        true
    })
}

unsafe extern "C-unwind" fn filter(
    _proxy: CGEventTapProxy,
    kind: CGEventType,
    event: NonNull<CGEvent>,
    info: *mut c_void,
) -> *mut CGEvent {
    // SAFETY: The context is owned by the tap on this run loop and lives until its source is removed.
    let context = unsafe { &*info.cast::<Context>() };
    let pass = event.as_ptr();
    if kind != CGEventType::KeyDown && kind != CGEventType::KeyUp {
        context.held.set(None);
        let _ = context.window.eval(format!(
            "window.dispatchEvent(new CustomEvent('snv-shortcut-disabled',{{detail:{}}}))",
            context.token
        ));
        return pass;
    }
    if !focused(&context.window) {
        context.held.set(None);
        return pass;
    }
    let event = unsafe { event.as_ref() };
    let field = |f| CGEvent::integer_value_field(Some(event), f);
    if field(CGEventField::EventSourceUserData) == crate::host::INJECTED {
        return pass;
    }
    let key = field(CGEventField::KeyboardEventKeycode);
    let code = match key {
        48 => "Tab",
        49 => "Space",
        _ => return pass,
    };
    let down = kind == CGEventType::KeyDown;
    let flags = CGEvent::flags(Some(event));
    let modifiers = flags
        & (CGEventFlags::MaskCommand
            | CGEventFlags::MaskControl
            | CGEventFlags::MaskAlternate
            | CGEventFlags::MaskShift);
    let (command, control) = if down {
        if modifiers != CGEventFlags::MaskCommand
            && !(key == 49 && modifiers == CGEventFlags::MaskControl)
        {
            return pass;
        }
        (
            modifiers == CGEventFlags::MaskCommand,
            modifiers == CGEventFlags::MaskControl,
        )
    } else {
        match context.held.get() {
            Some((held, command, control)) if held == key => (command, control),
            _ => return pass,
        }
    };
    let repeat = field(CGEventField::KeyboardEventAutorepeat) != 0;
    let code = format!(
        "window.dispatchEvent(new CustomEvent('snv-shortcut-key',{{detail:{{token:{},code:'{code}',down:{down},repeat:{repeat},command:{command},control:{control}}}}}))",
        context.token
    );
    if context.window.eval(code).is_err() {
        return pass;
    }
    context.held.set(down.then_some((key, command, control)));
    std::ptr::null_mut()
}
