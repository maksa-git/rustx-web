use crate::model::{DocContent, DocMetadata, JumpTarget, LoadedDoc, TocItem};
use hayro::hayro_interpret::font::GlyphRun;
use hayro::hayro_interpret::{
    interpret_page, BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image,
    ImageDrawProps, InterpreterCache, InterpreterSettings, SoftMask, TransformExt,
};
use hayro::hayro_syntax::{LoadPdfError, Pdf};
use hayro::kurbo::{BezPath, Rect};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};
use rustx_media::image_decode::{rotate_90_ccw, rotate_90_cw, DecodedImage};
#[cfg(test)]
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

pub type PdfBackendHandle = Arc<PdfBackend>;

pub struct PdfBackend {
    pdf: Pdf,
    page_dims: Vec<(f32, f32)>,
    texts: Mutex<Vec<Option<String>>>,
}

impl PdfBackend {
    pub fn open_with_password(path: &Path, password: &str) -> Result<LoadedDoc, PdfOpenError> {
        let bytes = rustx_common::shell_files::read_regular(path, 256 * 1024 * 1024)
            .map_err(|e| PdfOpenError::Failed(format!("Read PDF failed: {}", e)))?;
        let file_bytes = bytes.len() as u64;
        let pdf = match Pdf::new_with_password(bytes, password) {
            Ok(p) => p,
            Err(LoadPdfError::Decryption(_)) => return Err(PdfOpenError::NeedsPassword),
            Err(e) => return Err(PdfOpenError::Failed(format!("Invalid PDF: {}", e))),
        };

        let pages = pdf.pages();
        let page_count = pages.len();
        let mut page_dims = Vec::with_capacity(page_count);
        let mut toc = Vec::with_capacity(page_count.min(200));
        for (i, p) in pages.iter().enumerate() {
            let (w, h) = p.render_dimensions();
            page_dims.push((w.max(1.0), h.max(1.0)));
            if i < 250 {
                toc.push(TocItem {
                    title: format!("Page {}", i + 1),
                    level: 1,
                    target: JumpTarget::Page(i),
                });
            }
        }

        let pdf_meta = pdf.metadata();
        let title = pdf_meta
            .title
            .as_deref()
            .map(decode_pdf_text_bytes)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                path.file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Document.pdf")
                    .to_string()
            });
        let author = pdf_meta
            .author
            .as_deref()
            .map(decode_pdf_text_bytes)
            .unwrap_or_default();
        let subject = pdf_meta
            .subject
            .as_deref()
            .map(decode_pdf_text_bytes)
            .unwrap_or_default();

        let mut extra = Vec::new();
        extra.push(("PDF Spec".into(), format!("{:?}", pdf.version())));
        extra.push(("Objects".into(), format!("{}", pdf.len())));
        if let Some(creator) = pdf_meta.creator.as_deref().map(decode_pdf_text_bytes) {
            if !creator.is_empty() {
                extra.push(("Creator".into(), creator));
            }
        }
        if let Some(producer) = pdf_meta.producer.as_deref().map(decode_pdf_text_bytes) {
            if !producer.is_empty() {
                extra.push(("Producer".into(), producer));
            }
        }

        let meta = DocMetadata {
            title,
            author,
            subject,
            format: "PDF".into(),
            page_count,
            word_count: 0,
            file_bytes,
            extra,
        };

        let handle = Arc::new(Self {
            pdf,
            page_dims,
            texts: Mutex::new(vec![None; page_count]),
        });

        Ok(LoadedDoc {
            path: path.to_path_buf(),
            meta,
            toc,
            content: DocContent::Pdf(handle),
        })
    }

    pub fn page_count(&self) -> usize {
        self.page_dims.len()
    }

    pub fn page_base_dims(&self, idx: usize) -> (f32, f32) {
        self.page_dims.get(idx).copied().unwrap_or((612.0, 792.0))
    }

    pub fn render_page(
        &self,
        page_idx: usize,
        zoom: f32,
        rot_quarters: u8,
        night_invert: bool,
    ) -> Result<DecodedImage, String> {
        let pages = self.pdf.pages();
        let page = pages
            .get(page_idx)
            .ok_or_else(|| format!("Page {} out of range", page_idx + 1))?;
        let (pw, ph) = page.render_dimensions();
        let pw = pw.max(1.0);
        let ph = ph.max(1.0);
        let max_scale = (3600.0 / pw).min(3600.0 / ph);
        let scale = zoom.clamp(0.2, 4.0).min(max_scale);
        if !scale.is_finite() || scale <= 0.0 || pw.min(ph) * scale < 1.0 {
            return Err("Invalid PDF page dimensions".into());
        }

        let cache = RenderCache::new();
        let interp = InterpreterSettings::default();
        let rset = RenderSettings::default();
        let pix = hayro::render(
            page,
            &cache,
            &interp,
            &rset,
            &PixmapSettings {
                x_scale: scale,
                y_scale: scale,
                bg_color: WHITE,
            },
        );

        let w = pix.width() as u32;
        let h = pix.height() as u32;
        let mut rgba = pix.data_as_u8_slice().to_vec();
        if night_invert {
            for px in rgba.chunks_exact_mut(4) {
                let r = 255u8.saturating_sub(px[0]);
                let g = 255u8.saturating_sub(px[1]);
                let b = 255u8.saturating_sub(px[2]);
                px[0] = ((r as u16 * 225) / 255 + 14).min(255) as u8;
                px[1] = ((g as u16 * 228) / 255 + 16).min(255) as u8;
                px[2] = ((b as u16 * 235) / 255 + 20).min(255) as u8;
                px[3] = 255;
            }
        }

        let mut img = DecodedImage {
            width: w,
            height: h,
            rgba,
            format: "PDF".into(),
            file_bytes: 0,
        };
        match rot_quarters % 4 {
            1 => img = rotate_90_cw(&img),
            2 => {
                img = rotate_90_cw(&rotate_90_cw(&img));
            }
            3 => img = rotate_90_ccw(&img),
            _ => {}
        }
        Ok(img)
    }

    pub fn extract_page_text(&self, page_idx: usize) -> String {
        if let Ok(guard) = self.texts.lock() {
            if let Some(Some(cached)) = guard.get(page_idx) {
                return cached.clone();
            }
        }
        let Some(page) = self.pdf.pages().get(page_idx) else {
            return String::new();
        };
        let (pw, ph) = page.render_dimensions();
        let cache = InterpreterCache::new();
        let mut ctx = Context::new(
            page.initial_transform(true).to_kurbo(),
            Rect::new(0.0, 0.0, pw.max(1.0) as f64, ph.max(1.0) as f64),
            &cache,
            page.xref(),
            InterpreterSettings::default(),
        );
        let mut dev = PdfTextCollector::default();
        interpret_page(page, &mut ctx, &mut dev);
        let text = dev.finish();
        if let Ok(mut guard) = self.texts.lock() {
            if let Some(slot) = guard.get_mut(page_idx) {
                *slot = Some(text.clone());
            }
        }
        text
    }

    pub fn search_all(&self, query: &str) -> Vec<(usize, usize)> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        let mut hits = Vec::new();
        for i in 0..self.page_count() {
            let text = self.extract_page_text(i).to_lowercase();
            let count = text.matches(&q).count();
            if count > 0 {
                hits.push((i, count));
            }
        }
        hits
    }
}

