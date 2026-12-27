//! Who wrote a new document. The engine's empty HWP document still names the person who once made
//! it, the date, and a file on that person's computer. A new document names nobody.
use rhwp::model::document::Document;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn nobody(doc: &mut Document) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos() / 100;
    for (name, bytes) in &mut doc.extra_streams {
        if name.ends_with("HwpSummaryInformation") && bytes.len() >= 48 {
            *bytes = summary(&bytes[..44], now as u64 + 116_444_736_000_000_000);
        } else if name.ends_with("_LinkDoc") {
            bytes.fill(0);
        }
    }
}

/// An OLE property set with empty texts. `head`: everything before the place of the section.
fn summary(head: &[u8], now: u64) -> Vec<u8> {
    const TEXT: u32 = 0x1f;
    const TIME: u32 = 0x40;
    const NUMBER: u32 = 3;
    // title, subject, author, keywords, comments, last saved by, date in words
    let mut values: Vec<(u32, Vec<u8>)> = [2, 3, 4, 5, 6, 8, 20].map(|id| (id, [TEXT, 1, 0].map(u32::to_le_bytes).concat())).into();
    // made, last saved
    values.extend([12, 13].map(|id| (id, [&TIME.to_le_bytes()[..], &now.to_le_bytes()].concat())));
    // pages
    values.push((14, [NUMBER, 1].map(u32::to_le_bytes).concat()));
    let (mut index, mut body) = (Vec::new(), Vec::new());
    for (id, value) in &values {
        index.extend(id.to_le_bytes());
        index.extend(((8 + 8 * values.len() + body.len()) as u32).to_le_bytes());
        body.extend(value);
    }
    let size = (8 + index.len() + body.len()) as u32;
    [head, &48u32.to_le_bytes(), &size.to_le_bytes(), &(values.len() as u32).to_le_bytes(), &index, &body].concat()
}
