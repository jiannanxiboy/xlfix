import { execFileSync } from "node:child_process"

execFileSync(process.platform === "win32" ? "py" : "python3",
  ["-B", "../../tools/experiments/wasm/build.py", "--wasm-only"], { stdio: "inherit" })
