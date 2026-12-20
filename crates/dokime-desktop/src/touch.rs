// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Touch screens on Windows.
//!
//! GPUI's Windows layer reads precision touchpads but not touch screens, which Windows hands to
//! a window as gestures. This module turns a finger pan into scrolling under the finger and a
//! pinch into a pinch event, so pages scroll and plots zoom by touch, and opens the touch
//! keyboard when a tap focuses a text box. Taps keep arriving as mouse clicks.

use gpui_kit::*;

/// Starts gesture handling for `window` and the touch keyboard for its text boxes.
pub fn install(window: &mut Window, cx: &mut App) {
    #[cfg(windows)]
    win::install(window, cx);
    #[cfg(not(windows))]
    let _ = (window, cx);
}

#[cfg(windows)]
mod win {
    use gpui_kit::{
        component::input::{InputEvent, InputState},
        *,
    };
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::{
        cell::{Cell, RefCell},
        time::{Duration, Instant},
    };
    use windows::Win32::System::SystemServices::{
        GC_PAN, GC_PAN_WITH_GUTTER, GC_PAN_WITH_INERTIA, GC_PAN_WITH_SINGLE_FINGER_HORIZONTALLY, GC_PAN_WITH_SINGLE_FINGER_VERTICALLY,
        GC_ZOOM,
    };
    use windows::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        Graphics::Gdi::ScreenToClient,
        UI::{
            Input::{Pointer::GetPointerType, Touch::*},
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::{GF_BEGIN, GF_END, PT_PEN, PT_TOUCH, WM_GESTURE, WM_POINTERDOWN},
        },
    };

    /// A tap this recent focusing a text box opens the touch keyboard.
    const TAP: Duration = Duration::from_millis(800);

    thread_local! {
        static QUEUE: RefCell<Vec<PlatformInput>> = const { RefCell::new(Vec::new()) };
        static WAKE: RefCell<Option<tokio::sync::mpsc::UnboundedSender<()>>> = const { RefCell::new(None) };
        static TOUCHED: Cell<Option<Instant>> = const { Cell::new(None) };
        static GESTURE: Cell<Gesture> = const { Cell::new(Gesture { at: POINT { x: 0, y: 0 }, distance: 0 }) };
        static SCALE: Cell<f32> = const { Cell::new(1.0) };
    }

    #[derive(Clone, Copy)]
    struct Gesture {
        at: POINT,
        distance: u64,
    }

    fn hwnd(window: &Window) -> Option<HWND> {
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as *mut _)),
            _ => None,
        }
    }

    pub(super) fn install(window: &mut Window, cx: &mut App) {
        let Some(hwnd) = hwnd(window) else { return };
        SCALE.with(|s| s.set(window.scale_factor()));
        let pan = GESTURECONFIG {
            dwID: GID_PAN,
            dwWant: (GC_PAN | GC_PAN_WITH_SINGLE_FINGER_VERTICALLY | GC_PAN_WITH_SINGLE_FINGER_HORIZONTALLY | GC_PAN_WITH_INERTIA).0,
            dwBlock: GC_PAN_WITH_GUTTER.0,
        };
        let zoom = GESTURECONFIG {
            dwID: GID_ZOOM,
            dwWant: GC_ZOOM.0,
            dwBlock: 0,
        };
        // Both calls only change how Windows reports this window's touch input.
        unsafe {
            if let Err(error) = SetGestureConfig(hwnd, 0, &[pan, zoom], size_of::<GESTURECONFIG>() as u32) {
                tracing::warn!(%error, "Configure touch gestures");
            }
            if !SetWindowSubclass(hwnd, Some(subclass), 1, 0).as_bool() {
                tracing::warn!("Receive touch gestures");
                return;
            }
        }
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        WAKE.with(|w| *w.borrow_mut() = Some(tx));
        window
            .spawn(cx, async move |cx| {
                while rx.recv().await.is_some() {
                    let events = QUEUE.with(|q| std::mem::take(&mut *q.borrow_mut()));
                    if cx
                        .update(|window, cx| {
                            SCALE.with(|s| s.set(window.scale_factor()));
                            for event in events {
                                window.dispatch_event(event, cx);
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        keyboard(hwnd, cx);
    }

    /// Opens the touch keyboard when a tap focuses a text box, and closes it when the box loses focus.
    fn keyboard(hwnd: HWND, cx: &mut App) {
        let raw = hwnd.0 as isize;
        cx.observe_new::<InputState>(move |_, _, cx| {
            cx.subscribe_self(move |_, event: &InputEvent, _| {
                let hwnd = HWND(raw as *mut _);
                match event {
                    InputEvent::Focus if TOUCHED.with(Cell::get).is_some_and(|t| t.elapsed() < TAP) => pane(hwnd, true),
                    InputEvent::Blur => pane(hwnd, false),
                    _ => {}
                }
            })
            .detach();
        })
        .detach();
    }

    fn pane(hwnd: HWND, show: bool) {
        use windows::{UI::ViewManagement::InputPane, Win32::System::WinRT::IInputPaneInterop};
        let result = (|| {
            let interop = windows::core::factory::<InputPane, IInputPaneInterop>()?;
            // The pane belongs to this window, which outlives the call.
            let pane: InputPane = unsafe { interop.GetForWindow(hwnd)? };
            if show { pane.TryShow() } else { pane.TryHide() }
        })();
        if let Err(error) = result {
            tracing::debug!(%error, show, "Touch keyboard");
        }
    }

    fn queue(event: PlatformInput) {
        QUEUE.with(|q| q.borrow_mut().push(event));
        WAKE.with(|w| {
            if let Some(tx) = w.borrow().as_ref() {
                let _ = tx.send(());
            }
        });
    }

    unsafe extern "system" fn subclass(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM, _: usize, _: usize) -> LRESULT {
        if message == WM_POINTERDOWN {
            let mut kind = Default::default();
            // The pointer id comes from this message, which Windows keeps valid while it is handled.
            if unsafe { GetPointerType(wparam.0 as u32 & 0xffff, &mut kind) }.is_ok() && (kind == PT_TOUCH || kind == PT_PEN) {
                TOUCHED.with(|t| t.set(Some(Instant::now())));
            }
        } else if message == WM_GESTURE && gesture(hwnd, HGESTUREINFO(lparam.0 as *mut _)) {
            // A handled gesture's information must be released by the window that handled it.
            unsafe {
                let _ = CloseGestureInfoHandle(HGESTUREINFO(lparam.0 as *mut _));
            }
            return LRESULT(0);
        }
        unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
    }

    /// Queues the event a pan or pinch stands for; false leaves the gesture to Windows.
    fn gesture(hwnd: HWND, handle: HGESTUREINFO) -> bool {
        let mut info = GESTUREINFO {
            cbSize: size_of::<GESTUREINFO>() as u32,
            ..Default::default()
        };
        // `info` has the size Windows expects and lives for the call.
        if unsafe { GetGestureInfo(handle, &mut info) }.is_err() || ![GID_PAN.0, GID_ZOOM.0].contains(&info.dwID) {
            return false;
        }
        TOUCHED.with(|t| t.set(Some(Instant::now())));
        let at = POINT {
            x: info.ptsLocation.x.into(),
            y: info.ptsLocation.y.into(),
        };
        let begin = info.dwFlags & GF_BEGIN != 0;
        let end = info.dwFlags & GF_END != 0;
        let last = GESTURE.with(Cell::get);
        GESTURE.with(|g| g.set(Gesture { at, distance: info.ullArguments }));
        let scale = SCALE.with(Cell::get).max(0.5);
        let mut client = at;
        // Windows reports gesture positions on the screen; GPUI wants them in the window.
        unsafe {
            let _ = ScreenToClient(hwnd, &mut client);
        }
        let position = point(px(client.x as f32 / scale), px(client.y as f32 / scale));
        let phase = if begin {
            TouchPhase::Started
        } else if end {
            TouchPhase::Ended
        } else {
            TouchPhase::Moved
        };
        if info.dwID == GID_PAN.0 {
            let delta = if begin {
                point(px(0.), px(0.))
            } else {
                point(px((at.x - last.at.x) as f32 / scale), px((at.y - last.at.y) as f32 / scale))
            };
            queue(PlatformInput::Scroll(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(delta),
                modifiers: Modifiers::default(),
                touch_phase: phase,
                source: ScrollSource::Touch,
            }));
        } else {
            let delta = if begin || last.distance == 0 { 0. } else { info.ullArguments as f32 / last.distance as f32 - 1. };
            queue(PlatformInput::Pinch(PinchEvent {
                position,
                delta,
                modifiers: Modifiers::default(),
                phase,
            }));
        }
        true
    }
}
