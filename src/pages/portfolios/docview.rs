//! Real document preview parsing for the in-app viewer.
//!
//! Uploaded documents are stored as `data:` URLs on `Document.url`. This
//! module decodes those bytes and parses the actual file contents client-side
//! (pure Rust — runs in wasm): spreadsheets via calamine, DOCX/ZIP via the
//! zip crate + quick-xml. PDFs need no parsing — the browser's native viewer
//! renders the data URL directly.

use base64::Engine;
use leptos::prelude::*;
use std::io::{Cursor, Read};

// ── data URL → bytes ────────────────────────────────────────────────────────

pub fn data_url_bytes(url: &str) -> Option<Vec<u8>> {
    let b64 = url.split_once("base64,")?.1;
    base64::engine::general_purpose::STANDARD.decode(b64).ok()
}

// ── Spreadsheets (xlsx / xls / csv) ─────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub struct SheetData {
    pub name: String,
    pub rows: Vec<Vec<String>>,
    pub truncated: bool,
}

const MAX_ROWS: usize = 500;
const MAX_COLS: usize = 60;

fn cell_to_string(c: &calamine::Data) -> String {
    use calamine::Data::*;
    match c {
        Int(i) => i.to_string(),
        Float(f) => {
            if f.fract() == 0.0 && f.abs() < 1e15 {
                format!("{}", *f as i64)
            } else {
                format!("{}", f)
            }
        }
        String(s) => s.clone(),
        Bool(b) => b.to_string(),
        DateTime(dt) => format!("{}", dt),
        DateTimeIso(s) | DurationIso(s) => s.clone(),
        Error(_) => "#ERR".to_string(),
        Empty => std::string::String::new(),
    }
}

pub fn parse_sheets(bytes: &[u8], file_type: &str) -> Vec<SheetData> {
    if file_type == "csv" {
        return vec![parse_csv(bytes)];
    }
    use calamine::Reader as _;
    let mut wb = match calamine::open_workbook_auto_from_rs(Cursor::new(bytes)) {
        Ok(w) => w,
        Err(_) => return vec![],
    };
    let mut out = Vec::new();
    for name in wb.sheet_names().to_vec() {
        if let Ok(range) = wb.worksheet_range(&name) {
            let (h, w) = range.get_size();
            let rows: Vec<Vec<String>> = range
                .rows()
                .take(MAX_ROWS)
                .map(|r| r.iter().take(MAX_COLS).map(cell_to_string).collect())
                .collect();
            out.push(SheetData {
                name,
                rows,
                truncated: h > MAX_ROWS || w > MAX_COLS,
            });
        }
    }
    out
}

/// Minimal RFC-4180-ish CSV parser (quotes, commas, CRLF).
fn parse_csv(bytes: &[u8]) -> SheetData {
    let text = String::from_utf8_lossy(bytes);
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if in_quotes && chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            '"' => in_quotes = !in_quotes,
            ',' if !in_quotes => row.push(std::mem::take(&mut field)),
            '\n' | '\r' if !in_quotes => {
                if c == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                row.push(std::mem::take(&mut field));
                if row.iter().any(|f| !f.is_empty()) {
                    rows.push(std::mem::take(&mut row));
                }
                if rows.len() >= MAX_ROWS {
                    break;
                }
            }
            _ => field.push(c),
        }
    }
    row.push(field);
    if row.iter().any(|f| !f.is_empty()) {
        rows.push(row);
    }
    let truncated = rows.len() >= MAX_ROWS;
    SheetData {
        name: "CSV".to_string(),
        rows,
        truncated,
    }
}

// ── DOCX ────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub enum DocBlock {
    H1(String),
    H2(String),
    P(String),
    Li(String),
}

