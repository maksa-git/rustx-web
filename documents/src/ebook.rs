use crate::model::{
    append_span, count_blocks_words, decode_image_bytes, first_available_cmd, natural_cmp,
    normalize_ws, spans_plain_text, DocBlock, DocContent, DocMetadata, InlineSpan, JumpTarget,
    LoadedDoc, RasterPageSource, TempSessionDir, TocItem, read_zip_bytes, read_zip_string,
    read_part, read_text, MAX_PART,
};
use crate::office::{
    attr_local, decode_general_ref, load_csv, load_docx, load_odp, load_odt, load_pptx, load_rtf,
    load_spreadsheet, resolve_zip_rel,
};
use crate::pdf::{PdfBackend, PdfOpenError};
use pulldown_cmark::{Event as MdEvent, Options as MdOptions, Parser as MdParser, Tag, TagEnd};
use quick_xml::events::Event;
use quick_xml::Reader;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use zip::ZipArchive;

pub enum DocOpenResult {
    Loaded(LoadedDoc),
    NeedsPassword,
    Error(String),
}

pub fn open_document(path: &Path, password: &str) -> DocOpenResult {
    let absolute = match std::path::absolute(path) {
        Ok(path) => path,
        Err(err) => return DocOpenResult::Error(err.to_string()),
    };
    let path = absolute.as_path();
    if !path.is_file() {
        return DocOpenResult::Error(format!("File not found: {}", path.display()));
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let res: Result<LoadedDoc, String> = match ext.as_str() {
        "pdf" => match PdfBackend::open_with_password(path, password) {
            Ok(d) => return DocOpenResult::Loaded(d),
            Err(PdfOpenError::NeedsPassword) => return DocOpenResult::NeedsPassword,
            Err(PdfOpenError::Failed(e)) => Err(e),
        },
        "docx" => load_docx(path),
        "odt" => load_odt(path),
        "rtf" => load_rtf(path),
        "pptx" => load_pptx(path),
        "odp" => load_odp(path),
        "xlsx" | "xlsm" | "xlsb" | "xls" | "ods" => load_spreadsheet(path),
        "csv" | "tsv" => load_csv(path),
        "epub" => load_epub(path),
        "fb2" => load_fb2(path),
        "cbz" => load_cbz(path),
        "cbt" => load_cbt(path),
        "cbr" => load_cbr(path),
        "xps" | "oxps" => load_xps(path),
        "md" | "markdown" => load_markdown(path),
        "html" | "htm" | "xhtml" => load_html(path),
        "djvu" => load_legacy_djvu(path),
        "ps" | "eps" => load_legacy_ps(path),
        "doc" | "ppt" => load_legacy_office(path, &ext),
        _ => load_plain_text(path, &ext),
    };

    match res {
        Ok(d) => DocOpenResult::Loaded(d),
        Err(e) => DocOpenResult::Error(e),
    }
}

pub fn load_markdown(path: &Path) -> Result<LoadedDoc, String> {
    let file_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let src = read_text(path).map_err(|e| format!("Read Markdown failed: {}", e))?;
    let (blocks, toc) = parse_markdown_text(&src);
    let words = count_blocks_words(&blocks);
    let title = toc
        .first()
        .map(|t| t.title.clone())
        .unwrap_or_else(|| {
            path.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Document.md")
                .to_string()
        });
    Ok(LoadedDoc {
        path: path.to_path_buf(),
        meta: DocMetadata {
            title,
            author: String::new(),
            subject: String::new(),
            format: "MARKDOWN".into(),
            page_count: (words / 300).max(1),
            word_count: words,
            file_bytes,
            extra: vec![("Headings".into(), toc.len().to_string())],
        },
        toc: toc.clone(),
        content: DocContent::Reflow { blocks },
    })
}

pub fn parse_markdown_text(src: &str) -> (Vec<DocBlock>, Vec<TocItem>) {
    let mut opts = MdOptions::empty();
    opts.insert(MdOptions::ENABLE_TABLES);
    opts.insert(MdOptions::ENABLE_STRIKETHROUGH);
    opts.insert(MdOptions::ENABLE_TASKLISTS);
    opts.insert(MdOptions::ENABLE_HEADING_ATTRIBUTES);

    let parser = MdParser::new_ext(src, opts);
    let mut blocks: Vec<DocBlock> = Vec::new();
    let mut toc: Vec<TocItem> = Vec::new();

    let mut heading_lvl: Option<u8> = None;
    let mut heading_txt = String::new();
    let mut in_para = false;
    let mut in_quote = false;
    let mut list_stack: Vec<Option<u64>> = Vec::new();
    let mut in_item = false;
    let mut item_marker = String::new();
    let mut cur_spans: Vec<InlineSpan> = Vec::new();
    let mut in_code_block = false;
    let mut code_lang = String::new();
    let mut code_buf = String::new();

    let mut in_table = false;
    let mut in_head = false;
    let mut tbl_headers: Vec<String> = Vec::new();
    let mut tbl_rows: Vec<Vec<String>> = Vec::new();
    let mut tbl_row: Vec<String> = Vec::new();
    let mut in_cell = false;
    let mut cell_txt = String::new();

    let mut bold = false;
    let mut italic = false;
    let mut strike = false;
    let mut link = false;

    for ev in parser {
        match ev {
            MdEvent::Start(tag) => match tag {
                Tag::Heading { level, .. } => {
                    heading_lvl = Some(level as u8);
                    heading_txt.clear();
                }
                Tag::Paragraph => {
                    if !in_item && !in_quote {
                        in_para = true;
                        cur_spans.clear();
                    }
                }
                Tag::BlockQuote(_) => {
                    in_quote = true;
                    cur_spans.clear();
                }
                Tag::CodeBlock(kind) => {
                    in_code_block = true;
                    code_lang = match kind {
                        pulldown_cmark::CodeBlockKind::Fenced(l) => l.to_string(),
                        pulldown_cmark::CodeBlockKind::Indented => String::new(),
                    };
                    code_buf.clear();
                }
                Tag::List(start) => list_stack.push(start),
                Tag::Item => {
                    in_item = true;
                    cur_spans.clear();
                    item_marker = match list_stack.last_mut() {
                        Some(Some(n)) => {
                            let s = format!("{}.", n);
                            *n += 1;
                            s
                        }
                        _ => "•".into(),
                    };
                }
                Tag::Table(_) => {
                    in_table = true;
                    tbl_headers.clear();
                    tbl_rows.clear();
                }
                Tag::TableHead => {
                    in_head = true;
                    tbl_row.clear();
                }
                Tag::TableRow => tbl_row.clear(),
                Tag::TableCell => {
                    in_cell = true;
                    cell_txt.clear();
                }
                Tag::Strong => bold = true,
                Tag::Emphasis => italic = true,
                Tag::Strikethrough => strike = true,
                Tag::Link { .. } => link = true,
                _ => {}
            },
            MdEvent::End(tag) => match tag {
                TagEnd::Heading(_) => {
                    if let Some(lvl) = heading_lvl.take() {
                        let t = normalize_ws(&heading_txt);
                        if !t.is_empty() {
                            let idx = blocks.len();
                            toc.push(TocItem {
                                title: t.clone(),
                                level: lvl,
                                target: JumpTarget::Block(idx),
                            });
                            blocks.push(DocBlock::Heading { level: lvl, text: t });
                        }
                    }
                }
                TagEnd::Paragraph => {
                    if in_para {
                        in_para = false;
                        if !cur_spans.is_empty() {
                            blocks.push(DocBlock::Paragraph(std::mem::take(&mut cur_spans)));
                        }
                    } else if in_quote || in_item {
                        append_span(&mut cur_spans, InlineSpan::plain(" "));
                    }
                }
                TagEnd::BlockQuote(_) => {
                    in_quote = false;
                    if !cur_spans.is_empty() {
                        blocks.push(DocBlock::Quote(std::mem::take(&mut cur_spans)));
                    }
                }
                TagEnd::CodeBlock => {
                    in_code_block = false;
                    blocks.push(DocBlock::CodeBlock {
                        lang: std::mem::take(&mut code_lang),
                        code: std::mem::take(&mut code_buf),
                    });
                }
                TagEnd::List(_) => {
                    list_stack.pop();
                }
                TagEnd::Item => {
                    in_item = false;
                    if !cur_spans.is_empty() {
                        let depth = list_stack.len().saturating_sub(1).min(4) as u8;
                        blocks.push(DocBlock::ListItem {
                            depth,
                            marker: std::mem::take(&mut item_marker),
                            spans: std::mem::take(&mut cur_spans),
                        });
                    }
                }
                TagEnd::TableCell => {
                    in_cell = false;
                    tbl_row.push(normalize_ws(&cell_txt));
                }
                TagEnd::TableHead => {
                    in_head = false;
                    tbl_headers = std::mem::take(&mut tbl_row);
                }
                TagEnd::TableRow => {
                    if !in_head && !tbl_row.is_empty() {
                        tbl_rows.push(std::mem::take(&mut tbl_row));
                    }
                }
                TagEnd::Table => {
                    in_table = false;
                    if !tbl_headers.is_empty() || !tbl_rows.is_empty() {
                        blocks.push(DocBlock::Table {
                            headers: std::mem::take(&mut tbl_headers),
                            rows: std::mem::take(&mut tbl_rows),
                        });
                    }
                }
                TagEnd::Strong => bold = false,
                TagEnd::Emphasis => italic = false,
                TagEnd::Strikethrough => strike = false,
                TagEnd::Link => link = false,
                _ => {}
            },
            MdEvent::Text(t) => {
                if in_code_block {
                    code_buf.push_str(&t);
                } else if in_cell {
                    cell_txt.push_str(&t);
                } else if heading_lvl.is_some() {
                    heading_txt.push_str(&t);
                } else {
                    append_span(
                        &mut cur_spans,
                        InlineSpan {
                            text: t.to_string(),
                            bold,
                            italic,
                            code: false,
                            strike,
                            link,
                        },
                    );
                }
            }
            MdEvent::Code(t) => {
                if in_cell {
                    cell_txt.push_str(&t);
                } else if heading_lvl.is_some() {
                    heading_txt.push_str(&t);
                } else {
                    append_span(
                        &mut cur_spans,
                        InlineSpan {
                            text: t.to_string(),
                            bold,
                            italic,
                            code: true,
                            strike,
                            link,
                        },
                    );
                }
            }
            MdEvent::TaskListMarker(checked) => {
                item_marker = if checked { "[x]".into() } else { "[ ]".into() };
            }
            MdEvent::SoftBreak | MdEvent::HardBreak => {
                if in_code_block {
                    code_buf.push('\n');
                } else if in_cell {
                    cell_txt.push(' ');
                } else if heading_lvl.is_some() {
                    heading_txt.push(' ');
                } else {
                    append_span(&mut cur_spans, InlineSpan::plain(" "));
                }
            }
            MdEvent::Rule if !in_table => blocks.push(DocBlock::Rule),
            _ => {}
        }
    }
    if blocks.is_empty() {
        blocks.push(DocBlock::Paragraph(vec![InlineSpan::plain("(Empty Markdown)")]));
    }
    (blocks, toc)
}

pub fn load_html(path: &Path) -> Result<LoadedDoc, String> {
    let file_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let xml = read_text(path).map_err(|e| format!("Read HTML failed: {}", e))?;
    let (doc_title, blocks, toc) = parse_html_fragment(&xml, None, "");
    let title = if doc_title.is_empty() {
        path.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Page.html")
            .to_string()
    } else {
        doc_title
    };
    let words = count_blocks_words(&blocks);
    Ok(LoadedDoc {
        path: path.to_path_buf(),
        meta: DocMetadata {
            title,
            author: String::new(),
            subject: String::new(),
            format: "HTML".into(),
            page_count: (words / 300).max(1),
            word_count: words,
            file_bytes,
            extra: Vec::new(),
        },
        toc: toc.clone(),
        content: DocContent::Reflow { blocks },
    })
}

fn parse_html_fragment(
    src: &str,
    mut zip: Option<&mut ZipArchive<BufReader<File>>>,
    base_dir: &str,
) -> (String, Vec<DocBlock>, Vec<TocItem>) {
    let mut r = Reader::from_str(src);
    r.config_mut().check_end_names = false;
    let mut buf = Vec::new();

    let mut page_title = String::new();
    let mut blocks: Vec<DocBlock> = Vec::new();
    let mut toc: Vec<TocItem> = Vec::new();

    let mut skip_depth: usize = 0;
    let mut in_title = false;
    let mut in_pre = false;
    let mut heading_lvl: Option<u8> = None;
    let mut in_quote = false;
    let mut list_stack: Vec<bool> = Vec::new();
    let mut in_li = false;
    let mut cur_spans: Vec<InlineSpan> = Vec::new();
    let mut acc_plain = String::new();

    let mut bold = false;
    let mut italic = false;
    let mut code = false;
    let mut strike = false;
    let mut link = false;

    let mut in_table = false;
    let mut tbl_headers: Vec<String> = Vec::new();
    let mut tbl_rows: Vec<Vec<String>> = Vec::new();
    let mut tbl_row: Vec<String> = Vec::new();
    let mut row_is_th = false;
    let mut in_cell = false;
    let mut cell_txt = String::new();

    let flush_para = |spans: &mut Vec<InlineSpan>, out: &mut Vec<DocBlock>| {
        let plain = normalize_ws(&spans_plain_text(spans));
        if !plain.is_empty() {
            out.push(DocBlock::Paragraph(std::mem::take(spans)));
        } else {
            spans.clear();
        }
    };

    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(e) => {
                let tag = e.local_name().as_ref().to_ascii_lowercase();
                if skip_depth > 0 {
                    skip_depth += 1;
                } else {
                    match tag.as_str() {
                        "script" | "style" | "svg" => skip_depth = 1,
                        "title" => {
                            in_title = true;
                            acc_plain.clear();
                        }
                        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                            flush_para(&mut cur_spans, &mut blocks);
                            heading_lvl = tag[1..].parse::<u8>().ok();
                            acc_plain.clear();
                        }
                        "p" | "div" => {
                            if !in_li && !in_cell && !in_pre {
                                flush_para(&mut cur_spans, &mut blocks);
                            }
                        }
                        "blockquote" => {
                            flush_para(&mut cur_spans, &mut blocks);
                            in_quote = true;
                        }
                        "pre" => {
                            flush_para(&mut cur_spans, &mut blocks);
                            in_pre = true;
                            acc_plain.clear();
                        }
                        "ul" => {
                            flush_para(&mut cur_spans, &mut blocks);
                            list_stack.push(false);
                        }
                        "ol" => {
                            flush_para(&mut cur_spans, &mut blocks);
                            list_stack.push(true);
                        }
                        "li" => {
                            flush_para(&mut cur_spans, &mut blocks);
                            in_li = true;
                            cur_spans.clear();
                        }
                        "table" => {
                            flush_para(&mut cur_spans, &mut blocks);
                            in_table = true;
                            tbl_headers.clear();
                            tbl_rows.clear();
                        }
                        "tr" if in_table => {
                            tbl_row.clear();
                            row_is_th = false;
                        }
                        "th" if in_table => {
                            in_cell = true;
                            row_is_th = true;
                            cell_txt.clear();
                        }
                        "td" if in_table => {
                            in_cell = true;
                            cell_txt.clear();
                        }
                        "b" | "strong" => bold = true,
                        "i" | "em" => italic = true,
                        "code" | "kbd" | "tt" => code = true,
                        "s" | "del" | "strike" => strike = true,
                        "a" => link = true,
                        "hr" => blocks.push(DocBlock::Rule),
                        "br" => {
                            if in_pre {
                                acc_plain.push('\n');
                            } else {
                                append_span(&mut cur_spans, InlineSpan::plain(" "));
                            }
                        }
                        "img" | "image" => {
                            let src_attr = attr_local(&e, "src").or_else(|| attr_local(&e, "href"));
                            if let (Some(src_rel), Some(z)) = (src_attr, zip.as_deref_mut()) {
                                let target = resolve_zip_rel(base_dir, &src_rel);
                                if let Some(bytes) = read_zip_bytes(z, &target) {
                                    if let Some(dec) = decode_image_bytes(&bytes, 760) {
                                        blocks.push(DocBlock::Image {
                                            width: dec.width,
                                            height: dec.height,
                                            rgba: dec.rgba,
                                            caption: attr_local(&e, "alt").unwrap_or_default(),
                                        });
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            Event::Empty(e) => {
                if skip_depth == 0 {
                    let tag = e.local_name().as_ref().to_ascii_lowercase();
                    match tag.as_str() {
                        "hr" => blocks.push(DocBlock::Rule),
                        "br" => {
                            if in_pre {
                                acc_plain.push('\n');
                            } else {
                                append_span(&mut cur_spans, InlineSpan::plain(" "));
                            }
                        }
                        "img" | "image" => {
                            let src_attr = attr_local(&e, "src").or_else(|| attr_local(&e, "href"));
                            if let (Some(src_rel), Some(z)) = (src_attr, zip.as_deref_mut()) {
                                let target = resolve_zip_rel(base_dir, &src_rel);
                                if let Some(bytes) = read_zip_bytes(z, &target) {
                                    if let Some(dec) = decode_image_bytes(&bytes, 760) {
                                        blocks.push(DocBlock::Image {
                                            width: dec.width,
                                            height: dec.height,
                                            rgba: dec.rgba,
                                            caption: attr_local(&e, "alt").unwrap_or_default(),
                                        });
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            Event::Text(e) => {
                if skip_depth == 0 {
                    let txt = e.as_ref();
                    if in_title || in_pre || heading_lvl.is_some() {
                        acc_plain.push_str(txt);
                    } else if in_cell {
                        cell_txt.push_str(txt);
                    } else {
                        let norm = if txt.chars().all(|c| c.is_whitespace()) {
                            " ".to_string()
                        } else {
                            normalize_ws(txt)
                        };
                        let leading = txt.starts_with(char::is_whitespace);
                        let trailing = txt.ends_with(char::is_whitespace);
                        let mut out = String::new();
                        if leading && !cur_spans.last().map(|s| s.text.ends_with(' ')).unwrap_or(true)
                        {
                            out.push(' ');
                        }
                        out.push_str(&norm);
                        if trailing && !out.ends_with(' ') {
                            out.push(' ');
                        }
                        append_span(
                            &mut cur_spans,
                            InlineSpan {
                                text: out,
                                bold,
                                italic,
                                code,
                                strike,
                                link,
                            },
                        );
                    }
                }
            }
            Event::GeneralRef(gr) => {
                if skip_depth == 0 {
                    let dec = decode_general_ref(&gr);
                    if in_title || in_pre || heading_lvl.is_some() {
                        acc_plain.push_str(&dec);
                    } else if in_cell {
                        cell_txt.push_str(&dec);
                    } else {
                        append_span(
                            &mut cur_spans,
                            InlineSpan {
                                text: dec,
                                bold,
                                italic,
                                code,
                                strike,
                                link,
                            },
                        );
                    }
                }
            }
            Event::End(e) => {
                let tag = e.local_name().as_ref().to_ascii_lowercase();
                if skip_depth > 0 {
                    skip_depth -= 1;
                } else {
                    match tag.as_str() {
                        "title" => {
                            in_title = false;
                            if page_title.is_empty() {
                                page_title = normalize_ws(&acc_plain);
                            }
                            acc_plain.clear();
                        }
                        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                            if let Some(lvl) = heading_lvl.take() {
                                let t = normalize_ws(&acc_plain);
                                if !t.is_empty() {
                                    let idx = blocks.len();
                                    toc.push(TocItem {
                                        title: t.clone(),
                                        level: lvl,
                                        target: JumpTarget::Block(idx),
                                    });
                                    blocks.push(DocBlock::Heading { level: lvl, text: t });
                                }
                            }
                            acc_plain.clear();
                        }
                        "pre" => {
                            in_pre = false;
                            if !acc_plain.trim().is_empty() {
                                blocks.push(DocBlock::CodeBlock {
                                    lang: String::new(),
                                    code: std::mem::take(&mut acc_plain),
                                });
                            }
                        }
                        "blockquote" => {
                            in_quote = false;
                            if !cur_spans.is_empty() {
                                blocks.push(DocBlock::Quote(std::mem::take(&mut cur_spans)));
                            }
                        }
                        "p" => {
                            if !in_li && !in_cell && !in_quote {
                                flush_para(&mut cur_spans, &mut blocks);
                            }
                        }
                        "ul" | "ol" => {
                            list_stack.pop();
                        }
                        "li" => {
                            in_li = false;
                            let plain = normalize_ws(&spans_plain_text(&cur_spans));
                            if !plain.is_empty() {
                                let depth = list_stack.len().saturating_sub(1).min(4) as u8;
                                blocks.push(DocBlock::ListItem {
                                    depth,
                                    marker: "•".into(),
                                    spans: std::mem::take(&mut cur_spans),
                                });
                            } else {
                                cur_spans.clear();
                            }
                        }
                        "th" | "td" if in_table => {
                            in_cell = false;
                            tbl_row.push(normalize_ws(&cell_txt));
                        }
                        "tr" if in_table => {
                            if !tbl_row.is_empty() {
                                if row_is_th && tbl_headers.is_empty() {
                                    tbl_headers = std::mem::take(&mut tbl_row);
                                } else {
                                    tbl_rows.push(std::mem::take(&mut tbl_row));
                                }
                            }
                        }
                        "table" if in_table => {
                            in_table = false;
                            if !tbl_headers.is_empty() || !tbl_rows.is_empty() {
                                blocks.push(DocBlock::Table {
                                    headers: std::mem::take(&mut tbl_headers),
                                    rows: std::mem::take(&mut tbl_rows),
                                });
                            }
                        }
                        "b" | "strong" => bold = false,
                        "i" | "em" => italic = false,
                        "code" | "kbd" | "tt" => code = false,
                        "s" | "del" | "strike" => strike = false,
                        "a" => link = false,
                        _ => {}
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    flush_para(&mut cur_spans, &mut blocks);
    (page_title, blocks, toc)
}

pub fn load_epub(path: &Path) -> Result<LoadedDoc, String> {
    let file_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let f = File::open(path).map_err(|e| format!("Cannot open EPUB: {}", e))?;
    let mut zip = ZipArchive::new(BufReader::new(f)).map_err(|e| format!("Invalid EPUB zip: {}", e))?;

    let container =
        read_zip_string(&mut zip, "META-INF/container.xml").ok_or("Missing EPUB container.xml")?;
    let mut opf_path = String::new();
    {
        let mut r = Reader::from_str(&container);
        let mut buf = Vec::new();
        while let Ok(ev) = r.read_event_into(&mut buf) {
            match ev {
                Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "rootfile" => {
                    if let Some(p) = attr_local(&e, "full-path") {
                        opf_path = p;
                        break;
                    }
                }
                Event::Eof => break,
                _ => {}
            }
            buf.clear();
        }
    }
    if opf_path.is_empty() {
        return Err("Invalid EPUB container: no rootfile".into());
    }
    let opf_dir = Path::new(&opf_path)
        .parent()
        .and_then(|p| p.to_str())
        .unwrap_or("")
        .to_string();
    let opf_xml = read_zip_string(&mut zip, &opf_path).ok_or("Missing OPF package file")?;

    let (mut title, mut author, mut subject) = (String::new(), String::new(), String::new());
    let mut manifest: HashMap<String, String> = HashMap::new();
    let mut spine: Vec<String> = Vec::new();
    {
        let mut r = Reader::from_str(&opf_xml);
        let mut buf = Vec::new();
        let mut cur: Option<&'static str> = None;
        let mut acc = String::new();
        while let Ok(ev) = r.read_event_into(&mut buf) {
            match ev {
                Event::Start(e) => match e.local_name().as_ref() {
                    "title" => {
                        cur = Some("title");
                        acc.clear();
                    }
                    "creator" => {
                        cur = Some("author");
                        acc.clear();
                    }
                    "description" | "subject" => {
                        cur = Some("subject");
                        acc.clear();
                    }
                    "item" => {
                        if let (Some(id), Some(href)) = (attr_local(&e, "id"), attr_local(&e, "href"))
                        {
                            manifest.insert(id, resolve_zip_rel(&opf_dir, &href));
                        }
                    }
                    "itemref" => {
                        if let Some(idref) = attr_local(&e, "idref") {
                            spine.push(idref);
                        }
                    }
                    _ => {}
                },
                Event::Empty(e) => match e.local_name().as_ref() {
                    "item" => {
                        if let (Some(id), Some(href)) = (attr_local(&e, "id"), attr_local(&e, "href"))
                        {
                            manifest.insert(id, resolve_zip_rel(&opf_dir, &href));
                        }
                    }
                    "itemref" => {
                        if let Some(idref) = attr_local(&e, "idref") {
                            spine.push(idref);
                        }
                    }
                    _ => {}
                },
                Event::Text(e) if cur.is_some() => acc.push_str(e.as_ref()),
                Event::GeneralRef(gr) if cur.is_some() => acc.push_str(&decode_general_ref(&gr)),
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
    }
    if title.is_empty() {
        title = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Book.epub")
            .to_string();
    }

    let mut all_blocks: Vec<DocBlock> = Vec::new();
    let mut toc: Vec<TocItem> = Vec::new();

    for (c_idx, idref) in spine.iter().enumerate() {
        let Some(href) = manifest.get(idref).cloned() else {
            continue;
        };
        let Some(ch_xml) = read_zip_string(&mut zip, &href) else {
            continue;
        };
        let ch_dir = Path::new(&href)
            .parent()
            .and_then(|p| p.to_str())
            .unwrap_or("");
        let base_idx = all_blocks.len();
        let (ch_title, ch_blocks, mut ch_toc) = parse_html_fragment(&ch_xml, Some(&mut zip), ch_dir);
        if ch_blocks.is_empty() {
            continue;
        }
        let label = ch_toc
            .first()
            .map(|t| t.title.clone())
            .filter(|s| !s.is_empty())
            .or_else(|| (!ch_title.is_empty()).then_some(ch_title))
            .unwrap_or_else(|| format!("Chapter {}", c_idx + 1));
        if c_idx > 0 {
            all_blocks.push(DocBlock::PageBreak(label.clone()));
        }
        let anchor = all_blocks.len();
        if ch_toc.is_empty() {
            toc.push(TocItem {
                title: label,
                level: 1,
                target: JumpTarget::Block(anchor),
            });
        } else {
            let offset = if c_idx > 0 { base_idx + 1 } else { base_idx };
            for item in &mut ch_toc {
                if let JumpTarget::Block(b) = item.target {
                    item.target = JumpTarget::Block(b + offset);
                }
            }
            toc.append(&mut ch_toc);
        }
        all_blocks.extend(ch_blocks);
    }

    if all_blocks.is_empty() {
        all_blocks.push(DocBlock::Paragraph(vec![InlineSpan::plain("(Empty EPUB)")]));
    }
    let words = count_blocks_words(&all_blocks);
    Ok(LoadedDoc {
        path: path.to_path_buf(),
        meta: DocMetadata {
            title,
            author,
            subject,
            format: "EPUB".into(),
            page_count: (words / 300).max(1),
            word_count: words,
            file_bytes,
            extra: vec![("Chapters".into(), spine.len().to_string())],
        },
        toc: toc.clone(),
        content: DocContent::Reflow { blocks: all_blocks },
    })
}

pub fn load_fb2(path: &Path) -> Result<LoadedDoc, String> {
    let file_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let xml = read_text(path).map_err(|e| format!("Read FB2 failed: {}", e))?;
    let mut r = Reader::from_str(&xml);
    let mut buf = Vec::new();

    let mut title = String::new();
    let mut author = String::new();
    let mut blocks: Vec<DocBlock> = Vec::new();
    let mut toc: Vec<TocItem> = Vec::new();
    let mut in_body = false;
    let mut in_title = false;
    let mut in_book_title = false;
    let mut section_depth: u8 = 0;
    let mut in_p = false;
    let mut cur_spans: Vec<InlineSpan> = Vec::new();
    let mut acc = String::new();
    let mut bold = false;
    let mut italic = false;

    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(e) => match e.local_name().as_ref() {
                "book-title" if !in_body => {
                    in_book_title = true;
                    acc.clear();
                }
                "author" if !in_body => acc.clear(),
                "body" => in_body = true,
                "section" if in_body => section_depth = section_depth.saturating_add(1),
                "title" if in_body => {
                    in_title = true;
                    acc.clear();
                }
                "p" | "v" | "subtitle" if in_body => {
                    if in_title {
                        if !acc.is_empty() && !acc.ends_with(' ') {
                            acc.push(' ');
                        }
                    } else {
                        in_p = true;
                        cur_spans.clear();
                    }
                }
                "strong" => bold = true,
                "emphasis" => italic = true,
                _ => {}
            },
            Event::Text(e) => {
                let t = e.as_ref();
                if in_book_title || in_title || (!in_body && !t.trim().is_empty()) {
                    acc.push_str(t);
                } else if in_p {
                    append_span(
                        &mut cur_spans,
                        InlineSpan {
                            text: t.to_string(),
                            bold,
                            italic,
                            code: false,
                            strike: false,
                            link: false,
                        },
                    );
                }
            }
            Event::GeneralRef(gr) => {
                let d = decode_general_ref(&gr);
                if in_book_title || in_title {
                    acc.push_str(&d);
                } else if in_p {
                    append_span(
                        &mut cur_spans,
                        InlineSpan {
                            text: d,
                            bold,
                            italic,
                            code: false,
                            strike: false,
                            link: false,
                        },
                    );
                }
            }
            Event::End(e) => match e.local_name().as_ref() {
                "book-title" if in_book_title => {
                    in_book_title = false;
                    title = acc.trim().to_string();
                }
                "author" if !in_body => {
                    let a = normalize_ws(&acc);
                    if !a.is_empty() && author.is_empty() {
                        author = a;
                    }
                    acc.clear();
                }
                "body" => in_body = false,
                "section" if in_body => section_depth = section_depth.saturating_sub(1),
                "title" if in_body => {
                    in_title = false;
                    let t = normalize_ws(&acc);
                    if !t.is_empty() {
                        let idx = blocks.len();
                        let lvl = section_depth.clamp(1, 5);
                        toc.push(TocItem {
                            title: t.clone(),
                            level: lvl,
                            target: JumpTarget::Block(idx),
                        });
                        blocks.push(DocBlock::Heading { level: lvl, text: t });
                    }
                }
                "p" | "v" | "subtitle" if in_body && !in_title => {
                    in_p = false;
                    if !cur_spans.is_empty() {
                        blocks.push(DocBlock::Paragraph(std::mem::take(&mut cur_spans)));
                    }
                }
                "strong" => bold = false,
                "emphasis" => italic = false,
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    if title.is_empty() {
        title = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Book.fb2")
            .to_string();
    }
    if blocks.is_empty() {
        blocks.push(DocBlock::Paragraph(vec![InlineSpan::plain("(Empty FB2)")]));
    }
    let words = count_blocks_words(&blocks);
    Ok(LoadedDoc {
        path: path.to_path_buf(),
        meta: DocMetadata {
            title,
            author,
            subject: String::new(),
            format: "FB2".into(),
            page_count: (words / 300).max(1),
            word_count: words,
            file_bytes,
            extra: Vec::new(),
        },
        toc: toc.clone(),
        content: DocContent::Reflow { blocks },
    })
}

fn is_comic_image_name(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    !low.contains("__macosx/")
        && [".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp"]
            .iter()
            .any(|ext| low.ends_with(ext))
}

const COMIC_BUDGET: u64 = 256 * 1024 * 1024;
const MAX_PAGES: usize = 10_000;

pub fn load_cbz(path: &Path) -> Result<LoadedDoc, String> {
    let file_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let f = File::open(path).map_err(|e| format!("Open CBZ failed: {}", e))?;
    let mut zip = ZipArchive::new(BufReader::new(f)).map_err(|e| format!("Invalid CBZ: {}", e))?;
    let mut names = Vec::new();
    for i in 0..zip.len() {
        let entry = zip.by_index(i).map_err(|e| e.to_string())?;
        if !entry.is_dir() && is_comic_image_name(entry.name()) {
            if names.len() >= MAX_PAGES { return Err("Too many comic pages".into()); }
            names.push(entry.name().to_string());
        }
    }
    names.sort_by(|a, b| natural_cmp(a, b));
    if names.is_empty() {
        return Err("Comic archive contains no supported images".into());
    }
    let mut pages = Vec::with_capacity(names.len());
    let mut labels = Vec::with_capacity(names.len());
    let mut toc = Vec::with_capacity(names.len().min(120));
    let mut remaining = COMIC_BUDGET;
    for (i, n) in names.iter().enumerate() {
        if let Some(data) = read_zip_bytes(&mut zip, n) {
            remaining = remaining.checked_sub(data.len() as u64).ok_or("Comic exceeds 256 MiB")?;
            let lbl = Path::new(n)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(n)
                .to_string();
            if i < 120 {
                toc.push(TocItem {
                    title: format!("{}. {}", i + 1, lbl),
                    level: 1,
                    target: JumpTarget::Page(pages.len()),
                });
            }
            labels.push(lbl);
            pages.push(RasterPageSource::Bytes(data.into()));
        } else {
            return Err(format!("Failed to read comic page {n} (32 MiB limit)"));
        }
    }
    let title = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("Comic.cbz")
        .to_string();
    Ok(LoadedDoc {
        path: path.to_path_buf(),
        meta: DocMetadata {
            title,
            author: String::new(),
            subject: String::new(),
            format: "CBZ".into(),
            page_count: pages.len(),
            word_count: 0,
            file_bytes,
            extra: vec![("Comic Pages".into(), pages.len().to_string())],
        },
        toc,
        content: DocContent::RasterPages {
            pages,
            labels,
            _temp_dir: None,
        },
    })
}

fn load_cbt(path: &Path) -> Result<LoadedDoc, String> {
    let file_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let f = File::open(path).map_err(|e| format!("Open CBT failed: {}", e))?;
    let mut ar = tar::Archive::new(BufReader::new(f));
    let mut raw_pages: Vec<(String, Vec<u8>)> = Vec::new();
    let mut remaining = COMIC_BUDGET;
    for entry in ar.entries().map_err(|e| format!("Invalid CBT tar: {}", e))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        if entry.header().entry_type().is_file() && is_comic_image_name(&name) {
            if raw_pages.len() >= MAX_PAGES { return Err("Too many comic pages".into()); }
            let data = read_part(entry, remaining.min(MAX_PART))
                .ok_or("Unreadable comic or size limit exceeded (32 MiB/page, 256 MiB total)")?;
            remaining -= data.len() as u64;
            raw_pages.push((name, data));
        }
    }
    raw_pages.sort_by(|a, b| natural_cmp(&a.0, &b.0));
    if raw_pages.is_empty() {
        return Err("CBT archive contains no supported images".into());
    }
    let mut pages = Vec::with_capacity(raw_pages.len());
    let mut labels = Vec::with_capacity(raw_pages.len());
    let mut toc = Vec::new();
    for (i, (n, data)) in raw_pages.into_iter().enumerate() {
        let lbl = Path::new(&n).file_name().and_then(|s| s.to_str()).unwrap_or(&n).to_string();
        if i < 120 {
            toc.push(TocItem {
                title: format!("{}. {}", i + 1, lbl),
                level: 1,
                target: JumpTarget::Page(i),
            });
        }
        labels.push(lbl);
        pages.push(RasterPageSource::Bytes(data.into()));
    }
    let title = path.file_name().and_then(|s| s.to_str()).unwrap_or("Comic.cbt").to_string();
    Ok(LoadedDoc {
        path: path.to_path_buf(),
        meta: DocMetadata {
            title,
            author: String::new(),
            subject: String::new(),
            format: "CBT".into(),
            page_count: pages.len(),
            word_count: 0,
            file_bytes,
            extra: Vec::new(),
        },
        toc,
        content: DocContent::RasterPages {
            pages,
            labels,
            _temp_dir: None,
        },
    })
}

// LatestWorker joins on shutdown. A converter that waits for stdin or never
// exits must not hold the document window and its private directory forever.
fn convert(cmd: &mut Command) -> Result<(), String> {
    use std::time::{Duration, Instant};
    let tool = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .spawn().map_err(|e| format!("Could not start {tool}: {e}"))?;
    let deadline = Instant::now() + Duration::from_secs(60);
    let error = loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => return Err(format!("{tool} failed ({status})")),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
            Ok(None) => break format!("{tool} timed out"),
            Err(e) => break format!("Could not wait for {tool}: {e}"),
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    Err(error)
}

fn load_cbr(path: &Path) -> Result<LoadedDoc, String> {
    let file_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let title = path.file_name().and_then(|s| s.to_str()).unwrap_or("Comic.cbr").to_string();
    let temp = TempSessionDir::create("rustx-cbr")?;
    if let Some(cmd) = first_available_cmd(&["unrar", "bsdtar", "7z"]) {
        let abs_path = std::path::absolute(path).map_err(|e| e.to_string())?;
        let mut extractor = Command::new(&cmd);
        match cmd.as_str() {
            "unrar" => extractor.args(["x", "-inul", "-y", "--"]).arg(&abs_path),
            "7z" => extractor.args(["x", "-y", "--"]).arg(&abs_path),
            // `-f` consumes the immediately following argv slot, so pass an absolute path
            // (never starts with `-`) and place `--` after it to end option parsing.
            _ => extractor.arg("-xf").arg(&abs_path).arg("--"),
        };
        convert(extractor.current_dir(&temp.path))?;
    } else {
        return Ok(LoadedDoc {
            path: path.to_path_buf(),
            meta: DocMetadata {
                title,
                author: String::new(),
                subject: String::new(),
                format: "CBR".into(),
                page_count: 0,
                word_count: 0,
                file_bytes,
                extra: Vec::new(),
            },
            toc: Vec::new(),
            content: DocContent::NeedsExternalTool {
                format: "CBR Comic Archive".into(),
                message: "RAR comic archives require 7z or unrar to unpack pages.".into(),
                apt: &["p7zip-full", "unrar-free"],
                pacman: &["p7zip", "unrar"],
                dnf: &["p7zip", "p7zip-plugins", "unrar"],
                apk: &["7zip", "unrar"],
            },
        });
    };
    collect_temp_pages(path, title, "CBR", file_bytes, temp)
}

fn collect_temp_pages(
    orig_path: &Path,
    title: String,
    format: &str,
    file_bytes: u64,
    temp: std::sync::Arc<TempSessionDir>,
) -> Result<LoadedDoc, String> {
    let mut img_paths = Vec::new();
    collect_files_recursive(&temp.path, &mut img_paths);
    img_paths.retain(|p| is_comic_image_name(&p.to_string_lossy()));
    img_paths.sort_by(|a, b| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
    if img_paths.is_empty() {
        return Err(format!("No rendered pages generated for {}", format));
    }
    let mut pages = Vec::with_capacity(img_paths.len());
    let mut labels = Vec::with_capacity(img_paths.len());
    let mut toc = Vec::new();
    for (i, p) in img_paths.into_iter().enumerate() {
        let lbl = format!("Page {}", i + 1);
        if i < 120 {
            toc.push(TocItem {
                title: lbl.clone(),
                level: 1,
                target: JumpTarget::Page(i),
            });
        }
        labels.push(lbl);
        pages.push(RasterPageSource::File(p));
    }
    Ok(LoadedDoc {
        path: orig_path.to_path_buf(),
        meta: DocMetadata {
            title,
            author: String::new(),
            subject: String::new(),
            format: format.into(),
            page_count: pages.len(),
            word_count: 0,
            file_bytes,
            extra: Vec::new(),
        },
        toc,
        content: DocContent::RasterPages {
            pages,
            labels,
            _temp_dir: Some(temp),
        },
    })
}

fn collect_files_recursive(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            collect_files_recursive(&p, out);
        } else if kind.is_file() {
            out.push(p);
        }
    }
}

pub fn load_xps(path: &Path) -> Result<LoadedDoc, String> {
    let file_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let f = File::open(path).map_err(|e| format!("Open XPS failed: {}", e))?;
    let mut zip = ZipArchive::new(BufReader::new(f)).map_err(|e| format!("Invalid XPS zip: {}", e))?;
    let mut pages = Vec::new();
    for i in 0..zip.len() {
        if let Ok(entry) = zip.by_index(i) {
            let n = entry.name().to_ascii_lowercase();
            if n.ends_with(".fpage") {
                pages.push(entry.name().to_string());
            }
        }
    }
    pages.sort_by(|a, b| natural_cmp(a, b));
    let mut blocks = Vec::new();
    let mut toc = Vec::new();
    for (pidx, fpage) in pages.iter().enumerate() {
        let Some(xml) = read_zip_string(&mut zip, fpage) else {
            continue;
        };
        if pidx > 0 {
            blocks.push(DocBlock::PageBreak(format!("Page {}", pidx + 1)));
        }
        toc.push(TocItem {
            title: format!("Page {}", pidx + 1),
            level: 1,
            target: JumpTarget::Block(blocks.len()),
        });
        let mut r = Reader::from_str(&xml);
        let mut buf = Vec::new();
        let mut cur_line = String::new();
        let mut last_y: f32 = -1000.0;
        while let Ok(ev) = r.read_event_into(&mut buf) {
            match ev {
                Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "Glyphs" => {
                    if let Some(u) = attr_local(&e, "UnicodeString") {
                        let y = attr_local(&e, "OriginY")
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(last_y);
                        if last_y > -500.0 && (y - last_y).abs() > 6.0 && !cur_line.trim().is_empty() {
                            blocks.push(DocBlock::Paragraph(vec![InlineSpan::plain(
                                std::mem::take(&mut cur_line),
                            )]));
                        }
                        if !cur_line.is_empty() && !cur_line.ends_with(' ') {
                            cur_line.push(' ');
                        }
                        cur_line.push_str(&u);
                        last_y = y;
                    }
                }
                Event::Eof => break,
                _ => {}
            }
            buf.clear();
        }
        if !cur_line.trim().is_empty() {
            blocks.push(DocBlock::Paragraph(vec![InlineSpan::plain(cur_line)]));
        }
    }
    if blocks.is_empty() {
        blocks.push(DocBlock::Paragraph(vec![InlineSpan::plain("(No text glyphs in XPS)")]));
    }
    let words = count_blocks_words(&blocks);
    let title = path.file_name().and_then(|s| s.to_str()).unwrap_or("Document.xps").to_string();
    Ok(LoadedDoc {
        path: path.to_path_buf(),
        meta: DocMetadata {
            title,
            author: String::new(),
            subject: String::new(),
            format: "XPS".into(),
            page_count: pages.len().max(1),
            word_count: words,
            file_bytes,
            extra: Vec::new(),
        },
        toc: toc.clone(),
        content: DocContent::Reflow { blocks },
    })
}

fn load_legacy_djvu(path: &Path) -> Result<LoadedDoc, String> {
    let file_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let title = path.file_name().and_then(|s| s.to_str()).unwrap_or("Document.djvu").to_string();
    if let Some(cmd) = first_available_cmd(&["ddjvu"]) {
        let temp = TempSessionDir::create("rustx-djvu")?;
        let out_pat = temp.path.join("page-%04d.ppm");
        convert(Command::new(cmd)
            .args(["-format=ppm", "-eachpage"])
            .arg(path)
            .arg(&out_pat))?;
        return collect_temp_pages(path, title, "DJVU", file_bytes, temp);
    }
    Ok(LoadedDoc {
        path: path.to_path_buf(),
        meta: DocMetadata {
            title,
            author: String::new(),
            subject: String::new(),
            format: "DJVU".into(),
            page_count: 0,
            word_count: 0,
            file_bytes,
            extra: Vec::new(),
        },
        toc: Vec::new(),
        content: DocContent::NeedsExternalTool {
            format: "DjVu Document".into(),
            message: "DjVu rendering requires `ddjvu` (djvulibre-bin).".into(),
            apt: &["djvulibre-bin"],
            pacman: &["djvulibre"],
            dnf: &["djvulibre"],
            apk: &["djvulibre"],
        },
    })
}

fn load_legacy_ps(path: &Path) -> Result<LoadedDoc, String> {
    let file_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let title = path.file_name().and_then(|s| s.to_str()).unwrap_or("Document.ps").to_string();
    if let Some(cmd) = first_available_cmd(&["gs"]) {
        let temp = TempSessionDir::create("rustx-gs")?;
        let pdf_out = temp.path.join("converted.pdf");
        convert(Command::new(cmd)
            .args([
                "-dBATCH",
                "-dSAFER",
                "-dNOPAUSE",
                "-sDEVICE=pdfwrite",
                &format!("-sOutputFile={}", pdf_out.display()),
            ])
            .arg(path))?;
        if pdf_out.is_file() {
            if let Ok(mut d) = PdfBackend::open_with_password(&pdf_out, "") {
                d.path = path.to_path_buf();
                d.meta.title = title;
                d.meta.format = "PS/EPS".into();
                d.meta.file_bytes = file_bytes;
                return Ok(d);
            }
        }
        return Err("Ghostscript did not produce a readable PDF".into());
    }
    Ok(LoadedDoc {
        path: path.to_path_buf(),
        meta: DocMetadata {
            title,
            author: String::new(),
            subject: String::new(),
            format: "PS/EPS".into(),
            page_count: 0,
            word_count: 0,
            file_bytes,
            extra: Vec::new(),
        },
        toc: Vec::new(),
        content: DocContent::NeedsExternalTool {
            format: "PostScript / EPS".into(),
            message: "PostScript/EPS conversion requires Ghostscript (`gs`).".into(),
            apt: &["ghostscript"],
            pacman: &["ghostscript"],
            dnf: &["ghostscript"],
            apk: &["ghostscript"],
        },
    })
}

fn load_legacy_office(path: &Path, ext: &str) -> Result<LoadedDoc, String> {
    let file_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let title = path.file_name().and_then(|s| s.to_str()).unwrap_or("Document").to_string();
    if let Some(cmd) = first_available_cmd(&["soffice", "libreoffice"]) {
        let temp = TempSessionDir::create("rustx-lo")?;
        convert(Command::new(cmd)
            .args(["--headless", "--convert-to", "pdf", "--outdir"])
            .arg(&temp.path)
            .arg(path))?;
        let entries = fs::read_dir(&temp.path).map_err(|e| e.to_string())?;
        for pdf_p in entries.flatten().map(|e| e.path()) {
            if pdf_p.extension().and_then(|e| e.to_str()) != Some("pdf") { continue; }
            if let Ok(mut d) = PdfBackend::open_with_password(&pdf_p, "") {
                d.path = path.to_path_buf();
                d.meta.title = title;
                d.meta.format = ext.to_ascii_uppercase();
                d.meta.file_bytes = file_bytes;
                return Ok(d);
            }
        }
        return Err("LibreOffice did not produce a readable PDF".into());
    }
    Ok(LoadedDoc {
        path: path.to_path_buf(),
        meta: DocMetadata {
            title,
            author: String::new(),
            subject: String::new(),
            format: ext.to_ascii_uppercase(),
            page_count: 0,
            word_count: 0,
            file_bytes,
            extra: Vec::new(),
        },
        toc: Vec::new(),
        content: DocContent::NeedsExternalTool {
            format: format!("Legacy .{} Document", ext),
            message: format!(
                "Binary .{} files require LibreOffice (`soffice`) to convert cleanly.",
                ext
            ),
            apt: &["libreoffice-writer", "libreoffice-impress"],
            pacman: &["libreoffice-fresh"],
            dnf: &["libreoffice-writer", "libreoffice-impress"],
            apk: &["libreoffice"],
        },
    })
}

fn load_plain_text(path: &Path, ext: &str) -> Result<LoadedDoc, String> {
    let file_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let txt = read_text(path).map_err(|e| format!("Read text failed: {}", e))?;
    let mut blocks = Vec::new();
    if matches!(ext, "xml" | "json" | "toml" | "yaml" | "yml" | "rs" | "sh") {
        blocks.push(DocBlock::CodeBlock {
            lang: ext.into(),
            code: txt,
        });
    } else {
        for para in txt.split("\n\n") {
            let trimmed = para.trim();
            if !trimmed.is_empty() {
                blocks.push(DocBlock::Paragraph(vec![InlineSpan::plain(trimmed)]));
            }
        }
    }
    if blocks.is_empty() {
        blocks.push(DocBlock::Paragraph(vec![InlineSpan::plain("(Empty text file)")]));
    }
    let words = count_blocks_words(&blocks);
    let title = path.file_name().and_then(|s| s.to_str()).unwrap_or("Text").to_string();
    Ok(LoadedDoc {
        path: path.to_path_buf(),
        meta: DocMetadata {
            title,
            author: String::new(),
            subject: String::new(),
            format: if ext.is_empty() { "TEXT".into() } else { ext.to_ascii_uppercase() },
            page_count: (words / 300).max(1),
            word_count: words,
            file_bytes,
            extra: Vec::new(),
        },
        toc: Vec::new(),
        content: DocContent::Reflow { blocks },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    #[test]
    fn markdown_parses_headings_tables_and_tasks() {
        let md = "# Title\n\n- [x] Done task\n- [ ] Open task\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\n```rust\nfn x() {}\n```\n";
        let (blocks, toc) = parse_markdown_text(md);
        assert_eq!(toc.len(), 1);
        assert_eq!(toc[0].title, "Title");
        assert!(matches!(&blocks[1], DocBlock::ListItem { marker, .. } if marker == "[x]"));
        assert!(matches!(&blocks[2], DocBlock::ListItem { marker, .. } if marker == "[ ]"));
        assert!(matches!(&blocks[3], DocBlock::Table { headers, rows } if headers == &["A", "B"] && rows[0] == ["1", "2"]));
        assert!(matches!(&blocks[4], DocBlock::CodeBlock { lang, .. } if lang == "rust"));
    }

    #[test]
    fn epub_fb2_and_cbz_parse() {
        let dir = TempSessionDir::create("rustx-ebook-test").unwrap();
        let epub_p = dir.path.join("sample.epub");
        {
            let mut zw = zip::ZipWriter::new(File::create(&epub_p).unwrap());
            let opts = SimpleFileOptions::default();
            zw.start_file("META-INF/container.xml", opts).unwrap();
            zw.write_all(br#"<container><rootfiles><rootfile full-path="OEBPS/content.opf"/></rootfiles></container>"#).unwrap();
            zw.start_file("OEBPS/content.opf", opts).unwrap();
            zw.write_all(br#"<package xmlns:dc="d"><metadata><dc:title>My Book</dc:title><dc:creator>Bob</dc:creator></metadata><manifest><item id="c1" href="ch1.xhtml"/></manifest><spine><itemref idref="c1"/></spine></package>"#).unwrap();
            zw.start_file("OEBPS/ch1.xhtml", opts).unwrap();
            zw.write_all(br#"<html><body><h1>Chapter One</h1><p>First sentence here.</p></body></html>"#).unwrap();
            zw.finish().unwrap();
        }
        let epub = load_epub(&epub_p).unwrap();
        assert_eq!(epub.meta.title, "My Book");
        assert_eq!(epub.meta.author, "Bob");
        assert_eq!(epub.toc[0].title, "Chapter One");

        let fb2_p = dir.path.join("story.fb2");
        fs::write(&fb2_p, r#"<FictionBook><description><title-info><book-title>Tale</book-title><author><first-name>Jane</first-name><last-name>Doe</last-name></author></title-info></description><body><section><title><p>Part 1</p></title><p>Once upon a time.</p></section></body></FictionBook>"#).unwrap();
        let fb2 = load_fb2(&fb2_p).unwrap();
        assert_eq!(fb2.meta.title, "Tale");
        assert_eq!(fb2.toc[0].title, "Part 1");

        let cbz_p = dir.path.join("issue.cbz");
        {
            let mut zw = zip::ZipWriter::new(File::create(&cbz_p).unwrap());
            let opts = SimpleFileOptions::default();
            let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255]));
            let mut png_bytes = Vec::new();
            image::DynamicImage::ImageRgba8(img)
                .write_to(&mut std::io::Cursor::new(&mut png_bytes), image::ImageFormat::Png)
                .unwrap();
            zw.start_file("page10.png", opts).unwrap();
            zw.write_all(&png_bytes).unwrap();
            zw.start_file("page2.png", opts).unwrap();
            zw.write_all(&png_bytes).unwrap();
            zw.finish().unwrap();
        }
        let cbz = load_cbz(&cbz_p).unwrap();
        let DocContent::RasterPages { labels, .. } = cbz.content else { panic!("expected raster"); };
        assert_eq!(labels, vec!["page2.png", "page10.png"]);
    }
}
