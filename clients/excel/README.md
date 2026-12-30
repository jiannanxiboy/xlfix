# bg 0.3.0 · Excel 工作簿修复

适用于 Windows x64 和 64 位桌面 Excel。安装 [Microsoft Edge WebView2 运行时](https://developer.microsoft.com/microsoft-edge/webview2/) 后即可离线运行。独立 EXE 无需安装 Excel。此包是未签名的本地试用版，处理可信的 XLSX 和 Excel 97–2003 XLS（BIFF8）。

## 先试用

把 ZIP 完整解压到固定的本机目录，双击 `xlfix_desktop.exe` 即可试用。它和 Excel 启动的修复窗口是同一程序。试用不修改现有插件注册。界面与 Web 0.6.0 共享 Vue 源码，文件交给本地 Rust 引擎处理。

## 安装、升级与回滚

使用 PowerShell 7 x64。安装前保存工作，正常退出 Excel 和修复窗口。**已安装 0.2.x 时，先在旧版目录执行下面的卸载命令。** 确认三项 `Registered` 均为 `False`，保留旧目录方便回滚。

```powershell
./addin.ps1 -Action Unregister
./addin.ps1 -Action Status
```

在要使用的版本目录执行注册命令。确认三项均为 `True` 后，启动 Excel，选择 **bg → 打开 bg**。

```powershell
./addin.ps1 -Action Register
./addin.ps1 -Action Status
```

注册只涉及当前用户的 COM 类、ProgID 和 Excel 加载项。注册表仍指向其他目录时脚本会停止。回滚时先在新版目录卸载，再在旧目录重新注册。组织策略禁止未签名加载项或 Office 启动子进程时，请保留原有策略，改用独立窗口。

## 如何使用

1. **选择文件**或把一份工作簿拖进窗口。无需提前打开工作簿。选择磁盘文件时，尚未保存的编辑不会纳入诊断。启动按钮不会保存、读取或导出当前工作簿。
2. **核对处理方案**。建议修复、建议优化默认勾选，可选清理默认关闭。可按组、规则、工作表或对象调整，范围取决于引擎提供的明细。点风险图标、数量或箭头打开明细，点“完成”应用，取消或按 Esc 放弃草稿。
3. **性能诊断**和**查看占用**复用网页报告。查看报告或跳回相关处理项不会重选方案。体积明细按压缩后字节估算，部分格式或缺少证据时没有这一入口。
4. **生成副本**。点“生成副本”即确认执行所有勾选项，直接进入系统另存框。未选择任何操作时可生成原样副本。选择同格式的新文件名，取消另存或已有同名文件时保留勾选。程序不覆盖原件或其他文件，不修改 Excel 中打开的工作簿。
5. **核对结果**。可以打开所在文件夹、查看实际执行的操作或处理下一份文件。仅优化导致文件增大时可能回退为原始字节，修复副本可能变大。请在 Excel 中验证内容、格式和相对链接。未发现候选不保证文件完好。
6. **取消与日志**。扫描和写入时可以取消，正在执行的计算或磁盘同步可能需要等待。进入最终提交后以实际结果为准。帮助里可查看本次处理日志。自动复制不可用时，选中日志后按 Ctrl+C。返回首页或切换工作簿会清空当前记录。

## 运行与数据边界

- 使用系统原生文件选择框、另存框和轻量首屏。选择框显示后才开始加载本地 WebView2 页面。帮助、调整窗口大小、拖入文件或直接传入工作簿也会启动页面。页面内嵌在程序中，无需运行网页服务器或联网下载应用。运行时使用 `%LOCALAPPDATA%\xlfix\ExcelWebView2` 管理本机浏览器数据。
- Ribbon 只提供一个入口。`COMAddIn.Object` 的 `InspectExternal`、`InspectSaved` 和 `InspectSnapshot` 仍然保留。后两者分别读取活动工作簿的已保存文件和 Excel 通过 `SaveCopyAs` 导出的当前编辑快照。窗口会标明来源。读取已保存文件时会提示是否遗漏未保存的编辑。
- Excel 通过一条限长的匿名管道交付输入，命令行不含文件名。快照用 `%LOCALAPPDATA%\xlfix\Snapshots` 下的随机名，相关句柄全部关闭后由系统删除。Excel 在导出期间会同步等待，导出阶段无法由窗口取消。若在系统接管临时文件之前异常退出，可能留下快照。
- 工作簿、诊断结果和日志只在本机处理。应用在写入前验证内容指纹、Windows 文件身份、时间与大小，在目标目录暂存并同步，最后拒绝覆盖式发布。请避免同时修改原件，并留意自行选择的同步盘、系统文件对话框和其他加载项。
- 不支持加密、签名、含宏或 XLSB 文件。当前工作簿入口拒绝受保护视图。进程隔离不构成恶意文件沙箱。尚未覆盖全部共同编辑、自动保存、网络盘、x86、ARM64 和企业部署场景。
- 包内有 Rust 和前端第三方声明、`desktop.json` 构建信息及主要文件的 `SHA256.txt`。同批次的 `xlfix-web.json` 和 `desktop.json` 应有相同的 `ui_source_sha256` 与 `style_sha256`。公开发布前需要签名并完成目标环境与依赖许可验收。

## 源码构建和复测

在仓库的 `clients/excel` 下使用 Rust stable x86_64-pc-windows-msvc、MSVC、Windows SDK、Node 22、Python 3.11+ 和 PowerShell 7.3+。默认调用 `py`，可用 `$env:XLFIX_PYTHON` 指定解释器。

```powershell
py -m pip install playwright==1.60.0 Pillow==12.2.0
py -m playwright install chromium
npm ci --prefix ../web --ignore-scripts --no-audit --no-fund
./build.ps1 -Check
./package.ps1
```

`build.ps1` 执行类型检查和发布构建，首次缺少 `node_modules` 时安装锁定依赖。`-Check` 加入格式、Clippy、Rust 测试和两种窗口尺寸的页面回归。常规产物在 `target/release`，桌面构建不需要 WASM 工具链。`package.ps1` 默认在仓库 `dist` 创建版本化 ZIP，若已存在请另给 `-Output`。架构与修改入口见仓库 `docs/excel-ui.md`。

在有桌面 Excel 的机器上，优先使用隔离验证。它从指定目录直接加载真实 DLL，在 PowerShell 的 STA 内模拟加载项容器，连接单独创建的空 Excel 实例。全过程保留现有注册，不检查 Ribbon 自动加载。`-Export` 需要私有样本 1，会自动操作本次启动的文件框并校验输出。

```powershell
pwsh -STA -File ./smoke.ps1 -Isolated -Export
pwsh -STA -File ./smoke.ps1 -Isolated -Export -InstalledDir ../../dist/bg-excel-0.3.0-win-x64
cargo test -p xlfix-desktop --release --locked -- --ignored --nocapture
```

最后一条需要本地 `sample/` 与已核验的 `repaired/`。需要验收 Ribbon 时，在**已注册到待验目录**的测试机运行以下命令。若省略 `-InstalledDir` 且未指定 `-Isolated`，脚本会尝试临时注册源码构建并在退出时注销，仅适用于没有现有注册的环境。

```powershell
./smoke.ps1 -InstalledDir ../../dist/bg-excel-0.3.0-win-x64 -Ribbon -Export
```
