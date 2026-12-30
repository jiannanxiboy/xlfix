use anyhow::{Context, Result, bail, ensure};
use std::{env, fs, path::Path, time::Instant};
use xlfix_native::{Event, Goal, Options, Plan, Policy, Scope, Selection, analyze, diagnose};

fn usage() -> String {
    let optional = Policy::from(Scope::Optimize)
        .optional_rules()
        .collect::<Vec<_>>()
        .join(",");
    format!("xlfix diagnose INPUT | plan INPUT SCOPE [OPTIONS] | repair INPUT OUTPUT [OPTIONS] | optimize INPUT OUTPUT [OPTIONS] | apply INPUT PLAN.json OUTPUT
SCOPE: repair | optimize
OPTIONS: [--goals recovery,startup,style,runtime,size] [--include {optional}] [--dead-names default|small|single|all]")
}

fn options(scope: &str, flags: &[String]) -> Result<Selection> {
    let scope = serde_json::from_value(scope.into()).context("expected repair or optimize")?;
    let (mut goals, mut include) = (None, Vec::new());
    let mut dead_names = None;
    for pair in flags.chunks(2) {
        let [flag, value] = pair else { bail!(usage()) };
        match flag.as_str() {
            "--goals" if goals.is_none() => {
                goals = Some(
                    value
                        .split(',')
                        .map(|v| serde_json::from_value::<Goal>(v.into()))
                        .collect::<Result<Vec<_>, _>>()?,
                );
            }
            "--dead-names" if dead_names.is_none() => {
                dead_names = Some(serde_json::from_value(value.clone().into())?);
            }
            "--include" => include.extend(value.split(',').map(str::to_owned)),
            _ => bail!(usage()),
        }
    }
    Options {
        scope,
        goals,
        include,
        dead_names,
    }
    .select()
}

mod client;

pub fn run() -> Result<()> {
    let clock = Instant::now();
    let progress = |e: &Event| {
        let mut v = serde_json::to_value(e).unwrap();
        v["elapsed_ms"] = (clock.elapsed().as_millis() as u64).into();
        eprintln!("{v}");
    };
    let args: Vec<_> = env::args().skip(1).collect();
    if let [cmd, rest @ ..] = args.as_slice()
        && cmd == "client"
    {
        match client::run(rest) {
            Ok(data) => println!("{data}"),
            Err(error) => {
                eprintln!("{}", serde_json::json!(error));
                std::process::exit(1);
            }
        }
        return Ok(());
    }
    let (input, selection, output) = match args.as_slice() {
        [cmd] if cmd == "--help" || cmd == "-h" => {
            println!("{}", usage());
            return Ok(());
        }
        [cmd, input] if cmd == "diagnose" => {
            let a = diagnose(Path::new(input), &progress)?;
            println!("{}", serde_json::to_string_pretty(&a.report)?);
            return Ok(());
        }
        [cmd, input, plan, out] if cmd == "apply" => {
            let p: Plan = serde_json::from_slice(&fs::read(plan)?)
                .context("invalid plan; regenerate old plans with xlfix plan")?;
            (input, Selection::replay(p), Some(Path::new(out)))
        }
        [cmd, input, scope, flags @ ..] if cmd == "plan" => (input, options(scope, flags)?, None),
        [cmd, input, out, flags @ ..]
            if matches!(cmd.as_str(), "repair" | "optimize") && !out.starts_with("--") =>
        {
            (input, options(cmd, flags)?, Some(Path::new(out)))
        }
        _ => bail!(usage()),
    };
    if let Some(out) = output {
        ensure!(!out.exists(), "output exists");
    }
    let a = analyze(
        Path::new(input),
        selection.scan(output.is_some()),
        &progress,
    )?;
    let p = selection.plan(&a.report)?;
    let p = if let Some(out) = output {
        a.execute_with_report(&p, out, &progress)?.applied
    } else {
        p
    };
    println!("{}", serde_json::to_string_pretty(&p)?);
    Ok(())
}
