//! Graphics devices: D3D11 on the GPU that a screen hangs on (the low-power one
//! where both have one), Direct2D,
//! DirectWrite, and the Windows compositor with its D2D interop device.

use windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
use windows::UI::Composition::{CompositionDrawingSurface, CompositionGraphicsDevice, Compositor};
use windows::Win32::Graphics::Direct2D::{D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1CreateFactory, ID2D1Device, ID2D1Factory1};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1};
use windows::Win32::Graphics::Direct3D11::{D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device};
use windows::Win32::Graphics::DirectWrite::{DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory, IDWriteFactory};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, DXGI_GPU_PREFERENCE_MINIMUM_POWER, IDXGIAdapter1, IDXGIDevice, IDXGIDevice3, IDXGIFactory6};
use windows::Win32::System::Memory::{HeapOptimizeResources, HeapSetInformation};
use windows::Win32::System::SystemServices::{HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION, HEAP_OPTIMIZE_RESOURCES_INFORMATION};
use windows::Win32::System::WinRT::Composition::ICompositorInterop;
use windows::core::{Interface, Result};

#[derive(Clone)]
pub struct RenderDevice {
    pub d3d: ID3D11Device,
    pub d2d_factory: ID2D1Factory1,
    pub d2d: ID2D1Device,
    pub dwrite: IDWriteFactory,
    pub compositor: Compositor,
    pub graphics: CompositionGraphicsDevice,
}

/// Whether a new graphics device can be made now (a driver that restarts
/// takes a moment).
pub fn works() -> bool {
    create_d3d().is_ok()
}

/// The GPUs, the integrated one first, so the NVIDIA one can stay asleep. The
/// next one is only looked at when it is asked for.
fn adapters() -> Result<impl Iterator<Item = IDXGIAdapter1>> {
    let factory: IDXGIFactory6 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }?;
    Ok((0..).map_while(move |i| unsafe { factory.EnumAdapterByGpuPreference(i, DXGI_GPU_PREFERENCE_MINIMUM_POWER) }.ok()))
}

/// Whether a screen hangs on it now.
fn has_screen(a: &IDXGIAdapter1) -> bool {
    unsafe { a.EnumOutputs(0) }.is_ok()
}

/// The first that `shows` something: what is drawn on another GPU than the
/// screen's is copied over with every frame, and with "second screen only" on a
/// laptop it flickered until the driver gave up (#506, #517).
fn first_with_screen<T>(all: impl Iterator<Item = T>, shows: impl Fn(&T) -> bool) -> Option<T> {
    let mut first = None;
    for a in all {
        if shows(&a) {
            return Some(a);
        }
        first = first.or(Some(a));
    }
    first
}

fn id_of(a: &IDXGIAdapter1) -> Option<(u32, i32)> {
    unsafe { a.GetDesc1() }.ok().map(|d| (d.AdapterLuid.LowPart, d.AdapterLuid.HighPart))
}

/// Whether to go over to another GPU: no screen hangs on ours any more, and one
/// does on another. With all screens asleep there is none anywhere.
fn goes_over(ours: (u32, i32), all: &[((u32, i32), bool)]) -> bool {
    !all.iter().any(|(id, shows)| *id == ours && *shows) && all.iter().any(|(_, shows)| *shows)
}

fn create_d3d() -> Result<ID3D11Device> {
    unsafe {
        let adapter = first_with_screen(adapters()?, has_screen).ok_or_else(|| windows::core::Error::from_hresult(windows::Win32::Graphics::Dxgi::DXGI_ERROR_NOT_FOUND))?;

        let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_0];
        let mut d3d = None;
        D3D11CreateDevice(
            &adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            Default::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut d3d),
            None,
            None,
        )?;
        d3d.ok_or_else(|| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))
    }
}

/// What Direct2D may keep for itself between two drawings (bytes).
const MOST_TEXTURES: u64 = 24 << 20;
/// It lets go in steps: what the first `rest` frees is gone with the next.
pub const RESTS: u32 = 3;
pub const NEXT_REST_MS: u32 = 1200;

impl RenderDevice {
    /// Needs a DispatcherQueue on the current thread (created in `main`).
    pub fn new() -> Result<Self> {
        let d3d = create_d3d()?;
        unsafe {
            let d2d_factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dxgi_device: IDXGIDevice = d3d.cast()?;
            let d2d = d2d_factory.CreateDevice(&dxgi_device)?;
            // It would keep up to 128 MB of pictures it may need again.
            d2d.SetMaximumTextureMemory(MOST_TEXTURES);
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;

            let compositor = Compositor::new()?;
            let interop: ICompositorInterop = compositor.cast()?;
            let graphics = interop.CreateGraphicsDevice(&d2d)?;

            Ok(Self { d3d, d2d_factory, d2d, dwrite, compositor, graphics })
        }
    }

    /// The same device with surfaces of its own. Windows puts surfaces together
    /// on large pictures, and one small surface that stays keeps all of its
    /// picture: what comes and goes is apart from the dock and the island, and
    /// takes its pictures with it.
    pub fn apart(&self) -> Self {
        let own = self.compositor.cast::<ICompositorInterop>().and_then(|c| unsafe { c.CreateGraphicsDevice(&self.d2d) });
        match own {
            Ok(graphics) => Self { graphics, ..self.clone() },
            Err(e) => {
                crate::log::debug(&format!("no surfaces apart: {e}"));
                self.clone()
            }
        }
    }