pub enum PdfOpenError {
    NeedsPassword,
    Failed(String),
}

#[derive(Default)]
struct PdfTextCollector {
    out: String,
    last_x: f64,
    last_y: f64,
    has_last: bool,
}

impl PdfTextCollector {
    fn finish(mut self) -> String {
        while self.out.ends_with(['\n', ' ']) {
            self.out.pop();
        }
        self.out
    }
}

impl<'a> Device<'a> for PdfTextCollector {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode, _: bool, _: bool) {}
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}

    fn draw_glyph_run(
        &mut self,
        glyph_run: &GlyphRun<'_, 'a>,
        props: DrawProps<'a>,
        _: &DrawMode,
    ) {
        let mut first_in_run = true;
        for glyph in glyph_run.glyphs() {
            let txt = match glyph.as_unicode() {
                Some(hayro::hayro_interpret::hayro_cmap::BfString::Char(c)) => {
                    let mut buf = [0u8; 4];
                    c.encode_utf8(&mut buf).to_string()
                }
                Some(hayro::hayro_interpret::hayro_cmap::BfString::String(s)) => s,
                None => {
                    let code = glyph.char_code();
                    if (0x20..=0x7E).contains(&code) {
                        char::from_u32(code).map(|c| c.to_string()).unwrap_or_default()
                    } else {
                        continue;
                    }
                }
            };
            if txt.is_empty() {
                continue;
            }
            let xf = props.transform * glyph.transform();
            let pt = xf.translation();
            if self.has_last {
                if (pt.y - self.last_y).abs() > 4.0 {
                    if !self.out.ends_with('\n') {
                        self.out.push('\n');
                    }
                } else if (first_in_run && (pt.x - self.last_x) > 8.0)
                    || (!first_in_run && (pt.x - self.last_x) > 26.0)
                {
                    if !self.out.ends_with([' ', '\n']) && !txt.starts_with(' ') {
                        self.out.push(' ');
                    }
                }
            }
            self.out.push_str(&txt);
            self.last_x = pt.x;
            self.last_y = pt.y;
            self.has_last = true;
            first_in_run = false;
        }
    }
}

