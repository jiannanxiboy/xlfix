# xlfix 浏览器验证原型

[验证报告](../../../docs/research/wasm-v01.md) · [原生基线](../../../docs/archive/reports/v0.1.md)

从仓库根目录运行。构建产物为单文件 `dist/xlfix-offline.html`。可以只复制这个文件到本机，断网后直接双击打开。无需本地 HTTP 服务。请使用可信的 XLSX 或 BIFF8 XLS 测试副本。默认使用 Excel 兼容压缩。快速 Deflate 仅用于对照。

页面会先完整诊断，再按所选档位预览默认计划。点击确认才生成副本，重建 BIFF8、移除占位控件等有损操作需要额外确认。确认 ID 由[统一客户端协议](../../../docs/client-v02.md)校验。完成后点击“下载副本”。如果没有可用动作，可以下载原样副本。切换文件、取消或关闭页面时释放本次会话。原型没有提供手选动作、宏处理、加密支持或通用恶意文件防护。

## 构建

本轮使用 Windows x64、Rust 1.100.1、Zig 0.14.1、Node 22 和 Python 3.13。首次准备工具链和依赖需要网络。下列命令将 Zig 装在 Git 忽略的本机工具目录，已安装相同版本的 Zig 时可跳过此步。

```powershell
rustup target add wasm32-wasip1
py -m pip install --target .local/toolchains/zig ziglang==0.14.1
npm ci --prefix packages/sdk --ignore-scripts --no-audit --no-fund
npm test --prefix packages/sdk
py -B tools/experiments/wasm/build.py
```

- [build.py](build.py) 从 Workspace 直接构建 [xlfix-wasm](../../../crates/xlfix-wasm) 和 [共享 SDK](../../../packages/sdk/README.md)，将脚本、Worker、WASM 和样式连同 CSP 散列打包成一个 HTML。仅改页面可用 `--html-only`，单独编译 Rust 可用 `--wasm-only`。
- Rust 目标为 `wasm32-wasip1`，产物为 `target/wasm32-wasip1/release/xlfix_wasm.wasm`。Zig 编译静态 zlib。[压缩器](../../../crates/xlfix-core/src/xml/writer/excel/codec.rs) 默认选择与原生相同的配置。
- [api.rs](../../../crates/xlfix-wasm/src/api.rs) 保留一次分析结果，接受预览选项和可重放计划。[host.rs](../../../crates/xlfix-wasm/src/host.rs) 通过 [worker.js](../../../packages/sdk/src/worker.js) 在进程内读写。Worker 只提供所需的 WASI 导入，没有文件路径或网络接口。
- [app.js](app.js) 通过 SDK 选文件、预览、确认、取消和生成下载。部署验证页时只需该 HTML，勿托管整个仓库。

## 复测

公开 CI 使用合成工作簿，无需 Excel 或私有样本。在构建后运行下列命令。

```powershell
py -m pip install playwright==1.60.0 psutil==7.2.2
py -m playwright install chromium
$lab = "tools/experiments/wasm"
py -B "$lab/smoke.py"
```

[smoke.py](smoke.py) 在断网 Chromium 中检查页面下载和 SDK。它对比原生能力声明、动作 ID、计划、输出和六类输入错误，并覆盖规则目录、进度、复用分析、多次预览、非法选择、重复或篡改动作、错误指纹、取消及释放。

全量测试需要可信的 `.local/baselines/v0.1/`。下列命令还会用 v0.1 对 15 份原件生成自定义计划，核对两个平台的目标筛选、名称或视图选项，向浏览器传入冻结引擎的计划，核对实际动作和副本字节。旧计划原样提交，比较诊断和执行结果时只转换冻结基线中的目标名与策略目标顺序。测试还会先省略有损动作的确认 ID，检查引擎拒绝执行后能在同一会话重试。

```powershell
py -B tools/check_baseline.py
py -B "$lab/smoke.py" --samples
py -B "$lab/verify.py" --folder .local/runs/wasm-all --keep
py -B "$lab/controls.py"
py -B "$lab/verify.py" --quick --samples 8 13 14 15 --rounds 3 --folder .local/runs/wasm-memory
# 本机安装了 Edge 时
py -B "$lab/verify.py" --channel msedge --quick --samples 1 5 12 8 13 14 15 --folder .local/runs/wasm-edge
# 仅用可信副本在独立的 Windows Excel 实例中验证
./tools/verify.ps1 -dir .local/runs/wasm-all/fast-optimize
```

每次选择新的 `--folder`。默认保留 CSV，工作簿只在临时目录存在。`--keep` 额外保留副本供 Excel 验证，限单轮。全量会验证 30 次默认压缩流程和 13 次替代压缩流程。`--quick` 只运行默认优化。完整诊断与冻结 CLI 现场对照，计划、生效动作和下载文件指纹与冻结记录对照。解压差异须逐部件检查。替代压缩导致的回退只有在输出等于原件、动作清空、回退前体积确实增大且差异严格限于预期外链部件时才通过检查。

[controls.py](controls.py) 覆盖输入上限、损坏输入、诊断与执行取消、存储耗尽、输入更改、重复运行和体积回退。测试加载独立 HTML 时直接将浏览器上下文设为离线。另用 Playwright 在模拟 HTTPS 源上提供唯一的文档请求，拦截其余网络请求，检查页面与 Worker 的行为。模拟源无需部署或上传文件。
