//! Still pictures: decoded with WIC only while drawing, so no copy stays in this process.

use windows::Win32::Foundation::{GENERIC_READ, HMODULE, HWND};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_SINGLETHREADED, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
    ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_PRESENT, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_DISCARD,
    DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIDevice, IDXGIDevice3, IDXGIFactory2, IDXGISwapChain1,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapCacheOnLoad, WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant,
    WICBitmapPaletteTypeCustom, WICBitmapTransformFlipHorizontal, WICBitmapTransformFlipVertical,
    WICBitmapTransformOptions, WICBitmapTransformRotate90, WICBitmapTransformRotate180,
    WICBitmapTransformRotate270, WICDecodeMetadataCacheOnDemand, WICRect,
};
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantToUInt32};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::core::{PCWSTR, Result, w};
use windows_core::Interface;

use crate::desktop::Picture;
use crate::model::{self, Framing};
use crate::util::wide;

fn factory() -> Result<IWICImagingFactory> {
    // SAFETY: COM is initialised on the UI thread.
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

/// Whether the file exists and Windows has a decoder for it.
pub fn can_open(path: &str) -> bool {
    let wide_path = wide(path);
    factory().is_ok_and(|f| {
        // SAFETY: `wide_path` is NUL-terminated and outlives the call.
        unsafe {
            f.CreateDecoderFromFilename(
                PCWSTR(wide_path.as_ptr()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
            .and_then(|d| d.GetFrame(0))
        }
        .is_ok()
    })
}

/// The rotation phone cameras record instead of turning the pixels (EXIF orientation).
fn orientation(value: u32) -> WICBitmapTransformOptions {
    let (r90, r180, r270) = (
        WICBitmapTransformRotate90,
        WICBitmapTransformRotate180,
        WICBitmapTransformRotate270,
    );
    let (fh, fv) = (
        WICBitmapTransformFlipHorizontal,
        WICBitmapTransformFlipVertical,
    );
    match value {
        2 => fh,
        3 => r180,
        4 => fv,
        5 => WICBitmapTransformOptions(r90.0 | fh.0),
        6 => r90,
        7 => WICBitmapTransformOptions(r270.0 | fh.0),
        8 => r270,
        _ => WICBitmapTransformOptions(0),
    }
}

/// The visible part of the picture, ready to copy to the screen.
struct Pixels {
    x: i32,
    y: i32,
    w: i32,
    data: Vec<u8>,
}

fn render(path: &str, framing: Framing, sw: i32, sh: i32) -> Result<Option<Pixels>> {
    let factory = factory()?;
    let wide_path = wide(path);
    // SAFETY: all pointers passed to WIC are valid for the duration of each call.
    unsafe {
        let decoder = factory.CreateDecoderFromFilename(
            PCWSTR(wide_path.as_ptr()),
            None,
            GENERIC_READ,
            WICDecodeMetadataCacheOnDemand,
        )?;
        let frame = decoder.GetFrame(0)?;

        let mut value = PROPVARIANT::default();
        let turn = frame
            .GetMetadataQueryReader()
            .and_then(|r| {
                r.GetMetadataByName(w!("/app1/ifd/{ushort=274}"), &mut value)
                    .or_else(|_| r.GetMetadataByName(w!("/ifd/{ushort=274}"), &mut value))
            })
            .and_then(|()| PropVariantToUInt32(&value))
            .map_or(WICBitmapTransformOptions(0), orientation);

        let converter = factory.CreateFormatConverter()?;
        converter.Initialize(
            &frame,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let mut source: IWICBitmapSource = converter.cast()?;
        if turn.0 != 0 {
            // Rotating needs the whole picture in memory for the length of this paint.
            let cached = factory.CreateBitmapFromSource(&source, WICBitmapCacheOnLoad)?;
            let rotator = factory.CreateBitmapFlipRotator()?;
            rotator.Initialize(&cached, turn)?;
            source = rotator.cast()?;
        }

        let (mut iw, mut ih) = (0, 0);
        source.GetSize(&mut iw, &mut ih)?;
        let dst = model::place(iw, ih, sw as u32, sh as u32, framing);

        if (dst.w as u32, dst.h as u32) != (iw, ih) {
            let scaler = factory.CreateBitmapScaler()?;
            scaler.Initialize(
                &source,
                dst.w as u32,
                dst.h as u32,
                WICBitmapInterpolationModeFant,
            )?;
            source = scaler.cast()?;
        }

        let flip = (if framing.flip_x {
            WICBitmapTransformFlipHorizontal.0
        } else {
            0
        }) | (if framing.flip_y {
            WICBitmapTransformFlipVertical.0
        } else {
            0
        });
        if flip != 0 {
            let cached = factory.CreateBitmapFromSource(&source, WICBitmapCacheOnLoad)?;
            let rotator = factory.CreateBitmapFlipRotator()?;
            rotator.Initialize(&cached, WICBitmapTransformOptions(flip))?;
            source = rotator.cast()?;
        }

        let (left, top) = (dst.x.max(0), dst.y.max(0));
        let w = (dst.x + dst.w).min(sw) - left;
        let h = (dst.y + dst.h).min(sh) - top;
        if w <= 0 || h <= 0 {
            return Ok(None);
        }
        let mut data = vec![0u8; w as usize * h as usize * 4];
        let area = WICRect {
            X: left - dst.x,
            Y: top - dst.y,
            Width: w,
            Height: h,
        };
        source.CopyPixels(&area, w as u32 * 4, &mut data)?;
        Ok(Some(Pixels {
            x: left,
            y: top,
            w,
            data,
        }))
    }
}

/// The whole screen: the picture over black, 32-bit BGRA.
fn compose(width: u32, height: u32, picture: &Picture) -> Vec<u8> {
    let mut screen = vec![0u8; width as usize * height as usize * 4];
    let (pixels, _) = screen.as_chunks_mut::<4>();
    pixels.fill([0, 0, 0, 255]);
    if let Ok(Some(px)) = render(&picture.path, picture.framing, width as i32, height as i32) {
        for (y, line) in px.data.chunks_exact(px.w as usize * 4).enumerate() {
            let start = (px.y as usize + y) * width as usize + px.x as usize;
            let (line, _) = line.as_chunks::<4>();
            for (to, from) in pixels[start..start + line.len()].iter_mut().zip(line) {
                // Premultiplied colours over black are the colours themselves.
                *to = [from[0], from[1], from[2], 255];
            }
        }
    }
    screen
}

/// The swap chain of one wallpaper window. Windows keeps showing its last frame.
pub struct Surface {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    chain: IDXGISwapChain1,
}

fn device() -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let mut error = windows::core::Error::empty();
    // WARP, Windows' software renderer, covers machines without a usable GPU.
    for driver in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
        let (mut device, mut context) = (None, None);
        // SAFETY: the out pointers are valid.
        let created = unsafe {
            D3D11CreateDevice(
                None,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_SINGLETHREADED,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        };
        match (created, device, context) {
            (Ok(()), Some(device), Some(context)) => return Ok((device, context)),
            (Err(e), ..) => error = e,
            _ => {}
        }
    }
    Err(error)
}

fn surface(hwnd: HWND, width: u32, height: u32) -> Result<Surface> {
    let (device, context) = device()?;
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
    // SAFETY: `hwnd` is a window of this thread and `desc` is complete.
    let chain = unsafe {
        let factory: IDXGIFactory2 = device.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()?;
        factory.CreateSwapChainForHwnd(&device, hwnd, &desc, None, None)?
    };
    Ok(Surface {
        device,
        context,
        chain,
    })
}

/// Puts the picture on the window, creating its swap chain the first time.
pub fn show(hwnd: HWND, width: u32, height: u32, picture: &Picture, slot: &mut Option<Surface>) {
    if slot.is_none() {
        *slot = surface(hwnd, width, height).ok();
    }
    let Some(s) = slot else { return };
    let screen = compose(width, height, picture);
    // SAFETY: `screen` holds exactly `height` rows of `width * 4` bytes, like the back buffer.
    let shown = unsafe {
        s.chain.GetBuffer::<ID3D11Texture2D>(0).and_then(|buffer| {
            s.context
                .UpdateSubresource(&buffer, 0, None, screen.as_ptr().cast(), width * 4, 0);
            s.chain.Present(0, DXGI_PRESENT(0)).ok()
        })
    };
    // SAFETY: releases what the driver cached for this upload.
    unsafe {
        s.context.ClearState();
        s.context.Flush();
        if let Ok(dxgi) = s.device.cast::<IDXGIDevice3>() {
            dxgi.Trim();
        }
    }
    // A lost device is replaced on the next picture.
    if shown.is_err() {
        *slot = None;
    }
}
