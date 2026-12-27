//! benteler-exports — Phase 0 Spike 3.
//!
//! In-browser PDF + XLSX export for the BENTELER Rust rebuild, replacing the
//! live v1.8.23 app's jsPDF + SheetJS exports with pure-Rust byte generation
//! in WASM (no server round-trip, no JS bridge for generation).
//!
//! * PDF: printpdf 0.14.0, real vector text via built-in base-14 Helvetica,
//!   hand-positioned layout (A4 landscape, like the live app), form ref
//!   0811.QM.30 on the Daily Audit PDF. Word-boundary wrapping implemented
//!   here from the font's own width table — never breaks a word mid-word.
//! * XLSX: rust_xlsxwriter 0.104.0 (`wasm` feature), `save_to_buffer`.
//! * Delivery: web-sys Blob + anchor download, and Web Share Level 2
//!   (`navigator.share` with real `File` objects + `canShare` guard) for the
//!   iOS standalone-PWA case where the `download` attribute is ignored.

use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

// ---------------------------------------------------------------------------
// Data model (mirrors the live app's audit shape)
// ---------------------------------------------------------------------------

/// One checklist line of a Daily Audit: criterion, result, optional note.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditRow {
    pub criterion: String,
    /// "OK" | "NOK" | "N/A"
    pub result: String,
    pub note: String,
}

/// Minimal audit payload for the spike: header fields + one table of rows.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditReport {
    pub project: String,  // e.g. "Front Bumper"
    pub date: String,     // ISO date string, e.g. "2026-12-26"
    pub shift: u8,        // 1 | 2 | 3
    pub auditor: String,  // technician name
    pub form_ref: String, // "0811.QM.30" — printed on Daily Audit PDFs only
    pub rows: Vec<AuditRow>,
}

/// Sample payload used by the spike's readability checks (and the first
/// Chromium gate). 4 rows prove table + text-layer + XLSX-cell round-trip;
/// the wrap test below uses a 16-row audit with the long labels.
pub fn sample_audit() -> AuditReport {
    AuditReport {
        project: "Front Bumper".into(),
        date: "2026-12-26".into(),
        shift: 1,
        auditor: "Spike Technician".into(),
        form_ref: "0811.QM.30".into(),
        rows: vec![
            AuditRow { criterion: "Surface - scratches".into(), result: "OK".into(), note: "".into() },
            AuditRow { criterion: "Surface - dents".into(), result: "NOK".into(), note: "Dent LH corner".into() },
            AuditRow { criterion: "Fixation - clips".into(), result: "OK".into(), note: "".into() },
            AuditRow { criterion: "KTL coating".into(), result: "N/A".into(), note: "Not applicable".into() },
        ],
    }
}

/// 16-row audit with long criterion labels (the live checklist's shape),
/// used to prove word-boundary wrapping + pagination. Labels are the
/// English wording style of the live §A/§B checklist.
pub fn sample_audit_16() -> AuditReport {
    let criteria = [
        "Surface - scratches on visible areas",
        "Surface - dents and deformations",
        "Surface - paint defects and runs",
        "Fixation - clips correctly engaged",
        "Fixation - screws torque verified",
        "KTL coating thickness measurement",
        "KTL coating adhesion test result",
        "Dimensional check - mounting points",
        "Dimensional check - overall length",
        "Welds - visual inspection completed",
        "Welds - spatter removal verified",
        "Labelling - part number readable",
        "Labelling - traceability code present",
        "Cleanliness - no contamination found",
        "Packaging - protection in place",
        "Documentation - checklist fully signed",
    ];
    let mut report = sample_audit();
    report.rows = criteria
        .iter()
        .enumerate()
        .map(|(i, c)| AuditRow {
            criterion: (*c).into(),
            result: if i % 5 == 4 { "NOK".into() } else { "OK".into() },
            note: if i % 5 == 4 { "See remark".into() } else { "".into() },
        })
        .collect();
    report
}

// ---------------------------------------------------------------------------
// Word-boundary wrapping (printpdf has no layout engine)
// ---------------------------------------------------------------------------

/// The Helvetica metrics face, parsed once and shared. Parsing the font
/// bytes on every `helvetica_text_width_pt` call made the 16-row PDF take
/// ~290 ms in a debug build; a single parse keeps generation fast (and
/// matters more in WASM on a phone, where the < 500 ms target applies).
fn helvetica_font() -> &'static printpdf::ParsedFont {
    use std::sync::OnceLock;
    static FONT: OnceLock<printpdf::ParsedFont> = OnceLock::new();
    FONT.get_or_init(|| {
        printpdf::BuiltinFont::Helvetica
            .get_parsed_font()
            .expect("Helvetica metrics face parses")
    })
}

