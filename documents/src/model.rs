use crate::pdf::PdfBackendHandle;
use rustx_common::shell_files::{read_config, read_regular, save_document, write_config};
use rustx_media::classify::command_exists;
use rustx_media::image_decode::{decode_image_file, DecodedImage};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::{BufWriter, Read, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Debug, Default)]
pub struct DocMetadata {
    pub title: String,
    pub author: String,
    pub subject: String,
    pub format: String,
    pub page_count: usize,
    pub word_count: usize,
    pub file_bytes: u64,
    pub extra: Vec<(String, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JumpTarget {
    Page(usize),
    Block(usize),
    Sheet(usize),
}

#[derive(Clone, Debug)]
pub struct TocItem {
    pub title: String,
    pub level: u8,
    pub target: JumpTarget,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineSpan {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
    pub link: bool,
}

impl InlineSpan {
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            bold: false,
            italic: false,
            code: false,
            strike: false,
            link: false,
        }
    }
}

#[derive(Clone, Debug)]
pub enum DocBlock {
    Heading { level: u8, text: String },
    Paragraph(Vec<InlineSpan>),
    ListItem {
        depth: u8,
        marker: String,
        spans: Vec<InlineSpan>,
    },
    Quote(Vec<InlineSpan>),
    CodeBlock { lang: String, code: String },
    Table {
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    Image {
        width: u32,
        height: u32,
        rgba: Vec<u8>,
        caption: String,
    },
    Rule,
    PageBreak(String),
}

#[derive(Clone, Debug)]
pub struct Slide {
    pub title: String,
    pub blocks: Vec<DocBlock>,
    pub notes: String,
}

#[derive(Clone, Debug)]
pub struct SheetData {
    pub name: String,
    pub rows: Vec<Vec<String>>,
    pub col_count: usize,
    pub truncated_note: Option<String>,
}

#[derive(Clone)]
pub enum RasterPageSource {
    Bytes(Arc<Vec<u8>>),
    File(PathBuf),
}

impl RasterPageSource {
    pub fn decode(&self, max_svg_dim: u32) -> Result<DecodedImage, String> {
        match self {
            RasterPageSource::Bytes(data) => {
                decode_image_bytes(data, max_svg_dim).ok_or_else(|| "Unsupported page image".into())
            }
            RasterPageSource::File(path) => decode_image_file(path, max_svg_dim),
        }
    }
}

pub struct TempSessionDir {
    pub path: PathBuf,
}

impl TempSessionDir {
    pub fn create(prefix: &str) -> Result<Arc<Self>, String> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("{}-{}-{}", prefix, std::process::id(), nanos));
        fs::DirBuilder::new().mode(0o700).create(&dir)
            .map_err(|e| format!("Failed creating temp dir: {}", e))?;
        Ok(Arc::new(Self { path: dir }))
    }
}

impl Drop for TempSessionDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

pub enum DocContent {
    Pdf(PdfBackendHandle),
    RasterPages {
        pages: Vec<RasterPageSource>,
        labels: Vec<String>,
        _temp_dir: Option<Arc<TempSessionDir>>,
    },
    Slides(Vec<Slide>),
    Reflow {
        blocks: Vec<DocBlock>,
    },
    Spreadsheet {
        sheets: Vec<SheetData>,
    },
    NeedsExternalTool {
        format: String,
        message: String,
        apt: &'static [&'static str],
        pacman: &'static [&'static str],
        dnf: &'static [&'static str],
        apk: &'static [&'static str],
    },
}

pub struct LoadedDoc {
    pub path: PathBuf,
    pub meta: DocMetadata,
    pub toc: Vec<TocItem>,
    pub content: DocContent,
}

pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let (mut i, mut j) = (0usize, 0usize);
    while i < ab.len() && j < bb.len() {
        let ca = ab[i];
        let cb = bb[j];
        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            let i0 = i;
            let j0 = j;
            while i < ab.len() && ab[i].is_ascii_digit() {
                i += 1;
            }
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1;
            }
            let sa = &a[i0..i];
            let sb = &b[j0..j];
            let na = sa.trim_start_matches('0');
            let nb = sb.trim_start_matches('0');
            let ord = na
                .len()
                .cmp(&nb.len())
                .then_with(|| na.cmp(nb))
                .then_with(|| sa.len().cmp(&sb.len()));
            if ord != Ordering::Equal {
                return ord;
            }
        } else {
            let ord = ca.to_ascii_lowercase().cmp(&cb.to_ascii_lowercase());
            if ord != Ordering::Equal {
                return ord;
            }
            i += 1;
            j += 1;
        }
    }
    ab.len().cmp(&bb.len())
}

pub fn append_span(spans: &mut Vec<InlineSpan>, span: InlineSpan) {
    if span.text.is_empty() {
        return;
    }
    if let Some(last) = spans.last_mut() {
        if last.bold == span.bold
            && last.italic == span.italic
            && last.code == span.code
            && last.strike == span.strike
            && last.link == span.link
        {
            last.text.push_str(&span.text);
            return;
        }
    }
    spans.push(span);
}

pub fn spans_plain_text(spans: &[InlineSpan]) -> String {
    let mut out = String::new();
    for s in spans {
        out.push_str(&s.text);
    }
    out
}

