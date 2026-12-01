//! Importing a signature Outlook saved as HTML.
//!
//! Outlook keeps each signature as `%APPDATA%\Microsoft\Signatures\<Name>.htm`, with its pictures
//! in `<Name>_files\`. Copying the `.htm` alone loses the logos, and pasting the HTML as-is keeps
//! Word's markup, which is half VML and conditional comments. This turns it into the signature
//! people see in Outlook: the layout, the links and the logos, with the logos carried inside as
//! `data:` images so the signature does not depend on that folder still being there. They become
//! inline parts of the message when it is sent (see `outbox::embed_pictures`).

use base64::Engine;

use crate::sanitize::{html_to_text, sanitize};

/// A signature ready to store: HTML for the composer, text for the plain part of a message.
#[derive(Debug, Clone)]
pub struct ImportedSignature {
    pub html: String,
    pub text: String,
}

/// Convert an Outlook `.htm` signature. `file` reads a path relative to the `.htm`'s folder
/// (already URL-decoded), returning `None` when there is no such file.
pub fn from_outlook(bytes: &[u8], file: impl Fn(&str) -> Option<Vec<u8>>) -> ImportedSignature {
    let html = decode(bytes);
    let body = body_of(&html);
    let with_pictures = inline_pictures(body, &file);
    // Remote allowed: a logo hosted on the company website is the sender's own choice, and links
    // are the point of a signature. Script, forms and the like still go.
    let clean = sanitize(&with_pictures, true).html;
    let html = tighten_paragraphs(&clean);
    // `html_to_text` flattens to one line for the search index; mark where lines end first.
    const EOL: char = '\u{1}';
    let mut marked = html.clone();
    for tag in ["</p>", "<br>", "</div>", "</tr>", "</li>"] {
        marked = marked.replace(tag, &format!("{tag}{EOL}"));
    }
    let text = html_to_text(&marked)
        .split(EOL)
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    ImportedSignature { html, text }
}