/// Width of `text` in points at `size_pt`, measured with the built-in
/// Helvetica metrics face (the same widths the PDF writer uses for the
/// standard-14 font). Unknown glyphs fall back to 600/1000 em.
pub fn helvetica_text_width_pt(text: &str, size_pt: f32) -> f32 {
    let font = helvetica_font();
    let upem = font.units_per_em.max(1) as f32;
    let mut total: f32 = 0.0;
    for ch in text.chars() {
        let w = font
            .lookup_glyph_index(ch as u32)
            .and_then(|gid| font.get_glyph_width(gid))
            .unwrap_or(600) as f32;
        total += w;
    }
    total / upem * size_pt
}

/// Wrap `text` to lines of at most `max_width_pt`, breaking ONLY on word
/// boundaries. A single word longer than the column is kept whole on its
/// own line (it may overflow the column visually, but it is never split
/// mid-word — that is the acceptance bar carried over from v1.2.5).
pub fn wrap_text(text: &str, size_pt: f32, max_width_pt: f32) -> Vec<String> {
    let space_w = helvetica_text_width_pt(" ", size_pt);
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut cur_w = 0.0f32;
    for word in text.split_whitespace() {
        let w = helvetica_text_width_pt(word, size_pt);
        if cur.is_empty() {
            cur.push_str(word);
            cur_w = w;
        } else if cur_w + space_w + w <= max_width_pt {
            cur.push(' ');
            cur.push_str(word);
            cur_w += space_w + w;
        } else {
            lines.push(std::mem::take(&mut cur));
            cur.push_str(word);
            cur_w = w;
        }
    }
    if !cur.is_empty() || lines.is_empty() {
        lines.push(cur);
    }
    lines
}

// ---------------------------------------------------------------------------
// PDF — printpdf 0.14 (manual positioning, vector text)
// ---------------------------------------------------------------------------

/// Build the Daily Audit PDF as raw bytes (vector text, NOT a raster image).
///
/// A4 landscape (297 x 210 mm, like the live jsPDF export), 12 mm margins:
/// header band with title + form ref 0811.QM.30 + project/date/shift/auditor,
/// ruled table Criterion | Result | Note, footer with page number.
#[wasm_bindgen]
pub fn make_audit_pdf(report: JsValue) -> Result<Vec<u8>, JsValue> {
    let report: AuditReport = serde_wasm_bindgen::from_value(report)
        .map_err(|e| JsValue::from_str(&format!("bad audit payload: {e}")))?;
    make_audit_pdf_bytes(&report).map_err(|e| JsValue::from_str(&e))
}

