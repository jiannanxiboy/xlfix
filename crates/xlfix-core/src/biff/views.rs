//! Optional BIFF8 view changes. Ambiguous window layouts disable this rule only.
use super::*;

const SELECTED: u16 = 0x0200;
const DISPLAYED: u16 = 0x0400;
const PREVIEW: u16 = 0x0800;
const RULE: &str = rules::NORMAL_VIEW.id;

pub(super) type Patches = BTreeMap<String, (u64, u8, Option<String>)>;

// BoundSheet8 uses compressed Unicode or UTF-16LE. A damaged title must
// never invalidate an otherwise usable Window2 patch.
fn title(v: &[u8]) -> Option<String> {
    let n = usize::from(*v.get(6)?);
    if !(1..=31).contains(&n) {
        return None;
    }
    let text: String = match v.get(7)? {
        0 => v.get(8..8 + n)?.iter().copied().map(char::from).collect(),
        1 => String::from_utf16(
            &v.get(8..8 + n * 2)?
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(u16::from_le_bytes)
                .collect::<Vec<_>>(),
        )
        .ok()?,
        _ => return None,
    };
    client::label(text)
}

#[derive(Default)]
pub(super) struct Scan {
    tabs: Vec<(u64, bool, Option<String>)>,
    active: Option<usize>,
    // 0 is workbook globals, 1..=tabs.len() are worksheet substreams.
    index: usize,
    open: bool,
    worksheet: bool,
    window: Option<(u64, u16)>,
    candidates: Vec<(usize, u64, u8)>,
}

impl Scan {
    // Restrict to the observed single-window layout, with worksheet BOFs in
    // tab order. Match each physical substream to its BoundSheet8 offset.
    pub(super) fn observe(&mut self, id: u16, start: u64, v: &[u8]) -> bool {
        if !self.open && id != 0x809 {
            return false;
        }
        match id {
            0x809 => {
                if self.open || v.len() != 16 || word(v) != 0x600 {
                    return false;
                }
                self.open = true;
                if self.index == 0 {
                    return start == 0 && word(&v[2..]) == 5;
                }
                self.worksheet = false;
                word(&v[2..]) == 0x10 && self.tabs.get(self.index - 1).is_some_and(|t| t.0 == start)
            }
            0x85 => {
                if self.index != 0 || v.len() < 8 || v[5] != 0 || v[4] > 2 {
                    return false;
                }
                self.tabs.push((
                    u32::from_le_bytes(v[..4].try_into().unwrap()) as u64,
                    v[4] == 0,
                    title(v),
                ));
                true
            }
            0x3d => {
                if self.index != 0 || v.len() != 18 || self.active.is_some() || word(&v[14..]) != 1
                {
                    return false;
                }
                self.active = Some(word(&v[10..]) as usize + 1);
                true
            }
            0x81 => {
                // WsBool.fDialog must be clear.
                if self.index == 0 || self.worksheet || v.len() != 2 || word(v) & 0x10 != 0 {
                    return false;
                }
                self.worksheet = true;
                true
            }
            0x23e => {
                if self.index == 0 || self.window.is_some() || v.len() != 18 {
                    return false;
                }
                self.window = Some((start + 5, word(v)));
                true
            }
            // PLV.fPageLayoutView cannot be set for a page break preview.
            0x88b => v.len() == 16 && v[14] & 1 == 0,
            0x0a => {
                if !v.is_empty() {
                    return false;
                }
                self.open = false;
                if self.index == 0 {
                    if !self
                        .active
                        .is_some_and(|i| self.tabs.get(i - 1).is_some_and(|t| t.1))
                    {
                        return false;
                    }
                } else {
                    let Some((offset, flags)) = self.window.take() else {
                        return false;
                    };
                    let active = self.active == Some(self.index);
                    let expected = if active { SELECTED | DISPLAYED } else { 0 };
                    if !self.worksheet || flags & (SELECTED | DISPLAYED) != expected {
                        return false;
                    }
                    if !active && self.tabs[self.index - 1].1 && flags & PREVIEW != 0 {
                        self.candidates
                            .push((self.index, offset, ((flags & !PREVIEW) >> 8) as u8));
                    }
                }
                self.index += 1;
                true
            }
            _ => true,
        }
    }

    pub(super) fn finish(self, report: &mut Diagnosis) -> Patches {
        if self.open || self.index != self.tabs.len() + 1 {
            return Patches::new();
        }
        let mut patches = Patches::new();
        for (index, offset, byte) in self.candidates {
            let object = format!("Workbook/Sheet{index}/Window2");
            patches.insert(
                object.clone(),
                (offset, byte, self.tabs[index - 1].2.clone()),
            );
            report.add(
                rules::NORMAL_VIEW,
                &object,
                1,
                "将该非活动工作表从分页预览切到普通视图，切回预览时需重新分页",
            );
        }
        patches
    }
}

pub(super) fn write(
    stream: &mut (impl Write + Seek),
    patches: &Patches,
    plan: &Plan,
    s: &Sink,
) -> Result<()> {
    let selected = plan.actions.iter().filter(|a| a.rule == RULE);
    let total = selected.clone().count() as u64;
    #[cfg(any(target_arch = "wasm32", feature = "client-diagnostics"))]
    if total > 0 {
        web_step!(Views);
    }
    for (i, action) in selected.enumerate() {
        let &(offset, byte, _) = patches
            .get(&action.object)
            .context("missing Window2 patch")?;
        stream.seek(SeekFrom::Start(offset))?;
        stream.write_all(&[byte])?;
        emit(s, RULE, &action.object, i as u64 + 1, total, "sheets");
    }
    Ok(())
}

#[test]
fn sheet_label_uses_biff8_encoding() {
    assert_eq!(title(b"\0\0\0\0\0\0\x02\0A\xe9").as_deref(), Some("Aé"));
    assert_eq!(
        title(b"\0\0\0\0\0\0\x02\x01\x68\x88\x31\x00").as_deref(),
        Some("表1")
    );
    assert!(title(b"\0\0\0\0\0\0\x02\x01\x68").is_none());
}
