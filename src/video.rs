//! MP4 playback on its own thread: Media Foundation decodes on the GPU and Direct2D places
//! each frame on every monitor. Everything is released when the thread ends.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::Duration;

use windows::Win32::Foundation::{HMODULE, HWND, RECT, S_OK};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_OPTIONS_TARGET,
    D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_INTERPOLATION_MODE_LINEAR,
    D2D1CreateDevice, ID2D1Bitmap1, ID2D1DeviceContext,
};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D10::ID3D10Multithread;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11CreateDevice, ID3D11Device, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_PRESENT, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_DISCARD,
    DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIDevice, IDXGIFactory2, IDXGISurface, IDXGISwapChain1,
};
use windows::Win32::Media::MediaFoundation::{
    CLSID_MFMediaEngineClassFactory, IMFAttributes, IMFDXGIDeviceManager, IMFMediaEngine,
    IMFMediaEngineClassFactory, IMFMediaEngineNotify, IMFMediaEngineNotify_Impl,
    MF_MEDIA_ENGINE_CALLBACK, MF_MEDIA_ENGINE_DXGI_MANAGER, MF_MEDIA_ENGINE_EVENT_ERROR,
    MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, MF_VERSION, MFARGB, MFCreateAttributes,
    MFCreateDXGIDeviceManager, MFSTARTUP_FULL, MFShutdown, MFStartup,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::core::{BSTR, Result, implement};
use windows_core::Interface;
use windows_numerics::Matrix3x2;

use crate::desktop::Wall;
use crate::model::{self, Framing};
use crate::util::{WM_APP_VIDEO_ERROR, WM_APP_VIDEO_READY, post};

enum Command {
    Pause(bool),
    Mute(bool),
    Framing(Framing),
}

/// Handle of the playback thread. Dropping it stops the video without waiting.
pub struct Video {
    commands: Sender<Command>,
}

impl Video {
    pub fn pause(&self, on: bool) {
        let _ = self.commands.send(Command::Pause(on));
    }

    pub fn mute(&self, on: bool) {
        let _ = self.commands.send(Command::Mute(on));
    }

    pub fn framing(&self, framing: Framing) {
        let _ = self.commands.send(Command::Framing(framing));
    }
}

pub struct Start {
    pub path: String,
    pub framing: Framing,
    pub muted: bool,
    pub paused: bool,
    /// Sent back with the ready and error messages, to tell videos apart.
    pub generation: usize,
}

pub fn start(walls: &[Wall], start: Start) -> Video {
    let (commands, receiver) = channel();
    let screens: Vec<(isize, u32, u32)> = walls
        .iter()
        .map(|w| (w.hwnd.0 as isize, w.width, w.height))
        .collect();
    std::thread::spawn(move || {
        let generation = start.generation;
        // SAFETY: balanced by CoUninitialize after every COM object of `play` is gone.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            if MFStartup(MF_VERSION, MFSTARTUP_FULL).is_ok() {
                if play(&screens, &start, &receiver).is_err() {
                    post(WM_APP_VIDEO_ERROR, generation);
                }
                let _ = MFShutdown();
            } else {
                post(WM_APP_VIDEO_ERROR, generation);
            }
            CoUninitialize();
        }
    });
    Video { commands }
}

#[implement(IMFMediaEngineNotify)]
struct Notify {
    failed: Arc<AtomicBool>,
}

impl IMFMediaEngineNotify_Impl for Notify_Impl {
    fn EventNotify(&self, event: u32, _: usize, _: u32) -> Result<()> {
        if event == MF_MEDIA_ENGINE_EVENT_ERROR.0 as u32 {
            self.failed.store(true, Ordering::SeqCst);
        }
        Ok(())
    }
}

struct Screen {
    chain: IDXGISwapChain1,
    width: u32,
    height: u32,
}

struct Frame {
    texture: ID3D11Texture2D,
    bitmap: ID2D1Bitmap1,
    width: u32,
    height: u32,
}

fn properties(target: bool) -> D2D1_BITMAP_PROPERTIES1 {
    D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_IGNORE,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: if target {
            D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW
        } else {
            D2D1_BITMAP_OPTIONS_NONE
        },
        ..Default::default()
    }
}

fn new_frame(
    device: &ID3D11Device,
    context: &ID2D1DeviceContext,
    width: u32,
    height: u32,
) -> Result<Frame> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        ..Default::default()
    };
    // SAFETY: `desc` is complete and the out pointer is valid.
    unsafe {
        let mut texture = None;
        device.CreateTexture2D(&desc, None, Some(&mut texture))?;
        let texture = texture.ok_or_else(windows::core::Error::empty)?;
        let surface: IDXGISurface = texture.cast()?;
        let bitmap = context.CreateBitmapFromDxgiSurface(&surface, Some(&properties(false)))?;
        Ok(Frame {
            texture,
            bitmap,
            width,
            height,
        })
    }
}

