#[derive(Debug, Clone)]
pub struct ProcessedImage {
    pub png_bytes: Vec<u8>,
    pub thumb_png_bytes: Vec<u8>,
    pub pixel_fingerprint: [u8; 32],
    pub width: u32,
    pub height: u32,
}

#[cfg(target_os = "windows")]
mod wic_impl {
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA,
        IWICBitmapDecoder, IWICBitmapFrameDecode, IWICBitmapScaler, IWICBitmapSource,
        IWICImagingFactory, WICBitmapDitherTypeNone, WICBitmapEncoderNoCache,
        WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnLoad,
    };
    use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize, IStream, STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET,
    };

    use super::ProcessedImage;
    use crate::error::{PanomError, PanomResult};

    const MAX_PIXELS: u64 = 64_000_000;
    const THUMB_MAX_DIM: u32 = 240;

    /// Ensures the current thread has COM initialized (MTA, or tolerates existing STA).
    struct ComMtaGuard(bool);

    impl ComMtaGuard {
        #[allow(unsafe_code)]
        fn ensure() -> PanomResult<Self> {
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            if hr.is_ok() {
                Ok(Self(true))
            } else if hr == RPC_E_CHANGED_MODE {
                Ok(Self(false))
            } else {
                Err(PanomError::Window(format!(
                    "WIC COM başlatılamadı: {}",
                    hr.message()
                )))
            }
        }
    }

    impl Drop for ComMtaGuard {
        fn drop(&mut self) {
            if self.0 {
                #[allow(unsafe_code)]
                unsafe {
                    CoUninitialize();
                }
            }
        }
    }

    #[allow(unsafe_code)]
    fn create_factory() -> PanomResult<IWICImagingFactory> {
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
            .map_err(|e| PanomError::Window(format!("WICImagingFactory oluşturulamadı: {e}")))
    }

    #[allow(unsafe_code)]
    fn stream_from_bytes(bytes: &[u8]) -> PanomResult<IStream> {
        unsafe {
            let stream = CreateStreamOnHGlobal(windows::Win32::Foundation::HGLOBAL::default(), true)
                .map_err(|e| PanomError::Window(format!("IStream oluşturulamadı: {e}")))?;
            let mut written = 0_u32;
            let len_u32 = u32::try_from(bytes.len())
                .map_err(|_| PanomError::Config("Görsel tamponu çok büyük".to_owned()))?;
            let hr = stream.Write(bytes.as_ptr().cast(), len_u32, Some(&raw mut written));
            if hr.is_err() || written != len_u32 {
                return Err(PanomError::Window(format!(
                    "IStream Write hatası: {}",
                    hr.message()
                )));
            }
            stream
                .Seek(0, STREAM_SEEK_SET, None)
                .map_err(|e| PanomError::Window(format!("IStream Seek hatası: {e}")))?;
            Ok(stream)
        }
    }

    #[allow(unsafe_code)]
    fn read_entire_stream(stream: &IStream) -> PanomResult<Vec<u8>> {
        unsafe {
            let mut stat = STATSTG::default();
            stream
                .Stat(&raw mut stat, STATFLAG_NONAME)
                .map_err(|e| PanomError::Window(format!("IStream Stat hatası: {e}")))?;
            let len = usize::try_from(stat.cbSize)
                .map_err(|_| PanomError::Config("Kodlanan görsel çok büyük".to_owned()))?;
            stream
                .Seek(0, STREAM_SEEK_SET, None)
                .map_err(|e| PanomError::Window(format!("IStream rewind hatası: {e}")))?;
            let mut buf = vec![0_u8; len];
            let mut read = 0_u32;
            let len_u32 = u32::try_from(len)
                .map_err(|_| PanomError::Config("Kodlanan görsel çok büyük".to_owned()))?;
            let hr = stream.Read(buf.as_mut_ptr().cast(), len_u32, Some(&raw mut read));
            if hr.is_err() {
                return Err(PanomError::Window(format!(
                    "IStream Read hatası: {}",
                    hr.message()
                )));
            }
            buf.truncate(read as usize);
            Ok(buf)
        }
    }

    /// Prepends a 14-byte `BITMAPFILEHEADER` to raw `CF_DIB`/`CF_DIBV5` bytes so WIC decodes any DIB cleanly.
    pub(crate) fn wrap_dib_as_bmp(dib: &[u8]) -> PanomResult<Vec<u8>> {
        if dib.len() < 40 {
            return Err(PanomError::Config("Geçersiz DIB başlığı (< 40 bayt)".to_owned()));
        }
        let header_size = u32::from_le_bytes([dib[0], dib[1], dib[2], dib[3]]);
        if header_size < 40 || (header_size as usize) > dib.len() {
            return Err(PanomError::Config("Bozuk DIB biSize alanı".to_owned()));
        }
        let bit_count = u16::from_le_bytes([dib[14], dib[15]]);
        let compression = u32::from_le_bytes([dib[16], dib[17], dib[18], dib[19]]);
        let clr_used = u32::from_le_bytes([dib[32], dib[33], dib[34], dib[35]]);

        let bitfields_bytes = if header_size == 40 {
            match compression {
                3 => 12_u32, // BI_BITFIELDS (3 DWORD color masks)
                6 => 16_u32, // BI_ALPHABITFIELDS (4 DWORD RGBA masks)
                _ => 0_u32,
            }
        } else {
            0_u32
        };
        let palette_entries = if clr_used > 0 {
            clr_used
        } else if bit_count <= 8 {
            1_u32 << bit_count
        } else {
            0_u32
        };
        let off_bits = 14_u32
            .saturating_add(header_size)
            .saturating_add(bitfields_bytes)
            .saturating_add(palette_entries.saturating_mul(4));
        let file_size = u32::try_from(14_usize.saturating_add(dib.len()))
            .map_err(|_| PanomError::Config("DIB > 4 GB desteklenmiyor".to_owned()))?;

        let mut out = Vec::with_capacity(14 + dib.len());
        out.extend_from_slice(b"BM");
        out.extend_from_slice(&file_size.to_le_bytes());
        out.extend_from_slice(&0_u32.to_le_bytes());
        out.extend_from_slice(&off_bits.to_le_bytes());
        out.extend_from_slice(dib);
        Ok(out)
    }

    #[allow(unsafe_code)]
    fn encode_source_as_png(
        factory: &IWICImagingFactory,
        source: &IWICBitmapSource,
    ) -> PanomResult<Vec<u8>> {
        unsafe {
            let out_stream = CreateStreamOnHGlobal(windows::Win32::Foundation::HGLOBAL::default(), true)
                .map_err(|e| PanomError::Window(format!("Çıktı IStream hatası: {e}")))?;
            let encoder = factory
                .CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())
                .map_err(|e| PanomError::Window(format!("WIC PNG encoder hatası: {e}")))?;
            encoder
                .Initialize(&out_stream, WICBitmapEncoderNoCache)
                .map_err(|e| PanomError::Window(format!("Encoder init hatası: {e}")))?;
            let mut frame = None;
            encoder
                .CreateNewFrame(&raw mut frame, std::ptr::null_mut())
                .map_err(|e| PanomError::Window(format!("Encoder CreateNewFrame hatası: {e}")))?;
            let frame = frame.ok_or_else(|| PanomError::Window("WIC frame boş".to_owned()))?;
            frame
                .Initialize(None)
                .map_err(|e| PanomError::Window(format!("Frame init hatası: {e}")))?;

            let (mut w, mut h) = (0_u32, 0_u32);
            source
                .GetSize(&raw mut w, &raw mut h)
                .map_err(|e| PanomError::Window(format!("Source GetSize hatası: {e}")))?;
            frame
                .SetSize(w, h)
                .map_err(|e| PanomError::Window(format!("Frame SetSize hatası: {e}")))?;
            let mut fmt = GUID_WICPixelFormat32bppBGRA;
            frame
                .SetPixelFormat(&raw mut fmt)
                .map_err(|e| PanomError::Window(format!("Frame SetPixelFormat hatası: {e}")))?;
            frame
                .WriteSource(source, std::ptr::null())
                .map_err(|e| PanomError::Window(format!("Frame WriteSource hatası: {e}")))?;
            frame
                .Commit()
                .map_err(|e| PanomError::Window(format!("Frame Commit hatası: {e}")))?;
            encoder
                .Commit()
                .map_err(|e| PanomError::Window(format!("Encoder Commit hatası: {e}")))?;

            read_entire_stream(&out_stream)
        }
    }

    #[allow(unsafe_code)]
    fn decode_to_bgra(
        factory: &IWICImagingFactory,
        encoded_bytes: &[u8],
    ) -> PanomResult<(IWICBitmapSource, u32, u32)> {
        unsafe {
            let stream = stream_from_bytes(encoded_bytes)?;
            let decoder: IWICBitmapDecoder = factory
                .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)
                .map_err(|e| PanomError::Window(format!("WIC decoder hatası: {e}")))?;
            let frame: IWICBitmapFrameDecode = decoder
                .GetFrame(0)
                .map_err(|e| PanomError::Window(format!("WIC frame hatası: {e}")))?;
            let (mut w, mut h) = (0_u32, 0_u32);
            frame
                .GetSize(&raw mut w, &raw mut h)
                .map_err(|e| PanomError::Window(format!("WIC boyut hatası: {e}")))?;
            if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
                return Err(PanomError::Config(format!(
                    "Görsel boyutu güvenli sınırlar dışında: {w}x{h}"
                )));
            }
            let converter = factory
                .CreateFormatConverter()
                .map_err(|e| PanomError::Window(format!("WIC converter hatası: {e}")))?;
            converter
                .Initialize(
                    &frame,
                    &GUID_WICPixelFormat32bppBGRA,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeCustom,
                )
                .map_err(|e| PanomError::Window(format!("BGRA dönüşüm hatası: {e}")))?;
            let src: IWICBitmapSource = windows::core::Interface::cast(&converter)
                .map_err(|e| PanomError::Window(format!("WIC interface cast hatası: {e}")))?;
            Ok((src, w, h))
        }
    }

    #[allow(unsafe_code)]
    pub fn process_clipboard_image(
        raw_png: Option<&[u8]>,
        raw_dib: Option<&[u8]>,
        max_image_bytes: usize,
    ) -> PanomResult<ProcessedImage> {
        let _com = ComMtaGuard::ensure()?;
        let (src_bgra, w, h, preserved_png, factory) = {
            let factory = create_factory()?;
            let (src_bgra, w, h, preserved_png) = if let Some(png) = raw_png {
                if png.len() > max_image_bytes {
                    return Err(PanomError::Config(
                        "Pano PNG görseli boyut sınırını aşıyor".to_owned(),
                    ));
                }
                let (src, w, h) = decode_to_bgra(&factory, png)?;
                (src, w, h, Some(png.to_vec()))
            } else if let Some(dib) = raw_dib {
                let bmp = wrap_dib_as_bmp(dib)?;
                let (src, w, h) = decode_to_bgra(&factory, &bmp)?;
                (src, w, h, None)
            } else {
                return Err(PanomError::Config("Görsel verisi bulunamadı".to_owned()));
            };
            (src_bgra, w, h, preserved_png, factory)
        };

        let stride = w
            .checked_mul(4)
            .ok_or_else(|| PanomError::Config("Görsel stride taşması".to_owned()))?;
        let buf_len = usize::try_from(u64::from(stride) * u64::from(h))
            .map_err(|_| PanomError::Config("Görsel bellek taşması".to_owned()))?;
        let mut bgra_pixels = vec![0_u8; buf_len];
        unsafe {
            src_bgra
                .CopyPixels(std::ptr::null(), stride, &mut bgra_pixels)
                .map_err(|e| PanomError::Window(format!("CopyPixels hatası: {e}")))?;
        }

        let mut hasher = blake3::Hasher::new();
        hasher.update(&w.to_le_bytes());
        hasher.update(&h.to_le_bytes());
        hasher.update(&bgra_pixels);
        let pixel_fingerprint = *hasher.finalize().as_bytes();

        let png_bytes = if let Some(p) = preserved_png {
            p
        } else {
            let encoded = encode_source_as_png(&factory, &src_bgra)?;
            if encoded.len() > max_image_bytes {
                return Err(PanomError::Config(
                    "Kodlanan PNG boyut sınırını aşıyor".to_owned(),
                ));
            }
            encoded
        };

        let max_side = w.max(h);
        let thumb_png_bytes = if max_side <= THUMB_MAX_DIM {
            png_bytes.clone()
        } else {
            let (tw, th) = if w >= h {
                let scaled_h = (u64::from(h) * u64::from(THUMB_MAX_DIM) / u64::from(w)).max(1);
                (THUMB_MAX_DIM, u32::try_from(scaled_h).unwrap_or(1))
            } else {
                let scaled_w = (u64::from(w) * u64::from(THUMB_MAX_DIM) / u64::from(h)).max(1);
                (u32::try_from(scaled_w).unwrap_or(1), THUMB_MAX_DIM)
            };
            unsafe {
                let scaler: IWICBitmapScaler = factory
                    .CreateBitmapScaler()
                    .map_err(|e| PanomError::Window(format!("WIC scaler hatası: {e}")))?;
                scaler
                    .Initialize(&src_bgra, tw, th, WICBitmapInterpolationModeFant)
                    .map_err(|e| PanomError::Window(format!("Thumbnail ölçekleme hatası: {e}")))?;
                let thumb_src: IWICBitmapSource = windows::core::Interface::cast(&scaler)
                    .map_err(|e| PanomError::Window(format!("Scaler cast hatası: {e}")))?;
                encode_source_as_png(&factory, &thumb_src)?
            }
        };

        Ok(ProcessedImage {
            png_bytes,
            thumb_png_bytes,
            pixel_fingerprint,
            width: w,
            height: h,
        })
    }

    #[allow(unsafe_code)]
    pub fn png_to_dib_bytes(png_bytes: &[u8]) -> PanomResult<Vec<u8>> {
        let _com = ComMtaGuard::ensure()?;
        let (w, h, stride, pixels) = {
            let factory = create_factory()?;
            let (src_bgra, w, h) = decode_to_bgra(&factory, png_bytes)?;
            let stride = w
                .checked_mul(4)
                .ok_or_else(|| PanomError::Config("DIB stride taşması".to_owned()))?;
            let pix_len = usize::try_from(u64::from(stride) * u64::from(h))
                .map_err(|_| PanomError::Config("DIB bellek taşması".to_owned()))?;
            let mut pixels = vec![0_u8; pix_len];
            unsafe {
                src_bgra
                    .CopyPixels(std::ptr::null(), stride, &mut pixels)
                    .map_err(|e| PanomError::Window(format!("CopyPixels hatası: {e}")))?;
            }
            (w, h, stride, pixels)
        };
        let pix_len = pixels.len();

        // Write bottom-up 32bpp BI_RGB BITMAPINFOHEADER + BGRA pixels for maximum CF_DIB app compatibility.
        let mut dib = Vec::with_capacity(40 + pix_len);
        dib.extend_from_slice(&40_u32.to_le_bytes()); // biSize
        dib.extend_from_slice(&i32::try_from(w).unwrap_or(1).to_le_bytes());
        dib.extend_from_slice(&i32::try_from(h).unwrap_or(1).to_le_bytes()); // positive => bottom-up
        dib.extend_from_slice(&1_u16.to_le_bytes()); // biPlanes
        dib.extend_from_slice(&32_u16.to_le_bytes()); // biBitCount
        dib.extend_from_slice(&0_u32.to_le_bytes()); // biCompression = BI_RGB
        dib.extend_from_slice(&u32::try_from(pix_len).unwrap_or(0).to_le_bytes());
        dib.extend_from_slice(&0_i32.to_le_bytes());
        dib.extend_from_slice(&0_i32.to_le_bytes());
        dib.extend_from_slice(&0_u32.to_le_bytes());
        dib.extend_from_slice(&0_u32.to_le_bytes());

        let row_bytes = stride as usize;
        for row in pixels.chunks_exact(row_bytes).rev() {
            dib.extend_from_slice(row);
        }
        Ok(dib)
    }

    #[allow(unsafe_code)]
    pub fn decode_png_to_bgra(png_bytes: &[u8]) -> PanomResult<(Vec<u8>, u32, u32)> {
        let _com = ComMtaGuard::ensure()?;
        let factory = create_factory()?;
        let (src_bgra, w, h) = decode_to_bgra(&factory, png_bytes)?;
        let stride = w
            .checked_mul(4)
            .ok_or_else(|| PanomError::Config("Görsel stride taşması".to_owned()))?;
        let buf_len = usize::try_from(u64::from(stride) * u64::from(h))
            .map_err(|_| PanomError::Config("Görsel bellek taşması".to_owned()))?;
        let mut pixels = vec![0_u8; buf_len];
        unsafe {
            src_bgra
                .CopyPixels(std::ptr::null(), stride, &mut pixels)
                .map_err(|e| PanomError::Window(format!("CopyPixels hatası: {e}")))?;
        }
        Ok((pixels, w, h))
    }

    #[allow(unsafe_code)]
    pub fn encode_bgra_to_png(bgra: &[u8], w: u32, h: u32) -> PanomResult<Vec<u8>> {
        let _com = ComMtaGuard::ensure()?;
        if w == 0 || h == 0 {
            return Err(PanomError::Config("Boş görsel PNG kodlanamaz".to_owned()));
        }
        let stride = w
            .checked_mul(4)
            .ok_or_else(|| PanomError::Config("PNG stride taşması".to_owned()))?;
        let expected_len = usize::try_from(u64::from(stride) * u64::from(h))
            .map_err(|_| PanomError::Config("PNG bellek taşması".to_owned()))?;
        if bgra.len() < expected_len {
            return Err(PanomError::Config("BGRA piksel tamponu yetersiz".to_owned()));
        }
        let factory = create_factory()?;
        let bmp = unsafe {
            factory
                .CreateBitmapFromMemory(w, h, &GUID_WICPixelFormat32bppBGRA, stride, bgra)
                .map_err(|e| PanomError::Window(format!("WIC bellek bitmap hatası: {e}")))?
        };
        let src: IWICBitmapSource = windows::core::Interface::cast(&bmp)
            .map_err(|e| PanomError::Window(format!("WIC bitmap cast hatası: {e}")))?;
        encode_source_as_png(&factory, &src)
    }

    #[allow(unsafe_code)]
    pub fn scale_bgra_wic(
        bgra: &[u8],
        src_w: u32,
        src_h: u32,
        dst_w: u32,
        dst_h: u32,
    ) -> PanomResult<Vec<u8>> {
        let _com = ComMtaGuard::ensure()?;
        if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
            return Err(PanomError::Config("Geçersiz ölçekleme boyutu".to_owned()));
        }
        let src_stride = src_w
            .checked_mul(4)
            .ok_or_else(|| PanomError::Config("Kaynak stride taşması".to_owned()))?;
        let dst_stride = dst_w
            .checked_mul(4)
            .ok_or_else(|| PanomError::Config("Hedef stride taşması".to_owned()))?;
        let dst_len = usize::try_from(u64::from(dst_stride) * u64::from(dst_h))
            .map_err(|_| PanomError::Config("Hedef bellek taşması".to_owned()))?;
        let factory = create_factory()?;
        let bmp = unsafe {
            factory
                .CreateBitmapFromMemory(
                    src_w,
                    src_h,
                    &GUID_WICPixelFormat32bppBGRA,
                    src_stride,
                    bgra,
                )
                .map_err(|e| PanomError::Window(format!("WIC bellek bitmap hatası: {e}")))?
        };
        let src: IWICBitmapSource = windows::core::Interface::cast(&bmp)
            .map_err(|e| PanomError::Window(format!("WIC bitmap cast hatası: {e}")))?;
        let scaler: IWICBitmapScaler = unsafe {
            factory
                .CreateBitmapScaler()
                .map_err(|e| PanomError::Window(format!("WIC scaler hatası: {e}")))?
        };
        unsafe {
            scaler
                .Initialize(&src, dst_w, dst_h, WICBitmapInterpolationModeFant)
                .map_err(|e| PanomError::Window(format!("WIC ölçekleme hatası: {e}")))?;
        }
        let mut out = vec![0_u8; dst_len];
        unsafe {
            scaler
                .CopyPixels(std::ptr::null(), dst_stride, &mut out)
                .map_err(|e| PanomError::Window(format!("Scaler CopyPixels hatası: {e}")))?;
        }
        Ok(out)
    }
}

