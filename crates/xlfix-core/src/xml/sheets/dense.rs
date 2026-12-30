//! Developer-only probes for dense sheets skipped by the normal rule gates.
//! Do not change the workbook, synthesize a repair or retain decoded XML.
use super::*;
use std::cell::Cell;
use std::time::{Duration, Instant};
use std::{fs::File, io};
use zip::ZipArchive;

// Keep this connection test-only until the prototype has a verified writer.
#[allow(dead_code)]
#[path = "../../../../../examples/column_style.rs"]
mod column_prototype;

struct DigestReader<R> {
    source: R,
    hash: blake3::Hasher,
}

impl<R: Read> Read for DigestReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.source.read(buf)?;
        self.hash.update(&buf[..n]);
        Ok(n)
    }
}

fn check(sample: u32, sheet: u32, passes: usize) -> Result<()> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("../../sample/workbook{sample}.xlsx"));
    let part = format!("xl/worksheets/sheet{sheet}.xml");
    // Independent real ZIP entries joined as one input stream exercise
    // offsets beyond u32::MAX. This is not a synthetic Excel document.
    let mut archives = (0..passes)
        .map(|_| -> Result<_> { Ok(ZipArchive::new(File::open(&path)?)?) })
        .collect::<Result<Vec<_>>>()?;
    let mut workbook = String::new();
    archives[0].by_name(WB)?.read_to_string(&mut workbook)?;
    let mut names = Names::default();
    names.collect(&workbook, 0)?;
    let mut references = Part::default();
    let mut links = links::References::new()?;
    let mut size = 0;
    let mut source: Box<dyn Read + Send + '_> = Box::new(io::empty());
    for archive in &mut archives {
        let entry = archive.by_name(&part)?;
        size += entry.size();
        source = Box::new(source.chain(entry));
    }
    if passes > 1 {
        assert!(size > u32::MAX as u64);
    }
    let mut reader = DigestReader {
        source,
        hash: blake3::Hasher::new(),
    };
    let mut output = blake3::Hasher::new();
    let mut emitted = 0;
    let started = Instant::now();
    let last = Cell::new(started);
    let gap = Cell::new(Duration::ZERO);
    let pos = Cell::new(0);
    super::references(
        2,
        &mut reader,
        size,
        &part,
        &|e| {
            let now = Instant::now();
            gap.set(gap.get().max(now - last.replace(now)));
            assert_eq!((e.stage, e.total), ("scan", size));
            assert!(e.completed > pos.replace(e.completed) && e.completed <= size);
        },
        |data| {
            let text = std::str::from_utf8(data)?;
            references.scan(&mut names, &part, None, text);
            links.inspect(text);
            output.update(data);
            emitted += data.len() as u64;
            Ok(())
        },
    )?;
    references.finish(&mut names);
    assert_eq!((pos.get(), emitted), (size, size));
    assert_eq!(reader.hash.finalize(), output.finalize());
    println!(
        "sample={sample} sheet={sheet} passes={passes} bytes={size} elapsed_ms={} max_gap_ms={} identical=true",
        started.elapsed().as_millis(),
        gap.get().as_millis()
    );
    Ok(())
}

#[test]
#[ignore = "development benchmark, see tools/check_large.py --dense"]
fn dense_values() -> Result<()> {
    check(13, 10, 1)?;
    check(13, 15, 1)
}

#[test]
#[ignore = "development benchmark, see tools/check_large.py --dense"]
fn dense_styles() -> Result<()> {
    check(15, 5, 1)
}

#[test]
#[ignore = "development benchmark, see tools/check_large.py --dense"]
fn dense_over_4gib() -> Result<()> {
    check(13, 10, 20)
}

// Measure the original XML pipeline and the same pipeline with column-style
// observing the inflater. Hash the reference stream in both configurations.
#[test]
#[ignore = "read-only column-style benchmark on local workbooks"]
fn shared_column_scan() -> Result<()> {
    for (book, sheets) in [(14, &[8, 13][..]), (13, &[10, 15]), (15, &[5])] {
        let mut z = ZipArchive::new(File::open(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!("../../sample/workbook{book}.xlsx")),
        )?)?;
        let mut reference = None;
        for round in 0..4 {
            for shared in [round % 2 == 0, round % 2 != 0] {
                let started = Instant::now();
                let mut result = vec![];
                let xfs = column_prototype::Xfs::new();
                for sheet in sheets {
                    let name = format!("xl/worksheets/sheet{sheet}.xml");
                    let mut run = |source: &mut (dyn Read + Send), size| {
                        let mut output = blake3::Hasher::new();
                        references(2, source, size, &name, &|_| {}, |bytes| {
                            output.update(bytes);
                            Ok(())
                        })?;
                        result.push(output.finalize());
                        Ok(())
                    };
                    if shared {
                        let report =
                            column_prototype::inspect(&mut z, &name, &xfs, Some(&mut run), false)?;
                        if book == 15 {
                            let r = report.expect("expected full validation");
                            assert_eq!((r.start, r.bottom, r.candidates.len()), (868, 64690, 240));
                            assert_eq!(
                                r.candidates.iter().map(|c| c.savings.cells).sum::<u64>(),
                                15_317_280
                            );
                            assert_eq!(
                                r.candidates.iter().map(|c| c.savings.bytes).sum::<u64>(),
                                379_878_954
                            );
                        } else {
                            assert!(report.is_none());
                        }
                    } else {
                        let mut entry = z.by_name(&name)?;
                        let size = entry.size();
                        run(&mut entry, size)?;
                    }
                }
                let elapsed = started.elapsed();
                assert_eq!(reference.get_or_insert_with(|| result.clone()), &result);
                println!(
                    "sample={book} round={round} shared={shared} us={} excluded={}",
                    elapsed.as_micros(),
                    shared && book != 15
                );
            }
        }
    }
    Ok(())
}