    /// Whether the screens now hang on another GPU than this one.
    pub fn is_elsewhere(&self) -> bool {
        let ours = self.d3d.cast::<IDXGIDevice>().and_then(|d| unsafe { d.GetAdapter() }).and_then(|a| a.cast::<IDXGIAdapter1>());
        let Some(ours) = ours.ok().as_ref().and_then(id_of) else { return false };
        let Ok(all) = adapters() else { return false };
        goes_over(ours, &all.filter_map(|a| Some((id_of(&a)?, has_screen(&a)))).collect::<Vec<_>>())
    }

    /// Nothing will be drawn for a while: hands back the memory that Direct2D,
    /// the graphics driver and the heaps keep for the next time. Drawing
    /// simply takes it again. The surfaces' pictures and the state Direct2D draws
    /// with stay as they are, as some of them are on the screen: with those
    /// handed back too, the island and the dock showed each other's on an AMD
    /// chip (#519). What comes and goes takes its own along (see `apart`).
    pub fn rest(&self) {
        unsafe {
            self.d2d.ClearResources(0);
            // What was let go of only goes once the driver has been told.
            if let Ok(c) = self.d3d.GetImmediateContext() {
                c.Flush();
            }
            if let Ok(d) = self.d3d.cast::<IDXGIDevice3>() {
                d.Trim();
            }
            let all = HEAP_OPTIMIZE_RESOURCES_INFORMATION { Version: HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION, Flags: 0 };
            if let Err(e) = HeapSetInformation(None, HeapOptimizeResources, Some((&raw const all).cast()), size_of_val(&all)) {
                crate::log::debug(&format!("heaps keep their spare memory: {e}"));
            }
        }
    }

    /// A premultiplied BGRA surface for D2D drawing, in physical pixels.
    pub fn create_surface(&self, w: f32, h: f32) -> Result<CompositionDrawingSurface> {
        self.graphics.CreateDrawingSurface(
            windows::Foundation::Size { Width: w.max(1.0), Height: h.max(1.0) },
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            DirectXAlphaMode::Premultiplied,
        )
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn it_draws_on_the_gpu_that_a_screen_hangs_on() {
        let pick = |all: &[(&'static str, bool)]| first_with_screen(all.iter().copied(), |(_, shows)| *shows).map(|(n, _)| n);
        assert_eq!(pick(&[("integrated", true), ("NVIDIA", true)]), Some("integrated"), "the other can sleep");
        assert_eq!(pick(&[("integrated", false), ("NVIDIA", true)]), Some("NVIDIA"));
        assert_eq!(pick(&[("integrated", false), ("NVIDIA", false)]), Some("integrated"), "all asleep");
        assert_eq!(pick(&[]), None);
    }

    #[test]
    fn it_goes_over_only_when_its_own_gpu_shows_nothing_and_another_does() {
        let (a, b) = ((1, 0), (2, 0));
        assert!(goes_over(a, &[(a, false), (b, true)]));
        assert!(!goes_over(b, &[(a, true), (b, true)]), "ours still shows something");
        assert!(!goes_over(b, &[(a, false), (b, false)]), "the screens only sleep");
        assert!(goes_over(a, &[(b, true)]), "ours was unplugged");
    }

    /// What this process holds: private bytes (MB), and how much of that its
    /// heaps have in use and reserved from Windows (MB).
    pub fn memory() -> String {
        #[repr(C)]
        #[derive(Default)]
        struct Counters([u32; 2], [usize; 9]);
        #[repr(C)]
        #[derive(Default)]
        struct Summary(u32, usize, usize, usize, usize);
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn K32GetProcessMemoryInfo(p: isize, c: *mut Counters, n: u32) -> i32;
            fn GetProcessHeaps(n: u32, h: *mut isize) -> u32;
            fn HeapSummary(h: isize, f: u32, s: *mut Summary) -> i32;
        }
        let (mut c, mut heaps) = (Counters::default(), [0isize; 64]);
        c.0[0] = size_of::<Counters>() as u32;
        let (mut used, mut held) = (0, 0);
        unsafe {
            K32GetProcessMemoryInfo(-1, &mut c, size_of::<Counters>() as u32);
            let n = GetProcessHeaps(64, heaps.as_mut_ptr()).min(64);
            for h in &heaps[..n as usize] {
                let mut s = Summary(size_of::<Summary>() as u32, 0, 0, 0, 0);
                HeapSummary(*h, 0, &mut s);
                used += s.1;
                held += s.2;
            }
        }
        let mb = |b: usize| b as f64 / 1048576.0;
        format!("private {:.1} MB, heaps use {:.1} of {:.1}", mb(c.1[8]), mb(used), mb(held))
    }

    /// What the graphics card's memory manager counts for this process (MB).
    pub fn graphics_mb(dev: &super::RenderDevice) -> f64 {
        use windows::Win32::Graphics::Dxgi::{DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter3, IDXGIDevice};
        use windows::core::Interface;
        let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        let asked = dev.d3d.cast::<IDXGIDevice>().and_then(|d| unsafe { d.GetAdapter() }).and_then(|a| a.cast::<IDXGIAdapter3>());
        if let Ok(a) = asked {
            let _ = unsafe { a.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info) };
        }
        info.CurrentUsage as f64 / 1048576.0
    }
}