#[cfg(not(target_os = "windows"))]
mod wic_impl {
    use super::ProcessedImage;
    use crate::error::{PanomError, PanomResult};

    pub fn process_clipboard_image(
        _raw_png: Option<&[u8]>,
        _raw_dib: Option<&[u8]>,
        _max_image_bytes: usize,
    ) -> PanomResult<ProcessedImage> {
        Err(PanomError::Window(
            "WIC görsel işleme yalnızca Windows ortamında çalışır".to_owned(),
        ))
    }

    pub fn png_to_dib_bytes(_png_bytes: &[u8]) -> PanomResult<Vec<u8>> {
        Err(PanomError::Window(
            "DIB dönüşümü yalnızca Windows ortamında çalışır".to_owned(),
        ))
    }

    pub fn decode_png_to_bgra(_png_bytes: &[u8]) -> PanomResult<(Vec<u8>, u32, u32)> {
        Err(PanomError::Window(
            "WIC PNG decode yalnızca Windows ortamında çalışır".to_owned(),
        ))
    }

    pub fn encode_bgra_to_png(_bgra: &[u8], _w: u32, _h: u32) -> PanomResult<Vec<u8>> {
        Err(PanomError::Window(
            "WIC PNG encode yalnızca Windows ortamında çalışır".to_owned(),
        ))
    }