fn draw(
    context: &ID2D1DeviceContext,
    screen: &Screen,
    frame: &Frame,
    framing: Framing,
) -> Result<()> {
    let r = model::place(
        frame.width,
        frame.height,
        screen.width,
        screen.height,
        framing,
    );
    let dest = D2D_RECT_F {
        left: r.x as f32,
        top: r.y as f32,
        right: (r.x + r.w) as f32,
        bottom: (r.y + r.h) as f32,
    };
    let mirror = Matrix3x2 {
        M11: if framing.flip_x { -1.0 } else { 1.0 },
        M12: 0.0,
        M21: 0.0,
        M22: if framing.flip_y { -1.0 } else { 1.0 },
        M31: if framing.flip_x {
            dest.left + dest.right
        } else {
            0.0
        },
        M32: if framing.flip_y {
            dest.top + dest.bottom
        } else {
            0.0
        },
    };
    let black = D2D1_COLOR_F {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 1.0,
    };
    // SAFETY: the back buffer is wrapped, drawn on and released before presenting.
    unsafe {
        let surface: IDXGISurface = screen.chain.GetBuffer(0)?;
        let target = context.CreateBitmapFromDxgiSurface(&surface, Some(&properties(true)))?;
        context.SetTarget(&target);
        context.BeginDraw();
        context.Clear(Some(&black));
        context.SetTransform(&mirror);
        context.DrawBitmap(
            &frame.bitmap,
            Some(&dest),
            1.0,
            D2D1_INTERPOLATION_MODE_LINEAR,
            None,
            None,
        );
        let drawn = context.EndDraw(None, None);
        context.SetTarget(None);
        drawn?;
        screen.chain.Present(0, DXGI_PRESENT(0)).ok()
    }
}

fn play(screens: &[(isize, u32, u32)], start: &Start, commands: &Receiver<Command>) -> Result<()> {
    // SAFETY: standard D3D11, Direct2D and Media Engine setup; every out pointer is valid.
    unsafe {
        let mut device = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
        let device: ID3D11Device = device.ok_or_else(windows::core::Error::empty)?;
        let _ = device
            .cast::<ID3D10Multithread>()?
            .SetMultithreadProtected(true);

        let dxgi: IDXGIDevice = device.cast()?;
        let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
        let context =
            D2D1CreateDevice(&dxgi, None)?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;

        let mut outputs = Vec::new();
        for &(hwnd, width, height) in screens {
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: width,
                Height: height,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                ..Default::default()
            };
            let chain =
                factory.CreateSwapChainForHwnd(&device, HWND(hwnd as *mut _), &desc, None, None)?;
            outputs.push(Screen {
                chain,
                width,
                height,
            });
        }

        let mut token = 0;
        let mut manager: Option<IMFDXGIDeviceManager> = None;
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager = manager.ok_or_else(windows::core::Error::empty)?;
        manager.ResetDevice(&device, token)?;

        let failed = Arc::new(AtomicBool::new(false));
        let notify: IMFMediaEngineNotify = Notify {
            failed: Arc::clone(&failed),
        }
        .into();
        let mut attributes: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attributes, 3)?;
        let attributes = attributes.ok_or_else(windows::core::Error::empty)?;
        attributes.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
        attributes.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &manager)?;
        attributes.SetUINT32(
            &MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT,
            DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32,
        )?;
        let class: IMFMediaEngineClassFactory =
            CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
        let engine: IMFMediaEngine = class.CreateInstance(0, &attributes)?;
        engine.SetLoop(true)?;
        engine.SetMuted(start.muted)?;
        engine.SetSource(&BSTR::from(start.path.as_str()))?;
        if !start.paused {
            engine.Play()?;
        }

        let result = frames(
            &engine, &device, &context, &outputs, start, commands, &failed,
        );
        let _ = engine.Shutdown();
        result
    }
}

fn frames(
    engine: &IMFMediaEngine,
    device: &ID3D11Device,
    context: &ID2D1DeviceContext,
    screens: &[Screen],
    start: &Start,
    commands: &Receiver<Command>,
    failed: &AtomicBool,
) -> Result<()> {
    let mut framing = start.framing;
    let mut paused = start.paused;
    let mut frame: Option<Frame> = None;
    let mut last = i64::MIN;
    let mut ready = false;
    loop {
        // While paused the thread sleeps until a command arrives.
        let command = if paused {
            commands.recv().map_err(|_| TryRecvError::Disconnected)
        } else {
            commands.try_recv()
        };
        match command {
            Ok(Command::Pause(on)) => {
                paused = on;
                // SAFETY: the engine is alive until this function returns.
                unsafe {
                    if on {
                        engine.Pause()?;
                    } else {
                        engine.Play()?;
                    }
                }
                continue;
            }
            // SAFETY: as above.
            Ok(Command::Mute(on)) => unsafe { engine.SetMuted(on)? },
            Ok(Command::Framing(new)) => {
                framing = new;
                if let Some(f) = &frame {
                    for screen in screens {
                        draw(context, screen, f, framing)?;
                    }
                }
                continue;
            }
            Err(TryRecvError::Disconnected) => return Ok(()),
            Err(TryRecvError::Empty) => {}
        }
        if failed.load(Ordering::SeqCst) {
            return Err(windows::core::Error::empty());
        }
        // SAFETY: the texture matches the size passed as destination.
        unsafe {
            let mut time = 0i64;
            let tick = (Interface::vtable(engine).OnVideoStreamTick)(engine.as_raw(), &mut time);
            if tick == S_OK && time != last {
                let (mut w, mut h) = (0u32, 0u32);
                engine.GetNativeVideoSize(Some(&mut w), Some(&mut h))?;
                if w > 0 && h > 0 {
                    if frame.as_ref().is_none_or(|f| (f.width, f.height) != (w, h)) {
                        frame = Some(new_frame(device, context, w, h)?);
                    }
                    if let Some(f) = &frame {
                        let area = RECT {
                            left: 0,
                            top: 0,
                            right: w as i32,
                            bottom: h as i32,
                        };
                        let black = MFARGB::default();
                        engine.TransferVideoFrame(&f.texture, None, &area, Some(&black))?;
                        for screen in screens {
                            draw(context, screen, f, framing)?;
                        }
                        last = time;
                        if !ready {
                            ready = true;
                            post(WM_APP_VIDEO_READY, start.generation);
                        }
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}