/// Pure-Rust core (no wasm-bindgen types) so the same code is unit-testable
/// on the host with `cargo test`.
pub fn make_audit_pdf_bytes(report: &AuditReport) -> Result<Vec<u8>, String> {
    use printpdf::*;

    // Page geometry (mm). A4 landscape.
    const PAGE_W: f32 = 297.0;
    const PAGE_H: f32 = 210.0;
    const MARGIN: f32 = 12.0;
    const CONTENT_W: f32 = PAGE_W - 2.0 * MARGIN;
    // Columns: Criterion | Result | Note
    const COL_CRIT: f32 = 150.0;
    const COL_RESULT: f32 = 28.0;
    const COL_NOTE: f32 = CONTENT_W - COL_CRIT - COL_RESULT; // ~95 mm
    const HEADER_FONT: f32 = 16.0;
    const META_FONT: f32 = 10.0;
    const TABLE_FONT: f32 = 10.0;
    const ROW_PAD: f32 = 1.5; // mm padding top/bottom inside a row
    const LINE_H: f32 = TABLE_FONT * 1.25 / 2.83465; // pt -> mm (1 pt = 0.35278 mm)

    let navy = Rgb { r: 0.0, g: 0.227, b: 0.439, icc_profile: None };
    let grey = Rgb { r: 0.4, g: 0.4, b: 0.4, icc_profile: None };
    let black = Rgb { r: 0.0, g: 0.0, b: 0.0, icc_profile: None };
    let line_grey = Rgb { r: 0.75, g: 0.75, b: 0.75, icc_profile: None };
    let header_fill = Rgb { r: 0.922, g: 0.953, b: 0.980, icc_profile: None }; // #EBF3FA ice-blue

    let mut doc = PdfDocument::new("BENTELER Daily Quality Audit");
    let mut pages: Vec<PdfPage> = Vec::new();
    let mut page_no = 0usize;
    let mut ops: Vec<Op> = Vec::new();

    // --- helpers (closures over nothing; plain fns take ops) ---
    fn text_op(ops: &mut Vec<Op>, x_mm: f32, y_mm: f32, size_pt: f32, bold: bool, col: &Rgb, s: &str) {
        let font = if bold { BuiltinFont::HelveticaBold } else { BuiltinFont::Helvetica };
        ops.extend_from_slice(&[
            Op::StartTextSection,
            Op::SetTextCursor { pos: Point::new(Mm(x_mm), Mm(y_mm)) },
            Op::SetFont { font: PdfFontHandle::Builtin(font), size: Pt(size_pt) },
            Op::SetLineHeight { lh: Pt(size_pt) },
            Op::SetFillColor { col: Color::Rgb(col.clone()) },
            Op::ShowText { items: vec![TextItem::Text(s.to_string())] },
            Op::EndTextSection,
        ]);
    }
    fn hline(ops: &mut Vec<Op>, x0: f32, x1: f32, y: f32, col: &Rgb, width_pt: f32) {
        ops.extend_from_slice(&[
            Op::SetOutlineColor { col: Color::Rgb(col.clone()) },
            Op::SetOutlineThickness { pt: Pt(width_pt) },
            Op::DrawLine {
                line: Line {
                    points: vec![
                        LinePoint { p: Point::new(Mm(x0), Mm(y)), bezier: false },
                        LinePoint { p: Point::new(Mm(x1), Mm(y)), bezier: false },
                    ],
                    is_closed: false,
                },
            },
        ]);
    }
    fn vline(ops: &mut Vec<Op>, x: f32, y0: f32, y1: f32, col: &Rgb, width_pt: f32) {
        ops.extend_from_slice(&[
            Op::SetOutlineColor { col: Color::Rgb(col.clone()) },
            Op::SetOutlineThickness { pt: Pt(width_pt) },
            Op::DrawLine {
                line: Line {
                    points: vec![
                        LinePoint { p: Point::new(Mm(x), Mm(y0)), bezier: false },
                        LinePoint { p: Point::new(Mm(x), Mm(y1)), bezier: false },
                    ],
                    is_closed: false,
                },
            },
        ]);
    }
    fn fill_rect(ops: &mut Vec<Op>, x: f32, y: f32, w: f32, h: f32, col: &Rgb) {
        ops.extend_from_slice(&[
            Op::SetFillColor { col: Color::Rgb(col.clone()) },
            Op::DrawPolygon {
                polygon: Polygon {
                    rings: vec![PolygonRing {
                        points: vec![
                            LinePoint { p: Point::new(Mm(x), Mm(y)), bezier: false },
                            LinePoint { p: Point::new(Mm(x + w), Mm(y)), bezier: false },
                            LinePoint { p: Point::new(Mm(x + w), Mm(y + h)), bezier: false },
                            LinePoint { p: Point::new(Mm(x), Mm(y + h)), bezier: false },
                        ],
                    }],
                    mode: PaintMode::Fill,
                    winding_order: WindingOrder::NonZero,
                },
            },
        ]);
    }

    // Header band height: title (16pt) + meta lines, from top edge.
    let header_top = PAGE_H - MARGIN; // y of title baseline (from bottom)
    let table_top = header_top - 22.0; // y of header-row top edge
    let footer_y = MARGIN - 2.0;

    let mut start_page = |ops: &mut Vec<Op>, page_no: usize| {
        // Title
        text_op(ops, MARGIN, header_top, HEADER_FONT, true, &navy, "BENTELER - Daily Quality Audit");
        // Form ref, right-aligned (approx: measure and offset)
        let ref_text = format!("Form {}", report.form_ref);
        let ref_w_mm = helvetica_text_width_pt(&ref_text, META_FONT + 2.0) / 2.83465;
        text_op(
            ops,
            PAGE_W - MARGIN - ref_w_mm,
            header_top,
            META_FONT + 2.0,
            true,
            &navy,
            &ref_text,
        );
        // Meta line
        let meta = format!(
            "Project: {}    Date: {}    Shift: {}    Auditor: {}",
            report.project, report.date, report.shift, report.auditor
        );
        text_op(ops, MARGIN, header_top - 8.0, META_FONT, false, &black, &meta);
        hline(ops, MARGIN, PAGE_W - MARGIN, header_top - 12.0, &navy, 1.2);
        // Table header row (ice-blue fill)
        let head_h = LINE_H + 2.0 * ROW_PAD;
        fill_rect(ops, MARGIN, table_top - head_h, CONTENT_W, head_h, &header_fill);
        text_op(ops, MARGIN + 2.0, table_top - ROW_PAD - TABLE_FONT / 2.83465, TABLE_FONT, true, &navy, "Criterion");
        text_op(ops, MARGIN + COL_CRIT + 2.0, table_top - ROW_PAD - TABLE_FONT / 2.83465, TABLE_FONT, true, &navy, "Result");
        text_op(ops, MARGIN + COL_CRIT + COL_RESULT + 2.0, table_top - ROW_PAD - TABLE_FONT / 2.83465, TABLE_FONT, true, &navy, "Note");
        hline(ops, MARGIN, PAGE_W - MARGIN, table_top, &navy, 0.8);
        hline(ops, MARGIN, PAGE_W - MARGIN, table_top - head_h, &navy, 0.8);
        let _ = page_no;
    };

    start_page(&mut ops, page_no);
    let mut y = table_top - (LINE_H + 2.0 * ROW_PAD); // top edge of current row

    for row in &report.rows {
        let crit_lines = wrap_text(&row.criterion, TABLE_FONT, (COL_CRIT - 4.0) * 2.83465);
        let note_lines = wrap_text(&row.note, TABLE_FONT, (COL_NOTE - 4.0) * 2.83465);
        let n_lines = crit_lines.len().max(note_lines.len()).max(1);
        let row_h = n_lines as f32 * LINE_H + 2.0 * ROW_PAD;

        // New page if the row does not fit above the footer.
        if y - row_h < footer_y + 8.0 {
            // Footer for the finished page
            page_no += 1;
            text_op(
                &mut ops,
                MARGIN,
                footer_y,
                8.0,
                false,
                &grey,
                &format!("Page {} - Generated by BENTELER Rust rebuild (Phase 0 spike)", page_no),
            );
            pages.push(PdfPage::new(Mm(PAGE_W), Mm(PAGE_H), std::mem::take(&mut ops)));
            start_page(&mut ops, page_no);
            y = table_top - (LINE_H + 2.0 * ROW_PAD);
        }

        // Row text (first line baseline)
        let base_y = y - ROW_PAD - TABLE_FONT / 2.83465;
        for (i, line) in crit_lines.iter().enumerate() {
            text_op(&mut ops, MARGIN + 2.0, base_y - i as f32 * LINE_H, TABLE_FONT, false, &black, line);
        }
        text_op(&mut ops, MARGIN + COL_CRIT + 2.0, base_y, TABLE_FONT, true, &black, &row.result);
        for (i, line) in note_lines.iter().enumerate() {
            text_op(&mut ops, MARGIN + COL_CRIT + COL_RESULT + 2.0, base_y - i as f32 * LINE_H, TABLE_FONT, false, &black, line);
        }
        // Ruled lines: bottom of row + verticals
        hline(&mut ops, MARGIN, PAGE_W - MARGIN, y - row_h, &line_grey, 0.5);
        vline(&mut ops, MARGIN + COL_CRIT, y, y - row_h, &line_grey, 0.5);
        vline(&mut ops, MARGIN + COL_CRIT + COL_RESULT, y, y - row_h, &line_grey, 0.5);
        y -= row_h;
    }

    // Outer border + footer on the last page
    vline(&mut ops, MARGIN, table_top, y, &line_grey, 0.5);
    vline(&mut ops, PAGE_W - MARGIN, table_top, y, &line_grey, 0.5);
    page_no += 1;
    text_op(
        &mut ops,
        MARGIN,
        footer_y,
        8.0,
        false,
        &grey,
        &format!("Page {} - Generated by BENTELER Rust rebuild (Phase 0 spike)", page_no),
    );
    pages.push(PdfPage::new(Mm(PAGE_W), Mm(PAGE_H), ops));

    let bytes = doc
        .with_pages(pages)
        .save(&PdfSaveOptions::default(), &mut Vec::new());
    if bytes.is_empty() {
        return Err("printpdf produced empty output".into());
    }
    Ok(bytes)
}

