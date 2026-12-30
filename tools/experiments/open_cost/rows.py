"""Cell, row and column contrasts for the remaining tails in samples 11 and 15."""
import re

SPLIT = {"SPLIT5", "SPLITTAIL5"}
BOUNDARIES = {"FIRST5": [257], "MID5": [8193], "LAST5": [16142], "LASTTAIL5": [16142],
              "DENSE5": list(range(15, 708)), "EVEN5": [14+16128*i//693 for i in range(1, 694)]}
TAIL = {"TAIL5", "HALF5", "BARE5", "SHORT5", "SPAN5", "HEIGHT5", "FIXED5", "BOTH5",
        "SPLITTAIL5", "LASTTAIL5"}
COLS = {"COLS5", "HALFCOLS5", "XF5", "BOTH5", "FLAT5", "MASK5", "WIDTH5"} | SPLIT | set(BOUNDARIES)
GROUPS5 = TAIL | COLS
SIMPLE_ROW = re.compile(rb'<row r="(\d+)" spans="1:(\d+)">((?:<c r="[A-Z]+\d+"/>)+)</row>')
SEGMENT = re.compile(rb'<col min="(\d+)" max="(\d+)"( [^>]*)/>')


def expand_columns(xml):
    """Require continuous, non-overlapping ranges and compare every column's attributes."""
    attrs = []
    for item in SEGMENT.finditer(xml):
        low, high = int(item[1]), int(item[2])
        assert low == len(attrs) + 1 and low <= high <= 16384
        attrs.extend([item[3]] * (high - low + 1))
    assert len(attrs) == 16384
    return attrs


def rows20(xml, group):
    """Keep the last row and any row with more metadata than r and spans."""
    last = re.search(rb'<dimension ref="[A-Z]+\d+:[A-Z]+(\d+)"', xml)[1]

    def edit(m):
        if m[1] == last:
            return m[0]
        if group == "ROWS20":
            return b""
        return m[0].replace(m[3], b"")
    return SIMPLE_ROW.sub(edit, xml)


def columns5(xml, group):
    head, rest = xml.split(b"<cols>")
    cols, rest = rest.split(b"</cols>")
    entries = re.findall(rb"<col [^>]*/>", cols)
    assert b"".join(entries) == cols and len(entries) == 706
    # 13 definitions for A:IV, then 63 blocks, 11 column ranges per block.
    far = b"".join(entries[13:])
    assert far.count(b' style="305"') == 693 and far.count(b' hidden="1"') == 63
    if group in BOUNDARIES:
        # The same logical settings as COLS5. Move or multiply only the boundaries.
        limits = [14, *BOUNDARIES[group], 16385]
        out = b"".join(entries[:12]) + b"".join(
            b'<col min="%d" max="%d" width="9" style="305"/>' % (a, b-1)
            for a, b in zip(limits[:-1], limits[1:], strict=True))
        assert expand_columns(out) == expand_columns(columns5(xml, "COLS5"))
    elif group in SPLIT:
        # Split the last 243 columns of each distant 256-column block into twelve subranges.
        # No column gets different attributes. The number of segments goes from 706 to 1,399.
        def split(m):
            lo, hi = int(m[1]), int(m[2])
            if lo <= 256 or hi - lo != 242:
                return m[0]
            return b"".join(b'<col min="%d" max="%d"%s/>' % (lo+20*i, lo+20*i+19 if i<11 else hi, m[3])
                            for i in range(12))
        out = SEGMENT.sub(split, cols)
        assert out.count(b"<col ") == 1399 and expand_columns(out) == expand_columns(cols)
    elif group == "XF5":
        # Retain widths, hidden flags and all 706 definitions.
        out = b"".join(entries[:13]) + far.replace(b' style="305"', b"")
    elif group in ("FLAT5", "MASK5", "WIDTH5"):
        # Keep the exact 706 segment boundaries; vary widths and hidden runs independently.
        def normalized(entry):
            hidden = b' hidden="1"' in entry
            if (group == "MASK5" and hidden) or (group == "WIDTH5" and not hidden):
                return entry
            return entry[:entry.index(b' width=')] + b' width="9" style="305"/>'
        out = b"".join(entries[:13] + [normalized(e) for e in entries[13:]])
        assert out.count(b"<col ") == 706
        assert out.count(b' hidden="1"') == (63 if group == "MASK5" else 0)
        assert re.findall(rb'<col min="\d+" max="\d+"', out) == re.findall(rb'<col min="\d+" max="\d+"', cols)
        if group == "FLAT5":
            assert expand_columns(out) == expand_columns(columns5(xml, "COLS5"))
    else:
        blocks = 31 if group == "HALFCOLS5" else 0
        parts = entries[:13 + blocks * 11]
        top = str(256 * (blocks + 1)).encode()
        assert parts[-1].endswith(b'max="' + top + b'" width="9" style="305"/>')
        parts[-1] = parts[-1].replace(b'max="' + top + b'"', b'max="16384"')
        out = b"".join(parts)
    return head + b"<cols>" + out + b"</cols>" + rest


def layout5(xml, group):
    if group in COLS:
        xml = columns5(xml, group)
    if group not in TAIL:
        return xml
    first = xml.index(b'<row r="868">')
    last = xml.index(b'<row r="64690"', first)
    tail = xml[first:last]
    assert tail.count(b"<c ") == tail.count(b"/>") == 638220 and b"</c>" not in tail
    assert tail.count(b'<row ') == tail.count(b'</row>') == 63822
    if group in {"TAIL5", "BOTH5", "SPLITTAIL5", "LASTTAIL5"}:
        changed = b""
    elif group == "HALF5":
        changed = tail[tail.index(b'<row r="32779">'):]
        assert changed.count(b"<row ") == 31911
    elif group in {"BARE5", "SHORT5"}:
        changed = re.sub(rb'<c [^>]+/>', b"", tail)
        if group == "SHORT5":
            changed = changed.replace(b"></row>", b"/>")
    else:
        def header(m):
            n = int(m[1])
            if group == "SPAN5":
                width = 12 if n <= 880 else 253 if n == 64689 else 10
                return b'<row r="%d" spans="1:%d">' % (n, width)
            fixed = b' customHeight="1"' if group == "FIXED5" else b""
            return b'<row r="%d" ht="14.25"%s>' % (n, fixed)

        changed, count = re.subn(rb'<row r="(\d+)">', header, tail)
        assert count == 63822
        assert re.sub(rb' (?:spans|ht|customHeight)="[^"]+"', b"", changed) == tail
    return xml[:first] + changed + xml[last:]