/// Extract paragraph text + heading level from word/document.xml.
pub fn parse_docx(bytes: &[u8]) -> Vec<DocBlock> {
    let mut z = match zip::ZipArchive::new(Cursor::new(bytes)) {
        Ok(z) => z,
        Err(_) => return vec![],
    };
    let mut xml = String::new();
    match z.by_name("word/document.xml") {
        Ok(mut f) => {
            if f.read_to_string(&mut xml).is_err() {
                return vec![];
            }
        }
        Err(_) => return vec![],
    }
    docx_blocks(&xml)
}

fn docx_blocks(xml: &str) -> Vec<DocBlock> {
    use quick_xml::events::Event;
    use quick_xml::Reader;

    let mut blocks = Vec::new();
    let mut rdr = Reader::from_str(xml);
    let mut buf = Vec::new();

    let mut in_p = false;
    let mut in_t = false;
    let mut in_num = false;
    let mut text = String::new();
    let mut style = String::new();

    loop {
        match rdr.read_event_into(&mut buf) {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                let local = e.name().local_name();
                match local.as_ref() {
                    b"p" => {
                        in_p = true;
                        in_t = false;
                        in_num = false;
                        text.clear();
                        style.clear();
                    }
                    b"pStyle" if in_p => {
                        if let Some(v) = attr_val(&e, b"val") {
                            style = v;
                        }
                    }
                    b"numPr" if in_p => in_num = true,
                    b"t" if in_p => in_t = true,
                    b"tab" if in_p && in_t => text.push('\t'),
                    b"br" if in_p => text.push('\n'),
                    _ => {}
                }
            }
            Ok(Event::Text(t)) => {
                if in_p && in_t {
                    if let Ok(s) = t.xml_content() {
                        text.push_str(&s);
                    } else if let Ok(s) = std::str::from_utf8(t.as_ref()) {
                        text.push_str(s);
                    }
                }
            }
            Ok(Event::End(e)) => {
                match e.name().local_name().as_ref() {
                    b"p" => {
                        if in_p {
                            let t = text.trim();
                            if !t.is_empty() {
                                let lvl = style
                                    .strip_prefix("Heading")
                                    .and_then(|n| n.parse::<u32>().ok())
                                    .unwrap_or(0);
                                blocks.push(match (lvl, in_num) {
                                    (1, _) => DocBlock::H1(t.to_string()),
                                    (2, _) => DocBlock::H2(t.to_string()),
                                    (n, _) if n >= 3 => DocBlock::P(format!("**{}**", t)),
                                    (_, true) => DocBlock::Li(t.to_string()),
                                    _ => DocBlock::P(t.to_string()),
                                });
                            }
                        }
                        in_p = false;
                        in_t = false;
                        in_num = false;
                    }
                    b"t" => in_t = false,
                    _ => {}
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    blocks
}

/// Extract attribute `w:val` (or plain `val`) from a start/empty element.
fn attr_val(e: &quick_xml::events::BytesStart, key: &[u8]) -> Option<String> {
    for a in e.attributes().flatten() {
        let local = a.key.local_name();
        if local.as_ref() == key || a.key.as_ref().ends_with(key) {
            return Some(String::from_utf8_lossy(&a.value).into_owned());
        }
    }
    None
}

// ── ZIP archives ────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub struct ZipEntry {
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
    pub is_image: bool,
    /// data: URL for image entries (extracted, capped at 8 MB each).
    pub data_url: Option<String>,
}

const MAX_ZIP_IMAGES: usize = 50;
const MAX_ZIP_IMG_BYTES: usize = 8 * 1024 * 1024;

fn image_mime(name: &str) -> Option<&'static str> {
    let ext = name.rsplit('.').next()?.to_lowercase();
    Some(match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        _ => return None,
    })
}