// ---------------------------------------------------------------------------
// XLSX — rust_xlsxwriter 0.104 (`wasm` feature), in-memory save
// ---------------------------------------------------------------------------

/// Build the audit XLSX workbook as raw bytes (real .xlsx, not CSV-in-xlsx).
///
/// Sheet "Audit": title row, bold header Criterion | Result | Note, one row
/// per AuditRow with a result fill (green OK / red NOK / grey N/A), column
/// widths set, panes frozen below the header.
#[wasm_bindgen]
pub fn make_audit_xlsx(report: JsValue) -> Result<Vec<u8>, JsValue> {
    let report: AuditReport = serde_wasm_bindgen::from_value(report)
        .map_err(|e| JsValue::from_str(&format!("bad audit payload: {e}")))?;
    make_audit_xlsx_bytes(&report).map_err(|e| JsValue::from_str(&e))
}

/// Pure-Rust core (no wasm-bindgen types) so the same code is unit-testable
/// on the host with `cargo test`.
pub fn make_audit_xlsx_bytes(report: &AuditReport) -> Result<Vec<u8>, String> {
    use rust_xlsxwriter::{Color, Format, Workbook};

    let mut workbook = Workbook::new();
    let sheet = workbook.add_worksheet();
    sheet
        .set_name("Audit")
        .map_err(|e| format!("sheet name: {e}"))?;
    sheet
        .set_column_width(0, 52.0)
        .map_err(|e| format!("col width: {e}"))?;
    sheet
        .set_column_width(1, 10.0)
        .map_err(|e| format!("col width: {e}"))?;
    sheet
        .set_column_width(2, 32.0)
        .map_err(|e| format!("col width: {e}"))?;
    sheet
        .set_freeze_panes(2, 0)
        .map_err(|e| format!("freeze panes: {e}"))?;

    let title = Format::new().set_bold().set_font_size(14);
    let header = Format::new().set_bold().set_background_color(Color::RGB(0xEBF3FA));
    let ok = Format::new().set_background_color(Color::RGB(0xC6EFCE));
    let nok = Format::new().set_background_color(Color::RGB(0xFFC7CE));
    let na = Format::new().set_background_color(Color::RGB(0xE7E6E6));

    let title_text = format!(
        "Daily Quality Audit - {} - {} - Shift {} - Form {}",
        report.project, report.date, report.shift, report.form_ref
    );
    sheet
        .write_string_with_format(0, 0, title_text, &title)
        .map_err(|e| format!("write title: {e}"))?;
    for (col, h) in ["Criterion", "Result", "Note"].iter().enumerate() {
        sheet
            .write_string_with_format(1, col as u16, *h, &header)
            .map_err(|e| format!("write header: {e}"))?;
    }
    for (i, row) in report.rows.iter().enumerate() {
        let r = (i + 2) as u32;
        sheet
            .write_string(r, 0, &row.criterion)
            .map_err(|e| format!("write criterion: {e}"))?;
        let fmt = match row.result.as_str() {
            "OK" => &ok,
            "NOK" => &nok,
            _ => &na,
        };
        sheet
            .write_string_with_format(r, 1, &row.result, fmt)
            .map_err(|e| format!("write result: {e}"))?;
        sheet
            .write_string(r, 2, &row.note)
            .map_err(|e| format!("write note: {e}"))?;
    }

    workbook
        .save_to_buffer()
        .map_err(|e| format!("xlsx save_to_buffer: {e}"))
}

