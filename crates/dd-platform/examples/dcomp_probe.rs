//! DirectComposition spike: can a foreign process composite a visual into the desktop?
//!
//! This answers one question with a screenshot: if a D3D11 + DirectComposition swap chain
//! is attached to the shell's desktop window, does the shell composite it *behind the
//! icons*?
//!
//! It is deliberately minimal and read-only with respect to the desktop configuration:
//! it creates a composition target for the desktop window, clears a composition swap
//! chain to magenta, commits, pumps messages for a few seconds and exits. Nothing is
//! parented, no wallpaper setting is touched, and the composition target dies with the
//! process.
//!
//! ```powershell
//! cargo run -p dd-platform --example dcomp_probe -- 25
//! ```
//!
//! Every step prints its HRESULT so a failure is explicit rather than "nothing appeared".

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
    ID3D11DeviceContext, ID3D11RenderTargetView, ID3D11Texture2D,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIDevice, IDXGIFactory2,
    IDXGISwapChain1,
};
use windows::core::{BOOL, Interface, Result};

fn main() {
    if let Err(err) = run() {
        eprintln!("dcomp probe failed: {err}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let seconds: u64 = std::env::args()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .unwrap_or(20);

    // Which desktop window? Use the same discovery the host uses, so the probe tests the
    // window the product would target.
    let Some((desktop, _dedicated, _above)) = dd_platform::desktop_host::desktop_window() else {
        eprintln!("no desktop window found");
        std::process::exit(2);
    };
    println!("desktop window: {desktop:?}");

    // SAFETY: all Direct3D/DirectComposition calls below are documented COM and device
    // creation calls. Every out-pointer points at a stack local that outlives the call,
    // every returned interface is owned here, and the composition target is released when
    // this function returns.
    unsafe {
        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            Default::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&raw mut device),
            None,
            Some(&raw mut context),
        )?;
        let device = device.expect("device");
        let context = context.expect("context");
        println!("d3d11 device created");

        let dxgi_device: IDXGIDevice = device.cast()?;
        let dcomp: IDCompositionDevice = DCompositionCreateDevice(&dxgi_device)?;
        println!("dcomp device created");

        // THE question: can a target be created for a window owned by Explorer?
        let target: IDCompositionTarget = match dcomp.CreateTargetForHwnd(desktop, false) {
            Ok(target) => {
                println!("CreateTargetForHwnd: OK (foreign HWND accepted)");
                target
            }
            Err(err) => {
                println!("CreateTargetForHwnd: FAILED: {err}");
                return Ok(());
            }
        };

        let visual: IDCompositionVisual = dcomp.CreateVisual()?;
        target.SetRoot(&visual)?;
        println!("visual set as target root");

        let mut rect = RECT::default();
        let _ = windows::Win32::UI::WindowsAndMessaging::GetWindowRect(desktop, &raw mut rect);
        let width = (rect.right - rect.left).max(1) as u32;
        let height = (rect.bottom - rect.top).max(1) as u32;
        println!("desktop rect: {width}x{height}");

        let factory: IDXGIFactory2 = CreateDXGIFactory1()?;
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width,
            Height: height,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: BOOL(0),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            Flags: 0,
        };
        let swapchain: IDXGISwapChain1 =
            factory.CreateSwapChainForComposition(&dxgi_device, &desc, None)?;
        println!("composition swap chain created");

        // Magenta, fully opaque, premultiplied.
        let buffer: ID3D11Texture2D = swapchain.GetBuffer(0)?;
        let mut view: Option<ID3D11RenderTargetView> = None;
        device.CreateRenderTargetView(&buffer, None, Some(&raw mut view))?;
        let view = view.expect("rtv");
        context.ClearRenderTargetView(&view, &[1.0, 0.0, 1.0, 1.0]);
        context.Flush();

        visual.SetContent(&swapchain)?;
        dcomp.Commit()?;
        swapchain.Present(0, DXGI_PRESENT(0)).ok()?;
        println!("first frame presented");

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
        while std::time::Instant::now() < deadline {
            // Keep presenting so the composition engine keeps a fresh buffer.
            let buffer: ID3D11Texture2D = swapchain.GetBuffer(0)?;
            let mut view: Option<ID3D11RenderTargetView> = None;
            device.CreateRenderTargetView(&buffer, None, Some(&raw mut view))?;
            if let Some(view) = view {
                context.ClearRenderTargetView(&view, &[1.0, 0.0, 1.0, 1.0]);
            }
            context.Flush();
            let _ = swapchain.Present(0, DXGI_PRESENT(0));
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        println!("probe finished");
    }

    Ok(())
}