    pub fn scale_bgra_wic(
        _bgra: &[u8],
        _src_w: u32,
        _src_h: u32,
        _dst_w: u32,
        _dst_h: u32,
    ) -> PanomResult<Vec<u8>> {
        Err(PanomError::Window(
            "WIC ölçekleme yalnızca Windows ortamında çalışır".to_owned(),
        ))
    }
}

pub use wic_impl::{
    decode_png_to_bgra, encode_bgra_to_png, png_to_dib_bytes, process_clipboard_image,
    scale_bgra_wic,
};
#[cfg(all(test, target_os = "windows"))]
pub(crate) use wic_impl::wrap_dib_as_bmp;

/// Decodes PNG/JPEG/BMP/GIF/TIFF bytes via Windows WIC and converts to 8-bit grayscale (`luma8`).
pub fn decode_image_bytes_to_luma8(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let (bgra, width, height) = decode_png_to_bgra(bytes).map_err(|e| e.to_string())?;
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "Görsel boyutu taşması".to_owned())?;
    if bgra.len() < expected {
        return Err("Eksik BGRA piksel tamponu".to_owned());
    }
    let mut luma = Vec::with_capacity((width as usize) * (height as usize));
    for px in bgra[..expected].as_chunks::<4>().0 {
        let blue = u16::from(px[0]);
        let green = u16::from(px[1]);
        let red = u16::from(px[2]);
        let lum = (red * 77 + green * 150 + blue * 29) >> 8;
        #[allow(clippy::cast_possible_truncation)]
        luma.push(lum as u8);
    }
    Ok((width, height, luma))
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageCropRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageRedactRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    #[serde(default)]
    pub mode: Option<String>,
}

