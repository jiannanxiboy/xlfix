//! Bounded decoding and literal matching across XML block boundaries.
use super::{BLOCK, blocks};
use crate::{Sink, emit};
use anyhow::{Result, ensure};
use std::io::Read;

pub(super) fn literals(
    r: &mut impl Read,
    size: u64,
    name: &str,
    stage: &str,
    s: &Sink,
    needles: &[&str],
    mut visit: impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    let mut buf = vec![0; size.min(BLOCK as u64) as usize];
    let (mut carry, mut pos) = (0, 0u64);
    while pos < size {
        let n = (size - pos).min((buf.len() - carry) as u64) as usize;
        ensure!(n != 0, "oversize literal");
        let len = carry + n;
        r.read_exact(&mut buf[carry..len])?;
        pos += n as u64;
        let text = match std::str::from_utf8(&buf[..len]) {
            Ok(v) => v,
            Err(e) if pos < size && e.error_len().is_none() => {
                std::str::from_utf8(&buf[..e.valid_up_to()])?
            }
            Err(e) => return Err(e.into()),
        };
        let mut end = text.len();
        if pos < size {
            for needle in needles {
                let p = needle.as_bytes();
                if let Some(k) = (1..p.len())
                    .rev()
                    .find(|&k| text.as_bytes().ends_with(&p[..k]))
                {
                    end = end.min(text.len() - k);
                }
            }
        }
        visit(&text[..end])?;
        buf.copy_within(end..len, 0);
        carry = len - end;
        if size > BLOCK as u64 {
            emit(s, stage, name, pos, size, "bytes");
        }
    }
    ensure!(r.read(&mut [0])? == 0, "XML size mismatch in {name}");
    Ok(())
}

// Split before '<': names and [id]Sheet! never span this boundary, and the
// opening formula tag stays with its leading '='. Carry only the last fragment.
pub(super) fn scan_text(
    r: &mut impl Read,
    size: u64,
    name: &str,
    s: &Sink,
    buf: &mut Vec<u8>,
    mut visit: impl FnMut(&str),
) -> Result<()> {
    buf.clear();
    let mut pos = 0;
    let mut utf16 = false;
    while pos < size {
        let start = buf.len();
        let n = (size - pos).min(BLOCK as u64) as usize;
        buf.resize(start + n, 0);
        r.read_exact(&mut buf[start..])?;
        if pos == 0 {
            utf16 = buf.starts_with(&[0xff, 0xfe]);
        }
        pos += n as u64;
        let end = if pos == size {
            buf.len()
        } else if utf16 {
            buf[start..]
                .as_chunks::<2>()
                .0
                .iter()
                .rposition(|v| *v == [b'<', 0])
                .map_or(0, |i| start + 2 * i)
        } else {
            memchr::memrchr(b'<', &buf[start..]).map_or(0, |i| start + i)
        };
        let end = if !utf16 && end == 0 {
            blocks::text_break(buf).unwrap_or(0)
        } else {
            end
        };
        if end > 0 {
            if utf16 {
                let (pairs, odd) = buf[..end].as_chunks::<2>();
                ensure!(odd.is_empty(), "truncated UTF-16 in {name}");
                let units = pairs
                    .iter()
                    .skip(usize::from(pos == buf.len() as u64))
                    .map(|p| u16::from_le_bytes(*p));
                let text = char::decode_utf16(units).collect::<std::result::Result<String, _>>()?;
                visit(&text);
            } else {
                visit(std::str::from_utf8(&buf[..end])?);
            }
            buf.copy_within(end.., 0);
            buf.truncate(buf.len() - end);
        }
        if size > BLOCK as u64 {
            emit(s, "references", name, pos, size, "bytes");
        }
    }
    ensure!(r.read(&mut [0])? == 0, "XML size mismatch in {name}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::{ONE, SS};
    const STYLE: &str = r#"<cellStyles count="1100"><cellStyle name="CustomStyle0001" xfId="0"/>"#;
    const BASE_XF: &str =
        r#"<cellStyleXfs count="1100"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/>"#;

    use std::cell::Cell;

    #[test]
    fn streaming_literals_preserve_cross_block_styles_and_utf8() -> Result<()> {
        for i in [1, 3, STYLE.len() - 1] {
            let source = format!(
                "{}{}{}{}",
                " ".repeat(BLOCK - i),
                STYLE,
                " ".repeat(BLOCK * 2),
                BASE_XF
            );
            let mut joined = String::new();
            let mut count = 0;
            literals(
                &mut source.as_bytes(),
                source.len() as u64,
                SS,
                "styles",
                &|_| {},
                &[STYLE, BASE_XF, "<cellStyle "],
                |text| {
                    count += text.matches(STYLE).count();
                    joined.push_str(text);
                    Ok(())
                },
            )?;
            assert_eq!(count, 1);
            assert_eq!(joined, source);
        }
        let source = format!("{}😀<f>=", " ".repeat(BLOCK - 1));
        let mut result = String::new();
        literals(
            &mut source.as_bytes(),
            source.len() as u64,
            ONE,
            "rewrite",
            &|_| {},
            &["<f>="],
            |part| {
                result.push_str(&part.replace("<f>=", "<f>"));
                Ok(())
            },
        )?;
        assert_eq!(result, source.replace("<f>=", "<f>"));
        Ok(())
    }

    #[test]
    fn split_patterns_and_unicode_stay_intact() -> Result<()> {
        let mut buf = Vec::new();
        for utf16 in [false, true] {
            for (prefix, suffix) in [
                ("<f>", "=[177]表!A1</f>"),
                ("<f>=[17", "7]表!A1</f>"),
                ("<f>=Some", "Name</f>"),
                (r#"<pageSetup copies=""#, r#"0"/>"#),
                ("<t>", "😀</t>"),
            ] {
                let pattern = format!("{prefix}{suffix}");
                let split = if utf16 { BLOCK / 2 - 1 } else { BLOCK };
                let padding = split - prefix.len() - usize::from(suffix.starts_with('😀'));
                let text = format!(
                    "{}{}{}",
                    "<a/>".repeat(padding / 4),
                    " ".repeat(padding % 4),
                    pattern
                );
                let input = if utf16 {
                    std::iter::once(0xfeff)
                        .chain(text.encode_utf16())
                        .flat_map(u16::to_le_bytes)
                        .collect()
                } else {
                    text.as_bytes().to_vec()
                };
                let size = input.len() as u64;
                let progress = Cell::new(0);
                let mut reconstructed = String::new();
                let mut hits = 0;
                scan_text(
                    &mut input.as_slice(),
                    size,
                    "sheet",
                    &|e| {
                        assert_eq!(e.total, size);
                        assert!(progress.get() < e.completed);
                        progress.set(e.completed);
                    },
                    &mut buf,
                    |chunk| {
                        hits += chunk.matches(&pattern).count();
                        reconstructed.push_str(chunk);
                    },
                )?;
                assert_eq!(hits, 1);
                assert_eq!(reconstructed, text);
                assert_eq!(progress.get(), size);
            }
        }
        Ok(())
    }
    #[test]
    fn reject_truncated_streams() {
        for (mut bytes, size) in [
            (&b"<a>"[..], 4),
            (&b"<a>"[..], 2),
            (&[255, 254, 60][..], 3),
            (&[0xf0, 0x9f][..], 2),
        ] {
            assert!(scan_text(&mut bytes, size, "part", &|_| {}, &mut vec![], |_| {}).is_err());
        }
    }
}
