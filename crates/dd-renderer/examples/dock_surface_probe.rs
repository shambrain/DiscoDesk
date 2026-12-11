//! Probes dock rendering on the real desktop without the engine.
//!
//! Creates the same topmost, shaped window the engine uses, draws the dock with the real
//! [`DockRenderer`], and feeds it a deterministic synthetic spectrum so the visualizer band
//! can be checked even when no audio device is producing frames.
//!
//! Usage: `dock_surface_probe [popup|styled|child]`, where `styled` (the default) matches
//! the engine's window. It runs for `DD_DOCK_PROBE_SECONDS` (default 8) and exits.
//!
//! This is a diagnostic: it reports frames presented, it does not judge whether the panel
//! looks right. Capture the screen and compare, as `docs/DISCODOCK_SPEC.md` describes.

#![cfg(windows)]

use std::time::{Duration, Instant};

use dd_renderer::{DockChrome, DockRenderer, VisualizerInput, VisualizerSettings};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateRoundRectRgn, SetWindowRgn};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, HWND_TOPMOST, MSG, PM_REMOVE, PeekMessageW,
    RegisterClassW, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW,
    SetWindowPos, ShowWindow, TranslateMessage, WINDOW_EX_STYLE, WM_DESTROY, WM_ERASEBKGND,
    WM_NCHITTEST, WNDCLASSW, WS_CHILD, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE,
};
use windows::core::{PCWSTR, w};

/// The dock size the engine lays out at 1× scaling.
const SIZE: (u32, u32) = (560, 92);

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: the probe window has no state to protect; every unhandled message goes to
    // the default procedure, which is what DefWindowProcW is for.
    unsafe {
        match message {
            WM_ERASEBKGND => LRESULT(1),
            WM_NCHITTEST => LRESULT(-1),
            WM_DESTROY => LRESULT(0),
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // SAFETY: sets the process-wide DPI awareness before any window exists, so the probe
    // rectangle is in physical pixels exactly like the engine's.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let mode = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "styled".to_owned());
    let seconds: u64 = std::env::var("DD_DOCK_PROBE_SECONDS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(8);

    // SAFETY: registering a class with a static name and a procedure that is valid for
    // the process lifetime; the handle is only read.
    let instance = unsafe { GetModuleHandleW(PCWSTR::null())? };
    let class = w!("DiscoDeskProbe");
    let descriptor = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: instance.into(),
        lpszClassName: class,
        ..WNDCLASSW::default()
    };
    // SAFETY: the descriptor points at statics and a procedure that outlives the process.
    unsafe {
        let _ = RegisterClassW(&raw const descriptor);
    }

    let (ex, style) = match mode.as_str() {
        "popup" => (WINDOW_EX_STYLE(0), WS_POPUP | WS_VISIBLE),
        "styled" => (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, WS_POPUP | WS_VISIBLE),
        "child" => (WINDOW_EX_STYLE(0), WS_CHILD | WS_VISIBLE),
        other => return Err(format!("unknown mode {other}").into()),
    };
    let parent = if mode == "child" {
        // SAFETY: a plain top-level window of the class registered above.
        Some(unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                w!("parent"),
                WS_POPUP | WS_VISIBLE,
                300,
                200,
                600,
                200,
                None,
                None,
                Some(instance.into()),
                None,
            )?
        })
    } else {
        None
    };
    // SAFETY: the class is registered and the parent, when present, is a live window.
    let window = unsafe {
        CreateWindowExW(
            ex,
            class,
            w!("probe"),
            style,
            if parent.is_some() { 10 } else { 300 },
            if parent.is_some() { 10 } else { 200 },
            SIZE.0 as i32,
            SIZE.1 as i32,
            parent,
            None,
            Some(instance.into()),
            None,
        )?
    };
    // SAFETY: position and region calls on a window created above. `SetWindowRgn` takes
    // ownership of the region on success, so it is not deleted here.
    unsafe {
        let _ = SetWindowPos(
            parent.unwrap_or(window),
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        if mode == "styled" {
            let region = CreateRoundRectRgn(0, 0, SIZE.0 as i32 + 1, SIZE.1 as i32 + 1, 48, 48);
            let _ = SetWindowRgn(window, Some(region), true);
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        }
    }
    println!("mode={mode} window={window:?}");

    let mut renderer = DockRenderer::new(window.0 as isize, SIZE.0, SIZE.1)?;
    let settings = VisualizerSettings::default();
    let started = Instant::now();
    let mut clock = 0.0_f32;
    let mut last = Instant::now();
    while started.elapsed() < Duration::from_secs(seconds) {
        // SAFETY: the canonical PeekMessage/TranslateMessage/DispatchMessage loop for this
        // thread's queue.
        unsafe {
            let mut message = MSG::default();
            while PeekMessageW(&raw mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&raw const message);
                DispatchMessageW(&raw const message);
            }
        }
        let now = Instant::now();
        let dt = now.duration_since(last).as_secs_f32().min(0.05);
        last = now;
        clock += dt;
        renderer.render(
            DockChrome::default(),
            true,
            &settings,
            &synthetic(clock),
            clock,
            dt,
        )?;
        std::thread::sleep(Duration::from_millis(16));
    }
    println!("frames={}", renderer.frames_presented());
    Ok(())
}

/// A deterministic sweep, so the probe exercises the visualizer band without an audio
/// device. It is never used by the engine.
fn synthetic(time: f32) -> VisualizerInput {
    let mut input = VisualizerInput::silent();
    input.silent = false;
    input.channels = 2;
    input.spectrum_bins = 64;
    for (index, value) in input.spectrum.iter_mut().take(64).enumerate() {
        let x = index as f32 / 63.0;
        let swell = (x * std::f32::consts::PI).sin();
        let wobble = (time * 2.1 - x * 6.0).sin() * 0.25 + 0.55;
        *value = (swell * wobble).clamp(0.0, 1.0);
    }
    let samples = input.waveform.len() as f32;
    for (index, sample) in input.waveform.iter_mut().enumerate() {
        let x = index as f32 / samples;
        *sample = (x * 40.0 + time * 6.0).sin() * 0.4;
    }
    input.level_rms = 0.35;
    input.level_peak = 0.72;
    input.bands = [0.6, 0.5, 0.4, 0.35, 0.3, 0.2];
    input
}
