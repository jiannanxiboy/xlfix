use super::*;

pub const LIMIT: u64 = 16 << 20;

// A whitespace boundary outside markup cannot split an ASCII name. Keep the
// entire [id] plus the 160-byte lookahead used by References::inspect.
pub fn text_break(data: &[u8]) -> Option<usize> {
    let tail = data.len().saturating_sub(4096);
    let at = tail + data[tail..].iter().rposition(u8::is_ascii_whitespace)? + 1;
    let recent = &data[at.saturating_sub(168)..at];
    if at < 168 || recent.contains(&b'[') || recent.contains(&b'&') {
        return None;
    }
    if let Some(open) = memchr::memrchr(b'<', &data[..at])
        && !data[open..at].contains(&b'>')
    {
        return None;
    }
    Some(at)
}

// Split between adjacent elements so the whole <definedName>... pair
// and references in its text stay together. Allow long runs of whitespace.
pub fn visit(
    r: &mut impl Read,
    size: u64,
    name: &str,
    stage: &str,
    s: &Sink,
    mut consume: impl FnMut(usize, &str) -> Result<()>,
) -> Result<()> {
    let mut buf = Vec::with_capacity(BLOCK + 4096);
    let mut pos = 0;
    let mut base = 0;
    while pos < size {
        let start = buf.len();
        let n = (size - pos).min(BLOCK as u64) as usize;
        buf.resize(start + n, 0);
        r.read_exact(&mut buf[start..])?;
        pos += n as u64;
        let end = if pos == size {
            buf.len()
        } else {
            let from = start.saturating_sub(1);
            let tags = memchr::memrchr_iter(b'<', &buf[from..])
                .map(|i| from + i)
                .find(|&i| i > 0 && (buf[i - 1] == b'>' || buf[i - 1].is_ascii_whitespace()));
            tags.or_else(|| text_break(&buf)).unwrap_or(0)
        };
        if end != 0 {
            consume(base, std::str::from_utf8(&buf[..end])?)?;
            base += end;
            buf.copy_within(end.., 0);
            buf.truncate(buf.len() - end);
        }
        emit(s, stage, name, pos, size, "bytes");
    }
    ensure!(r.read(&mut [0])? == 0, "XML size mismatch in {name}");
    Ok(())
}

// Original byte offsets are sorted and non-overlapping. A deletion can
// start in one block and finish many blocks later.
pub fn rewrite<'a>(
    r: &mut impl Read,
    size: u64,
    out: &mut impl Write,
    name: &str,
    edits: impl Iterator<Item = (&'a Range<usize>, Option<usize>)>,
    s: &Sink,
) -> Result<()> {
    rewrite_with(r, size, out, name, edits, s)
}

pub(super) fn rewrite_with<'a, T: std::fmt::Display + Copy>(
    r: &mut impl Read,
    size: u64,
    out: &mut impl Write,
    name: &str,
    edits: impl Iterator<Item = (&'a Range<usize>, Option<T>)>,
    s: &Sink,
) -> Result<()> {
    let mut buf = vec![0; size.min(BLOCK as u64) as usize];
    let mut ranges = edits.peekable();
    let mut pos = 0usize;
    let total = usize::try_from(size)?;
    while pos < total {
        let end = pos + (total - pos).min(BLOCK);
        r.read_exact(&mut buf[..end - pos])?;
        let mut from = pos;
        while let Some(&(range, number)) = ranges.peek().filter(|(v, _)| v.start < end) {
            ensure!(
                range.end <= total && range.end >= from,
                "invalid name range"
            );
            if range.start > from {
                out.write_all(&buf[from - pos..range.start - pos])?;
            }
            if range.start >= pos
                && let Some(id) = number
            {
                write!(out, "{id}")?;
            }
            from = range.end.min(end);
            if range.end > end {
                break;
            }
            ranges.next();
        }
        out.write_all(&buf[from - pos..end - pos])?;
        pos = end;
        if size > BLOCK as u64 {
            emit(s, "rewrite", name, pos as u64, size, "bytes");
        }
    }
    ensure!(
        ranges.peek().is_none() && r.read(&mut [0])? == 0,
        "size mismatch in {name}"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_spanning_multiple_blocks_are_written_once() -> Result<()> {
        let raw = vec![b'A'; 3 * BLOCK];
        let ranges = [
            (2..BLOCK + 10, None),
            (BLOCK + 11..3 * BLOCK - 1, Some(123)),
        ];
        let mut out = Vec::new();
        rewrite(
            &mut raw.as_slice(),
            raw.len() as u64,
            &mut out,
            WB,
            ranges.iter().map(|(r, n)| (r, *n)),
            &|_| {},
        )?;
        assert_eq!(out, b"AAA123A");
        Ok(())
    }
}