fn decode_pdf_text_bytes(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&units).trim().to_string();
    }
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&units).trim().to_string();
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.trim().to_string();
    }
    bytes.iter().map(|&b| b as char).collect::<String>().trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::TempSessionDir;

    fn build_minimal_pdf(text: &str) -> Vec<u8> {
        let stream = format!("BT /F1 18 Tf 40 700 Td ({}) Tj ET", text);
        let objs = vec![
            "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_string(),
            "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_string(),
            "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 800] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>\nendobj\n".to_string(),
            "4 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n".to_string(),
            format!(
                "5 0 obj\n<< /Length {} >>\nstream\n{}\nendstream\nendobj\n",
                stream.len(),
                stream
            ),
        ];
        let mut pdf = b"%PDF-1.4\n".to_vec();
        let mut offsets = vec![0usize];
        for o in &objs {
            offsets.push(pdf.len());
            pdf.extend_from_slice(o.as_bytes());
        }
        let xref_pos = pdf.len();
        pdf.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
        for &off in &offsets[1..] {
            pdf.extend_from_slice(format!("{:010} 00000 n \n", off).as_bytes());
        }
        pdf.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
                objs.len() + 1,
                xref_pos
            )
            .as_bytes(),
        );
        pdf
    }

    #[test]
    fn hayro_renders_and_extracts_pdf_text() {
        let dir = TempSessionDir::create("rustx-pdf-test").unwrap();
        let path = dir.path.join("sample.pdf");
        fs::write(&path, build_minimal_pdf("Hello RustX PDF")).unwrap();
        let doc = match PdfBackend::open_with_password(&path, "") {
            Ok(d) => d,
            Err(PdfOpenError::NeedsPassword) => panic!("unexpected password"),
            Err(PdfOpenError::Failed(e)) => panic!("failed: {}", e),
        };
        assert_eq!(doc.meta.page_count, 1);
        let DocContent::Pdf(handle) = doc.content else {
            panic!("expected pdf");
        };
        let rendered = handle.render_page(0, 1.0, 0, false).unwrap();
        assert_eq!((rendered.width, rendered.height), (400, 800));
        let has_ink = rendered.rgba.chunks_exact(4).any(|px| px[0] < 240);
        assert!(has_ink, "PDF page should contain rendered dark ink pixels");
        let extracted = handle.extract_page_text(0);
        assert!(extracted.contains("Hello"), "extracted text: {:?}", extracted);
    }
}
