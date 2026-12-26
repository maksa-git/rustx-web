use crate::model::{
    append_span, count_blocks_words, decode_image_bytes, natural_cmp, normalize_ws,
    spans_plain_text, DocBlock, DocContent, DocMetadata, InlineSpan, JumpTarget, LoadedDoc,
    SheetData, Slide, TocItem, read_zip_bytes, read_zip_string, read_text, MAX_PART,
};
use calamine::{open_workbook_auto, Data, Reader as CalamineReader, Sheets};
use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::Reader;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::Path;
use zip::ZipArchive;

pub fn decode_general_ref(r: &BytesRef<'_>) -> String {
    if let Ok(Some(ch)) = r.resolve_char_ref() {
        return ch.to_string();
    }
    match r.as_ref() {
        "amp" => "&".into(),
        "lt" => "<".into(),
        "gt" => ">".into(),
        "quot" => "\"".into(),
        "apos" => "'".into(),
        "nbsp" => "\u{00A0}".into(),
        "ndash" => "–".into(),
        "mdash" => "—".into(),
        "hellip" => "…".into(),
        "lsquo" => "‘".into(),
        "rsquo" => "’".into(),
        "ldquo" => "“".into(),
        "rdquo" => "”".into(),
        "bull" => "•".into(),
        "copy" => "©".into(),
        "reg" => "®".into(),
        "trade" => "™".into(),
        "times" => "×".into(),
        "divide" => "÷".into(),
        "deg" => "°".into(),
        "plusmn" => "±".into(),
        "laquo" => "«".into(),
        "raquo" => "»".into(),
        other => format!("&{};", other),
    }
}

pub fn attr_local(e: &BytesStart<'_>, target_local: &str) -> Option<String> {
    for attr in e.attributes().flatten() {
        if attr.key.local_name().as_ref() == target_local {
            return Some(attr.value.into_owned());
        }
    }
    None
}

