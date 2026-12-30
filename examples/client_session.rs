//! Measure the cost of reopening a v0.2 session before execution. Local fixtures only.
use anyhow::{Result, ensure};
use std::{fs::File, path::Path, time::Instant};
use xlfix::{
    Goal, Options, Scope,
    client::{ExecuteRequest, Outcome, PROTOCOL_VERSION, PreviewRequest, SubmittedPlan},
    open_client,
};

fn measure(input: &Path, reopen: bool, round: usize) -> Result<(Outcome, blake3::Hash)> {
    let dir = tempfile::tempdir_in("target")?;
    let name = input.file_name().unwrap();
    let dest = dir.path().join(name);
    let start = Instant::now();
    let mut session = open_client(input, &|_| {})?;
    std::hint::black_box(session.inspect()?);
    let inspected = start.elapsed();
    let mut plan = session.preview(PreviewRequest {
        protocol_version: PROTOCOL_VERSION.into(),
        options: Options {
            scope: Scope::Optimize,
            goals: Some(vec![Goal::Size]),
            include: vec![],
            dead_names: None,
        },
    })?;
    let preview = start.elapsed() - inspected;
    plan.actions.retain(|a| !a.requires_confirmation);
    if reopen {
        drop(session);
        session = open_client(input, &|_| {})?;
    }
    let result = session.execute(
        ExecuteRequest {
            protocol_version: PROTOCOL_VERSION.into(),
            plan: SubmittedPlan::Client(plan),
            confirmed_action_ids: vec![],
        },
        &dest,
        &|_| {},
    )?;
    let total = start.elapsed();
    let hash = blake3::Hasher::new()
        .update_reader(File::open(dest)?)?
        .finalize();
    println!(
        "{round},{},{reopen},{},{},{}",
        name.to_string_lossy(),
        inspected.as_micros(),
        preview.as_micros(),
        total.as_micros()
    );
    Ok((result, hash))
}

fn main() -> Result<()> {
    let rounds = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "3".into())
        .parse::<usize>()?;
    ensure!(rounds > 0);
    println!("round,file,reopen,inspect_us,preview_us,total_us");
    for round in 1..=rounds {
        for n in 1..=15 {
            let ext = if matches!(n, 5 | 12) { "xls" } else { "xlsx" };
            let path = format!("sample/workbook{n}.{ext}");
            let first = (round + n) % 2 == 0;
            let (a, hash_a) = measure(Path::new(&path), first, round)?;
            let (b, hash_b) = measure(Path::new(&path), !first, round)?;
            ensure!(hash_a == hash_b && serde_json::to_vec(&a)? == serde_json::to_vec(&b)?);
        }
    }
    Ok(())
}
