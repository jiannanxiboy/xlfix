//! Measure the same scan selection used by the CLI, and the in-process client.
//! Report generation, including serialization, is on the clock. No input is written.
use anyhow::{Result, bail};
use std::{path::Path, time::Instant};
use xlfix::{Options, Scope, analyze, open_client};

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let path = Path::new(&args[2]);
    let start = Instant::now();
    let (data, us) = match args[1].as_str() {
        "client" => {
            let session = open_client(path, &|_| {})?;
            let data = serde_json::to_vec(&session.inspect()?)?;
            (data, start.elapsed().as_micros())
        }
        "repair" | "optimize" => {
            let scope = if args[1] == "repair" {
                Scope::Repair
            } else {
                Scope::Optimize
            };
            let sel = Options {
                scope,
                goals: None,
                include: vec![],
                dead_names: None,
            }
            .select()?;
            let a = analyze(path, sel.scan(true), &|_| {})?;
            let data = serde_json::to_vec(&(&a.report, sel.plan(&a.report)?))?;
            (data, start.elapsed().as_micros())
        }
        _ => bail!("expected client, repair or optimize"),
    };
    eprintln!("{us}");
    std::io::Write::write_all(&mut std::io::stdout().lock(), &data)?;
    Ok(())
}
