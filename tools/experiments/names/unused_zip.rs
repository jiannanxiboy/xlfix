// Research helper. Rewrite only the main XML in a fresh copy of the sample.
use std::{
    env,
    fs::{self, File},
    io::{BufWriter, Write},
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a: Vec<_> = env::args_os().collect();
    let mut z = ZipArchive::new(File::open(&a[1])?)?;
    let mut dst = ZipWriter::new(BufWriter::new(File::create_new(&a[3])?));
    for i in 0..z.len() {
        let f = z.by_index(i)?;
        if f.name() == "xl/workbook.xml" {
            dst.start_file(
                f.name(),
                SimpleFileOptions::default().compression_level(Some(1)),
            )?;
            dst.write_all(&fs::read(&a[2])?)?;
        } else {
            dst.raw_copy_file(f)?;
        }
    }
    dst.finish()?.flush()?;
    Ok(())
}
