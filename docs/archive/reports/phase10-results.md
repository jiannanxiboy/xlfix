# 第十阶段 · 可选列样式继承

2026-12-16。将[第九阶段](phase9-results.md)的 COL 方案接入 Rust 离线引擎。仅 runtime 支持 `--include column-style`。四档默认行为不变。当时的可选优化副本已清理。复现见 [列样式使用说明](../../rules.md#column-style)，当前默认输出保留原输入格式。

**适用边界**　样本 15 第 5 张表的 N868:IS64689 改用列默认样式，减少 15,317,280 个空单元格记录。原使用区域、A:M、前 867 行及完整末行均保留。第 64,691 行起，N:IS 列新增输入从 12 磅变为 11 磅，还会改变对应的主题字体属性和样式名。若未来需要往下扩展这一区域并保留原格式，请不要勾选此动作。

## 检测与执行

1. **诊断**　[扫描器](../../../src/xml/columns.rs)只在完整检查中启用，限于不需要名称保护、无畸形名称表达式且未命中其他默认修复的 XLSX。仅检查解压后超过 128 MiB 的表。依据工作簿 cellXfs 中匹配样本结构的三种 XF 描述取得索引，未写死 305、1065、1070 这三个单元格样式编号。当前匹配仍要求特定的字体、基础样式引用和 XML 写法。样式部件、表头、单行或表尾超过 1 MiB 时跳过该候选。布局限制为 A1:IS 及可拆分的 N:IV 列定义，核对列次序、筛选范围与合并区等。其他结构保持原处理。
2. **判定范围**　逐行检查 253 个位置。所有行 N:IS 必须恰好是连续、同样式、无内容的空单元格。前段 A:M 必须具备对应坐标。末段每行必须逐字节符合完整行模板，包括 H:J 的独立居中格式，重复段至少 128 MiB。A:M 数据或行属性变化会把该行纳入保留前段。N:IS 有缺口、值、公式、不同样式或额外属性则放弃该表。不会以筛选末行推断数据末行。
3. **计划**　[完整诊断和计划](../../../src/lib.rs)在 optional 中列出候选，默认 plan 不选。可按表筛选。[示例计划](../measurements/phase10/plan.json)仅含源文件指纹、档位和用户可见的动作信息。apply 重新诊断并校验选项、档位、对象、数量及影响说明。不接受用计划指定 XML 偏移。未选时，CLI 普通 plan、repair、apply 以及库的 diagnose_for、prepare_for 跳过该扫描。完整 diagnose 和 prepare 会发现该候选。
4. **执行**　重新核对源文件指纹后读取保留前段，将原 N:IV 列定义拆成 N:IS 和 IT:IV，后者沿用原样式。根据已经逐字节验证的模板写出重复段 A:M 及完整末行，再接上原表尾。无需把整表留在内存中或二次解压完整工作表。其他部件复用原压缩数据。column-scan 和 column-prefix 分别反馈扫描及读取前段的解压字节数，column-style 反馈 63,822 行的写入进度。仍按同步成功后发布的路径输出。

## 离线性能与回归

Windows release，五轮交替执行，每个进程置于 128 MiB 提交内存限制下。墙钟包含进程启动、诊断、指纹复核、写入和同步。apply 不含另一次 plan 命令。[逐轮记录](../measurements/phase10/bench.csv)

| 模式 | 耗时中位数 ms | 峰值提交内存 MiB | 最长事件间隔 ms |
|---|---:|---:|---:|
| 默认 runtime 复制 | 110.73 | 3.33 | 23 |
| 显式选中后直接 repair | 431.67 | 3.82 | 8 |
| apply 重放选中计划 | 431.91 | 3.81 | 9 |

- 各次选中输出 SHA-256 一致，原件为 58,222,559 字节，正式输出 19,060,597 字节。全部 288 个部件解压后与第九阶段 COL 实验包逐字节一致。实验包为 13,462,983 字节，使用了不同的压缩级别并重新压缩了所有部件。
- 与改动前程序逐份比较，完整诊断仅样本 15 新增一条可选项。[15 份样本的 60 组默认计划和输出摘要](../measurements/phase10/regression.csv)完全一致。样本 12 的 normal-view 仍与第六阶段归档一致。在样本 8、13 上显式请求不适用的 column-style，也得到原 runtime 输出。
- 27 项常规测试通过。另行运行[高密度测试](../logs/phase10/dense.log)通过。覆盖错误档位、伪造数量、删除计划动作、跳过扫描、行号位数变化、坐标缺口、格式差异、数据和公式等。格式化及 Clippy 检查通过。

## 本机 Excel

Excel 16.0 Build 20625，三轮交替以独立实例只读打开，不刷新外链，禁用宏和事件，未主动触发重算。[六次原始记录](../measurements/phase10/open.csv)

| 文件 | 第一轮 ms | 第二轮 ms | 第三轮 ms | 中位数 ms |
|---|---:|---:|---:|---:|
| 原始样本 | 13,449 | 13,494 | 13,657 | 13,494 |
| 正式输出 | 6,644 | 6,610 | 6,668 | 6,644 |

本机打开中位数降低 50.8%。两组第 5 张表均为 A1:IS64690，筛选 A2:M856，17 个公式、2 条批注。另在临时副本执行[输入及保存实验](../measurements/phase10/summary.csv)，10 个输入均能重开读回。检查原有 136 个非空单元格的地址和内容，与第九阶段 Excel 重存的 BASE 一致。74 条位置及区域格式记录与[第九阶段 COL](../measurements/phase9/comparison.csv)一致。未输入及输入后另存分别为 2,390、2,359 ms，输入后重开为 7,512 ms，各一次。

[布局复测](../measurements/phase10/geometry.csv)显示重存前后行高仍为 14.25 磅，三行文字自动增至 40.5 磅，IT868 仍为 12 磅，N64691 为 11 磅。没有测试实际打印或刷新外部链接。上述检查、计数和摘要对比仅用于开发验证。

## 复现

使用仓库根目录下的 PowerShell。先按[使用说明](../../../README.md)执行 plan、apply 或 repair。下列开发脚本使用 64 位 Windows Python。check_columns.py 需要第九阶段生成的 .local/runs/phase9/probes/COL.xlsx。缺少实验目录时先运行 `py tools/experiments/phase09/phase9_prepare.py`。

```powershell
cargo build --release --locked
cargo test --release --locked --features sample-tests
cargo clippy --release --locked --all-targets -- -D warnings
py tools/check_columns.py
py tools/check_large.py --dense
```