pub fn normalize_ws(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = false;
    for ch in raw.chars() {
        if ch.is_whitespace() {
            if !prev_space && !out.is_empty() {
                out.push(' ');
            }
            prev_space = true;
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}

pub const MAX_PART: u64 = 32 * 1024 * 1024;

pub fn read_text(path: &Path) -> Result<String, String> {
    let data = read_regular(path, MAX_PART).map_err(|e| e.to_string())?;
    String::from_utf8(data).map_err(|e| e.to_string())
}

pub fn read_part(reader: impl Read, limit: u64) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

pub fn read_zip_bytes<R: Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>, name: &str) -> Option<Vec<u8>> {
    let entry = zip.by_name(name).ok()?;
    if entry.size() > MAX_PART { return None; }
    read_part(entry, MAX_PART)
}

pub fn read_zip_string<R: Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>, name: &str) -> Option<String> {
    let bytes = read_zip_bytes(zip, name)?;
    Some(String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
}

pub fn decode_image_bytes(bytes: &[u8], max_dim: u32) -> Option<DecodedImage> {
    if bytes.is_empty() {
        return None;
    }
    let trim_head = String::from_utf8_lossy(&bytes[..bytes.len().min(256)]);
    if trim_head.contains("<svg") {
        let dir = TempSessionDir::create("rustx-svg-dec").ok()?;
        let p = dir.path.join("img.svg");
        fs::write(&p, bytes).ok()?;
        return decode_image_file(&p, max_dim).ok();
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let fmt = reader
        .format()
        .map(|f| format!("{:?}", f).to_uppercase())
        .unwrap_or_else(|| "IMG".to_string());
    use image::ImageDecoder;
    let decoder = reader.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    if u64::from(w) * u64::from(h) > 64 * 1024 * 1024 || decoder.total_bytes() > 256 * 1024 * 1024 {
        return None;
    }
    let dyn_img = image::DynamicImage::from_decoder(decoder).ok()?;
    let (w, h) = (dyn_img.width(), dyn_img.height());
    let scaled = if max_dim > 0 && (w > max_dim || h > max_dim) {
        dyn_img.resize(max_dim, max_dim, image::imageops::FilterType::Triangle)
    } else {
        dyn_img
    };
    let rgba = scaled.into_rgba8();
    let (rw, rh) = rgba.dimensions();
    Some(DecodedImage {
        width: rw,
        height: rh,
        rgba: rgba.into_raw(),
        format: fmt,
        file_bytes: bytes.len() as u64,
    })
}

pub fn count_blocks_words(blocks: &[DocBlock]) -> usize {
    let mut words = 0usize;
    for b in blocks {
        match b {
            DocBlock::Heading { text, .. } => words += text.split_whitespace().count(),
            DocBlock::Paragraph(sp) | DocBlock::Quote(sp) | DocBlock::ListItem { spans: sp, .. } => {
                for s in sp {
                    words += s.text.split_whitespace().count();
                }
            }
            DocBlock::CodeBlock { code, .. } => words += code.split_whitespace().count(),
            DocBlock::Table { headers, rows } => {
                for h in headers {
                    words += h.split_whitespace().count();
                }
                for r in rows {
                    for c in r {
                        words += c.split_whitespace().count();
                    }
                }
            }
            DocBlock::Image { caption, .. } => words += caption.split_whitespace().count(),
            DocBlock::Rule | DocBlock::PageBreak(_) => {}
        }
    }
    words
}

pub fn blocks_to_plain_text(blocks: &[DocBlock]) -> String {
    let mut out = String::new();
    for b in blocks {
        match b {
            DocBlock::Heading { text, .. } => {
                out.push_str(text);
                out.push_str("\n\n");
            }
            DocBlock::Paragraph(sp) => {
                out.push_str(&spans_plain_text(sp));
                out.push_str("\n\n");
            }
            DocBlock::ListItem { depth, marker, spans } => {
                for _ in 0..*depth {
                    out.push_str("  ");
                }
                if !marker.is_empty() {
                    out.push_str(marker);
                    out.push(' ');
                }
                out.push_str(&spans_plain_text(spans));
                out.push('\n');
            }
            DocBlock::Quote(sp) => {
                out.push_str("> ");
                out.push_str(&spans_plain_text(sp));
                out.push_str("\n\n");
            }
            DocBlock::CodeBlock { code, .. } => {
                out.push_str(code);
                out.push_str("\n\n");
            }
            DocBlock::Table { headers, rows } => {
                if !headers.is_empty() {
                    out.push_str(&headers.join("\t"));
                    out.push('\n');
                }
                for r in rows {
                    out.push_str(&r.join("\t"));
                    out.push('\n');
                }
                out.push('\n');
            }
            DocBlock::Image { caption, .. } => {
                if !caption.is_empty() {
                    out.push_str("[Image: ");
                    out.push_str(caption);
                    out.push_str("]\n\n");
                }
            }
            DocBlock::Rule => out.push_str("--------\n\n"),
            DocBlock::PageBreak(lbl) => {
                if !lbl.is_empty() {
                    out.push_str("--- ");
                    out.push_str(lbl);
                    out.push_str(" ---\n\n");
                }
            }
        }
    }
    out
}

pub fn slides_to_plain_text(slides: &[Slide]) -> String {
    let mut out = String::new();
    for (idx, s) in slides.iter().enumerate() {
        out.push_str(&format!("=== Slide {}: {} ===\n", idx + 1, s.title));
        out.push_str(&blocks_to_plain_text(&s.blocks));
        if !s.notes.trim().is_empty() {
            out.push_str("Notes: ");
            out.push_str(s.notes.trim());
            out.push_str("\n\n");
        }
    }
    out
}

pub fn export_sheet_csv(sheet: &SheetData, dest: &Path) -> Result<(), String> {
    save_document(dest, |file| write_csv(sheet, file)).map_err(|e| format!("CSV export failed: {e}"))
}

fn write_csv(sheet: &SheetData, file: &mut fs::File) -> std::io::Result<()> {
    let mut w = BufWriter::new(file);
    for row in &sheet.rows {
        for (i, cell) in row.iter().enumerate() {
            if i > 0 {
                w.write_all(b",")?;
            }
            if cell.contains([',', '"', '\n', '\r']) {
                let escaped = cell.replace('"', "\"\"");
                write!(w, "\"{}\"", escaped)?;
            } else {
                w.write_all(cell.as_bytes())?;
            }
        }
        w.write_all(b"\n")?;
    }
    w.flush()
}

pub fn first_available_cmd(cmds: &[&str]) -> Option<String> {
    for &c in cmds {
        if command_exists(c) {
            return Some(c.to_string());
        }
    }
    None
}

fn config_dir() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    home.is_absolute().then(|| home.join(".config/rustx-documents"))
}

#[derive(Default, Serialize, Deserialize)]
struct RecentStore {
    paths: Vec<String>,
}

const MAX_BOOKMARKED_DOCS: usize = 500;

#[derive(Default, Serialize, Deserialize)]
struct BookmarkStore {
    items: HashMap<String, Vec<usize>>,
    #[serde(default)]
    order: Vec<String>,
}

pub fn load_recent_docs() -> Vec<String> {
    let Some(dir) = config_dir() else { return Vec::new() };
    read_config(&dir.join("recent.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<RecentStore>(&s).ok())
        .map(|r| r.paths.into_iter().filter(|x| Path::new(x).is_file()).collect())
        .unwrap_or_default()
}

pub fn record_recent_doc(path: &Path) {
    let abs = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let key = abs.to_string_lossy().into_owned();
    let Some(dir) = config_dir() else { return };
    let _ = fs::create_dir_all(&dir);
    let mut items = load_recent_docs();
    items.retain(|x| x != &key);
    items.insert(0, key);
    items.truncate(16);
    if let Ok(json) = serde_json::to_string_pretty(&RecentStore { paths: items }) {
        let _ = write_config(&dir.join("recent.json"), &json);
    }
}

pub fn load_bookmarks(path: &Path) -> Vec<usize> {
    let abs = fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned();
    let Some(dir) = config_dir() else { return Vec::new() };
    let store = read_config(&dir.join("bookmarks.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<BookmarkStore>(&s).ok())
        .unwrap_or_default();
    store.items.get(&abs).cloned().unwrap_or_default()
}

fn apply_bookmark_toggle(store: &mut BookmarkStore, key: &str, target: usize) -> Vec<usize> {
    store.order.retain(|k| store.items.contains_key(k));
    if store.order.len() < store.items.len() {
        let mut legacy: Vec<String> = store
            .items
            .keys()
            .filter(|k| !store.order.contains(k))
            .cloned()
            .collect();
        legacy.sort();
        legacy.extend(std::mem::take(&mut store.order));
        store.order = legacy;
    }

    let mut set: BTreeSet<usize> = store
        .items
        .get(key)
        .map(|v| v.iter().copied().collect())
        .unwrap_or_default();
    if !set.insert(target) {
        set.remove(&target);
    }
    let updated: Vec<usize> = set.into_iter().collect();
    store.order.retain(|k| k != key);
    if updated.is_empty() {
        store.items.remove(key);
    } else {
        store.items.insert(key.to_string(), updated.clone());
        store.order.push(key.to_string());
    }
    if store.items.len() > MAX_BOOKMARKED_DOCS {
        let excess = store.items.len() - MAX_BOOKMARKED_DOCS;
        let to_evict = excess.min(store.order.len());
        for oldest in store.order.drain(..to_evict) {
            store.items.remove(&oldest);
        }
        while store.items.len() > MAX_BOOKMARKED_DOCS {
            if let Some(any) = store.items.keys().next().cloned() {
                store.items.remove(&any);
            } else {
                break;
            }
        }
    }
    updated
}

pub fn toggle_bookmark(path: &Path, target: usize) -> Vec<usize> {
    let abs = fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned();
    let Some(dir) = config_dir() else { return Vec::new() };
    let _ = fs::create_dir_all(&dir);
    let p = dir.join("bookmarks.json");
    let mut store = read_config(&p)
        .ok()
        .and_then(|s| serde_json::from_str::<BookmarkStore>(&s).ok())
        .unwrap_or_default();
    let updated = apply_bookmark_toggle(&mut store, &abs, target);
    if let Ok(json) = serde_json::to_string_pretty(&store) {
        let _ = write_config(&p, &json);
    }
    updated
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temporary_documents_are_private_and_parts_are_bounded() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempSessionDir::create("rustx-private-test").unwrap();
        assert_eq!(fs::metadata(&dir.path).unwrap().permissions().mode() & 0o077, 0);
        let path = dir.path.clone();
        drop(dir);
        assert!(!path.exists());
        assert_eq!(read_part(&b"123"[..], 3), Some(b"123".to_vec()));
        assert!(read_part(&b"1234"[..], 3).is_none());
    }

    #[test]
    fn natural_order_sorts_numbers_properly() {
        let mut items = ["page10.png", "page2.png", "page1.png", "Page20.png"];
        items.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(items, ["page1.png", "page2.png", "page10.png", "Page20.png"]);
    }

    #[test]
    fn csv_export_escapes_commas_and_quotes() {
        let sheet = SheetData {
            name: "Sheet1".into(),
            rows: vec![
                vec!["Name".into(), "Notes".into()],
                vec!["Alpha".into(), "Hello, \"RustX\"".into()],
            ],
            col_count: 2,
            truncated_note: None,
        };
        let dir = TempSessionDir::create("rustx-csv-test").unwrap();
        let out = dir.path.join("out.csv");
        export_sheet_csv(&sheet, &out).unwrap();
        let got = fs::read_to_string(&out).unwrap();
        assert_eq!(got, "Name,Notes\nAlpha,\"Hello, \"\"RustX\"\"\"\n");
    }

    #[test]
    fn bookmarks_store_caps_growth_and_evicts_oldest() {
        let mut store = BookmarkStore::default();
        for i in 0..(MAX_BOOKMARKED_DOCS + 5) {
            let key = format!("/docs/file-{i}.pdf");
            assert_eq!(apply_bookmark_toggle(&mut store, &key, 1), vec![1]);
        }
        assert_eq!(store.items.len(), MAX_BOOKMARKED_DOCS);
        assert_eq!(store.order.len(), MAX_BOOKMARKED_DOCS);
        for i in 0..5 {
            assert!(!store.items.contains_key(&format!("/docs/file-{i}.pdf")));
        }
        assert!(store.items.contains_key("/docs/file-5.pdf"));
        assert!(store
            .items
            .contains_key(&format!("/docs/file-{}.pdf", MAX_BOOKMARKED_DOCS + 4)));

        // Refreshing an existing oldest entry keeps it alive on the next eviction.
        assert_eq!(apply_bookmark_toggle(&mut store, "/docs/file-5.pdf", 2), vec![1, 2]);
        apply_bookmark_toggle(&mut store, "/docs/newest.pdf", 1);
        assert_eq!(store.items.len(), MAX_BOOKMARKED_DOCS);
        assert!(store.items.contains_key("/docs/file-5.pdf"));
        assert!(!store.items.contains_key("/docs/file-6.pdf"));

        // Removing the last bookmark on a document drops it from both maps.
        assert!(apply_bookmark_toggle(&mut store, "/docs/newest.pdf", 1).is_empty());
        assert!(!store.items.contains_key("/docs/newest.pdf"));
        assert!(!store.order.contains(&"/docs/newest.pdf".to_string()));

        // Legacy bookmarks.json without `order` deserializes and migrates cleanly.
        let mut legacy: BookmarkStore =
            serde_json::from_str(r#"{"items":{"/a.pdf":[1],"/b.pdf":[2]}}"#).unwrap();
        assert_eq!(apply_bookmark_toggle(&mut legacy, "/c.pdf", 3), vec![3]);
        assert_eq!(legacy.order, vec!["/a.pdf", "/b.pdf", "/c.pdf"]);
    }
}
