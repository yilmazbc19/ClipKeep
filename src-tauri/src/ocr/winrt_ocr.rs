use serde::Serialize;

use crate::error::PanomResult;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrWordBox {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrLineBox {
    pub text: String,
    pub words: Vec<OcrWordBox>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OcrRawRecognition {
    pub language_tag: String,
    pub angle_deg: f64,
    pub lines: Vec<OcrLineBox>,
    pub fallback_warning: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrLanguageInfo {
    pub tag: String,
    pub display_name: String,
}

/// Modular OCR backend trait (`WinRT` `Windows.Media.Ocr` default; extensible to Copilot+ NPU / AI providers).
pub trait OcrProvider: Send + Sync {
    fn available_languages(&self) -> Vec<OcrLanguageInfo>;
    fn max_image_dimension(&self) -> u32;
    fn recognize_bgra(
        &self,
        bgra: &[u8],
        width: u32,
        height: u32,
        preferred_lang: Option<&str>,
    ) -> PanomResult<OcrRawRecognition>;
}

#[cfg(target_os = "windows")]
mod winrt_impl {
    use std::sync::Once;
    use windows::Globalization::Language;
    use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows::Win32::System::Com::{
        COINIT_MULTITHREADED, CoIncrementMTAUsage, CoInitializeEx, CoUninitialize,
    };
    use windows::core::HSTRING;

    use super::{OcrLanguageInfo, OcrLineBox, OcrProvider, OcrRawRecognition, OcrWordBox};
    use crate::error::{PanomError, PanomResult};

    static PIN_WINRT_MTA: Once = Once::new();

    struct OcrComGuard(bool);

    impl OcrComGuard {
        #[allow(unsafe_code)]
        fn ensure() -> PanomResult<Self> {
            // Keep WinRT's process MTA alive across worker calls so CoUninitialize never unloads
            // Windows.Media.Ocr background threadpool callbacks mid-shutdown.
            PIN_WINRT_MTA.call_once(|| {
                let _ = unsafe { CoIncrementMTAUsage() };
            });
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            if hr.is_ok() {
                Ok(Self(true))
            } else if hr == RPC_E_CHANGED_MODE {
                Ok(Self(false))
            } else {
                Err(PanomError::Window(format!(
                    "OCR COM başlatılamadı: {}",
                    hr.message()
                )))
            }
        }
    }

    impl Drop for OcrComGuard {
        fn drop(&mut self) {
            if self.0 {
                #[allow(unsafe_code)]
                unsafe {
                    CoUninitialize();
                }
            }
        }
    }

    fn primary_subtag(tag: &str) -> &str {
        tag.split(['-', '_']).next().unwrap_or(tag).trim()
    }

    fn collect_available_languages() -> PanomResult<(Vec<Language>, Vec<OcrLanguageInfo>)> {
        let view = OcrEngine::AvailableRecognizerLanguages()
            .map_err(|e| PanomError::Window(format!("OCR dilleri sorgulanamadı: {e}")))?;
        let mut langs = Vec::new();
        let mut out = Vec::new();
        for lang in &view {
            let tag = lang
                .LanguageTag()
                .map(|s| s.to_string_lossy())
                .unwrap_or_default();
            let display_name = lang
                .DisplayName()
                .map_or_else(|_| tag.clone(), |s| s.to_string_lossy());
            if !tag.is_empty() {
                langs.push(lang);
                out.push(OcrLanguageInfo { tag, display_name });
            }
        }
        Ok((langs, out))
    }

    fn create_engine_dynamic(
        preferred_lang: Option<&str>,
    ) -> PanomResult<(OcrEngine, String, Option<String>)> {
        let (langs, infos) = collect_available_languages()?;
        if let Some(pref_raw) = preferred_lang.map(str::trim).filter(|s| !s.is_empty()) {
            // 1. Exact tag match among installed recognizer packs (e.g. "tr" or "en-US")
            for (idx, info) in infos.iter().enumerate() {
                if info.tag.eq_ignore_ascii_case(pref_raw)
                    && let Some(lang) = langs.get(idx)
                    && let Ok(engine) = OcrEngine::TryCreateFromLanguage(lang)
                {
                    return Ok((engine, info.tag.clone(), None));
                }
            }
            // 2. Primary language subtag match (e.g. configured "tr-TR" matches installed "tr")
            let pref_primary = primary_subtag(pref_raw);
            for (idx, info) in infos.iter().enumerate() {
                if primary_subtag(&info.tag).eq_ignore_ascii_case(pref_primary)
                    && let Some(lang) = langs.get(idx)
                    && let Ok(engine) = OcrEngine::TryCreateFromLanguage(lang)
                {
                    return Ok((engine, info.tag.clone(), None));
                }
            }
            // 3. Direct Language tag try
            if let Ok(lang) = Language::CreateLanguage(&HSTRING::from(pref_raw))
                && OcrEngine::IsLanguageSupported(&lang).unwrap_or(false)
                && let Ok(engine) = OcrEngine::TryCreateFromLanguage(&lang)
            {
                return Ok((engine, pref_raw.to_owned(), None));
            }
        }

        let build_warning = |used_tag: &str| -> Option<String> {
            preferred_lang
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|req| {
                    format!(
                        "Seçili '{req}' OCR dil paketi kurulu değil; '{used_tag}' kullanıldı. Windows Dil Ayarları'ndan ekleyebilirsiniz."
                    )
                })
        };

        // 4. User profile languages
        if let Ok(engine) = OcrEngine::TryCreateFromUserProfileLanguages() {
            let tag = engine
                .RecognizerLanguage()
                .and_then(|l| l.LanguageTag())
                .map_or_else(|_| "auto".to_owned(), |s| s.to_string_lossy());
            let warn = build_warning(&tag);
            return Ok((engine, tag, warn));
        }

        // 5. First installed recognizer pack
        if let (Some(first_info), Some(first_lang)) = (infos.first(), langs.first())
            && let Ok(engine) = OcrEngine::TryCreateFromLanguage(first_lang)
        {
            let warn = build_warning(&first_info.tag);
            return Ok((engine, first_info.tag.clone(), warn));
        }

        Err(PanomError::Config(
            "Yüklü Windows OCR dil paketi bulunamadı. Windows Ayarları'ndan Türkçe veya İngilizce dil paketini ekleyin."
                .to_owned(),
        ))
    }

    #[derive(Debug, Default, Clone, Copy)]
    pub struct WinRtOcrProvider;

    impl OcrProvider for WinRtOcrProvider {
        fn available_languages(&self) -> Vec<OcrLanguageInfo> {
            let Ok(_com) = OcrComGuard::ensure() else {
                return Vec::new();
            };
            collect_available_languages()
                .map(|(_, infos)| infos)
                .unwrap_or_default()
        }

        fn max_image_dimension(&self) -> u32 {
            let Ok(_com) = OcrComGuard::ensure() else {
                return 4096;
            };
            OcrEngine::MaxImageDimension()
                .unwrap_or(4096)
                .clamp(1024, 8192)
        }

        fn recognize_bgra(
            &self,
            bgra: &[u8],
            width: u32,
            height: u32,
            preferred_lang: Option<&str>,
        ) -> PanomResult<OcrRawRecognition> {
            let _com = OcrComGuard::ensure()?;
            let (engine, language_tag, fallback_warning) = create_engine_dynamic(preferred_lang)?;

            let w_i32 = i32::try_from(width)
                .map_err(|_| PanomError::Config("OCR genişlik sınırı aşıldı".to_owned()))?;
            let h_i32 = i32::try_from(height)
                .map_err(|_| PanomError::Config("OCR yükseklik sınırı aşıldı".to_owned()))?;
            let expected_len = usize::try_from(u64::from(width) * u64::from(height) * 4)
                .map_err(|_| PanomError::Config("OCR tampon taşması".to_owned()))?;
            if bgra.len() < expected_len {
                return Err(PanomError::Config("OCR BGRA tamponu eksik".to_owned()));
            }

            let writer = DataWriter::new()
                .map_err(|e| PanomError::Window(format!("WinRT DataWriter hatası: {e}")))?;
            writer
                .WriteBytes(&bgra[..expected_len])
                .map_err(|e| PanomError::Window(format!("DataWriter WriteBytes hatası: {e}")))?;
            let ibuf = writer
                .DetachBuffer()
                .map_err(|e| PanomError::Window(format!("DataWriter DetachBuffer hatası: {e}")))?;
            let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
                &ibuf,
                BitmapPixelFormat::Bgra8,
                w_i32,
                h_i32,
                BitmapAlphaMode::Premultiplied,
            )
            .map_err(|e| PanomError::Window(format!("SoftwareBitmap oluşturulamadı: {e}")))?;

            let async_op = engine
                .RecognizeAsync(&bitmap)
                .map_err(|e| PanomError::Window(format!("RecognizeAsync başlatılamadı: {e}")))?;
            let result = async_op
                .join()
                .map_err(|e| PanomError::Window(format!("Windows OCR tanıma hatası: {e}")))?;

            let angle_deg = result
                .TextAngle()
                .and_then(|r| r.Value())
                .unwrap_or(0.0);

            let mut lines = Vec::new();
            let raw_lines = result
                .Lines()
                .map_err(|e| PanomError::Window(format!("OCR satır okuma hatası: {e}")))?;
            for line in &raw_lines {
                let line_text = line
                    .Text()
                    .map(|s| s.to_string_lossy())
                    .unwrap_or_default();
                let mut words = Vec::new();
                if let Ok(raw_words) = line.Words() {
                    for word in &raw_words {
                        let text = word
                            .Text()
                            .map(|s| s.to_string_lossy())
                            .unwrap_or_default();
                        let rect = word.BoundingRect().unwrap_or_default();
                        if !text.trim().is_empty() {
                            words.push(OcrWordBox {
                                text,
                                x: rect.X,
                                y: rect.Y,
                                width: rect.Width,
                                height: rect.Height,
                            });
                        }
                    }
                }
                if !line_text.trim().is_empty() || !words.is_empty() {
                    lines.push(OcrLineBox {
                        text: line_text,
                        words,
                    });
                }
            }

            Ok(OcrRawRecognition {
                language_tag,
                angle_deg,
                lines,
                fallback_warning,
            })
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod winrt_impl {
    use super::{OcrLanguageInfo, OcrProvider, OcrRawRecognition};
    use crate::error::{PanomError, PanomResult};

    #[derive(Debug, Default, Clone, Copy)]
    pub struct WinRtOcrProvider;

    impl OcrProvider for WinRtOcrProvider {
        fn available_languages(&self) -> Vec<OcrLanguageInfo> {
            Vec::new()
        }
        fn max_image_dimension(&self) -> u32 {
            4096
        }
        fn recognize_bgra(
            &self,
            _bgra: &[u8],
            _width: u32,
            _height: u32,
            _preferred_lang: Option<&str>,
        ) -> PanomResult<OcrRawRecognition> {
            Err(PanomError::Window(
                "Windows.Media.Ocr yalnızca Windows ortamında çalışır".to_owned(),
            ))
        }
    }
}

pub use winrt_impl::WinRtOcrProvider;
