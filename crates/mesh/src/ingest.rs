//! Turns uploaded files and fetched documents into plain, searchable text.
//!
//! Supported: any UTF-8/UTF-16 text (Markdown, CSV, JSON, logs, source code),
//! HTML/XML, PDF, RTF, Office Open XML (DOCX, PPTX, XLSX), OpenDocument
//! (ODT, ODS, ODP) and EPUB. Images and scanned PDFs go through OCR; audio
//! and video carry no extractable text and are refused with an explanation.

use std::io::Read;

const IMAGES: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "heic", "heif", "bmp", "tif", "tiff"];
const MEDIA: &[&str] = &["ico", "mp3", "wav", "m4a", "flac", "ogg", "mp4", "mov", "mkv", "avi", "webm"];

/// A recogniser: file name and bytes in, text out.
pub type Ocr<'a> = &'a dyn Fn(&str, &[u8]) -> Result<String, String>;

/// Whether a file is a picture, by extension or by its first bytes.
pub fn looks_like_image(name: &str, bytes: &[u8]) -> bool {
    is_image(&extension(name), bytes)
}

fn is_image(ext: &str, bytes: &[u8]) -> bool {
    IMAGES.contains(&ext)
        || bytes.starts_with(b"\x89PNG")
        || bytes.starts_with(&[0xFF, 0xD8, 0xFF])
        || bytes.starts_with(b"GIF8")
        || (bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"))
}

/// Too little text to be a real document: a scan whose only text layer is a stamp.
fn nearly_empty(text: &str) -> bool {
    text.chars().filter(|c| !c.is_whitespace()).count() < 25
}
const MARKUP: &[&str] = &["html", "htm", "xhtml", "xml", "svg", "opml", "rss", "atom"];

fn extension(name: &str) -> String {
    name.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase()).unwrap_or_default()
}

/// Collapse layout whitespace but keep paragraph breaks, which drive chunking.
pub fn tidy(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank = 0;
    for line in text.lines() {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() {
            blank += 1;
            continue;
        }
        if !out.is_empty() {
            out.push_str(if blank > 0 { "\n\n" } else { "\n" });
        }
        blank = 0;
        out.push_str(&line);
    }
    out
}

fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest[..rest.len().min(12)].find(';');
        let decoded = end.and_then(|end| {
            let name = &rest[1..end];
            let ch = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                "mdash" => Some('—'),
                "ndash" => Some('–'),
                "hellip" => Some('…'),
                "deg" => Some('°'),
                _ => name
                    .strip_prefix("#x")
                    .or_else(|| name.strip_prefix("#X"))
                    .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                    .or_else(|| name.strip_prefix('#').and_then(|dec| dec.parse().ok()))
                    .and_then(char::from_u32),
            };
            ch.map(|ch| (ch, end + 1))
        });
        match decoded {
            Some((ch, used)) => {
                out.push(ch);
                rest = &rest[used..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Remove tags, scripts and styles; block-level tags become paragraph breaks.
pub fn strip_markup(text: &str) -> String {
    const BLOCKS: &[&str] = &["p", "div", "br", "li", "tr", "h1", "h2", "h3", "h4", "h5", "h6", "section", "article", "table", "blockquote", "pre", "title"];
    let lower = text.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len() / 2);
    let mut index = 0;
    while let Some(open) = text[index..].find('<').map(|at| at + index) {
        out.push_str(&text[index..open]);
        let tag = &lower[open..];
        let skip = [("<script", "</script>"), ("<style", "</style>"), ("<!--", "-->"), ("<head", "</head>")]
            .iter()
            .find(|(start, _)| tag.starts_with(start) && !tag.starts_with("<header"));
        if let Some((start, close)) = skip {
            // Keep the document title even though the rest of <head> is dropped.
            if *start == "<head" {
                if let Some(title) = html_title(&text[open..]) {
                    out.push_str(&title);
                    out.push_str("\n\n");
                }
            }
            index = tag.find(close).map_or(text.len(), |at| open + at + close.len());
            continue;
        }
        let Some(close) = text[open..].find('>').map(|at| at + open) else {
            index = text.len();
            break;
        };
        let name: String = lower[open + 1..close].trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
        out.push_str(if BLOCKS.contains(&name.as_str()) { "\n\n" } else { " " });
        index = close + 1;
    }
    out.push_str(&text[index..]);
    tidy(&decode_entities(&out))
}

/// The `<title>` of an HTML document, if it has one.
pub fn html_title(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let open = lower.find("<title")?;
    let start = open + lower[open..].find('>')? + 1;
    let end = start + lower[start..].find("</title")?;
    let title = tidy(&decode_entities(&html[start..end]));
    (!title.is_empty()).then_some(title)
}

fn zip_entries(bytes: &[u8], wanted: impl Fn(&str) -> bool) -> Result<Vec<(String, String)>, String> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| format!("could not open the document archive: {e}"))?;
    let mut names: Vec<String> = archive.file_names().filter(|name| wanted(name)).map(str::to_string).collect();
    // slide2.xml must come before slide10.xml.
    names.sort_by_key(|name| (name.len(), name.clone()));
    let mut out = Vec::new();
    for name in names {
        let mut text = String::new();
        if let Ok(entry) = archive.by_name(&name) {
            // Bound decompression so a crafted archive cannot exhaust memory.
            if entry.take(64 * 1024 * 1024).read_to_string(&mut text).is_ok() {
                out.push((name, text));
            }
        }
    }
    Ok(out)
}