pub fn parse_zip(bytes: &[u8]) -> Vec<ZipEntry> {
    let mut z = match zip::ZipArchive::new(Cursor::new(bytes)) {
        Ok(z) => z,
        Err(_) => return vec![],
    };
    let mut out = Vec::new();
    let mut images_done = 0usize;
    for i in 0..z.len() {
        let mut f = match z.by_index(i) {
            Ok(f) => f,
            Err(_) => continue,
        };
        let name = f.name().to_string();
        let is_dir = f.is_dir() || name.ends_with('/');
        let mime = image_mime(&name);
        let mut data_url = None;
        if let Some(m) = mime {
            if !is_dir && images_done < MAX_ZIP_IMAGES && f.size() as usize <= MAX_ZIP_IMG_BYTES {
                let mut buf = Vec::with_capacity(f.size() as usize);
                if f.read_to_end(&mut buf).is_ok() {
                    images_done += 1;
                    let b64 = base64::engine::general_purpose::STANDARD.encode(&buf);
                    data_url = Some(format!("data:{m};base64,{b64}"));
                }
            }
        }
        out.push(ZipEntry {
            name,
            size: f.size(),
            is_dir,
            is_image: mime.is_some(),
            data_url,
        });
    }
    out
}

// ── Preview dispatch ────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub enum Preview {
    None,
    Sheets(Vec<SheetData>),
    Docx(Vec<DocBlock>),
    Zip(Vec<ZipEntry>),
}

pub fn parse_preview(bytes: &[u8], file_type: &str) -> Preview {
    match file_type {
        "xlsx" | "xls" => {
            let s = parse_sheets(bytes, file_type);
            if s.is_empty() { Preview::None } else { Preview::Sheets(s) }
        }
        "csv" => Preview::Sheets(parse_sheets(bytes, "csv")),
        "docx" => {
            let b = parse_docx(bytes);
            if b.is_empty() { Preview::None } else { Preview::Docx(b) }
        }
        "zip" => {
            let e = parse_zip(bytes);
            if e.is_empty() { Preview::None } else { Preview::Zip(e) }
        }
        _ => Preview::None,
    }
}

// ── View components ─────────────────────────────────────────────────────────

fn fmt_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

#[component]
pub fn SheetView(sheets: Vec<SheetData>) -> impl IntoView {
    let sheets = StoredValue::new(sheets);
    let (active, set_active) = signal(0usize);
    view! {
        <div class="dv-sheet">
            <div class="dv-sheet-tabs">
                <For
                    each=move || {
                        sheets.with_value(|s| {
                            s.iter().enumerate().map(|(i, sh)| (i, sh.name.clone())).collect::<Vec<_>>()
                        })
                    }
                    key=|(i, _)| *i
                    children=move |(i, name)| {
                        view! {
                            <button class="dv-sheet-tab" class:dv-sheet-tab-active=move || active.get() == i
                                on:click=move |_| set_active.set(i)>
                                {name}
                            </button>
                        }
                    }
                />
            </div>
            <div class="dv-sheet-scroll">
                {move || {
                    let idx = active.get();
                    sheets.with_value(|s| s.get(idx).cloned()).map(|sh| {
                        let ncols = sh.rows.iter().map(|r| r.len()).max().unwrap_or(0);
                        view! {
                            <table class="dv-sheet-table">
                                <tbody>
                                    {sh.rows.iter().enumerate().map(|(ri, row)| {
                                        let is_header = ri == 0;
                                        view! {
                                            <tr class:dv-sheet-header-row=is_header>
                                                {(0..ncols).map(|ci| {
                                                    let cell = row.get(ci).cloned().unwrap_or_default();
                                                    view! {
                                                        <td class:dv-sheet-cell-head=is_header>{cell}</td>
                                                    }
                                                }).collect::<Vec<_>>()}
                                            </tr>
                                        }
                                    }).collect::<Vec<_>>()}
                                </tbody>
                            </table>
                        }.into_any()
                    }).unwrap_or_else(|| ().into_any())
                }}
            </div>
            {move || sheets.with_value(|s| {
                if s.get(active.get()).map(|sh| sh.truncated).unwrap_or(false) {
                    view! { <div class="dv-sheet-trunc">"Showing first 500 rows × 60 columns"</div> }.into_any()
                } else { ().into_any() }
            })}
        </div>
    }
}

