# 第六阶段｜按表选择 XLS 分页预览优化

2026-12-16 · [第五阶段实验](phase5-results.md) · [台账 K](ledger.md) · [使用说明](../../../README.md)

本阶段只实现样本 12 的 OTHER 方案。第 3 张表仍以 90% 的缩放比例显示分页预览。选中全部候选时，第 4、5、6、8、9、23 张表以普通视图打开。用户可以在计划中保留其中任意几张的原视图。四档默认均不改变视图。

## 诊断、选择和执行

1. [BIFF 扫描](../../../src/biff/views.rs)在已有记录遍历中读取窗口元数据。仅 startup 和 runtime 收集候选，完整诊断也会列出。只处理单窗口、单选、普通工作表子流与标签次序一致的 BIFF8 布局。按 [BoundSheet8](https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-xls/b9ec509a-235d-424e-871d-f8e721106501) 的偏移核对实际 BOF，排除隐藏表，通过 [WsBool](https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-xls/ccbd73f9-ff1d-4069-be31-13d16c074ec4) 排除对话表。
2. 以 [Window1](https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-xls/5e7b0663-0af0-4ff5-83fb-b3c42a7ed54f) 的 itabCur、ctabSel 和 [Window2](https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-xls/80576ec8-e7f0-4c99-90a7-d850587bc97b) 的 fSelected、fPaged 交叉确认活动表。遇到重复或缺失窗口记录、活动状态冲突、[页面布局视图](https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-xls/9aaa4e93-a6c2-4de1-b1bd-3c87e9affa5c)等不符合当前规则的结构时，整簿不生成视图候选。已有打开修复独立生效。
3. [计划](../../../src/lib.rs)将可选候选放入诊断的 `optional` 数组。默认 `plan` 不选中它们，`plan_with` 允许逐项选择。[CLI](../../../src/main.rs) 的 plan 和 repair 接受 `--include normal-view`。apply 按源文件指纹和档位重新诊断，校验每个动作的完整内容，拒绝重复和伪造。计划只保存对象标识，不接受外部提供的字节偏移。
4. [执行](../../../src/biff.rs)复用现有文件复制与 Workbook 流，按表清除 Window2 高字节的 0x08，仅对选中项发送 normal-view 进度。sst-runs 也按计划独立执行。若手工删去打开必需的 sst-runs，即使视图变更成功，原样本仍可能打不开。引擎不调用 Excel，不增加重算、导出、事后统计或内容校验。

## 真实样本验证

[默认回归](../measurements/phase6/regression.csv)将 12 份原件的四档计划和实际输出 SHA-256 与第四阶段记录比对，48 组均一致。诊断只有样本 12 新增了 6 个可选项。原始样本和第四阶段副本指纹均未变化。

对比样本 12 的默认 startup 与 选中六表的输出，文件均为 1,703,936 字节，只有 6 个字节各变更一位。以下为文件起点计数的零基偏移，仅用于本例复核。实际引擎按记录计算流内位置。

| 工作表序号 | 4 | 5 | 6 | 8 | 9 | 23 |
|---|---:|---:|---:|---:|---:|---:|
| 文件偏移 | 1,076,916 | 1,089,367 | 1,102,785 | 1,117,085 | 1,136,655 | 1,689,239 |

`plan` 加 `apply`、直接 `repair` 及当时的可选优化副本三者的公开记录编号均为 `013e1ba8a163f9d7ddd391f8052b300f5cfc44865d6a4ee8f9d29e97d7bf8aa6`。现行默认输出不含此可选动作。

[引擎计时](../measurements/phase6/engine.csv)在同一台机器上轮换执行 3 组 release 命令，预热后每组 11 次。含进程启动的中位耗时依次为第四阶段 15.479 ms、本阶段默认 15.386 ms、选中六表 15.343 ms。组间差异很小，不能说明引擎本身变快。选中六表的最长相邻事件间隔为 4 ms。

## Excel 验证

本机 Excel 16.0 Build 20625，禁用宏、事件和链接更新。B 为默认版，OTHER 为选中六表版。各 4 轮，逐轮交替先后顺序，单位为毫秒。所有保存均使用独立副本。

| Excel 环节 | B 中位数 | OTHER 中位数 | 下降 |
|---|---:|---:|---:|
| [新建实例后首次只读打开](../measurements/phase6/first.csv) | 1,687 | 1,239.5 | 26.5% |
| [预热后打开可写副本](../measurements/phase6/roundtrip.csv) | 876.5 | 319.5 | 63.5% |
| 保存 | 732.5 | 114 | 84.4% |
| 保存后只读重开 | 900 | 309 | 65.7% |

首次打开计时不含 Excel 进程启动。首次组在打开计时后另做完整重算，依次访问 7 张表，再访问并恢复分页预览，不保存。最后一次访问与恢复在 B 耗时 28 ms，OTHER 耗时 693 ms。需要立即将各表全部切回预览的用户，保留默认方案更合适。预热组先打开一次 B，后续各可写副本不主动完整重算，标记未保存后调用 Save 再重开。

- [内容核对](../measurements/phase6/compare.csv)在手动模式下按 UsedRange 对比 23 张表共 94,918 个位置，范围、Value2、Formula、各表缩放均相同。保存后重开均保留第 3 张活动表及预期视图。
- [导出版式](../measurements/phase6/pages.csv)在独立实例中分别选择 Microsoft Print to PDF 和 OneNote (Desktop) 两种虚拟驱动。用 Excel [ExportAsFixedFormat](https://learn.microsoft.com/en-us/office/vba/api/excel.worksheet.exportasfixedformat) 对两版文件及首轮重存件分别导出 7 张表，保留打印区域。每个驱动每组 11 页，共 88 页。使用 Poppler 以 144 dpi 渲染。各驱动内的页数、尺寸和解码后 RGB 像素摘要均与对应的 B 一致。未向打印机或 OneNote 发送内容。未覆盖实体设备、其他 Excel 版本或打印机长期配置。第五阶段发现的重存后 Pls 记录差异仍需注意。
- OneNote 组全部导出后，测试实例在退出前切回原打印机时返回错误。该实例已关闭。随后核对 Windows 默认打印机和新建 Excel 实例，均为原来的 Microsoft Print to PDF。第二组正常完成。
- [自动化测试](../../../tests/views.rs)覆盖逐表选择、未选中 SST、动作校验、CLI 重放、幂等性、原件及已修复输入、隐藏表、工作表偏移错位和窗口冲突。全项目 9 项单元测试及 9 项集成测试通过。
