/// Maximum `CF_HTML` slice inspected by the zero-dependency table extractor (256 KB).
const MAX_HTML_TABLE_BYTES: usize = 256 * 1024;
const MAX_TABLE_ROWS: usize = 200;
const MAX_TABLE_COLS: usize = 32;

/// Extracts a clean `(tsv, markdown)` representation from a Windows `CF_HTML` or HTML snippet
/// when it contains a real HTML `<table>` with at least 2 columns across its rows.
#[must_use]
pub fn extract_html_table_tsv_and_md(raw_html: &str) -> Option<(String, String)> {
    let bounded = if raw_html.len() > MAX_HTML_TABLE_BYTES {
        let mut end = MAX_HTML_TABLE_BYTES;
        while end > 0 && !raw_html.is_char_boundary(end) {
            end -= 1;
        }
        &raw_html[..end]
    } else {
        raw_html
    };

    let fragment = slice_cf_html_fragment(bounded).unwrap_or(bounded);
    let lower = fragment.to_ascii_lowercase();
    let tbl_start = lower.find("<table")?;
    let tbl_end_rel = lower[tbl_start..].find("</table>")?;
    let table_html = &fragment[tbl_start..tbl_start + tbl_end_rel + 8];
    let table_lower = &lower[tbl_start..tbl_start + tbl_end_rel + 8];

    let rows = parse_table_rows(table_html, table_lower);
    if rows.is_empty() {
        return None;
    }
    let col_count = rows.iter().map(Vec::len).max().unwrap_or(0);
    if col_count < 2 {
        return None;
    }

    let mut tsv_lines = Vec::with_capacity(rows.len());
    for r in &rows {
        let mut cells = Vec::with_capacity(col_count);
        for c_idx in 0..col_count {
            let clean = r
                .get(c_idx)
                .map_or("", String::as_str)
                .replace(['\t', '\r', '\n'], " ");
            cells.push(clean);
        }
        tsv_lines.push(cells.join("\t"));
    }

    let mut md_lines = Vec::with_capacity(rows.len() + 1);
    for (r_idx, r) in rows.iter().enumerate() {
        let mut cells = Vec::with_capacity(col_count);
        for c_idx in 0..col_count {
            let escaped = r
                .get(c_idx)
                .map_or("", String::as_str)
                .replace('|', "\\|")
                .replace(['\r', '\n'], " ");
            cells.push(escaped);
        }
        md_lines.push(format!("| {} |", cells.join(" | ")));
        if r_idx == 0 {
            let sep: Vec<&str> = std::iter::repeat_n("---", col_count).collect();
            md_lines.push(format!("| {} |", sep.join(" | ")));
        }
    }

    Some((tsv_lines.join("\n"), md_lines.join("\n")))
}

fn slice_cf_html_fragment(raw: &str) -> Option<&str> {
    let start_tag = "<!--StartFragment-->";
    let end_tag = "<!--EndFragment-->";
    let s = raw.find(start_tag)? + start_tag.len();
    let e_rel = raw[s..].find(end_tag)?;
    Some(&raw[s..s + e_rel])
}

fn parse_table_rows(html: &str, lower: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut cursor = 0_usize;
    while rows.len() < MAX_TABLE_ROWS {
        let Some(tr_rel) = lower[cursor..].find("<tr") else {
            break;
        };
        let tr_open = cursor + tr_rel;
        let Some(gt_rel) = lower[tr_open..].find('>') else {
            break;
        };
        let content_start = tr_open + gt_rel + 1;
        let Some(tr_close_rel) = lower[content_start..].find("</tr>") else {
            break;
        };
        let row_html = &html[content_start..content_start + tr_close_rel];
        let row_lower = &lower[content_start..content_start + tr_close_rel];
        let cells = parse_row_cells(row_html, row_lower);
        if !cells.is_empty() {
            rows.push(cells);
        }
        cursor = content_start + tr_close_rel + 5;
    }
    rows
}

fn parse_row_cells(row_html: &str, row_lower: &str) -> Vec<String> {
    let mut cells = Vec::new();
    let mut cursor = 0_usize;
    while cells.len() < MAX_TABLE_COLS {
        let data_cell_pos = row_lower[cursor..].find("<td");
        let header_cell_pos = row_lower[cursor..].find("<th");
        let (cell_rel, close_tag) = match (data_cell_pos, header_cell_pos) {
            (Some(d), Some(h)) if h < d => (h, "</th>"),
            (Some(d), _) => (d, "</td>"),
            (None, Some(h)) => (h, "</th>"),
            (None, None) => break,
        };
        let open_pos = cursor + cell_rel;
        let Some(gt_rel) = row_lower[open_pos..].find('>') else {
            break;
        };
        let inner_start = open_pos + gt_rel + 1;
        let Some(close_rel) = row_lower[inner_start..].find(close_tag) else {
            break;
        };
        let cell_raw = &row_html[inner_start..inner_start + close_rel];
        cells.push(strip_tags_and_entities(cell_raw));
        cursor = inner_start + close_rel + close_tag.len();
    }
    cells
}

fn strip_tags_and_entities(raw: &str) -> String {
    let mut text = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                text.push(' ');
            }
            _ if !in_tag => text.push(ch),
            _ => {}
        }
    }
    let decoded = text
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'");
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::extract_html_table_tsv_and_md;

    #[test]
    fn extracts_tsv_and_markdown_from_cf_html_table() {
        let cf_html = "Version:0.9\r\n<!--StartFragment--><table><thead><tr><th>Ad</th><th>Tutar &amp; Para</th></tr></thead><tbody><tr><td>Ahmet</td><td>1.250 TL</td></tr></tbody></table><!--EndFragment-->";
        let (tsv, md) = extract_html_table_tsv_and_md(cf_html).expect("table parsed");
        assert_eq!(tsv, "Ad\tTutar & Para\nAhmet\t1.250 TL");
        assert_eq!(
            md,
            "| Ad | Tutar & Para |\n| --- | --- |\n| Ahmet | 1.250 TL |"
        );
    }

    #[test]
    fn ignores_single_column_layout_tables() {
        let html = "<table><tr><td>Tek Sütun</td></tr></table>";
        assert!(extract_html_table_tsv_and_md(html).is_none());
    }
}