#[component]
pub fn DocxView(blocks: Vec<DocBlock>) -> impl IntoView {
    let blocks = StoredValue::new(blocks);
    view! {
        <div class="dv-docx">
            <For
                each=move || blocks.with_value(|b| {
                    b.iter().enumerate().map(|(i, bl)| (i, bl.clone())).collect::<Vec<_>>()
                })
                key=|(i, _)| *i
                children=move |(_, b)| match b {
                    DocBlock::H1(t) => view! { <h1 class="dv-docx-h1">{t}</h1> }.into_any(),
                    DocBlock::H2(t) => view! { <h2 class="dv-docx-h2">{t}</h2> }.into_any(),
                    DocBlock::P(t) => view! { <p class="dv-docx-p">{t}</p> }.into_any(),
                    DocBlock::Li(t) => view! { <div class="dv-docx-li">"• " {t}</div> }.into_any(),
                }
            />
        </div>
    }
}

#[component]
pub fn ZipView(entries: Vec<ZipEntry>) -> impl IntoView {
    let entries = StoredValue::new(entries);
    let (show_images, set_show_images) = signal(true);
    view! {
        <div class="dv-zip">
            <div class="dv-zip-bar">
                <span class="dv-zip-count">
                    {move || entries.with_value(|e| format!("{} items", e.len()))}
                </span>
                <label class="dv-zip-toggle">
                    <input type="checkbox" prop:checked=move || show_images.get()
                        on:change=move |ev| set_show_images.set(event_target_checked(&ev)) />
                    "Show images"
                </label>
            </div>
            <div class="dv-zip-scroll">
                {move || {
                    let list = entries.with_value(|e| e.clone());
                    let imgs: Vec<ZipEntry> = if show_images.get() {
                        list.iter().filter(|e| e.data_url.is_some()).cloned().collect()
                    } else { vec![] };
                    view! {
                        <div>
                            {if !imgs.is_empty() {
                                view! {
                                    <div class="dv-zip-img-grid">
                                        <For
                                            each=move || imgs.clone()
                                            key=|e| e.name.clone()
                                            children=move |e| {
                                                let url = e.data_url.clone().unwrap_or_default();
                                                let name = e.name.clone();
                                                view! {
                                                    <figure class="dv-zip-figure">
                                                        <img class="dv-zip-img" src={url} alt={name.clone()} />
                                                        <figcaption class="dv-zip-img-name">{name}</figcaption>
                                                    </figure>
                                                }
                                            }
                                        />
                                    </div>
                                }.into_any()
                            } else { ().into_any() }}
                            <table class="dv-sheet-table dv-zip-table">
                                <tbody>
                                    {list.iter().map(|e| {
                                        let name = if e.is_dir { format!("{}/", e.name.trim_end_matches('/')) } else { e.name.clone() };
                                        view! {
                                            <tr>
                                                <td class="dv-zip-name">
                                                    {if e.is_image { "🖼 " } else if e.is_dir { "📁 " } else { "📄 " }}
                                                    {name}
                                                </td>
                                                <td class="dv-zip-size">{fmt_size(e.size)}</td>
                                            </tr>
                                        }
                                    }).collect::<Vec<_>>()}
                                </tbody>
                            </table>
                        </div>
                    }.into_any()
                }}
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn zip_bytes(files: &[(&str, &str)]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, content) in files {
            w.start_file(*name, opts).unwrap();
            w.write_all(content.as_bytes()).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    #[test]
    fn csv_parses_rows() {
        let csv = b"Name,Qty\nWidget,3\nGadget,7\n";
        let sheets = parse_sheets(csv, "csv");
        assert_eq!(sheets.len(), 1);
        assert_eq!(sheets[0].rows[0], vec!["Name", "Qty"]);
        assert_eq!(sheets[0].rows[2], vec!["Gadget", "7"]);
    }

    #[test]
    fn docx_extracts_blocks() {
        let doc_xml = r#"<?xml version="1.0"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:body>
<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Asset Report</w:t></w:r></w:p>
<w:p><w:r><w:t>First paragraph text.</w:t></w:r></w:p>
<w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>Details</w:t></w:r></w:p>
<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>List item one</w:t></w:r></w:p>
</w:body></w:document>"#;
        let bytes = zip_bytes(&[
            ("[Content_Types].xml", r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#),
            ("word/document.xml", doc_xml),
        ]);
        let blocks = parse_docx(&bytes);
        assert_eq!(blocks.len(), 4);
        assert!(matches!(&blocks[0], DocBlock::H1(t) if t == "Asset Report"));
        assert!(matches!(&blocks[1], DocBlock::P(t) if t == "First paragraph text."));
        assert!(matches!(&blocks[2], DocBlock::H2(t) if t == "Details"));
        assert!(matches!(&blocks[3], DocBlock::Li(t) if t == "List item one"));
    }

    #[test]
    fn xlsx_reads_cells() {
        let sheet = r#"<?xml version="1.0"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
<sheetData>
<row r="1"><c r="A1" t="inlineStr"><is><t>Name</t></is></c><c r="B1" t="inlineStr"><is><t>Qty</t></is></c></row>
<row r="2"><c r="A2" t="inlineStr"><is><t>Widget</t></is></c><c r="B2"><v>42</v></c></row>
</sheetData></worksheet>"#;
        let workbook = r#"<?xml version="1.0"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
<sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#;
        let wb_rels = r#"<?xml version="1.0"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
</Relationships>"#;
        let root_rels = r#"<?xml version="1.0"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#;
        let bytes = zip_bytes(&[
            ("[Content_Types].xml", r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#),
            ("_rels/.rels", root_rels),
            ("xl/workbook.xml", workbook),
            ("xl/_rels/workbook.xml.rels", wb_rels),
            ("xl/worksheets/sheet1.xml", sheet),
        ]);
        let sheets = parse_sheets(&bytes, "xlsx");
        assert_eq!(sheets.len(), 1);
        assert_eq!(sheets[0].name, "Sheet1");
        assert_eq!(sheets[0].rows[0][0], "Name");
        assert_eq!(sheets[0].rows[1][0], "Widget");
        assert_eq!(sheets[0].rows[1][1], "42");
    }

    #[test]
    fn zip_lists_entries_and_extracts_image() {
        // 1x1 transparent PNG
        let png: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D,
            0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01,
            0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00,
            0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
            0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
            0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        w.start_file("photos/cat.png", opts).unwrap();
        w.write_all(png).unwrap();
        w.start_file("readme.txt", opts).unwrap();
        w.write_all(b"hello").unwrap();
        w.start_file("empty-dir/", opts).unwrap();
        let bytes = w.finish().unwrap().into_inner();

        let entries = parse_zip(&bytes);
        assert_eq!(entries.len(), 3);
        let img = entries.iter().find(|e| e.name == "photos/cat.png").unwrap();
        assert!(img.is_image);
        assert!(img.data_url.as_ref().unwrap().starts_with("data:image/png;base64,"));
        let txt = entries.iter().find(|e| e.name == "readme.txt").unwrap();
        assert!(!txt.is_image);
        assert!(txt.data_url.is_none());
        assert!(entries.iter().any(|e| e.is_dir));
    }

    #[test]
    fn data_url_roundtrip() {
        let url = "data:text/plain;base64,aGVsbG8=";
        assert_eq!(data_url_bytes(url).unwrap(), b"hello");
        assert!(data_url_bytes("https://x.com/f.pdf").is_none());
    }
}
