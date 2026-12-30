//! Opt-in JSON commands. Existing commands keep their original stdout/stderr.
use serde_json::{Value, json};
use std::{fs::File, io::Read, path::Path};
use xlfix_native::{
    client::{self, Code, Result, Stage},
    open_client,
};

fn read(path: &str, stage: Stage) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|f| {
            f.take(client::REQUEST_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
        })
        .map_err(|_| Code::Read.at(stage))?;
    if bytes.len() > client::REQUEST_BYTES {
        return Err(Code::TooLarge.at(stage));
    }
    Ok(bytes)
}

pub fn run(args: &[String]) -> Result<Value> {
    let progress = |e: &client::Progress| eprintln!("{}", json!(e));
    let open = |input: &str| open_client(Path::new(input), &progress);
    Ok(match args {
        [cmd] if cmd == "capabilities" => json!(client::capabilities()),
        [cmd, input] if cmd == "inspect" => json!(open(input)?.inspect()?),
        [cmd, input, path] if cmd == "plan" => {
            let request = serde_json::from_slice(&read(path, Stage::Preview)?)
                .map_err(|_| Code::InvalidRequest.at(Stage::Preview))?;
            json!(open(input)?.preview(request)?)
        }
        [cmd, input, path, out] if cmd == "execute" => {
            let request = serde_json::from_slice(&read(path, Stage::Validate)?)
                .map_err(|_| Code::InvalidRequest.at(Stage::Validate))?;
            json!(open(input)?.execute(request, Path::new(out), &progress)?)
        }
        _ => return Err(Code::InvalidRequest.at(Stage::Validate)),
    })
}
