# Web 文档体积分析实测

2026-12-29　[使用说明](../../clients/web/README.md#性能诊断) · [四轮计时](performance-size-times.csv) · [补充复测](performance-size-recheck.csv) · [读取对照](performance-size-parity.csv)

15 份本机原件各跑 4 轮。60 组配对从选择文件到处理方案可用的累计用时由 109.7484 秒变为 109.8479 秒，增加 **0.09%**。首次打开性能诊断的中位数由 4.4 毫秒变为 5.0 毫秒。前者包含 Worker 启动、校验、分析、预览和首次布局，后者包含诊断卡片和体积摘要，不包含用户展开明细的时间。

## 每份文件的诊断耗时中位数

| 样本 | 原版 ms | 新版 ms | 变化 ms | 相对变化 |
|---|---:|---:|---:|---:|
| 1 | 68.25 | 73.15 | +4.90 | +7.18% |
| 2 | 64.05 | 77.25 | +13.20 | +20.61% |
| 3 | 81.15 | 89.00 | +7.85 | +9.67% |
| 4 | 70.80 | 64.60 | -6.20 | -8.76% |
| 5 | 43.90 | 41.40 | -2.50 | -5.69% |
| 6 | 52.15 | 57.15 | +5.00 | +9.59% |
| 7 | 2045.30 | 1952.20 | -93.10 | -4.55% |
| 8 | 6136.85 | 6609.60 | +472.75 | +7.70% |
| 9 | 213.20 | 211.85 | -1.35 | -0.63% |
| 10 | 579.20 | 530.00 | -49.20 | -8.49% |
| 11 | 1717.00 | 1738.45 | +21.45 | +1.25% |
| 12 | 52.00 | 50.20 | -1.80 | -3.46% |
| 13 | 7591.00 | 7328.35 | -262.65 | -3.46% |
| 14 | 5702.60 | 5544.85 | -157.75 | -2.77% |
| 15 | 3032.35 | 2903.85 | -128.50 | -4.24% |

另对绝对增幅最大的 8 号和相对增幅最大的 2 号各加测 4 轮。8 号由 5255.45 毫秒变为 5370.90 毫秒，增加 2.20%。2 号由 61.85 毫秒变为 58.65 毫秒，减少 5.17%。补测单独报告，未替换首轮数据。不同批次有波动，不能据此推断其他工作簿的固定开销。

## 验证方法

- 原版 `0f5d83a0edb1`，新版 `330f207b3d19`。均使用断网 Chromium 148.0.7778.96，1360 × 900 视口。核对 HTML 清单和原件指纹，预热后逐轮交换新旧版顺序，每个样本两版各先跑两次。
- 读取对照单独运行，比较原始报告、处理方案、预览选择、输入读取次数及字节数。13 份 XLSX 另用 Python ZIP 目录逐项核对压缩大小。两份 XLS 沿用原流程。7 号的嵌入对象合计 56.52 MiB，10 号的图片合计 14.55 MiB。
- [浏览器回归](../../clients/web/test_performance.py)覆盖 15 份原件和 15 份副本、两种视图跨页合计、风险等级、处理项跳转及选择保留。默认生成的副本与既有清单逐字节一致。7 号与 15 号另验证改选后的执行结果。

## 统计边界

[预检](../../crates/xlfix-core/src/client/guard.rs)向可选采集器传递压缩字节数，不为体积分析重新打开或解压文件。[归属识别](../../crates/xlfix-core/src/client/performance/storage.rs)沿用工作簿的工作表关系，在同一次校验中读取小型关系和绘图 XML。单部件上限 1 MiB，两类数据分别累计最多 2 MiB，最多保留 8192 条相关内部关系。归属信息不完整时保留压缩大小，将不能确认专属的资源归到公共项。位置缺失时不推测地址。

在项目根目录保留改动前的 HTML 与同名 JSON 清单，构建新版后执行以下命令。

```powershell
$before = 'target/web-size-review/before/xlfix-web.html'
py -B clients/web/measure_performance.py --baseline $before --rounds 4 --out target/web-size-review/pairs.csv
py -B clients/web/measure_performance.py --baseline $before --rounds 4 --only 2 8 --out target/web-size-review/recheck.csv
py -B clients/web/measure_performance.py --baseline $before --compare --out target/web-size-review/parity-final.csv
py -B clients/web/test_performance.py --copies --changes
```
