//! Still pictures: decoded with WIC only while painting, so nothing stays in memory.

use windows::Win32::Foundation::{GENERIC_READ, RECT};
use windows::Win32::Graphics::Gdi::{
    BITMAPINFO, BITMAPINFOHEADER, BLACK_BRUSH, DIB_RGB_COLORS, ExcludeClipRect, FillRect,
    GetStockObject, HBRUSH, HDC, SetDIBitsToDevice,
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
    h: i32,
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
            h,
            data,
        }))
    }
}

/// Paints the picture over a black background.
pub fn paint(dc: HDC, client: RECT, picture: Option<&Picture>) {
    let pixels = picture.and_then(|p| {
        render(&p.path, p.framing, client.right, client.bottom)
            .ok()
            .flatten()
    });
    // SAFETY: `dc` belongs to the running WM_PAINT; the DIB header matches `data`.
    unsafe {
        if let Some(px) = &pixels {
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: px.w,
                    biHeight: -px.h,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            SetDIBitsToDevice(
                dc,
                px.x,
                px.y,
                px.w as u32,
                px.h as u32,
                0,
                0,
                0,
                px.h as u32,
                px.data.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
            );
            ExcludeClipRect(dc, px.x, px.y, px.x + px.w, px.y + px.h);
        }
        FillRect(dc, &client, HBRUSH(GetStockObject(BLACK_BRUSH).0));
    }
}