// ---------------------------------------------------------------------------
// Delivery — web-sys Blob + anchor download, with Web Share for iOS.
// ---------------------------------------------------------------------------

/// Download `bytes` as `filename` via Blob + `<a download>` click.
/// Works on desktop + Android + iOS Safari *in the browser tab*.
/// KNOWN LIMIT: in an iOS home-screen (standalone) PWA Safari IGNORES the
/// `download` attribute and navigates the webview to the blob URL — the user
/// is trapped with no back button. Use `share_file` (below) when
/// `navigator.standalone` is true; see EXPORTS_DESIGN.md §4.
#[wasm_bindgen]
pub fn download_bytes(filename: &str, mime: &str, bytes: &[u8]) -> Result<(), JsValue> {
    use web_sys::{Blob, BlobPropertyBag, HtmlAnchorElement, Url};
    let array = js_sys::Uint8Array::from(bytes);
    let opts = BlobPropertyBag::new();
    opts.set_type(mime);
    let blob = Blob::new_with_u8_array_sequence_and_options(
        &js_sys::Array::of1(&array.into()),
        &opts,
    )?;
    let url = Url::create_object_url_with_blob(&blob)?;
    let document = web_sys::window()
        .and_then(|w| w.document())
        .ok_or_else(|| JsValue::from_str("no document"))?;
    let link = document
        .create_element("a")?
        .dyn_into::<HtmlAnchorElement>()?;
    link.set_href(&url);
    link.set_download(filename);
    link.click();
    // Revoke after the click; the download itself keeps its own reference.
    let _ = Url::revoke_object_url(&url);
    Ok(())
}

