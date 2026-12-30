"""Narrow build-time seams. Fail closed on source drift, no edits in crates/."""
from pathlib import Path

HERE = Path(__file__).parent


def instrument(files, variant, archived=None):
    assert variant in ("previous", "trial", "adaptive", "bounded")
    prefix = "crates/xlfix-core/src/"

    def edit(file, before, after, count=1):
        p = prefix + file + ".rs"
        s = files[p].decode().replace("\r\n", "\n")
        if s.count(before) != count:
            raise ValueError(f"Review experiment hook in {file} at {before!r}")
        files[p] = s.replace(before, after).encode()

    # Keep archived comparisons runnable without executing an archived Python
    # overlay or changing the production CRC read loop.
    if variant == "previous":
        if not archived or not (archived / "profile.rs").is_file():
            raise SystemExit(f"Missing archived observer in {archived}")
        files[prefix + "xml/profile.rs"] = (archived / "profile.rs").read_bytes()
        for module in ("formula", "references", "dialect"):
            files[prefix + f"xml/profile/{module}.rs"] = (archived / f"{module}.rs").read_bytes()
    else:
        # Share the canonical scanner. Only the old metadata layout and the
        # optional command-line probes are specific to the experiment.
        for module in ("formula", "references", "dialect"):
            files[prefix + f"xml/profile/{module}.rs"] = files[prefix + f"client/performance/{module}.rs"]
        files[prefix + "xml/profile.rs"] = b"\n".join((
            files[prefix + "client/performance.rs"], (HERE / "profile.rs").read_bytes()))
        edit("xml/profile", "mod collector;\npub(super) use collector::Collector;\npub use collector::Profile;\n", "")
        edit("xml/profile", "struct Sheet {", "pub(crate) struct Sheet {")
    files[prefix + "xml/profile.rs"] += b"\n" + (HERE / "stream.rs").read_bytes()
    if variant == "previous":
        edit("xml/profile", "Scan::new(path, size, self.sheets.len())", "Scan::new(path, size, false, self.sheets.len())")
    edit("lib", "pub struct Diagnosis {", """pub struct Diagnosis {
    pub(crate) profile: xml::profile::Report,""")
    edit("lib", "let mut report = Diagnosis {", """let mut report = Diagnosis {
        profile: Default::default(),""")
    edit("xml", "mod open;", "mod open;\npub(crate) mod profile;")
    edit("xml/names", "pub(super) total: usize,", """pub(super) total: usize,
    pub(super) manual: bool,
    pub(super) saved_calculation: bool,
    pub(super) force_full: bool,
    pub(super) labels: Vec<String>,""")
    edit("xml/names", '''self.sheets.push((
                            attr(e, b"name")?.unwrap_or_default().to_uppercase(),
                            attr(e, b"id")?.unwrap_or_default(),
                        )),''', '''{
                            let name=attr(e,b"name")?.unwrap_or_default();
                            self.sheets.push((name.to_uppercase(),attr(e,b"id")?.unwrap_or_default()));
                            if self.labels.len()<4096 {
                                self.labels.push(if name.len()<=160 {name} else {String::new()});
                            }
                        },''')
    edit("xml/names", 'b"sheet" if self.depth == 2', '''b"calcPr" if self.depth == 1 => {
                            self.manual = attr(e, b"calcMode").ok().flatten().as_deref() == Some("manual");
                            self.force_full = attr(e, b"forceFullCalc").is_ok_and(|v|
                                matches!(v.as_deref(), Some("true" | "1")));
                            let default_off = |key: &[u8]| attr(e,key).is_ok_and(|v|
                                matches!(v.as_deref(), None | Some("false" | "0")));
                            self.saved_calculation = attr(e, b"calcId").ok().flatten()
                                .and_then(|v| v.parse::<u32>().ok()).is_some_and(|v|v>0)
                                && default_off(b"fullCalcOnLoad") && default_off(b"forceFullCalc")
                                && attr(e, b"calcCompleted").is_ok_and(|v|
                                    matches!(v.as_deref(), None | Some("true" | "1")));
                        }
                        b"sheet" if self.depth == 2''')
    edit("xml", "let sheets = candidates.sheets.len();", """let sheets = candidates.sheets.len();
    d.profile.index(&mut z, &candidates);""")
    edit("xml", 'd.metrics.insert("long_external_titles".into(), long_titles);', '''d.profile.directories = link_counts.values().sum();
    d.profile.links = link_counts.len();
    d.metrics.insert("long_external_titles".into(), long_titles);''')

    # Use the existing observer seam instead of patching the guard read loop.
    edit("client", "mod guard;", "pub(crate) mod guard;")
    edit("client/guard", "pub(super) trait Observer", "pub(crate) trait Observer")
    edit("client", "Self::open_observed(file, extension, sink, &mut ())", """let mut rows = crate::xml::profile::Stream::default();
        let mut session = Self::open_observed(file, extension, sink, &mut rows)?;
        if let Some(a) = session.inner.as_mut() {
            a.report.profile.merge(rows.sheets);
        }
        Ok(session)""")

    # Direct CLI repair: keep all original early exits and worker scheduling.
    edit("xml", "let metadata = z.clone();", """let metadata = z.clone();
        let seen = std::sync::Mutex::new(Vec::new());""")
    edit("xml", "open::run(runtime.workers,", "open::run(Some(&seen), runtime.workers,")
    edit("xml", "open::run(workers,", "open::run(None, workers,")
    edit("xml", "book.sheets = patches;", """d.profile.merge(seen.into_inner().unwrap_or_default());
        book.sheets = patches;""")
    f = "xml/open/scan"
    edit(f, "type Patches =", """use crate::xml::profile;
type Observer<'a> = Option<&'a std::sync::Mutex<Vec<profile::Sheet>>>;
type Patches =""")
    edit(f, "fn check(&self, z:", """fn observed(&self, seen: Observer<'_>, i: usize, z: &mut Archive, buf: &mut Vec<u8>, progress: impl FnMut(u64)) -> Result<bool> {
        let mut stat = seen.and_then(|_| profile::Probe::new(&self.name, self.size, i));
        let ok = self.check(&mut stat, z, buf, progress)?;
        if let (Some(out), Some(sc)) = (seen, stat) {
            if let Ok(mut v) = out.lock() { v.push(sc.finish()); }
        }
        Ok(ok)
    }
    fn check(&self, stat: &mut Option<profile::Probe>, z:""")
    edit(f, "self.size, Some(crc), progress", "self.size, Some(crc), stat, progress")
    edit(f, "self.size, None, progress", "self.size, None, stat, progress")
    edit(f, "crc: Option<u32>,", "crc: Option<u32>,\n    stat: &mut Option<profile::Probe>,")
    edit(f, "probe.observe(&buf[..n]);", """probe.observe(&buf[..n]);
        if let Some(sc) = stat { sc.push(&buf[..n]); }""")
    edit(f, "fn run<T>(", "fn run<T>(seen: Observer<'_>,")
    edit(f, "sequential(z, &jobs, s)", "sequential(seen, z, &jobs, s)", 2)
    edit(f, "sheet.check(&mut reader,", "sheet.observed(seen, i, &mut reader,")
    edit(f, "fn sequential(z:", "fn sequential(seen: Observer<'_>, z:")
    # The optional Web progress checkpoint between these lines is independent.
    edit(f, "for sheet in jobs {", "for (i, sheet) in jobs.iter().enumerate() {")
    edit(f, "if !sheet.check(z,", "if !sheet.observed(seen, i, z,")
    edit(f, "len, Some(crc), |_| {}", "len, Some(crc), &mut None, |_| {}")

    if variant == "previous":
        edit(f, "profile::Probe::new(&self.name, self.size, i)", "profile::Scan::new(&self.name, self.size, true, i)")
        edit(f, "Option<profile::Probe>", "Option<profile::Scan>", 2)

    # Optional direct repair experiment. Keep the full client experiment
    # byte-for-byte identical and avoid any additional file I/O.
    if variant in ("adaptive", "bounded"):
        files[prefix+"xml/profile/quick.rs"]=(HERE/"quick.rs").read_bytes()
        edit("xml/profile","mod references;", "mod references;\npub(crate) mod quick;")
        edit("xml/profile","    sampled: bool,", "    sampled: bool,\n    pub(crate) window: usize,")
        edit("xml/profile","            sampled: compact", "            window: LIMIT / 8,\n            sampled: compact")
        edit("xml/profile","non-overlapping 128 KiB windows","separated windows of up to 128 KiB")
        edit("xml/profile","let width = LIMIT / 8;","let width = self.window;")
        edit(f, "    size: u64,\n}", "    size: u64,\n    window: usize,\n}")
        edit(f, "            size: 0,", "            size: 0,\n            window: 0,")
        edit(f, "    Ok(sheets)", """    let width = profile::quick::width(sheets.iter().map(|s| s.size));
    for sheet in &mut sheets { sheet.window = width; }
    Ok(sheets)""")
        edit(f, "        let ok = self.check(&mut stat,",
             """        if let Some(sc) = &mut stat { sc.window = self.window; }
        let ok = self.check(&mut stat,""")
        if variant == "bounded":
            files[prefix+"xml/profile/bounded.rs"]=(HERE/"bounded.rs").read_bytes()
            edit("xml/profile", "pub(crate) mod quick;", "pub(crate) mod quick;\npub(crate) mod bounded;")
            edit(f, "profile::quick::width(", "profile::bounded::width(")