pub fn resolve_zip_rel(base_dir: &str, target: &str) -> String {
    let t = target.trim_start_matches('/');
    if target.starts_with('/') {
        return t.to_string();
    }
    let mut parts: Vec<&str> = if base_dir.is_empty() {
        Vec::new()
    } else {
        base_dir.split('/').filter(|s| !s.is_empty()).collect()
    };
    for seg in target.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

fn parse_rels_xml(xml: &str, base_dir: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut r = Reader::from_str(xml);
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "Relationship" => {
                if let (Some(id), Some(target)) = (attr_local(&e, "Id"), attr_local(&e, "Target"))
                {
                    map.insert(id, resolve_zip_rel(base_dir, &target));
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    map
}

fn parse_core_or_odf_meta(xml: &str) -> (String, String, String) {
    let (mut title, mut author, mut subject) = (String::new(), String::new(), String::new());
    let mut r = Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut cur: Option<&'static str> = None;
    let mut acc = String::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(e) => {
                cur = match e.local_name().as_ref() {
                    "title" => Some("title"),
                    "creator" => Some("author"),
                    "subject" | "description" => Some("subject"),
                    _ => None,
                };
                acc.clear();
            }
            Event::Text(e) => {
                if cur.is_some() {
                    acc.push_str(e.as_ref());
                }
            }
            Event::GeneralRef(gr) => {
                if cur.is_some() {
                    acc.push_str(&decode_general_ref(&gr));
                }
            }
            Event::End(_) => {
                let v = acc.trim().to_string();
                match cur.take() {
                    Some("title") if title.is_empty() => title = v,
                    Some("author") if author.is_empty() => author = v,
                    Some("subject") if subject.is_empty() => subject = v,
                    _ => {}
                }
                acc.clear();
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    (title, author, subject)
}

pub fn load_docx(path: &Path) -> Result<LoadedDoc, String> {
    let file_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let f = File::open(path).map_err(|e| format!("Cannot open DOCX: {}", e))?;
    let mut zip = ZipArchive::new(BufReader::new(f)).map_err(|e| format!("Invalid DOCX zip: {}", e))?;

    let (mut title, author, subject) = read_zip_string(&mut zip, "docProps/core.xml")
        .map(|x| parse_core_or_odf_meta(&x))
        .unwrap_or_default();
    if title.is_empty() {
        title = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Document.docx")
            .to_string();
    }

    let rels = read_zip_string(&mut zip, "word/_rels/document.xml.rels")
        .map(|x| parse_rels_xml(&x, "word"))
        .unwrap_or_default();
    let doc_xml =
        read_zip_string(&mut zip, "word/document.xml").ok_or("Missing word/document.xml")?;

    // Decode only referenced parts. Keep a budget for all retained RGBA blocks,
    // including multiple references to the same picture.
    let mut image_budget = 128 * 1024 * 1024usize;

    let mut blocks: Vec<DocBlock> = Vec::new();
    let mut toc: Vec<TocItem> = Vec::new();

    let mut r = Reader::from_str(&doc_xml);
    let mut buf = Vec::new();
    let mut in_p = false;
    let mut in_r = false;
    let mut in_t = false;
    let mut in_rpr = false;
    let mut p_style = String::new();
    let mut is_list = false;
    let mut ilvl: u8 = 0;
    let mut p_spans: Vec<InlineSpan> = Vec::new();
    let mut r_bold = false;
    let mut r_italic = false;
    let mut r_strike = false;
    let mut r_text = String::new();
    let mut pending_imgs: Vec<String> = Vec::new();

    let mut in_tbl = false;
    let mut in_tr = false;
    let mut in_tc = false;
    let mut cur_tbl_rows: Vec<Vec<String>> = Vec::new();
    let mut cur_tr: Vec<String> = Vec::new();
    let mut cur_tc_parts: Vec<String> = Vec::new();

    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(e) => match e.local_name().as_ref() {
                "tbl" => {
                    in_tbl = true;
                    cur_tbl_rows.clear();
                }
                "tr" if in_tbl => {
                    in_tr = true;
                    cur_tr.clear();
                }
                "tc" if in_tr => {
                    in_tc = true;
                    cur_tc_parts.clear();
                }
                "p" => {
                    in_p = true;
                    p_style.clear();
                    is_list = false;
                    ilvl = 0;
                    p_spans.clear();
                    pending_imgs.clear();
                }
                "pStyle" if in_p => {
                    if let Some(v) = attr_local(&e, "val") {
                        p_style = v;
                    }
                }
                "numPr" if in_p => is_list = true,
                "ilvl" if in_p => {
                    if let Some(v) = attr_local(&e, "val") {
                        ilvl = v.parse().unwrap_or(0);
                    }
                }
                "r" if in_p => {
                    in_r = true;
                    r_bold = false;
                    r_italic = false;
                    r_strike = false;
                    r_text.clear();
                }
                "rPr" if in_r => in_rpr = true,
                "b" if in_rpr => r_bold = attr_local(&e, "val").as_deref() != Some("0"),
                "i" if in_rpr => r_italic = attr_local(&e, "val").as_deref() != Some("0"),
                "strike" if in_rpr => r_strike = attr_local(&e, "val").as_deref() != Some("0"),
                "t" | "delText" if in_r => in_t = true,
                "blip" if in_p => {
                    if let Some(rid) = attr_local(&e, "embed") {
                        if let Some(target) = rels.get(&rid) {
                            pending_imgs.push(target.clone());
                        }
                    }
                }
                _ => {}
            },
            Event::Empty(e) => match e.local_name().as_ref() {
                "pStyle" if in_p => {
                    if let Some(v) = attr_local(&e, "val") {
                        p_style = v;
                    }
                }
                "numPr" if in_p => is_list = true,
                "ilvl" if in_p => {
                    if let Some(v) = attr_local(&e, "val") {
                        ilvl = v.parse().unwrap_or(0);
                    }
                }
                "b" if in_rpr => r_bold = attr_local(&e, "val").as_deref() != Some("0"),
                "i" if in_rpr => r_italic = attr_local(&e, "val").as_deref() != Some("0"),
                "strike" if in_rpr => r_strike = attr_local(&e, "val").as_deref() != Some("0"),
                "tab" if in_r => r_text.push('\t'),
                "br" | "cr" if in_r => r_text.push(' '),
                "blip" if in_p => {
                    if let Some(rid) = attr_local(&e, "embed") {
                        if let Some(target) = rels.get(&rid) {
                            pending_imgs.push(target.clone());
                        }
                    }
                }
                _ => {}
            },
            Event::Text(e) if in_t => r_text.push_str(e.as_ref()),
            Event::GeneralRef(gr) if in_t => r_text.push_str(&decode_general_ref(&gr)),
            Event::End(e) => match e.local_name().as_ref() {
                "t" | "delText" => in_t = false,
                "rPr" => in_rpr = false,
                "r" => {
                    in_r = false;
                    if !r_text.is_empty() {
                        append_span(
                            &mut p_spans,
                            InlineSpan {
                                text: std::mem::take(&mut r_text),
                                bold: r_bold,
                                italic: r_italic,
                                code: false,
                                strike: r_strike,
                                link: false,
                            },
                        );
                    }
                }
                "p" => {
                    in_p = false;
                    let plain = normalize_ws(&spans_plain_text(&p_spans));
                    if in_tc {
                        if !plain.is_empty() {
                            cur_tc_parts.push(plain);
                        }
                    } else {
                        if !plain.is_empty() {
                            let low_s = p_style.to_ascii_lowercase();
                            let heading_lvl = if low_s == "title" {
                                Some(1)
                            } else if low_s == "subtitle" {
                                Some(2)
                            } else if let Some(rest) = low_s.strip_prefix("heading") {
                                Some(rest.trim().parse::<u8>().unwrap_or(1).clamp(1, 6))
                            } else if low_s == "quote" || low_s == "intensequote" {
                                blocks.push(DocBlock::Quote(std::mem::take(&mut p_spans)));
                                None
                            } else {
                                None
                            };
                            if let Some(lvl) = heading_lvl {
                                let idx = blocks.len();
                                toc.push(TocItem {
                                    title: plain.clone(),
                                    level: lvl,
                                    target: JumpTarget::Block(idx),
                                });
                                blocks.push(DocBlock::Heading {
                                    level: lvl,
                                    text: plain,
                                });
                            } else if is_list {
                                blocks.push(DocBlock::ListItem {
                                    depth: ilvl.min(4),
                                    marker: "•".into(),
                                    spans: std::mem::take(&mut p_spans),
                                });
                            } else if !p_spans.is_empty() {
                                blocks.push(DocBlock::Paragraph(std::mem::take(&mut p_spans)));
                            }
                        }
                        for img_path in pending_imgs.drain(..) {
                            if img_path.starts_with("word/media/") {
                                if let Some(dec) = read_zip_bytes(&mut zip, &img_path)
                                    .and_then(|bytes| decode_image_bytes(&bytes, 820))
                                {
                                    image_budget = image_budget.checked_sub(dec.rgba.len())
                                        .ok_or("DOCX embedded images exceed 128 MiB")?;
                                    let cap = Path::new(&img_path)
                                        .file_name()
                                        .and_then(|s| s.to_str())
                                        .unwrap_or("")
                                        .to_string();
                                    blocks.push(DocBlock::Image {
                                        width: dec.width,
                                        height: dec.height,
                                        rgba: dec.rgba,
                                        caption: cap,
                                    });
                                }
                            }
                        }
                    }
                }
                "tc" if in_tr => {
                    in_tc = false;
                    cur_tr.push(cur_tc_parts.join(" "));
                }
                "tr" if in_tbl => {
                    in_tr = false;
                    if !cur_tr.is_empty() {
                        cur_tbl_rows.push(std::mem::take(&mut cur_tr));
                    }
                }
                "tbl" if in_tbl => {
                    in_tbl = false;
                    if !cur_tbl_rows.is_empty() {
                        let headers = cur_tbl_rows.remove(0);
                        blocks.push(DocBlock::Table {
                            headers,
                            rows: std::mem::take(&mut cur_tbl_rows),
                        });
                    }
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    if blocks.is_empty() {
        blocks.push(DocBlock::Paragraph(vec![InlineSpan::plain("(Empty document)")]));
    }
    let words = count_blocks_words(&blocks);
    let pages = (words / 300).max(1);
    Ok(LoadedDoc {
        path: path.to_path_buf(),
        meta: DocMetadata {
            title,
            author,
            subject,
            format: "DOCX".into(),
            page_count: pages,
            word_count: words,
            file_bytes,
            extra: vec![("Sections".into(), toc.len().to_string())],
        },
        toc: toc.clone(),
        content: DocContent::Reflow { blocks },
    })
}

pub fn load_odt(path: &Path) -> Result<LoadedDoc, String> {
    let file_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let f = File::open(path).map_err(|e| format!("Cannot open ODT: {}", e))?;
    let mut zip = ZipArchive::new(BufReader::new(f)).map_err(|e| format!("Invalid ODT zip: {}", e))?;

    let (mut title, author, subject) = read_zip_string(&mut zip, "meta.xml")
        .map(|x| parse_core_or_odf_meta(&x))
        .unwrap_or_default();
    if title.is_empty() {
        title = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Document.odt")
            .to_string();
    }
    let content_xml =
        read_zip_string(&mut zip, "content.xml").ok_or("Missing content.xml in ODT")?;

    let mut blocks: Vec<DocBlock> = Vec::new();
    let mut toc: Vec<TocItem> = Vec::new();
    let mut r = Reader::from_str(&content_xml);
    let mut buf = Vec::new();
    let mut list_depth: i32 = 0;
    let mut in_text_block: Option<(bool, u8)> = None;
    let mut cur_spans: Vec<InlineSpan> = Vec::new();
    let mut cur_text = String::new();
    let mut bold = false;
    let mut italic = false;

    let mut in_table = false;
    let mut cur_rows: Vec<Vec<String>> = Vec::new();
    let mut cur_row: Vec<String> = Vec::new();
    let mut in_cell = false;
    let mut cell_parts: Vec<String> = Vec::new();

    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(e) => match e.local_name().as_ref() {
                "list" => list_depth += 1,
                "table" => {
                    in_table = true;
                    cur_rows.clear();
                }
                "table-row" if in_table => cur_row.clear(),
                "table-cell" if in_table => {
                    in_cell = true;
                    cell_parts.clear();
                }
                "h" => {
                    let lvl = attr_local(&e, "outline-level")
                        .and_then(|s| s.parse::<u8>().ok())
                        .unwrap_or(1)
                        .clamp(1, 6);
                    in_text_block = Some((true, lvl));
                    cur_spans.clear();
                    cur_text.clear();
                }
                "p" => {
                    in_text_block = Some((false, 0));
                    cur_spans.clear();
                    cur_text.clear();
                }
                "span" if in_text_block.is_some() => {
                    if let Some(st) = attr_local(&e, "style-name") {
                        let sl = st.to_ascii_lowercase();
                        bold = sl.contains("bold") || sl.contains("strong");
                        italic = sl.contains("italic") || sl.contains("emph");
                    }
                }
                _ => {}
            },
            Event::Empty(e) => match e.local_name().as_ref() {
                "s" if in_text_block.is_some() => {
                    let c = attr_local(&e, "c").and_then(|s| s.parse().ok()).unwrap_or(1);
                    for _ in 0..c.min(16) {
                        cur_text.push(' ');
                    }
                }
                "tab" if in_text_block.is_some() => cur_text.push('\t'),
                "line-break" if in_text_block.is_some() => cur_text.push(' '),
                "image" if !in_cell => {
                    if let Some(href) = attr_local(&e, "href") {
                        let clean = href.trim_start_matches("./");
                        if let Some(bytes) = read_zip_bytes(&mut zip, clean) {
                            if let Some(dec) = decode_image_bytes(&bytes, 820) {
                                blocks.push(DocBlock::Image {
                                    width: dec.width,
                                    height: dec.height,
                                    rgba: dec.rgba,
                                    caption: clean.to_string(),
                                });
                            }
                        }
                    }
                }
                _ => {}
            },
            Event::Text(e) if in_text_block.is_some() => cur_text.push_str(e.as_ref()),
            Event::GeneralRef(gr) if in_text_block.is_some() => {
                cur_text.push_str(&decode_general_ref(&gr));
            }
            Event::End(e) => match e.local_name().as_ref() {
                "list" => list_depth = (list_depth - 1).max(0),
                "span" if in_text_block.is_some() => {
                    if !cur_text.is_empty() {
                        append_span(
                            &mut cur_spans,
                            InlineSpan {
                                text: std::mem::take(&mut cur_text),
                                bold,
                                italic,
                                code: false,
                                strike: false,
                                link: false,
                            },
                        );
                    }
                    bold = false;
                    italic = false;
                }
                "h" | "p" => {
                    if !cur_text.is_empty() {
                        append_span(
                            &mut cur_spans,
                            InlineSpan::plain(std::mem::take(&mut cur_text)),
                        );
                    }
                    let txt = normalize_ws(&spans_plain_text(&cur_spans));
                    if let Some((is_h, lvl)) = in_text_block.take() {
                        if in_cell {
                            if !txt.is_empty() {
                                cell_parts.push(txt);
                            }
                        } else if !txt.is_empty() {
                            if is_h {
                                let idx = blocks.len();
                                toc.push(TocItem {
                                    title: txt.clone(),
                                    level: lvl,
                                    target: JumpTarget::Block(idx),
                                });
                                blocks.push(DocBlock::Heading {
                                    level: lvl,
                                    text: txt,
                                });
                            } else if list_depth > 0 {
                                blocks.push(DocBlock::ListItem {
                                    depth: (list_depth as u8).saturating_sub(1).min(4),
                                    marker: "•".into(),
                                    spans: std::mem::take(&mut cur_spans),
                                });
                            } else {
                                blocks.push(DocBlock::Paragraph(std::mem::take(&mut cur_spans)));
                            }
                        }
                    }
                }
                "table-cell" if in_table => {
                    in_cell = false;
                    cur_row.push(cell_parts.join(" "));
                }
                "table-row" if in_table => {
                    if !cur_row.is_empty() {
                        cur_rows.push(std::mem::take(&mut cur_row));
                    }
                }
                "table" if in_table => {
                    in_table = false;
                    if !cur_rows.is_empty() {
                        let headers = cur_rows.remove(0);
                        blocks.push(DocBlock::Table {
                            headers,
                            rows: std::mem::take(&mut cur_rows),
                        });
                    }
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    if blocks.is_empty() {
        blocks.push(DocBlock::Paragraph(vec![InlineSpan::plain("(Empty ODT document)")]));
    }
    let words = count_blocks_words(&blocks);
    Ok(LoadedDoc {
        path: path.to_path_buf(),
        meta: DocMetadata {
            title,
            author,
            subject,
            format: "ODT".into(),
            page_count: (words / 300).max(1),
            word_count: words,
            file_bytes,
            extra: Vec::new(),
        },
        toc: toc.clone(),
        content: DocContent::Reflow { blocks },
    })
}

pub fn load_pptx(path: &Path) -> Result<LoadedDoc, String> {
    let file_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let f = File::open(path).map_err(|e| format!("Cannot open PPTX: {}", e))?;
    let mut zip = ZipArchive::new(BufReader::new(f)).map_err(|e| format!("Invalid PPTX zip: {}", e))?;

    let (mut title, author, subject) = read_zip_string(&mut zip, "docProps/core.xml")
        .map(|x| parse_core_or_odf_meta(&x))
        .unwrap_or_default();
    if title.is_empty() {
        title = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Presentation.pptx")
            .to_string();
    }

    let mut slide_paths: Vec<String> = Vec::new();
    for i in 0..zip.len() {
        if let Ok(entry) = zip.by_index(i) {
            let n = entry.name().to_string();
            if n.starts_with("ppt/slides/slide") && n.ends_with(".xml") && !n.contains("_rels") {
                slide_paths.push(n);
            }
        }
    }
    slide_paths.sort_by(|a, b| natural_cmp(a, b));
    if slide_paths.is_empty() {
        return Err("No slides found inside PPTX".into());
    }

    let mut slides: Vec<Slide> = Vec::with_capacity(slide_paths.len());
    let mut toc: Vec<TocItem> = Vec::with_capacity(slide_paths.len());

    for (idx, sp) in slide_paths.iter().enumerate() {
        let xml = read_zip_string(&mut zip, sp).unwrap_or_default();
        let fname = Path::new(sp)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("slide.xml");
        let rel_path = format!("ppt/slides/_rels/{}.rels", fname);
        let rels = read_zip_string(&mut zip, &rel_path)
            .map(|x| parse_rels_xml(&x, "ppt/slides"))
            .unwrap_or_default();

        let (slide_title, mut blocks) = parse_pptx_slide_xml(&xml, &rels, &mut zip);
        let notes = find_pptx_notes(&rels, &mut zip);
        let final_title = if slide_title.is_empty() {
            format!("Slide {}", idx + 1)
        } else {
            slide_title
        };
        if blocks.is_empty() && final_title == format!("Slide {}", idx + 1) {
            blocks.push(DocBlock::Paragraph(vec![InlineSpan::plain("(Visual slide)")]));
        }
        toc.push(TocItem {
            title: format!("{}. {}", idx + 1, final_title),
            level: 1,
            target: JumpTarget::Page(idx),
        });
        slides.push(Slide {
            title: final_title,
            blocks,
            notes,
        });
    }

    Ok(LoadedDoc {
        path: path.to_path_buf(),
        meta: DocMetadata {
            title,
            author,
            subject,
            format: "PPTX".into(),
            page_count: slides.len(),
            word_count: slides.iter().map(|s| count_blocks_words(&s.blocks)).sum(),
            file_bytes,
            extra: vec![("Slides".into(), slides.len().to_string())],
        },
        toc,
        content: DocContent::Slides(slides),
    })
}

fn find_pptx_notes<R: Read + std::io::Seek>(
    rels: &HashMap<String, String>,
    zip: &mut ZipArchive<R>,
) -> String {
    for target in rels.values() {
        if target.contains("notesSlide") && target.ends_with(".xml") {
            if let Some(xml) = read_zip_string(zip, target) {
                let mut r = Reader::from_str(&xml);
                let mut buf = Vec::new();
                let mut in_t = false;
                let mut paras = Vec::new();
                let mut cur = String::new();
                while let Ok(ev) = r.read_event_into(&mut buf) {
                    match ev {
                        Event::Start(e) if e.local_name().as_ref() == "t" => in_t = true,
                        Event::Text(e) if in_t => cur.push_str(e.as_ref()),
                        Event::GeneralRef(gr) if in_t => cur.push_str(&decode_general_ref(&gr)),
                        Event::End(e) => match e.local_name().as_ref() {
                            "t" => in_t = false,
                            "p" => {
                                let t = cur.trim().to_string();
                                if !t.is_empty() && t.parse::<u32>().is_err() {
                                    paras.push(t);
                                }
                                cur.clear();
                            }
                            _ => {}
                        },
                        Event::Eof => break,
                        _ => {}
                    }
                    buf.clear();
                }
                return paras.join("\n");
            }
        }
    }
    String::new()
}

fn parse_pptx_slide_xml<R: Read + std::io::Seek>(
    xml: &str,
    rels: &HashMap<String, String>,
    zip: &mut ZipArchive<R>,
) -> (String, Vec<DocBlock>) {
    let mut slide_title = String::new();
    let mut blocks = Vec::new();
    let mut r = Reader::from_str(xml);
    let mut buf = Vec::new();

    let mut is_title_shape = false;
    let mut in_p = false;
    let mut in_r = false;
    let mut in_t = false;
    let mut r_bold = false;
    let mut r_italic = false;
    let mut p_spans: Vec<InlineSpan> = Vec::new();
    let mut r_text = String::new();
    let mut p_lvl: u8 = 0;

    let mut in_tbl = false;
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut cell_parts: Vec<String> = Vec::new();
    let mut in_tc = false;
    let mut seen_imgs: HashSet<String> = HashSet::new();

    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(e) => match e.local_name().as_ref() {
                "sp" => is_title_shape = false,
                "ph" => {
                    if let Some(t) = attr_local(&e, "type") {
                        if t == "title" || t == "ctrTitle" {
                            is_title_shape = true;
                        }
                    }
                }
                "tbl" => {
                    in_tbl = true;
                    rows.clear();
                }
                "tr" if in_tbl => row.clear(),
                "tc" if in_tbl => {
                    in_tc = true;
                    cell_parts.clear();
                }
                "p" => {
                    in_p = true;
                    p_lvl = 0;
                    p_spans.clear();
                }
                "pPr" if in_p => {
                    if let Some(l) = attr_local(&e, "lvl") {
                        p_lvl = l.parse().unwrap_or(0);
                    }
                }
                "r" if in_p => {
                    in_r = true;
                    r_bold = false;
                    r_italic = false;
                    r_text.clear();
                }
                "rPr" if in_r => {
                    if attr_local(&e, "b").as_deref() == Some("1") {
                        r_bold = true;
                    }
                    if attr_local(&e, "i").as_deref() == Some("1") {
                        r_italic = true;
                    }
                }
                "t" if in_r => in_t = true,
                "blip" => {
                    if let Some(rid) = attr_local(&e, "embed") {
                        if let Some(target) = rels.get(&rid) {
                            if seen_imgs.insert(target.clone()) {
                                if let Some(bytes) = read_zip_bytes(zip, target) {
                                    if let Some(dec) = decode_image_bytes(&bytes, 720) {
                                        blocks.push(DocBlock::Image {
                                            width: dec.width,
                                            height: dec.height,
                                            rgba: dec.rgba,
                                            caption: String::new(),
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
                _ => {}
            },
            Event::Empty(e) => match e.local_name().as_ref() {
                "ph" => {
                    if let Some(t) = attr_local(&e, "type") {
                        if t == "title" || t == "ctrTitle" {
                            is_title_shape = true;
                        }
                    }
                }
                "pPr" if in_p => {
                    if let Some(l) = attr_local(&e, "lvl") {
                        p_lvl = l.parse().unwrap_or(0);
                    }
                }
                "rPr" if in_r => {
                    if attr_local(&e, "b").as_deref() == Some("1") {
                        r_bold = true;
                    }
                    if attr_local(&e, "i").as_deref() == Some("1") {
                        r_italic = true;
                    }
                }
                "br" if in_r => r_text.push(' '),
                "blip" => {
                    if let Some(rid) = attr_local(&e, "embed") {
                        if let Some(target) = rels.get(&rid) {
                            if seen_imgs.insert(target.clone()) {
                                if let Some(bytes) = read_zip_bytes(zip, target) {
                                    if let Some(dec) = decode_image_bytes(&bytes, 720) {
                                        blocks.push(DocBlock::Image {
                                            width: dec.width,
                                            height: dec.height,
                                            rgba: dec.rgba,
                                            caption: String::new(),
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
                _ => {}
            },
            Event::Text(e) if in_t => r_text.push_str(e.as_ref()),
            Event::GeneralRef(gr) if in_t => r_text.push_str(&decode_general_ref(&gr)),
            Event::End(e) => match e.local_name().as_ref() {
                "t" => in_t = false,
                "r" => {
                    in_r = false;
                    if !r_text.is_empty() {
                        append_span(
                            &mut p_spans,
                            InlineSpan {
                                text: std::mem::take(&mut r_text),
                                bold: r_bold,
                                italic: r_italic,
                                code: false,
                                strike: false,
                                link: false,
                            },
                        );
                    }
                }
                "p" => {
                    in_p = false;
                    let txt = normalize_ws(&spans_plain_text(&p_spans));
                    if !txt.is_empty() {
                        if in_tc {
                            cell_parts.push(txt);
                        } else if is_title_shape && slide_title.is_empty() {
                            slide_title = txt;
                        } else {
                            blocks.push(DocBlock::ListItem {
                                depth: p_lvl.min(3),
                                marker: "•".into(),
                                spans: std::mem::take(&mut p_spans),
                            });
                        }
                    }
                }
                "tc" if in_tbl => {
                    in_tc = false;
                    row.push(cell_parts.join(" "));
                }
                "tr" if in_tbl => {
                    if !row.is_empty() {
                        rows.push(std::mem::take(&mut row));
                    }
                }
                "tbl" if in_tbl => {
                    in_tbl = false;
                    if !rows.is_empty() {
                        let headers = rows.remove(0);
                        blocks.push(DocBlock::Table {
                            headers,
                            rows: std::mem::take(&mut rows),
                        });
                    }
                }
                "sp" => is_title_shape = false,
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    (slide_title, blocks)
}

pub fn load_odp(path: &Path) -> Result<LoadedDoc, String> {
    let file_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let f = File::open(path).map_err(|e| format!("Cannot open ODP: {}", e))?;
    let mut zip = ZipArchive::new(BufReader::new(f)).map_err(|e| format!("Invalid ODP zip: {}", e))?;

    let (mut title, author, subject) = read_zip_string(&mut zip, "meta.xml")
        .map(|x| parse_core_or_odf_meta(&x))
        .unwrap_or_default();
    if title.is_empty() {
        title = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Presentation.odp")
            .to_string();
    }
    let xml = read_zip_string(&mut zip, "content.xml").ok_or("Missing content.xml in ODP")?;

    let mut slides: Vec<Slide> = Vec::new();
    let mut toc: Vec<TocItem> = Vec::new();
    let mut r = Reader::from_str(&xml);
    let mut buf = Vec::new();

    let mut in_page = false;
    let mut in_notes = false;
    let mut is_title_frame = false;
    let mut slide_title = String::new();
    let mut blocks: Vec<DocBlock> = Vec::new();
    let mut notes_parts: Vec<String> = Vec::new();
    let mut in_p = false;
    let mut p_text = String::new();

    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(e) => match e.local_name().as_ref() {
                "page" => {
                    in_page = true;
                    in_notes = false;
                    slide_title = attr_local(&e, "name").unwrap_or_default();
                    blocks.clear();
                    notes_parts.clear();
                }
                "notes" if in_page => in_notes = true,
                "frame" if in_page && !in_notes => {
                    let cls = attr_local(&e, "class").unwrap_or_default();
                    is_title_frame = cls == "title";
                }
                "p" | "h" if in_page => {
                    in_p = true;
                    p_text.clear();
                }
                _ => {}
            },
            Event::Empty(e) => {
                if e.local_name().as_ref() == "image" && in_page && !in_notes {
                    if let Some(href) = attr_local(&e, "href") {
                        let clean = href.trim_start_matches("./");
                        if let Some(bytes) = read_zip_bytes(&mut zip, clean) {
                            if let Some(dec) = decode_image_bytes(&bytes, 720) {
                                blocks.push(DocBlock::Image {
                                    width: dec.width,
                                    height: dec.height,
                                    rgba: dec.rgba,
                                    caption: String::new(),
                                });
                            }
                        }
                    }
                }
            }
            Event::Text(e) if in_p => p_text.push_str(e.as_ref()),
            Event::GeneralRef(gr) if in_p => p_text.push_str(&decode_general_ref(&gr)),
            Event::End(e) => match e.local_name().as_ref() {
                "p" | "h" if in_page => {
                    in_p = false;
                    let txt = normalize_ws(&p_text);
                    if !txt.is_empty() {
                        if in_notes {
                            notes_parts.push(txt);
                        } else if is_title_frame && (slide_title.is_empty() || slide_title.starts_with("page")) {
                            slide_title = txt;
                        } else {
                            blocks.push(DocBlock::ListItem {
                                depth: 0,
                                marker: "•".into(),
                                spans: vec![InlineSpan::plain(txt)],
                            });
                        }
                    }
                }
                "frame" => is_title_frame = false,
                "notes" => in_notes = false,
                "page" if in_page => {
                    in_page = false;
                    let idx = slides.len();
                    let t = if slide_title.is_empty() {
                        format!("Slide {}", idx + 1)
                    } else {
                        std::mem::take(&mut slide_title)
                    };
                    toc.push(TocItem {
                        title: format!("{}. {}", idx + 1, t),
                        level: 1,
                        target: JumpTarget::Page(idx),
                    });
                    slides.push(Slide {
                        title: t,
                        blocks: std::mem::take(&mut blocks),
                        notes: notes_parts.join("\n"),
                    });
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    if slides.is_empty() {
        return Err("No slides found inside ODP".into());
    }
    Ok(LoadedDoc {
        path: path.to_path_buf(),
        meta: DocMetadata {
            title,
            author,
            subject,
            format: "ODP".into(),
            page_count: slides.len(),
            word_count: slides.iter().map(|s| count_blocks_words(&s.blocks)).sum(),
            file_bytes,
            extra: vec![("Slides".into(), slides.len().to_string())],
        },
        toc,
        content: DocContent::Slides(slides),
    })
}

pub fn load_rtf(path: &Path) -> Result<LoadedDoc, String> {
    let file_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let raw = rustx_common::shell_files::read_regular(path, MAX_PART).map_err(|e| format!("Read RTF failed: {}", e))?;
    let blocks = parse_rtf_bytes(&raw);
    let words = count_blocks_words(&blocks);
    let title = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("Document.rtf")
        .to_string();
    Ok(LoadedDoc {
        path: path.to_path_buf(),
        meta: DocMetadata {
            title,
            author: String::new(),
            subject: String::new(),
            format: "RTF".into(),
            page_count: (words / 300).max(1),
            word_count: words,
            file_bytes,
            extra: Vec::new(),
        },
        toc: Vec::new(),
        content: DocContent::Reflow { blocks },
    })
}

fn parse_rtf_bytes(raw: &[u8]) -> Vec<DocBlock> {
    #[derive(Clone, Copy)]
    struct State {
        bold: bool,
        italic: bool,
        skip: bool,
        fs: u16,
    }
    let mut stack = vec![State {
        bold: false,
        italic: false,
        skip: false,
        fs: 24,
    }];
    let mut blocks: Vec<DocBlock> = Vec::new();
    let mut cur_spans: Vec<InlineSpan> = Vec::new();
    let mut max_fs: u16 = 24;
    let mut uc_skip: usize = 1;

    let flush_para = |spans: &mut Vec<InlineSpan>, out: &mut Vec<DocBlock>, p_fs: u16| {
        let plain = normalize_ws(&spans_plain_text(spans));
        if !plain.is_empty() {
            if p_fs >= 34 {
                out.push(DocBlock::Heading { level: 1, text: plain });
                spans.clear();
            } else if p_fs >= 28 {
                out.push(DocBlock::Heading { level: 2, text: plain });
                spans.clear();
            } else {
                out.push(DocBlock::Paragraph(std::mem::take(spans)));
            }
        } else {
            spans.clear();
        }
    };

    const MAX_RTF_DEPTH: usize = 128;
    let mut i = 0usize;
    let mut skip_chars = 0usize;
    let mut ignored_depth = 0usize;
    while i < raw.len() {
        let b = raw[i];
        let mut st = *stack.last().unwrap_or(&State {
            bold: false,
            italic: false,
            skip: false,
            fs: 24,
        });
        if ignored_depth > 0 {
            st.skip = true;
        }
        match b {
            b'{' => {
                if stack.len() < MAX_RTF_DEPTH {
                    stack.push(st);
                } else {
                    ignored_depth = ignored_depth.saturating_add(1);
                }
                i += 1;
            }
            b'}' => {
                if ignored_depth > 0 {
                    ignored_depth -= 1;
                } else if stack.len() > 1 {
                    stack.pop();
                }
                i += 1;
            }
            b'\r' | b'\n' => i += 1,
            b'\\' => {
                i += 1;
                if i >= raw.len() {
                    break;
                }
                let next = raw[i];
                if matches!(next, b'\\' | b'{' | b'}') {
                    if !st.skip && skip_chars == 0 {
                        append_span(
                            &mut cur_spans,
                            InlineSpan {
                                text: (next as char).to_string(),
                                bold: st.bold,
                                italic: st.italic,
                                code: false,
                                strike: false,
                                link: false,
                            },
                        );
                    } else if skip_chars > 0 {
                        skip_chars -= 1;
                    }
                    i += 1;
                } else if next == b'*' {
                    if ignored_depth == 0 {
                        if let Some(top) = stack.last_mut() {
                            top.skip = true;
                        }
                    }
                    i += 1;
                } else if next == b'~' {
                    if !st.skip {
                        append_span(&mut cur_spans, InlineSpan::plain(" "));
                    }
                    i += 1;
                } else if next == b'\'' && i + 2 < raw.len() {
                    let hex = std::str::from_utf8(&raw[i + 1..i + 3]).unwrap_or("");
                    if let Ok(byte) = u8::from_str_radix(hex, 16) {
                        if !st.skip {
                            append_span(
                                &mut cur_spans,
                                InlineSpan {
                                    text: char::from(byte).to_string(),
                                    bold: st.bold,
                                    italic: st.italic,
                                    code: false,
                                    strike: false,
                                    link: false,
                                },
                            );
                        }
                    }
                    i += 3;
                } else if next.is_ascii_alphabetic() {
                    let start = i;
                    while i < raw.len() && raw[i].is_ascii_alphabetic() {
                        i += 1;
                    }
                    let word = std::str::from_utf8(&raw[start..i]).unwrap_or("");
                    let p_start = i;
                    if i < raw.len() && (raw[i] == b'-' || raw[i].is_ascii_digit()) {
                        if raw[i] == b'-' {
                            i += 1;
                        }
                        while i < raw.len() && raw[i].is_ascii_digit() {
                            i += 1;
                        }
                    }
                    let param: Option<i32> = std::str::from_utf8(&raw[p_start..i]).ok().and_then(|s| s.parse().ok());
                    if i < raw.len() && raw[i] == b' ' {
                        i += 1;
                    }
                    match word {
                        "fonttbl" | "colortbl" | "stylesheet" | "info" | "pict" | "object" | "header" | "footer" => {
                            if ignored_depth == 0 {
                                if let Some(top) = stack.last_mut() {
                                    top.skip = true;
                                }
                            }
                        }
                        "par" | "line" if !st.skip => {
                            flush_para(&mut cur_spans, &mut blocks, max_fs);
                            max_fs = stack.last().map(|s| s.fs).unwrap_or(24);
                        }
                        "tab" if !st.skip => append_span(&mut cur_spans, InlineSpan::plain("\t")),
                        "emdash" if !st.skip => append_span(&mut cur_spans, InlineSpan::plain("—")),
                        "endash" if !st.skip => append_span(&mut cur_spans, InlineSpan::plain("–")),
                        "bullet" if !st.skip => append_span(&mut cur_spans, InlineSpan::plain("•")),
                        "b" => {
                            if ignored_depth == 0 {
                                if let Some(top) = stack.last_mut() {
                                    top.bold = param.unwrap_or(1) != 0;
                                }
                            }
                        }
                        "i" => {
                            if ignored_depth == 0 {
                                if let Some(top) = stack.last_mut() {
                                    top.italic = param.unwrap_or(1) != 0;
                                }
                            }
                        }
                        "fs" => {
                            if ignored_depth == 0 {
                                if let Some(p) = param {
                                    let sz = p.clamp(12, 96) as u16;
                                    if let Some(top) = stack.last_mut() {
                                        top.fs = sz;
                                    }
                                    if !st.skip {
                                        max_fs = max_fs.max(sz);
                                    }
                                }
                            }
                        }
                        "uc" => uc_skip = param.unwrap_or(1).max(0) as usize,
                        "u" => {
                            if let Some(code) = param {
                                let cp = if code < 0 { (code + 65536) as u32 } else { code as u32 };
                                if let Some(ch) = char::from_u32(cp) {
                                    if !st.skip {
                                        append_span(
                                            &mut cur_spans,
                                            InlineSpan {
                                                text: ch.to_string(),
                                                bold: st.bold,
                                                italic: st.italic,
                                                code: false,
                                                strike: false,
                                                link: false,
                                            },
                                        );
                                    }
                                }
                                skip_chars = uc_skip;
                            }
                        }
                        _ => {}
                    }
                } else {
                    i += 1;
                }
            }
            _ => {
                if skip_chars > 0 {
                    skip_chars -= 1;
                } else if !st.skip {
                    append_span(
                        &mut cur_spans,
                        InlineSpan {
                            text: (b as char).to_string(),
                            bold: st.bold,
                            italic: st.italic,
                            code: false,
                            strike: false,
                            link: false,
                        },
                    );
                }
                i += 1;
            }
        }
    }
    flush_para(&mut cur_spans, &mut blocks, max_fs);
    if blocks.is_empty() {
        blocks.push(DocBlock::Paragraph(vec![InlineSpan::plain("(Empty RTF document)")]));
    }
    blocks
}

fn format_sheet_cell(d: &Data) -> String {
    match d {
        Data::Empty => String::new(),
        Data::String(s) => s.clone(),
        Data::Int(v) => v.to_string(),
        Data::Float(f) => {
            if !f.is_finite() {
                return f.to_string();
            }
            if f.fract().abs() < 1e-12 && f.abs() < 1e15 {
                format!("{}", *f as i64)
            } else {
                let s = format!("{:.10}", f);
                s.trim_end_matches('0').trim_end_matches('.').to_string()
            }
        }
        Data::Bool(b) => if *b { "TRUE".into() } else { "FALSE".into() },
        other => other.to_string(),
    }
}

pub fn load_spreadsheet(path: &Path) -> Result<LoadedDoc, String> {
    let file_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_uppercase())
        .unwrap_or_else(|| "SHEET".into());
    let mut wb: Sheets<BufReader<File>> =
        open_workbook_auto(path).map_err(|e| format!("Failed opening {}: {}", ext, e))?;
    let names = wb.sheet_names();
    if names.is_empty() {
        return Err("Workbook contains no worksheets".into());
    }

    const MAX_ROWS: usize = 25000;
    const MAX_COLS: usize = 200;
    let mut sheets = Vec::with_capacity(names.len());
    let mut toc = Vec::with_capacity(names.len());

    for (idx, name) in names.iter().enumerate() {
        let range = wb
            .worksheet_range(name)
            .map_err(|e| format!("Failed reading sheet '{}': {}", name, e))?;
        let total_rows = range.height();
        let total_cols = range.width();
        let take_rows = total_rows.min(MAX_ROWS);
        let take_cols = total_cols.min(MAX_COLS);
        let mut rows = Vec::with_capacity(take_rows);
        for r in range.rows().take(take_rows) {
            let mut row = Vec::with_capacity(take_cols);
            for c in r.iter().take(take_cols) {
                row.push(format_sheet_cell(c));
            }
            rows.push(row);
        }
        let truncated_note = if total_rows > MAX_ROWS || total_cols > MAX_COLS {
            Some(format!(
                "Showing {}x{} of {}x{} cells",
                take_rows, take_cols, total_rows, total_cols
            ))
        } else {
            None
        };
        toc.push(TocItem {
            title: name.clone(),
            level: 1,
            target: JumpTarget::Sheet(idx),
        });
        sheets.push(SheetData {
            name: name.clone(),
            rows,
            col_count: take_cols,
            truncated_note,
        });
    }

    let title = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("Workbook")
        .to_string();
    Ok(LoadedDoc {
        path: path.to_path_buf(),
        meta: DocMetadata {
            title,
            author: String::new(),
            subject: String::new(),
            format: ext,
            page_count: sheets.len(),
            word_count: 0,
            file_bytes,
            extra: vec![("Worksheets".into(), sheets.len().to_string())],
        },
        toc,
        content: DocContent::Spreadsheet { sheets },
    })
}

pub fn load_csv(path: &Path) -> Result<LoadedDoc, String> {
    let file_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let raw = read_text(path).map_err(|e| format!("Failed reading CSV: {}", e))?;
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let delim = if ext == "tsv" {
        '\t'
    } else {
        let first_line = raw.lines().next().unwrap_or("");
        if first_line.matches('\t').count() > first_line.matches(',').count() {
            '\t'
        } else if first_line.matches(';').count() > first_line.matches(',').count() {
            ';'
        } else {
            ','
        }
    };

    let rows = parse_csv_rows(raw, delim)?;
    let col_count = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    let sheet = SheetData {
        name: path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Table")
            .to_string(),
        rows,
        col_count,
        truncated_note: None,
    };
    Ok(LoadedDoc {
        path: path.to_path_buf(),
        meta: DocMetadata {
            title: sheet.name.clone(),
            author: String::new(),
            subject: String::new(),
            format: if ext == "tsv" { "TSV".into() } else { "CSV".into() },
            page_count: 1,
            word_count: 0,
            file_bytes,
            extra: vec![("Rows".into(), sheet.rows.len().to_string())],
        },
        toc: vec![TocItem {
            title: sheet.name.clone(),
            level: 1,
            target: JumpTarget::Sheet(0),
        }],
        content: DocContent::Spreadsheet {
            sheets: vec![sheet],
        },
    })
}

fn parse_csv_rows(input: &str, delim: char) -> Result<Vec<Vec<String>>, String> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = input.chars().peekable();
    let mut cells = 0;
    let mut started = false;
    while let Some(c) = chars.next() {
        if rows.len() >= 25_000 || row.len() >= 200 || cells >= 2_000_000 {
            return Err("CSV exceeds 25,000 rows, 200 columns or 2 million cells".into());
        }
        started = true;
        if in_quotes {
            if c == '"' {
                if chars.next_if_eq(&'"').is_some() {
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(c);
            }
        } else if c == '"' && field.is_empty() {
            in_quotes = true;
        } else if c == delim {
            row.push(std::mem::take(&mut field));
            cells += 1;
        } else if matches!(c, '\r' | '\n') {
            if c == '\r' { chars.next_if_eq(&'\n'); }
            row.push(std::mem::take(&mut field));
            rows.push(std::mem::take(&mut row));
            cells += 1;
            started = false;
        } else {
            field.push(c);
        }
    }
    if in_quotes { return Err("Unclosed quoted CSV field".into()); }
    if started {
        if row.len() >= 200 || cells >= 2_000_000 { return Err("CSV cell limit exceeded".into()); }
        row.push(field);
        rows.push(row);
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_handles_multiline_quotes_empty_end_and_limits() {
        let rows = parse_csv_rows("\"a\r\nb\",\"x\"\"y\"\r\n\"\"", ',').unwrap();
        assert_eq!(rows[0], ["a\r\nb", "x\"y"]);
        assert_eq!(rows[1], [""]);
        assert!(parse_csv_rows("\"unfinished", ',').is_err());
        assert!(parse_csv_rows(&",".repeat(200), ',').is_err());
        assert!(parse_csv_rows(&",".repeat(199), ',').is_ok());
    }
    use crate::model::TempSessionDir;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    #[test]
    fn docx_parses_headings_runs_and_tables() {
        let dir = TempSessionDir::create("rustx-docx-test").unwrap();
        let p = dir.path.join("test.docx");
        let f = File::create(&p).unwrap();
        let mut zw = zip::ZipWriter::new(f);
        let opts = SimpleFileOptions::default();
        zw.start_file("docProps/core.xml", opts).unwrap();
        zw.write_all(br#"<cp:coreProperties xmlns:cp="c" xmlns:dc="d"><dc:title>Spec</dc:title><dc:creator>Ada</dc:creator></cp:coreProperties>"#).unwrap();
        zw.start_file("word/document.xml", opts).unwrap();
        zw.write_all(br#"<w:document xmlns:w="w"><w:body>
            <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Overview</w:t></w:r></w:p>
            <w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Bold</w:t></w:r><w:r><w:t> text</w:t></w:r></w:p>
            <w:tbl><w:tr><w:tc><w:p><w:r><w:t>ColA</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>Val1</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
        </w:body></w:document>"#).unwrap();
        zw.finish().unwrap();

        let doc = load_docx(&p).unwrap();
        assert_eq!(doc.meta.title, "Spec");
        assert_eq!(doc.meta.author, "Ada");
        assert_eq!(doc.toc.len(), 1);
        let DocContent::Reflow { blocks, .. } = doc.content else {
            panic!("expected reflow");
        };
        assert!(matches!(&blocks[0], DocBlock::Heading { text, .. } if text == "Overview"));
        assert!(matches!(&blocks[1], DocBlock::Paragraph(sp) if sp[0].bold && sp[0].text == "Bold"));
        assert!(matches!(&blocks[2], DocBlock::Table { headers, rows } if headers == &["ColA"] && rows[0] == ["Val1"]));
    }

    #[test]
    fn pptx_and_rtf_and_csv_parse() {
        let dir = TempSessionDir::create("rustx-office-test").unwrap();
        let pptx_p = dir.path.join("deck.pptx");
        {
            let mut zw = zip::ZipWriter::new(File::create(&pptx_p).unwrap());
            let opts = SimpleFileOptions::default();
            zw.start_file("ppt/slides/slide1.xml", opts).unwrap();
            zw.write_all(br#"<p:sld xmlns:p="p" xmlns:a="a"><p:cSld><p:spTree>
                <p:sp><p:nvSpPr><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>Hello Deck</a:t></a:r></a:p></p:txBody></p:sp>
                <p:sp><p:txBody><a:p><a:r><a:t>Bullet one</a:t></a:r></a:p></p:txBody></p:sp>
            </p:spTree></p:cSld></p:sld>"#).unwrap();
            zw.finish().unwrap();
        }
        let deck = load_pptx(&pptx_p).unwrap();
        let DocContent::Slides(slides) = deck.content else { panic!("expected slides"); };
        assert_eq!(slides[0].title, "Hello Deck");

        let rtf_p = dir.path.join("note.rtf");
        fs::write(&rtf_p, r#"{\rtf1\ansi{\fonttbl{\f0 Arial;}}\b Bold\b0  and \u8364? Euro\par Next line}"#).unwrap();
        let rtf = load_rtf(&rtf_p).unwrap();
        let DocContent::Reflow { blocks, .. } = rtf.content else { panic!("expected reflow"); };
        assert_eq!(blocks.len(), 2);

        let csv_p = dir.path.join("data.csv");
        fs::write(&csv_p, "Name,Note\nAlice,\"Hi, there\"\n").unwrap();
        let csv = load_csv(&csv_p).unwrap();
        let DocContent::Spreadsheet { sheets } = csv.content else { panic!("expected sheet"); };
        assert_eq!(sheets[0].rows[1][1], "Hi, there");
    }

    #[test]
    fn rtf_caps_group_nesting_depth() {
        let mut raw = String::from(r"{\rtf1\b Outer ");
        raw.push_str(&"{".repeat(300));
        raw.push_str(r"\b0 TooDeep");
        raw.push_str(&"}".repeat(300));
        raw.push_str(" After}");
        let blocks = parse_rtf_bytes(raw.as_bytes());
        assert_eq!(blocks.len(), 1);
        let DocBlock::Paragraph(spans) = &blocks[0] else {
            panic!("expected paragraph");
        };
        let combined: String = spans.iter().map(|s| s.text.as_str()).collect();
        assert!(combined.contains("Outer"));
        assert!(combined.contains("After"));
        assert!(!combined.contains("TooDeep"));
        assert!(spans.iter().all(|s| s.bold));
    }
}