/// Share `bytes` as `filename` through the native share sheet
/// (navigator.share with files — Web Share API Level 2).
///
/// MUST be called synchronously inside the user's tap handler: the call
/// needs transient user activation (~5 s window); any `await` between the
/// tap and share() (e.g. generating the PDF first) can make Safari reject
/// with NotAllowedError. Pattern: generate the bytes BEFORE the tap where
/// possible, or generate synchronously in the handler and share immediately.
/// Validates first with navigator.canShare({ files: [file] }) — a real File
/// (name + MIME type), never a bare Blob. Returns Ok(false) when file
/// sharing is unavailable so the caller can fall back to download_bytes
/// (or, in standalone iOS PWA, to opening the blob URL inline).
#[wasm_bindgen]
pub async fn share_file(filename: &str, mime: &str, bytes: &[u8]) -> Result<bool, JsValue> {
    use wasm_bindgen_futures::JsFuture;
    use web_sys::{Blob, BlobPropertyBag, File, FilePropertyBag, ShareData};

    let navigator = web_sys::window()
        .map(|w| w.navigator())
        .ok_or_else(|| JsValue::from_str("no navigator"))?;
    let array = js_sys::Uint8Array::from(bytes);
    let opts = BlobPropertyBag::new();
    opts.set_type(mime);
    let blob = Blob::new_with_u8_array_sequence_and_options(
        &js_sys::Array::of1(&array.into()),
        &opts,
    )?;
    let mut file_opts = FilePropertyBag::new();
    file_opts.set_type(mime);
    let file = File::new_with_blob_sequence_and_options(
        &js_sys::Array::of1(&blob.into()),
        filename,
        &file_opts,
    )?;
    let mut data = ShareData::new();
    data.set_files(&js_sys::Array::of1(&file.into()));
    if !navigator.can_share_with_data(&data) {
        return Ok(false);
    }
    JsFuture::from(navigator.share_with_data(&data)).await?;
    Ok(true)
}

