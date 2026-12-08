/// Default byte budget for a text page.
pub const DEFAULT_PAGE_BYTES: usize = 16 * 1024;
/// Maximum byte budget for a text page.
pub const MAX_PAGE_BYTES: usize = 64 * 1024;

/// A bounded text page with a cursor into the original bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BytePage {
    pub offset: u64,
    pub next_offset: Option<u64>,
    pub eof: bool,
    pub content: String,
    pub lossy: bool,
}

/// Decode a byte window containing at most three bytes of UTF-8 lookahead.
pub fn decode_byte_page(
    bytes: &[u8],
    offset: u64,
    total_bytes: u64,
    max_bytes: usize,
) -> Result<BytePage, String> {
    if !(1..=MAX_PAGE_BYTES).contains(&max_bytes) {
        return Err(format!("max_bytes must be between 1 and {MAX_PAGE_BYTES}"));
    }
    let remaining = total_bytes
        .checked_sub(offset)
        .ok_or("offset exceeds stored byte length")?;
    let expected = remaining.min((max_bytes + 3) as u64) as usize;
    if bytes.len() != expected {
        return Err("byte page length does not match the requested stored range".into());
    }
    let mut content = String::with_capacity(max_bytes.min(bytes.len()));
    let mut consumed = 0;
    let mut lossy = false;
    for chunk in bytes.utf8_chunks() {
        let valid = chunk.valid();
        let available = (max_bytes - consumed).min(max_bytes - content.len());
        let mut end = available.min(valid.len());
        while !valid.is_char_boundary(end) {
            end -= 1;
        }
        content.push_str(&valid[..end]);
        consumed += end;
        if end < valid.len() {
            break;
        }
        let invalid = chunk.invalid();
        if !invalid.is_empty() {
            if invalid.len() > max_bytes - consumed || max_bytes - content.len() < 3 {
                break;
            }
            content.push('\u{fffd}');
            consumed += invalid.len();
            lossy = true;
        }
    }
    if consumed == 0 && remaining > 0 {
        return Err("max_bytes is too small for the next character; use at least 4".into());
    }
    let end = offset + consumed as u64;
    Ok(BytePage {
        offset,
        next_offset: (end < total_bytes).then_some(end),
        eof: end == total_bytes,
        content,
        lossy,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pages(bytes: &[u8], budget: usize) -> Vec<BytePage> {
        let mut offset = 0;
        let mut result = Vec::new();
        loop {
            let end = bytes.len().min(offset as usize + budget + 3);
            let page = decode_byte_page(
                &bytes[offset as usize..end],
                offset,
                bytes.len() as u64,
                budget,
            )
            .unwrap();
            assert!(page.content.len() <= budget);
            let next = page.next_offset;
            result.push(page);
            match next {
                Some(next) => {
                    assert!(next > offset);
                    offset = next;
                }
                None => return result,
            }
        }
    }

    #[test]
    fn sequential_pages_recover_every_unicode_byte() {
        let text = "aé東京🦀\n".repeat(15_000);
        let pages = pages(text.as_bytes(), 17);
        assert!(pages.iter().all(|p| !p.lossy));
        assert_eq!(
            pages.iter().map(|p| p.content.as_str()).collect::<String>(),
            text
        );
        assert!(pages.last().unwrap().eof);
    }

    #[test]
    fn invalid_bytes_have_bounded_expansion_and_explicit_loss() {
        let bytes = [0xff, 0xff, b'a', 0xe2, 0x82];
        let pages = pages(&bytes, 4);
        assert!(pages.iter().any(|p| p.lossy));
        assert_eq!(
            pages.iter().map(|p| p.content.as_str()).collect::<String>(),
            "��a�"
        );
        assert!(pages.last().unwrap().eof);
    }

    #[test]
    fn invalid_ranges_and_zero_progress_are_errors() {
        assert!(decode_byte_page(b"", 1, 0, 4).is_err());
        assert!(decode_byte_page(b"", 0, 0, 0).is_err());
        assert!(decode_byte_page(b"a", 0, 8, 4).is_err());
        assert!(decode_byte_page("🦀".as_bytes(), 0, 4, 1).is_err());
        assert!(decode_byte_page(b"", 0, 0, MAX_PAGE_BYTES + 1).is_err());
        assert!(decode_byte_page(b"", 7, 7, 4).unwrap().eof);
    }
}
