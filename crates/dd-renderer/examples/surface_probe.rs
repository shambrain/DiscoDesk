//! Presents the wallpaper pipeline into a plain top-level window.
//!
//! This is the surface-path probe: it answers "can this machine present a wgpu
//! surface to an HWND at all, and how fast" without involving the desktop host. The
//! desktop host is a child of a shell window, which is a much more unusual target;
//! when the desktop is black, this probe separates "the renderer or the swap chain is
//! broken" from "this particular parent window is not being composed".
//!
//! ```powershell
//! cargo run -p dd-renderer --example surface_probe --release
//! ```
//!
//! It creates one ordinary window, draws a gradient for about three seconds, prints the
//! per-frame timing, and closes. Nothing on the desktop is touched.

use std::time::{Duration, Instant};

use dd_renderer::settings::MotionBudget;
use dd_renderer::{DesktopRenderer, RenderMaps, SourceImage, VisualResponse};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW,
    RegisterClassW, SW_SHOW, ShowWindow, TranslateMessage, WM_QUIT, WNDCLASSW, WS_EX_APPWINDOW,
    WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};
use windows::core::{PCWSTR, w};

unsafe extern "system" fn probe_window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: forwarding an unhandled message to the default procedure is the
    // documented contract for a window procedure.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

fn main() -> Result<(), String> {
    // SAFETY: every call is a documented window API with stack-owned parameters; the
    // window handle is valid for as long as the view exists, because the view is
    // dropped before the window.
    let hwnd = unsafe {
        let instance = GetModuleHandleW(PCWSTR::null())
            .map_err(|err| format!("GetModuleHandleW failed: {err}"))?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(probe_window_proc),
            hInstance: instance.into(),
            lpszClassName: w!("DiscoDeskSurfaceProbe"),
            ..WNDCLASSW::default()
        };
        let _ = RegisterClassW(&raw const class);
        let hwnd = CreateWindowExW(
            WS_EX_APPWINDOW,
            w!("DiscoDeskSurfaceProbe"),
            w!("DiscoDesk surface probe"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            80,
            80,
            1280,
            720,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|err| format!("the probe window could not be created: {err}"))?;
        let _ = ShowWindow(hwnd, SW_SHOW);
        hwnd
    };

    let result = run(hwnd.0 as isize);

    // SAFETY: the view was dropped inside `run`, so no surface outlives the window.
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
    result
}

fn run(hwnd: isize) -> Result<(), String> {
    let renderer = DesktopRenderer::new().map_err(|err| err.to_string())?;
    println!("adapter: {}", renderer.adapter().name);
    let (width, height) = (1280, 720);
    let mut view = renderer
        .create_view(hwnd, width, height)
        .map_err(|err| format!("create_view: {err}"))?;
    println!("surface format: {:?}", view.format());

    // A gradient, so a black frame is unmistakably not the image.
    let mut rgb = Vec::with_capacity((width * height * 3) as usize);
    for y in 0..height {
        for x in 0..width {
            rgb.push((x * 255 / width) as u8);
            rgb.push((y * 255 / height) as u8);
            rgb.push(128);
        }
    }
    let image = SourceImage::from_rgb8(width, height, &rgb).map_err(|err| err.to_string())?;
    // Neutral maps: no protection, mid depth. Enough to exercise every sample.
    let maps = RenderMaps {
        width: 4,
        height: 4,
        maps_a: [90u8, 128, 128, 0].repeat(16),
        maps_b: [255u8, 0, 0, 255].repeat(16),
    };
    renderer
        .upload(&mut view, &image, &maps, None)
        .map_err(|err| format!("upload: {err}"))?;

    let response = VisualResponse::default();
    let budget = MotionBudget::default();
    let started = Instant::now();
    let mut last = started;
    let mut presented = 0u64;
    let mut slowest = 0u128;
    let mut total = 0u128;
    let deadline = started + Duration::from_secs(3);

    while Instant::now() < deadline {
        // SAFETY: the canonical PeekMessage/TranslateMessage/DispatchMessage loop with a
        // stack-owned MSG.
        unsafe {
            let mut message = MSG::default();
            while PeekMessageW(&raw mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&raw const message);
                DispatchMessageW(&raw const message);
                if message.message == WM_QUIT {
                    return Ok(());
                }
            }
        }

        let now = Instant::now();
        let dt = now.duration_since(last).as_secs_f32();
        last = now;
        let frame_started = Instant::now();
        match renderer.render(
            &mut view,
            budget,
            &response,
            now.duration_since(started).as_secs_f32(),
            dt,
        ) {
            Ok(()) => {
                presented += 1;
                let micros = frame_started.elapsed().as_micros();
                total += micros;
                slowest = slowest.max(micros);
                if presented % 20 == 1 {
                    println!("frame {presented}: {micros} us");
                }
            }
            Err(err) => return Err(format!("render: {err}")),
        }
        std::thread::sleep(Duration::from_millis(1));
    }

    println!(
        "presented {presented} frames in 3 s, {} occluded, average {} us, slowest {} us",
        view.frames_occluded(),
        if presented == 0 {
            0
        } else {
            total / u128::from(presented)
        },
        slowest
    );
    // Keep the last frame on screen briefly so a person can see it.
    std::thread::sleep(Duration::from_secs(2));
    drop(view);
    Ok(())
}
