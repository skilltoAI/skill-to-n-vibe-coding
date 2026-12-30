//! macOS Text Input Source Services. All borrowed properties stay within their
//! owning input source's lifetime and are copied before leaving this module.

use airhand_proto::session::{InputSource, InputSourceCommand, InputSourceState};
use objc2::MainThreadMarker;
use std::ffi::{CStr, c_char, c_void};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const MAIN_QUEUE_TIMEOUT: Duration = Duration::from_millis(500);

fn failed(request: u32, error: &str) -> InputSourceState {
    InputSourceState {
        request,
        current: None,
        sources: Vec::new(),
        error: Some(error.into()),
    }
}

/// Serialize the state read or switch with subsequent key events. HIToolbox
/// requires the main queue even for reading the current keyboard input source.
pub(super) fn perform_ordered(
    request: u32,
    command: InputSourceCommand,
    is_active: impl Fn() -> bool + Send + 'static,
) -> InputSourceState {
    let deadline = Instant::now() + MAIN_QUEUE_TIMEOUT;
    let (send, receive) = mpsc::sync_channel(1);
    dispatch2::DispatchQueue::main().exec_async(move || {
        let can_apply = || Instant::now() < deadline && is_active();
        if !can_apply() {
            return;
        }
        let Some(main_thread) = MainThreadMarker::new() else {
            let _ = send.send(failed(request, "unavailable"));
            return;
        };
        let state = if super::super::macos::input_allowed() {
            perform(main_thread, request, &command, can_apply)
        } else {
            failed(request, "inputPermission")
        };
        let _ = send.send(state);
    });
    receive
        .recv_timeout(MAIN_QUEUE_TIMEOUT)
        .unwrap_or_else(|_| failed(request, "unavailable"))
}

type Cf = *const c_void;
const UTF8: u32 = 0x0800_0100;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    static kTISPropertyInputSourceCategory: Cf;
    static kTISCategoryKeyboardInputSource: Cf;
    static kTISPropertyInputSourceID: Cf;
    static kTISPropertyLocalizedName: Cf;
    static kTISPropertyInputSourceLanguages: Cf;
    static kTISPropertyInputSourceIsSelectCapable: Cf;
    fn TISCreateInputSourceList(filter: Cf, include_all: u8) -> Cf;
    fn TISCopyCurrentKeyboardInputSource() -> Cf;
    fn TISGetInputSourceProperty(source: Cf, property: Cf) -> Cf;
    fn TISSelectInputSource(source: Cf) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: Cf);
    fn CFDictionaryCreate(
        allocator: Cf,
        keys: *const Cf,
        values: *const Cf,
        count: isize,
        key_callbacks: Cf,
        value_callbacks: Cf,
    ) -> Cf;
    fn CFArrayGetCount(array: Cf) -> isize;
    fn CFArrayGetValueAtIndex(array: Cf, index: isize) -> Cf;
    fn CFBooleanGetValue(value: Cf) -> u8;
    fn CFStringGetCString(string: Cf, buffer: *mut c_char, size: isize, encoding: u32) -> u8;
}

struct Owned(Cf);

impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: Only Create/Copy returns are wrapped.
            unsafe { CFRelease(self.0) };
        }
    }
}

unsafe fn string(value: Cf) -> Option<String> {
    let mut buf = [0; 1024];
    // SAFETY: The property is nullable or a live CFString and the buffer has the given capacity.
    if value.is_null() || unsafe { CFStringGetCString(value, buf.as_mut_ptr(), 1024, UTF8) } == 0 {
        return None;
    }
    // SAFETY: CFStringGetCString writes a terminator on success.
    unsafe { CStr::from_ptr(buf.as_ptr()) }
        .to_str()
        .ok()
        .map(str::to_owned)
}

fn current() -> Option<String> {
    // SAFETY: Copy gives an owned TISInputSource; the ID is borrowed until drop.
    unsafe {
        let source = Owned(TISCopyCurrentKeyboardInputSource());
        if source.0.is_null() {
            return None;
        }
        string(TISGetInputSourceProperty(
            source.0,
            kTISPropertyInputSourceID,
        ))
    }
}

fn perform(
    _main_thread: MainThreadMarker,
    request: u32,
    command: &InputSourceCommand,
    can_apply: impl Fn() -> bool,
) -> InputSourceState {
    let mut state = InputSourceState {
        request,
        current: current(),
        sources: Vec::new(),
        error: None,
    };
    // SAFETY: Filter contains system-lifetime CFString constants. Create/Copy
    // results are owned, and the array retains each source until selection completes.
    unsafe {
        let null = std::ptr::null();
        let filter = Owned(CFDictionaryCreate(
            null,
            &kTISPropertyInputSourceCategory,
            &kTISCategoryKeyboardInputSource,
            1,
            null,
            null,
        ));
        if filter.0.is_null() {
            state.error = Some("unavailable".into());
            return state;
        }
        let list = Owned(TISCreateInputSourceList(filter.0, 0));
        if list.0.is_null() {
            state.error = Some("unavailable".into());
            return state;
        }
        let mut handles = Vec::new();
        for index in 0..CFArrayGetCount(list.0).min(128) {
            let source = CFArrayGetValueAtIndex(list.0, index);
            let selectable =
                TISGetInputSourceProperty(source, kTISPropertyInputSourceIsSelectCapable);
            if selectable.is_null() || CFBooleanGetValue(selectable) == 0 {
                continue;
            }
            let Some(id) = string(TISGetInputSourceProperty(source, kTISPropertyInputSourceID))
            else {
                continue;
            };
            let name = string(TISGetInputSourceProperty(source, kTISPropertyLocalizedName))
                .unwrap_or_else(|| id.clone());
            let languages = TISGetInputSourceProperty(source, kTISPropertyInputSourceLanguages);
            let language = if !languages.is_null() && CFArrayGetCount(languages) > 0 {
                string(CFArrayGetValueAtIndex(languages, 0)).unwrap_or_default()
            } else {
                String::new()
            };
            state.sources.push(InputSource { id, name, language });
            handles.push(source);
        }
        if matches!(command, InputSourceCommand::Query) {
            return state;
        }
        let selected = state
            .sources
            .iter()
            .position(|source| Some(&source.id) == state.current.as_ref());
        let target = match command {
            InputSourceCommand::Query => None,
            InputSourceCommand::Next => {
                (!handles.is_empty()).then(|| selected.map_or(0, |i| (i + 1) % handles.len()))
            }
            InputSourceCommand::Select(id) => {
                state.sources.iter().position(|source| &source.id == id)
            }
            InputSourceCommand::Toggle => {
                let is_english =
                    |source: &InputSource| source.language.split(['-', '_']).next() == Some("en");
                let is_chinese =
                    |source: &InputSource| source.language.split(['-', '_']).next() == Some("zh");
                if selected.is_some_and(|i| is_english(&state.sources[i])) {
                    state.sources.iter().position(is_chinese)
                } else {
                    state.sources.iter().position(is_english)
                }
            }
        };
        match target {
            None => state.error = Some("missingSource".into()),
            Some(_) if !can_apply() => state.error = Some("unavailable".into()),
            Some(i) => {
                if TISSelectInputSource(handles[i]) != 0 {
                    state.error = Some("selectionFailed".into());
                }
                state.current = current();
                if state.error.is_none() && state.current.as_ref() != Some(&state.sources[i].id) {
                    state.error = Some("selectionUnconfirmed".into());
                }
            }
        }
    }
    state
}