/// Applies sensitive area redactions (solid dark bar or 12x12 pixel mosaic) followed by optional crop
/// to a packed 32bpp `BGRA` buffer. Pure-Rust coordinate-clamped operation.
#[allow(clippy::too_many_lines)]
pub fn apply_bgra_crop_and_redactions(
    src_bgra: &[u8],
    src_w: u32,
    src_h: u32,
    crop: Option<&ImageCropRect>,
    redactions: &[ImageRedactRect],
) -> crate::error::PanomResult<(Vec<u8>, u32, u32)> {
    let w_usize = usize::try_from(src_w)
        .map_err(|_| crate::error::PanomError::Config("Görsel genişliği geçersiz".to_owned()))?;
    let h_usize = usize::try_from(src_h)
        .map_err(|_| crate::error::PanomError::Config("Görsel yüksekliği geçersiz".to_owned()))?;
    let expected = w_usize
        .checked_mul(h_usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| crate::error::PanomError::Config("Görsel piksel tampon taşması".to_owned()))?;
    if src_w == 0 || src_h == 0 || src_bgra.len() < expected {
        return Err(crate::error::PanomError::Config(
            "Kaynak BGRA piksel verisi eksik veya boş".to_owned(),
        ));
    }

    let mut work = src_bgra[..expected].to_vec();
    let sw = i32::try_from(src_w).unwrap_or(i32::MAX);
    let sh = i32::try_from(src_h).unwrap_or(i32::MAX);

    for rect in redactions.iter().take(64) {
        if rect.width <= 0 || rect.height <= 0 {
            continue;
        }
        let x0 = rect.x.clamp(0, sw);
        let y0 = rect.y.clamp(0, sh);
        let x1 = rect.x.saturating_add(rect.width).clamp(0, sw);
        let y1 = rect.y.saturating_add(rect.height).clamp(0, sh);
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        let is_mosaic = rect
            .mode
            .as_deref()
            .is_some_and(|m| m.eq_ignore_ascii_case("mosaic"));
        if is_mosaic {
            let block = 12_i32;
            let mut tile_y = y0;
            while tile_y < y1 {
                let row_end = (tile_y + block).min(y1);
                let mut tile_x = x0;
                while tile_x < x1 {
                    let col_end = (tile_x + block).min(x1);
                    let mut sum_b = 0_u64;
                    let mut sum_g = 0_u64;
                    let mut sum_r = 0_u64;
                    let mut sum_a = 0_u64;
                    let mut count = 0_u64;
                    for py in tile_y..row_end {
                        for px in tile_x..col_end {
                            let idx = (usize::try_from(py).unwrap_or(0) * w_usize
                                + usize::try_from(px).unwrap_or(0))
                                * 4;
                            sum_b += u64::from(work[idx]);
                            sum_g += u64::from(work[idx + 1]);
                            sum_r += u64::from(work[idx + 2]);
                            sum_a += u64::from(work[idx + 3]);
                            count += 1;
                        }
                    }
                    if let (Some(ab_u), Some(ag_u), Some(ar_u), Some(aa_u)) = (
                        sum_b.checked_div(count),
                        sum_g.checked_div(count),
                        sum_r.checked_div(count),
                        sum_a.checked_div(count),
                    ) {
                        let ab = u8::try_from(ab_u).unwrap_or(0);
                        let ag = u8::try_from(ag_u).unwrap_or(0);
                        let ar = u8::try_from(ar_u).unwrap_or(0);
                        let aa = u8::try_from(aa_u).unwrap_or(255);
                        for py in tile_y..row_end {
                            for px in tile_x..col_end {
                                let idx = (usize::try_from(py).unwrap_or(0) * w_usize
                                    + usize::try_from(px).unwrap_or(0))
                                    * 4;
                                work[idx] = ab;
                                work[idx + 1] = ag;
                                work[idx + 2] = ar;
                                work[idx + 3] = aa;
                            }
                        }
                    }
                    tile_x = col_end;
                }
                tile_y = row_end;
            }
        } else {
            for py in y0..y1 {
                for px in x0..x1 {
                    let idx = (usize::try_from(py).unwrap_or(0) * w_usize
                        + usize::try_from(px).unwrap_or(0))
                        * 4;
                    work[idx] = 24;
                    work[idx + 1] = 18;
                    work[idx + 2] = 16;
                    work[idx + 3] = 255;
                }
            }
        }
    }

    if let Some(c) = crop
        && c.width > 0
        && c.height > 0
    {
        return crate::ocr::snip_overlay::crop_bgra_rect(
            &work, src_w, src_h, c.x, c.y, c.width, c.height,
        )
        .ok_or_else(|| {
            crate::error::PanomError::Config("Geçersiz kırpma dikdörtgeni".to_owned())
        });
    }

    Ok((work, src_w, src_h))
}

#[cfg(test)]
mod image_edit_tests {
    use super::*;

    #[test]
    fn redact_and_crop_bgra_modifies_exact_region() {
        let mut bgra = vec![200_u8; 4 * 10 * 10];
        // Set alpha = 255 for all pixels
        for px in bgra.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        let redactions = vec![ImageRedactRect {
            x: 2,
            y: 2,
            width: 3,
            height: 3,
            mode: Some("solid".to_owned()),
        }];
        let crop = ImageCropRect {
            x: 1,
            y: 1,
            width: 6,
            height: 6,
        };
        let (out, nw, nh) =
            apply_bgra_crop_and_redactions(&bgra, 10, 10, Some(&crop), &redactions)
                .expect("crop+redact");
        assert_eq!((nw, nh), (6, 6));
        // (1,1) in cropped coords = (2,2) original -> redacted dark bar
        let redacted_idx = (6 + 1) * 4;
        assert_eq!(out[redacted_idx], 24);
        assert_eq!(out[redacted_idx + 1], 18);
        assert_eq!(out[redacted_idx + 2], 16);
        // (0,0) in cropped coords = (1,1) original -> untouched
        assert_eq!(out[0], 200);
    }
}
