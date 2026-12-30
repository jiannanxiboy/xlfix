use std::{env, path::PathBuf, process::Command};

fn run(cmd: &mut Command) {
    let result = cmd
        .status()
        .unwrap_or_else(|e| panic!("Cannot run {cmd:?}: {e}"));
    assert!(
        result.success(),
        "{cmd:?} failed. See clients/excel/README.md for build prerequisites."
    );
}

fn main() {
    let web = PathBuf::from("../../web");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    println!("cargo:rerun-if-env-changed=XLFIX_PYTHON");
    for input in [
        "surface.py",
        "../../web/src",
        "../../web/build.mjs",
        "../../web/package.json",
        "../../web/package-lock.json",
        "../../web/tsconfig.json",
        "../../web/shadcn-LICENSE.txt",
        "../../../LICENSE",
        "../../../packages/sdk/src",
        "../../../packages/sdk/package.json",
        "../../../packages/sdk/tsconfig.json",
        "../../../Cargo.toml",
        "../../../crates/xlfix-core/Cargo.toml",
    ] {
        println!("cargo:rerun-if-changed={input}");
    }
    // Always use the repository's pinned Web toolchain. No network or WASM build.
    run(Command::new("node").current_dir(&web).args([
        "node_modules/typescript/bin/tsc",
        "-p",
        "../../packages/sdk/tsconfig.json",
    ]));
    run(Command::new("node")
        .current_dir(&web)
        .args(["build.mjs", "--excel"])
        .arg(&out)
        .arg(env!("CARGO_PKG_VERSION")));
    let python = env::var_os("XLFIX_PYTHON").unwrap_or_else(|| "py".into());
    run(Command::new(python).args(["-B", "surface.py"]).arg(&out));
    // Opt the standalone Windows UI into themed controls.
    println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
    );
}