fn office_text(extension: &str, bytes: &[u8]) -> Result<String, String> {
    let (wanted, paragraph_ends): (Box<dyn Fn(&str) -> bool>, &[&str]) = match extension {
        "docx" => (Box::new(|n: &str| n == "word/document.xml" || n.starts_with("word/footnotes")), &["</w:p>"]),
        "pptx" => (Box::new(|n: &str| n.starts_with("ppt/slides/slide") && n.ends_with(".xml")), &["</a:p>"]),
        "xlsx" => (Box::new(|n: &str| n == "xl/sharedStrings.xml"), &["</si>"]),
        "odt" | "ods" | "odp" => (Box::new(|n: &str| n == "content.xml"), &["</text:p>", "</text:h>", "</table:table-row>"]),
        "epub" => (Box::new(|n: &str| n.ends_with(".xhtml") || n.ends_with(".html") || n.ends_with(".htm")), &[]),
        _ => return Err("unsupported archive".into()),
    };
    let entries = zip_entries(bytes, wanted)?;
    if entries.is_empty() {
        return Err(format!("this .{extension} file has no readable document part"));
    }
    let mut out = String::new();
    for (index, (_, mut xml)) in entries.into_iter().enumerate() {
        for end in paragraph_ends {
            xml = xml.replace(end, &format!("{end}\n\n"));
        }
        if extension == "pptx" {
            out.push_str(&format!("Slide {}\n\n", index + 1));
        }
        out.push_str(&strip_markup(&xml));
        out.push_str("\n\n");
    }
    Ok(tidy(&out))
}

/// Keep the visible text of an RTF document; drop control words and groups
/// that hold fonts, colours and embedded objects.
fn rtf_text(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    let mut depth = 0usize;
    let mut hidden_below: Option<usize> = None;
    while let Some(ch) = chars.next() {
        match ch {
            '{' => depth += 1,
            '}' => {
                if hidden_below.is_some_and(|level| depth <= level) {
                    hidden_below = None;
                }
                depth = depth.saturating_sub(1);
            }
            '\\' => {
                let mut word = String::new();
                match chars.peek().copied() {
                    Some('\'') => {
                        chars.next();
                        let hex: String = chars.by_ref().take(2).collect();
                        if hidden_below.is_none() {
                            if let Some(decoded) = u8::from_str_radix(&hex, 16).ok().map(char::from) {
                                out.push(decoded);
                            }
                        }
                        continue;
                    }
                    Some(next) if !next.is_ascii_alphabetic() => {
                        chars.next();
                        if next == '*' {
                            hidden_below.get_or_insert(depth);
                        } else if hidden_below.is_none() && matches!(next, '\\' | '{' | '}') {
                            out.push(next);
                        }
                        continue;
                    }
                    _ => {}
                }
                while let Some(next) = chars.peek().copied().filter(|c| c.is_ascii_alphabetic()) {
                    word.push(next);
                    chars.next();
                }
                while chars.peek().is_some_and(|c| c.is_ascii_digit() || *c == '-') {
                    chars.next();
                }
                if chars.peek() == Some(&' ') {
                    chars.next();
                }
                match word.as_str() {
                    "par" | "line" | "sect" | "page" => out.push_str("\n\n"),
                    "tab" => out.push(' '),
                    "fonttbl" | "colortbl" | "stylesheet" | "info" | "pict" | "object" | "header" | "footer" => {
                        hidden_below.get_or_insert(depth);
                    }
                    _ => {}
                }
            }
            '\r' | '\n' => {}
            _ if hidden_below.is_none() => out.push(ch),
            _ => {}
        }
    }
    tidy(&out)
}