/// Whether the Web Share API with files is available in this browser.
/// Cheap pre-check for the UI (show the Share button only when true).
#[wasm_bindgen]
pub fn can_share_files() -> bool {
    let Some(navigator) = web_sys::window().map(|w| w.navigator()) else {
        return false;
    };
    // can_share needs a File to answer truthfully; a bare ShareData probe
    // with files: [] is not meaningful, so probe the method's existence via
    // a dummy empty file. If construction fails, report false.
    let Ok(blob) = web_sys::Blob::new() else { return false };
    let Ok(file) = web_sys::File::new_with_blob_sequence_and_options(
        &js_sys::Array::of1(&blob.into()),
        "probe.txt",
        &web_sys::FilePropertyBag::new(),
    ) else {
        return false;
    };
    let data = web_sys::ShareData::new();
    data.set_files(&js_sys::Array::of1(&file.into()));
    navigator.can_share_with_data(&data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_audit_has_rows() {
        assert_eq!(sample_audit().rows.len(), 4);
        assert_eq!(sample_audit().form_ref, "0811.QM.30");
    }

    /// Wrap must never split a word: every output line is made only of
    /// whole words from the input, in order. Checked over the 16 EN labels
    /// and 16 FR labels, at the live app's narrow 6.35 mm column and at the
    /// spike's 146 mm criterion column.
    #[test]
    fn wrap_never_breaks_words() {
        let en = [
            "Surface - scratches on visible areas",
            "Surface - dents and deformations",
            "Surface - paint defects and runs",
            "Fixation - clips correctly engaged",
            "Fixation - screws torque verified",
            "KTL coating thickness measurement",
            "KTL coating adhesion test result",
            "Dimensional check - mounting points",
            "Dimensional check - overall length",
            "Welds - visual inspection completed",
            "Welds - spatter removal verified",
            "Labelling - part number readable",
            "Labelling - traceability code present",
            "Cleanliness - no contamination found",
            "Packaging - protection in place",
            "Documentation - checklist fully signed",
        ];
        let fr = [
            "Surface - rayures sur zones visibles",
            "Surface - bosses et deformations",
            "Surface - defauts de peinture",
            "Fixation - clips correctement engages",
            "Fixation - couple de serrage verifie",
            "Epaisseur du revetement KTL mesuree",
            "Resultat du test d'adherence KTL",
            "Controle dimensionnel - points de montage",
            "Controle dimensionnel - longueur totale",
            "Soudures - inspection visuelle terminee",
            "Soudures - elimination des projections verifiee",
            "Etiquetage - numero de piece lisible",
            "Etiquetage - code de tracabilite present",
            "Proprete - aucune contamination constatee",
            "Emballage - protection en place",
            "Documentation - liste de controle signee",
        ];
        for label in en.iter().chain(fr.iter()) {
            for width_mm in [6.35f32, 146.0] {
                let width_pt = width_mm * 2.83465;
                let lines = wrap_text(label, 10.0, width_pt);
                assert!(!lines.is_empty(), "empty wrap for {label}");
                // Every line must be a whole-word subsequence of the input.
                let words: Vec<&str> = label.split_whitespace().collect();
                let mut idx = 0usize;
                for line in &lines {
                    for w in line.split_whitespace() {
                        assert_eq!(w, words[idx], "word split in {label:?} -> {lines:?}");
                        idx += 1;
                    }
                }
                assert_eq!(idx, words.len(), "lost words in {label:?} -> {lines:?}");
            }
        }
    }

    #[test]
    fn pdf_is_vector_text() {
        let bytes = make_audit_pdf_bytes(&sample_audit_16()).expect("pdf build");
        assert!(bytes.starts_with(b"%PDF"), "not a PDF");
        let doc = lopdf::Document::load_mem(&bytes).expect("lopdf parse");
        let text = doc.extract_text(&[1]).expect("extract text p1");
        for needle in ["0811.QM.30", "Front Bumper", "BENTELER", "2026-12-26"] {
            assert!(text.contains(needle), "missing {needle} in: {text}");
        }
        for row in &sample_audit_16().rows {
            // Every criterion word must appear whole in the text layer.
            for w in row.criterion.split_whitespace() {
                assert!(text.contains(w), "criterion word {w:?} missing from PDF text");
            }
        }
        // No raster image XObjects anywhere in the file.
        let mut images = 0usize;
        for (_id, obj) in doc.objects.iter() {
            if let lopdf::Object::Dictionary(d) = obj {
                if let Ok(lopdf::Object::Name(sub)) = d.get(b"Subtype") {
                    if sub == b"Image" {
                        images += 1;
                    }
                }
            }
        }
        assert_eq!(images, 0, "PDF contains raster /Image XObjects");
    }

    #[test]
    fn xlsx_cells_round_trip() {
        use calamine::{Reader, Xlsx};
        let bytes = make_audit_xlsx_bytes(&sample_audit()).expect("xlsx build");
        assert_eq!(&bytes[0..4], b"PK\x03\x04", "not a zip/xlsx");
        let mut wb: Xlsx<_> = Xlsx::new(std::io::Cursor::new(bytes)).expect("calamine open");
        assert!(wb.sheet_names().contains(&"Audit".to_string()));
        let range = wb.worksheet_range("Audit").expect("Audit sheet");
        let cell = |r: u32, c: u32| range.get_value((r, c)).map(|v| v.to_string());
        assert_eq!(cell(1, 0).as_deref(), Some("Criterion"));
        assert_eq!(cell(1, 1).as_deref(), Some("Result"));
        assert_eq!(cell(2, 0).as_deref(), Some("Surface - scratches"));
        assert_eq!(cell(2, 1).as_deref(), Some("OK"));
        assert_eq!(cell(3, 1).as_deref(), Some("NOK"));
        assert_eq!(cell(3, 2).as_deref(), Some("Dent LH corner"));
        assert_eq!(cell(5, 1).as_deref(), Some("N/A"));
        assert!(cell(0, 0).unwrap().contains("0811.QM.30"), "title lacks form ref");
    }
}