/// Outlook writes Windows-1252 and says so in a `<meta>`; newer versions write UTF-8, sometimes
/// with a BOM, and some write UTF-16.
fn decode(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = rest.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&units);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]).to_ascii_lowercase();
    if let Some(at) = head.find("charset=") {
        let name: String = head[at + 8..]
            .trim_start_matches(['"', '\''])
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
            .collect();
        if name != "utf-8" {
            if let Some(decoder) = mail_parser::decoders::charsets::map::charset_decoder(name.as_bytes()) {
                return decoder(bytes);
            }
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

/// What is between `<body …>` and `</body>`; the head holds Word's stylesheet and a title that
/// would otherwise come through as text.
fn body_of(html: &str) -> &str {
    let lower = html.to_ascii_lowercase();
    let Some(open) = lower.find("<body") else {
        return html;
    };
    let Some(start) = lower[open..].find('>').map(|i| open + i + 1) else {
        return html;
    };
    let end = lower[start..].find("</body").map_or(html.len(), |i| start + i);
    &html[start..end]
}

/// Replace every `src` that names a file beside the signature with that file as a `data:` image.
fn inline_pictures(html: &str, file: &impl Fn(&str) -> Option<Vec<u8>>) -> String {
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len());
    let mut done = 0;
    let mut from = 0;

    while let Some(rel) = lower[from..].find("src=") {
        let at = from + rel + 4;
        from = at;
        // Only an attribute, not "src=" inside some text.
        if !lower[..at - 4].ends_with(|c: char| c.is_whitespace()) {
            continue;
        }
        let (value_start, value_end) = match html.as_bytes().get(at) {
            Some(&q @ (b'"' | b'\'')) => {
                let Some(len) = html[at + 1..].find(q as char) else { break };
                (at + 1, at + 1 + len)
            }
            Some(_) => {
                let len = html[at..]
                    .find(|c: char| c.is_whitespace() || c == '>')
                    .unwrap_or(html.len() - at);
                (at, at + len)
            }
            None => break,
        };
        let value = &html[value_start..value_end];
        if value.contains(':') {
            continue; // http:, https:, cid:, data: — not a file of ours
        }
        let path = percent_decode(value);
        let Some(mime) = picture_type(&path) else { continue };
        let Some(data) = file(&path) else { continue };

        let encoded = base64::engine::general_purpose::STANDARD.encode(data);
        out.push_str(&html[done..at]);
        out.push_str(&format!("\"data:{mime};base64,{encoded}\""));
        done = if html.as_bytes()[at] == b'"' || html.as_bytes()[at] == b'\'' {
            value_end + 1
        } else {
            value_end
        };
        from = done;
    }
    out.push_str(&html[done..]);
    out
}

fn picture_type(path: &str) -> Option<&'static str> {
    let ext = path.rsplit('.').next()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "webp" => "image/webp",
        _ => return None,
    })
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Word gives every paragraph `class=MsoNormal`, whose zero margins live in the stylesheet the
/// sanitizer removes. Without them each line of the signature gets a blank line under it, so put
/// the zero margin on each paragraph itself.
fn tighten_paragraphs(html: &str) -> String {
    let mut out = String::with_capacity(html.len() + 64);
    let mut rest = html;
    while let Some(at) = rest.find("<p") {
        let after = &rest[at + 2..];
        if !(after.starts_with('>') || after.starts_with(' ')) {
            out.push_str(&rest[..at + 2]);
            rest = after;
            continue;
        }
        let Some(end) = after.find('>') else { break };
        let tag = &after[..end];
        out.push_str(&rest[..at]);
        match tag.find("style=\"") {
            Some(s) => {
                out.push_str("<p");
                out.push_str(&tag[..s + 7]);
                out.push_str("margin:0;");
                out.push_str(&tag[s + 7..]);
            }
            None => {
                out.push_str("<p style=\"margin:0\"");
                out.push_str(tag);
            }
        }
        out.push('>');
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 1, 2, 3];

    /// Roughly what Outlook writes, Word markup and all.
    fn outlook_htm() -> Vec<u8> {
        let mut v = b"<html xmlns:v=\"urn:schemas-microsoft-com:vml\"><head>\
<meta http-equiv=Content-Type content=\"text/html; charset=windows-1252\">\
<title>Sales</title><style>p.MsoNormal{margin:0cm;}</style></head>\
<body lang=EN-US><div class=WordSection1>\
<p class=MsoNormal><b><span style='font-size:11.0pt;color:#1F3864'>Murshida Mahamood</span></b></p>\
<p class=MsoNormal><span style='font-size:9.0pt'>Procurement Manager \x96 USR Lighting</span></p>\
<p class=MsoNormal><a href=\"https://usr.example\">usr.example</a></p>\
<p class=MsoNormal><!--[if gte vml 1]><v:shape><v:imagedata src=\"Sales_files/image001.png\"/></v:shape><![endif]-->\
<![if !vml]><img width=120 height=40 src=\"Sales%20Team_files/image001.png\" alt=Logo><![endif]></p>\
<script>alert(1)</script>\
</div></body></html>"
            .to_vec();
        v.shrink_to_fit();
        v
    }

    #[test]
    fn an_outlook_signature_keeps_its_text_links_and_logo() {
        let sig = from_outlook(&outlook_htm(), |p| {
            (p == "Sales Team_files/image001.png").then(|| PNG.to_vec())
        });
        // Windows-1252 decoded: 0x96 is an en dash.
        assert!(sig.html.contains("Procurement Manager – USR Lighting"), "{}", sig.html);
        assert!(sig.html.contains("href=\"https://usr.example\""), "{}", sig.html);
        assert!(sig.html.contains("src=\"data:image/png;base64,"), "{}", sig.html);
        assert!(sig.html.contains("width=\"120\""), "{}", sig.html);
        assert!(sig.html.contains("color:#1F3864"), "{}", sig.html);
        assert!(!sig.html.contains("script") && !sig.html.contains("alert"), "{}", sig.html);
        assert!(!sig.html.contains("Sales_files"), "VML leaked: {}", sig.html);
        assert!(sig.html.contains("<p style=\"margin:0\">"), "{}", sig.html);
        assert!(!sig.text.contains("Sales\n"), "the title leaked into the text: {:?}", sig.text);
        assert!(sig.text.starts_with("Murshida Mahamood\nProcurement Manager"), "{:?}", sig.text);
    }

    #[test]
    fn a_missing_picture_is_left_as_it_was_rather_than_guessed() {
        let sig = from_outlook(b"<body><img src=\"x_files/a.png\"></body>", |_| None);
        assert!(!sig.html.contains("data:"), "{}", sig.html);
    }
}