fn decode_text(bytes: &[u8]) -> Result<String, String> {
    let utf16 = |little: bool| {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|pair| if little { u16::from_le_bytes([pair[0], pair[1]]) } else { u16::from_be_bytes([pair[0], pair[1]]) })
            .collect();
        String::from_utf16_lossy(&units)
    };
    let text = match bytes {
        [0xFF, 0xFE, ..] => utf16(true),
        [0xFE, 0xFF, ..] => utf16(false),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    };
    let unreadable = text.chars().filter(|c| *c == '\u{FFFD}' || (c.is_control() && !c.is_whitespace())).count();
    if unreadable * 50 > text.chars().count().max(1) {
        return Err("This looks like a binary file with no text to read. Supported: text, Markdown, CSV, JSON, HTML, PDF, RTF, DOCX, PPTX, XLSX, ODT, EPUB".into());
    }
    Ok(text)
}

/// Extract the readable text of a document using this node's own OCR.
pub fn document_text(name: &str, bytes: &[u8]) -> Result<String, String> {
    extract(name, bytes, &crate::ocr::recognize)
}

/// Extract the readable text of a document, chosen by extension and content.
/// `ocr` is used for images and for PDFs that have no text layer.
pub fn extract(name: &str, bytes: &[u8], ocr: Ocr) -> Result<String, String> {
    let mut ext = extension(name);
    if MEDIA.contains(&ext.as_str()) {
        return Err(format!("A .{ext} file has no text to index. Transcribe it, then add the result."));
    }
    if is_image(&ext, bytes) {
        let text = ocr(name, bytes).map_err(|e| format!("This image needs text recognition, which failed: {e}"))?;
        return if text.trim().is_empty() { Err("No text was recognised in this image.".into()) } else { Ok(text) };
    }
    if bytes.starts_with(b"%PDF-") {
        ext = "pdf".into();
    }
    let text = match ext.as_str() {
        "pdf" => {
            // pdf-extract can panic on malformed files; contain it.
            let owned = bytes.to_vec();
            let layer = std::panic::catch_unwind(move || pdf_extract::extract_text_from_mem(&owned))
                .map_err(|_| "this PDF is malformed and could not be read".to_string())
                .and_then(|result| result.map(|text| tidy(&text)).map_err(|e| format!("could not read this PDF: {e}")));
            match layer {
                Ok(text) if !nearly_empty(&text) => text,
                // A scan: there is no text layer, so read the page images.
                other => match ocr(name, bytes) {
                    Ok(text) if !nearly_empty(&text) => text,
                    Ok(_) => return Err("No text was recognised in this PDF.".into()),
                    Err(e) => {
                        return Err(match other {
                            Err(first) => format!("{first}. Text recognition also failed: {e}"),
                            Ok(_) => format!("This PDF has no text layer and text recognition failed: {e}"),
                        })
                    }
                },
            }
        }
        "docx" | "pptx" | "xlsx" | "odt" | "ods" | "odp" | "epub" => office_text(&ext, bytes)?,
        "doc" | "ppt" | "xls" => return Err(format!("Legacy .{ext} files are not supported. Save it as .{ext}x or PDF.")),
        _ if bytes.starts_with(b"PK\x03\x04") => ["docx", "pptx", "xlsx", "odt", "epub"]
            .iter()
            .find_map(|kind| office_text(kind, bytes).ok())
            .ok_or("this archive is not a document Aetherion can read")?,
        "rtf" => rtf_text(&decode_text(bytes)?),
        _ if bytes.starts_with(b"{\\rtf") => rtf_text(&decode_text(bytes)?),
        _ => {
            let text = decode_text(bytes)?;
            let head = text.trim_start().get(..64).unwrap_or(text.trim_start()).to_ascii_lowercase();
            if MARKUP.contains(&ext.as_str()) || head.starts_with("<!doctype html") || head.starts_with("<html") {
                strip_markup(&text)
            } else {
                text
            }
        }
    };
    if text.trim().is_empty() {
        return Err("No readable text was found. A scanned or image-only document needs OCR first.".into());
    }
    Ok(text)
}

/// Refuse anything that is not a plain web document address.
pub fn validate_url(url: &str) -> Result<(), String> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")).ok_or("only http:// and https:// URLs are supported")?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default().to_ascii_lowercase();
    let host = authority.rsplit('@').next().unwrap_or_default();
    if host.is_empty() || host.contains(char::is_whitespace) {
        return Err("enter a valid URL".into());
    }
    // Cloud metadata endpoints are never documents. LAN documents stay allowed.
    if host.starts_with("169.254.") || host.starts_with("[fe80") || host.contains("metadata.google.internal") {
        return Err("this URL host is not allowed".into());
    }
    Ok(())
}

pub struct Fetched {
    pub title: String,
    pub body: String,
    pub bytes: usize,
}

/// Download a web document and extract its text. Blocking.
pub fn fetch_url(url: &str, max_bytes: u64) -> Result<Fetched, String> {
    validate_url(url)?;
    let response = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(6))
        .timeout(std::time::Duration::from_secs(30))
        .redirects(4)
        .user_agent("Aetherion/0.1 source-ingest")
        .build()
        .get(url)
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(code, _) => format!("the server answered HTTP {code}"),
            other => format!("could not retrieve the URL: {other}"),
        })?;
    let content_type = response.header("content-type").unwrap_or_default().to_ascii_lowercase();
    let mut bytes = Vec::new();
    response.into_reader().take(max_bytes + 1).read_to_end(&mut bytes).map_err(|e| format!("read URL: {e}"))?;
    if bytes.len() as u64 > max_bytes {
        return Err(format!("the remote document is larger than {} MB", max_bytes / 1_048_576));
    }
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let last = path.rsplit('/').next().unwrap_or_default();
    let by_type = [("pdf", "pdf"), ("html", "html"), ("wordprocessingml", "docx"), ("presentationml", "pptx"), ("spreadsheetml", "xlsx"), ("epub", "epub"), ("rtf", "rtf"), ("xml", "xml")]
        .iter()
        .find(|(needle, _)| content_type.contains(needle))
        .map(|(_, ext)| format!("document.{ext}"));
    let name = by_type.unwrap_or_else(|| if last.contains('.') { last.to_string() } else { "document.txt".into() });
    let html_name = name.ends_with(".html");
    let title = html_name
        .then(|| html_title(&String::from_utf8_lossy(&bytes)))
        .flatten()
        .unwrap_or_else(|| {
            let host = url.split("//").nth(1).and_then(|rest| rest.split('/').next()).unwrap_or("Web source");
            if last.contains('.') && !html_name { last.to_string() } else { host.to_string() }
        });
    Ok(Fetched { title, body: document_text(&name, &bytes)?, bytes: bytes.len() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn archive(files: &[(&str, &str)]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, body) in files {
            writer.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            writer.write_all(body.as_bytes()).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn html_keeps_prose_and_title_but_not_scripts() {
        let text = strip_markup("<html><head><title>Cold &amp; dry</title><style>x{}</style></head><body><h1>Manual</h1><script>bad()</script><p>Inspect the compressor &amp; door seals at 4&#176;C.</p><p>Second.</p></body></html>");
        assert!(!text.contains("bad()") && !text.contains("x{}"));
        assert!(text.starts_with("Cold & dry"));
        assert!(text.contains("Inspect the compressor & door seals at 4°C.\n\nSecond."));
    }

    #[test]
    fn plain_text_formats_pass_through_and_media_is_refused() {
        assert!(document_text("notes.md", b"# Inspection\nCheck seals").unwrap().contains("# Inspection"));
        assert!(document_text("records.csv", b"zone,temp\ncold-room,4").unwrap().contains("cold-room"));
        assert_eq!(document_text("utf16.txt", &[0xFF, 0xFE, b'h', 0, b'i', 0]).unwrap(), "hi");
        assert!(document_text("photo.mp3", b"ID3").unwrap_err().contains("no text"));
        assert!(document_text("blob.bin", &[0u8, 1, 2, 3, 0, 0, 7, 1]).is_err());
        assert!(document_text("page", b"<!DOCTYPE html><html><body><p>Hello</p></body></html>").unwrap() == "Hello");
    }

    #[test]
    fn images_and_text_free_pdfs_go_through_ocr() {
        let scan = |name: &str, _: &[u8]| Ok::<_, String>(format!("recognised from {name}"));
        assert_eq!(extract("sign.PNG", b"\x89PNG\r\n", &scan).unwrap(), "recognised from sign.PNG");
        // Recognised by content even without an extension.
        assert!(extract("camera", &[0xFF, 0xD8, 0xFF, 0xE0], &scan).is_ok());
        // Nothing found, or no engine: the reason reaches the operator.
        assert!(extract("blank.png", b"\x89PNG", &|_: &str, _: &[u8]| Ok(" \n".into())).unwrap_err().contains("No text"));
        let none = |_: &str, _: &[u8]| Err::<String, _>("no OCR engine on this device".into());
        assert!(extract("a.jpg", b"\xFF\xD8\xFF", &none).unwrap_err().contains("no OCR engine"));
        assert!(extract("scan.pdf", b"%PDF-1.4 not really", &none).unwrap_err().contains("no OCR engine"));
    }

    #[test]
    fn office_documents_are_read_from_their_archives() {
        let docx = archive(&[("word/document.xml", "<w:document><w:p><w:r><w:t>First paragraph.</w:t></w:r></w:p><w:p><w:r><w:t>Second.</w:t></w:r></w:p></w:document>")]);
        assert_eq!(document_text("report.docx", &docx).unwrap(), "First paragraph.\n\nSecond.");
        let pptx = archive(&[
            ("ppt/slides/slide10.xml", "<p:sld><a:p><a:t>Tenth</a:t></a:p></p:sld>"),
            ("ppt/slides/slide2.xml", "<p:sld><a:p><a:t>Second</a:t></a:p></p:sld>"),
        ]);
        let slides = document_text("deck.pptx", &pptx).unwrap();
        assert!(slides.find("Second").unwrap() < slides.find("Tenth").unwrap());
        // No extension: recognised by content.
        assert!(document_text("download", &docx).unwrap().contains("First paragraph."));
    }

    #[test]
    fn rtf_keeps_text_and_drops_formatting_tables() {
        let rtf = r"{\rtf1\ansi{\fonttbl{\f0 Helvetica;}}\f0\fs24 Check the \b door\b0  seals.\par Then log it.}";
        assert_eq!(document_text("note.rtf", rtf.as_bytes()).unwrap(), "Check the door seals.\n\nThen log it.");
    }

    #[test]
    fn only_document_urls_are_fetched() {
        assert!(validate_url("ftp://example.com/manual.pdf").is_err());
        assert!(validate_url("http://169.254.169.254/latest/meta-data").is_err());
        assert!(validate_url("http://user@169.254.169.254/x").is_err());
        assert!(validate_url("https://example.com/manual.pdf").is_ok());
        assert!(validate_url("http://192.168.1.8:8080/manual.txt").is_ok());
    }
}
