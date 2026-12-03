# ESP-Mosaico 开发与验证

CoreBoard V1.2.1 已通过 USB-C 接管及拔插回退、睡眠唤醒、显示、叫声和触摸的真机验收。验收固件为 `6d208cf`。在这台设备上，从 Vibe Mode 0.3.0 的「我的 IDEA → red_green_6d208cf → 运行」可重新打开，本地编号为 `d84da7`。[保存与重开记录](#2026-11-12-新版保存与重新打开)

同一启动连续采集 4 小时 32 分钟，共 273 个样本。三个可比状态组均未出现持续的内存下降。[分组数据与验收范围](#2026-11-12-内存趋势验收)

部分宠物动作仍有像素拉伸和轮廓抖动，已单独记录并暂缓处理。[动效问题 #20](https://github.com/yangzhyo/red-green/issues/20)

## 固定依赖

- ESP-IDF 6.2-dev：`0e6b480f858c69862ffb6001d96e9eef74599a6e`，递归初始化官方子模块。
- 官方 BSP：`716fc7bca30ed9c61166a0343bf6f5f995b5131f`，包含 BSP 相邻的 SPI NAND 组件。
- TinyUSB / LVGL 及传递依赖由 `firmware/mosaico/dependencies.lock` 固定。
- cJSON v1.7.19 在仓库保留原始 MIT 许可；主机测试与设备共用解析实现。

首次拉取执行 `git submodule update --init --recursive` 获取固定 BSP。在锁定 SDK 目录运行 `./install.sh esp32s31`，再设置 `RED_GREEN_IDF_PATH`、`IDF_TOOLS_PATH`：

```sh
bash scripts/mosaico-env.sh --preview set-target esp32s31
bash scripts/mosaico-env.sh build
sh firmware/mosaico/tests/run.sh
```

`sdkconfig.defaults` 中的串口是业务 CDC，日志使用 UART；不得将业务 CDC 同时用于 console 或开发工具。桌面自动发现 Espressif VID 下产品名为 `red-green Mosaico` 的设备，并进一步校验应用、资源、硬件与启动代次。

`RED_GREEN_MOSAICO_PORT` 仅用于显式指定测试 PTY 或诊断端口，正常运行无需设置。

## 资源与真实界面预览

三套精灵、六种状态的全部 26 帧和 CSS 动作由 `node scripts/gen-mosaico-assets.mjs` 导出；12 段现有 WAV 离线转成 48 kHz / PCM16 / 双声道。字体、源资产和转换结果共同参与 SHA256 握手，资源不匹配不接管。

固定气泡采用 32 px 预置彩色图片：💤、🚩❗、💥、👋💬、✨，运行中仍显示动词。图形来自 Twemoji（CC BY 4.0），[来源、许可与重建说明](../firmware/mosaico/assets/twemoji/README.md)随仓库保留。先在 `app/` 执行 `pnpm install --frozen-lockfile`，再导出资源；不依赖设备的 emoji 字体。更新图片资源后必须配套重建桌面应用和固件。

字体使用 Noto Sans CJK SC（SIL OFL，许可保留在生成目录），固定文案另有 16 px 子集；20/28 px、1 bit，覆盖字体中 U+0020–FFFF 的可用字形。执行 `cd app && pnpm install --frozen-lockfile` 后，`bash scripts/gen-mosaico-fonts.sh` 可从校验 SHA256 的固定上游提交重建。**超出字集的项目名会拒绝设备快照并回退电脑**，不显示方框。字体约 5.3 MiB，含彩色气泡的完整应用约 6.97 MiB；实物应用槽位为 7 MiB，构建使用已核对的布局检查容量。

原生预览运行与固件相同的 LVGL 界面代码，支持检查中文长名称和五行总览；不模拟物理屏幕、codec 或 USB：

```sh
cmake -S firmware/mosaico/tests/preview -B /tmp/rg-preview -G Ninja
cmake --build /tmp/rg-preview -j 8
/tmp/rg-preview/preview firmware/mosaico/tests/preview/five.json /tmp/rg-five.ppm 2000
python3 firmware/mosaico/tests/preview/bubbles.py /tmp/rg-preview/preview
python3 firmware/mosaico/tests/preview/metro.py /tmp/rg-preview/preview
ctest --test-dir /tmp/rg-preview --output-on-failure
```

需先通过固件配置取得锁定的 LVGL 依赖。`sh firmware/mosaico/tests/run.sh` 在主机使用 ASan/UBSan 验证授权期限、去重、过期、帧上限与轮播公平性。`node --test app/tests/*.test.js` 验证资源可重跑及设备用量投影。

气泡回归在真实 LVGL 中切换六种状态，检查三套皮肤下的颜色、可辨认尺寸、状态切换与运行中文字；[渲染预览](images/mosaico-bubbles-lvgl.png)。这次修复保留原宠物动效，已更新到 CoreBoard V1.2.1 与电脑常驻应用，用户确认符号清楚、颜色正常且没有遮挡。

2026-11-11 气泡修复实机验收：写入前备份当前应用与前方保护区域，并与设备摘要核对；仅更新 `main_app`，写后应用校验通过，前方启动器/分区表/Vibe/NVS 与后方资源区摘要均未变化。新资源版本为 `d2db1f1e250060c389545f36886699c9d563e80570fe2e7cc33cacb32ff641e3`，设备显示与音频健康通过。六状态每项显示 6 秒、连续两轮，12 个快照版本和 148 次健康续期通过；用户确认五组图形与运行中文字显示正常。检查结束后已恢复 LaunchAgent、真实会话和账号用量，设备重新接管；原宠物动效保持不变。

设备授权到期或显示/音频无进展时，高优先级任务关闭功放并切回等待画面；显示锁无法取得则拉低屏幕复位并重启。该软件路径已编译和模拟验证，硬故障下物理屏幕/声音的实际截止时间待真机测量。

Claude 的 `updated_at` 表示数值最后变化时间，设备显示“数值更新于 …”；没有可信 `resets_at` 时显示未知，到重置时刻后标为过期。Codex 继续使用成功快照 120 秒时效。

## Metro 界面与空闲熄屏（#22）

新版沿用“主角＋总览”黄金分栏，底色为纯黑，用量改为两条进度条，右侧保留五行固定色块。在验收固件 `6d208cf` 中，主角色块的背景和文字每 3 秒闪烁一次，先淡出 0.5 秒，再淡入 0.5 秒，随后常亮 2 秒。其它行保持显示。顶底文字内收 65 px，按保守 R96、内缩 8 px 的轮廓检查；这不是厂商标注的圆角半径。原宠物动作和彩色气泡保持不变；按用户实机反馈，气泡容器透明，取消白色底板与尾巴，运行中文字使用浅色。

主角与色块同步（#25）：每只停留 6 秒，完整走完两个 3 秒周期后切换，调度与透明度共用同一起点。普通快照、状态与用量更新不重启周期；待处理状态和叫声即时更新，主角优先选择等当前轮次结束。每四次选择保留一次全体公平轮播；多会话不连续两轮选中同一只，单会话继续闪烁。当前会话删除或授权失效立即清理。超过五个时，总览页跟随主角，保证对应色块可见；用量仍独立每 8 秒轮播。固件 `6d0265e` 的原生 LVGL 检查覆盖了两个完整周期、频繁快照和跨页切换，用户在设备上确认了先闪再停留的顺序。后续固件 `6d208cf` 将宠物和色块的淡入淡出同步，实际切换发生在该轮开始后 0.5 秒。

用户已确认：所有会话连续 idle 30 秒后关闭面板，触摸可亮屏至最后一次触摸后 30 秒。持续按住会续时；重复空闲快照和用量更新不续时。所有分页参与判断，任一非 idle（含待确认、轮到你、已完成、异常）自动唤醒并保持亮屏，无会话也视为空闲。

只关闭 CO5300 的 Display On/Off，不执行 Sleep In 或 MCU 深睡。暂停显示刷新并禁止滚动标签请求新帧，USB、授权、触摸轮询继续工作，熄屏期间仍由设备接管；恢复时先提交最新完整帧，再点亮面板。失联后触摸只显示等待连接，不显示旧会话。亮屏健康需要实际画面提交，另在官方 panel draw_bitmap 接口锁存底层写屏错误，避免 adapter 的空完成事件掩盖失败；熄屏健康需要关闭面板成功且 UI 计时器继续进展，面板控制失败仍走既有故障回退。

原生 LVGL 已覆盖计时、重复快照、长按/重复触摸、跨页活动、授权撤销、无会话、面板开关失败、没有实际重绘的健康超时。用户已确认新 Metro 布局及圆角文字正常、全空闲约 30 秒熄屏、触摸唤醒且 30 秒后再次熄屏、第六个运行会话自动唤醒并保持显示，以及熄屏失去授权后触摸只见等待连接；检查期间 750 次健康续期、4 个快照版本通过且设备启动代次未变化。透明气泡修正已通过真实 LVGL 回归并写入最终固件；用户确认白底与尾巴已消失，符号/文字清楚、其他界面正常。常驻应用已恢复真实会话和用量。

此前 Metro/透明气泡验收固件为 `23ea7a0`，7,310,176 / 7,340,032 字节，SHA256 为 `0de499b8218405553bc242f1ad99776659317239ea9a5c054ea9d984492dedf2`；配套资源版本为 `cc283b9c09fd209d75ede06b6d4fb2ec0f4725ccccded7635b3fd98e4145a5cf`。两次更新均先备份当前应用及保护区域，写后应用摘要通过，前后保护区域保持不变。用户随后确认持续日常使用超过两小时未见异常，此项按真实使用稳定性验收通过；没有据此声称已完成持续内存测量。

[最终 Metro 原生渲染预览](images/mosaico-metro-lvgl.png)。

## 本地 Idea 保存与切换（#23）

2026-11-11 已在这台 CoreBoard V1.2.1、Vibe Mode 0.3.0 上完成「保存当前开发版」及从保存条目重新启动的实机验证。无需上传社区或等待审核。实际入口如下：

1. 保持 USB 连接，单击 POWER 关机；按住 **AI** 键、单击 POWER 开机，看到 Vibe Mode 后松开 AI。此时电脑自动恢复宠物与用量表。
2. 进入「开发 → 保存当前开发版」，确认名称后点键盘 GO，等待完成；本机命名输入仅支持 ASCII、最多 32 个字符。
3. 在「我的 IDEA」选择保存条目，点「运行」，保持供电直到设备重新启动。red-green 与电脑完成应用、资源及显示/音频健康握手后，设备重新接管。

11 月 11 日首次保存时的设备记录如下。次日另存了新版，并删除了此处的旧副本。

| 项目 | 实测值 |
| --- | --- |
| 名称 | `red_green_mosaico` |
| 本地编号 | `dcd1bf`（不是社区六位下载码） |
| 版本 | `23ea7a0` |
| 设备显示大小 | 14,249 KiB，约 13.9 MiB |
| 保存前存储 | 已用 8 / 114 MiB |
| 原有条目 | `望潮 Tide Watcher`，编号 `688018`、版本 `6.18.0`，保存后仍在目录中 |

Vibe 保存了当前应用、分区表和原布局中的 model/font/product_assets 资源分区，因此副本比约 7 MiB 的 red-green 应用本身大。red-green 当前实际使用的宠物、字体、叫声均嵌入应用。此次没有安装其他应用、上传社区、更新 Vibe 或重写分区布局。

验证证据包括保存成功页、保存前后目录、本地条目详情、打开进度、电脑日志恢复 `Preparing → Device`，以及用户确认真实宠物、状态、用量和触摸正常。Vibe 实时身份与已登记设备一致，启动代次为 `6695187665783910469`、`stale=false`。退出后已释放官方 Gateway，正常应用继续管理业务 USB。

应用 SHA256 仍为上节的 `0de499…2dedf2`。按官方保存算法，用本机已校验应用与此前保持不变的分区表/资源备份重算，得到 release 摘要 `cd1bf709657a3463cbce38c58438db05f21aa4bf55c8b9ad1c52056dd46ccb3a`，对应编号 `dcd1bf`，与设备条目一致。这是本机重算与设备条目的一致性检查，**不是独立导出 NAND 后的逐字节校验**。本轮通过的是保存及同版本打开路径；没有通过安装其他应用来测试 NOR 被覆盖后的完整重装路径。

当前应用独立备份、组件摘要、设备截图及原始日志保存在本机 `~/Library/Application Support/red-green/mosaico-backups/20261111-local-idea/`，不提交设备原始数据。后续更新 red-green 固件后，需要再次保存才能保留新版本；旧条目代表此次保存的版本。只进入 Vibe、不运行其他应用时，松开 AI 正常关机再开机也可返回当前应用；切换过其他应用后，应从「我的 IDEA」打开已保存的 red-green。

### 2026-11-12 新版保存与重新打开

内存趋势验收后，已通过同一台设备的 Vibe Mode 0.3.0「保存当前开发版」另存当前 `6d208cf`，没有重新构建固件。保存前存储为 22 / 114 MiB，保存后目录中有三个条目：

| 条目 | 本地编号 | 版本 | 状态 |
| --- | --- | --- | --- |
| `red_green_6d208cf` | `d84da7` | `6d208cf` | 新副本，14,251 KiB，已重新打开 |
| `red_green_mosaico` | `dcd1bf` | `23ea7a0` | 保存时保留；随后按用户要求删除，见下文 |
| 望潮 Tide Watcher | `688018` | `6.18.0` | 原应用保留 |

保存成功页、三个条目的详情和打开进度均已留存。Vibe 实时启动编号为 `8751591401586485268`，身份匹配且 `stale=false`。应用 SHA256 仍为 `3fb0d4c4837bf21e6e9268ddbc5359d0cff171535cf06a98b25794d2d80b7a10`；用此前已验证的应用、分区表及资源备份按官方算法重算 release 为 `84da73bef60b9c8bdb80bd4c576fc69da27121c9018efdab00c193120433814a`，对应 `d84da7`，与设备一致。此项仍不是独立导出 NAND 的逐字节校验，也没有通过安装其他应用来覆盖测试完整恢复路径。

从新条目点击「运行」后，正常业务 USB 与 `Preparing → Device` 恢复；用户确认“显示和触摸都正常”，真实宠物、状态、用量和淡入淡出通过。新启动 `1c2904d083b4-2ab1bdadb40cc1d7` 在 uptime 60,157 ms 发出六会话活动亮屏样本，固件标记仍为 `6d208cf`，内存采样正常恢复；该启动单独计时，不拼接到之前的长期测试。电脑常驻应用二进制未变化，官方 Gateway 已释放，未上传社区。

本轮应用副本、组件摘要、截图、原始操作日志及 `verification.json` 保存在本机 `~/Library/Application Support/red-green/mosaico-backups/20261112-local-idea-6d208cf/`。今后进入 Vibe 后，选择「我的 IDEA → red_green_6d208cf → 运行」即可打开本次验收版本。

### 2026-11-12 旧本地副本清理

用户明确授权后，在 Vibe Mode 中核对名称、版本和编号，仅删除旧条目 `red_green_mosaico / 23ea7a0 / dcd1bf`。删除完成后的目录剩两个 Idea：新版 `red_green_6d208cf / 6d208cf / d84da7` 和「望潮 / 6.18.0 / 688018」，两者详情均已核对；随后从新版条目启动，业务 USB 与 `Preparing → Device` 恢复，官方 Gateway 已释放。

Mac 上的历史恢复备份未删除，旧应用文件 SHA256 复核仍为 `0de499b8218405553bc242f1ad99776659317239ea9a5c054ea9d984492dedf2`。本轮目标详情、删除确认/结果、保留条目及重新打开截图保存在本机 `~/Library/Application Support/red-green/mosaico-backups/20261112-remove-old-idea/`。

## 每分钟内存观测（#24）

固件在设备接管期间每 60000 ms 将可选 `memory` 对象附在原健康心跳上，熄屏仍采样；没有积压补发。分别记录内部 RAM 与 PSRAM 的当前剩余 `free`、最大连续空闲块 `largest`、历史最低剩余 `minimum`（单位字节），附 `uptime_ms`、固件版本、会话数、全空闲与屏幕开关。样本沿用该帧的启动编号和连接代次；旧主机忽略新增字段，旧固件仍可连接。

电脑只记录当前已验证连接中获准续期的合法样本，重复/倒退、间隔不足一分钟或畸形诊断数据会被忽略，不影响正常授权。USB 线程使用最多 8 条的非阻塞队列，后台线程写入 `~/Library/Logs/red-green-mosaico-memory.jsonl`；满 2 MiB 轮转到同路径加 `.1`，只保留这两份。记录时间为主机接收时刻；写入失败或队列满会丢样，采样断档必须在分析中显式处理。日志不含项目名称、会话内容、账号或用量。

```sh
python3 scripts/mosaico-memory-report.py
python3 scripts/mosaico-memory-report.py --json
# 也可传入指定 JSONL 路径；默认同时读取当前和上一份轮转记录。
```

报告先按启动编号及固件版本分开，再按全空闲、屏幕状态、会话数分组。排除每次观测最初 10 分钟；至少 30 个可比样本且跨度不少于 30 分钟才比较首尾各 5 点中位数。至少四个有效十分钟窗口持续下降时提示进一步定位；历史最低剩余只代表曾有峰值，不参与泄漏判断。间隔超过 90 秒或主机时间倒退标为断档；不足两小时、不连续、无可比样本都会显示，报告不自动宣称零泄漏或验收通过。

这是诊断线索：相同会话数仍可能有不同的字体/内容缓存，持续下降需要进一步追踪分配来源。下节给出验收固件同一次启动的完整趋势。测试可用 `RED_GREEN_MOSAICO_MEMORY_LOG` 指定独立日志路径，避免模拟样本混入真实记录。

### 2026-11-12 内存趋势验收

固件 `6d208cf`、同一次启动 `1c2904d083b4-371dd62ba8d0336f`，在 09:35:11–14:07:43（UTC+8）收到 273 个真实样本，跨度 4 小时 32 分钟；相邻设备采样间隔 60,000–60,503 ms，无断档、无重复或无效记录。此前其他固件或启动的样本没有合并计时。按上述规则排除预热并分组后，满足样本数和时间跨度要求的结果如下；变化为末五点中位数减去首五点中位数，单位字节。

| 可比状态 | 样本数 | 内部 RAM 剩余变化 | 内部 RAM 最大空闲块变化 | PSRAM 剩余／最大空闲块变化 |
| --- | ---: | ---: | ---: | ---: |
| 五会话、活动亮屏 | 53 | +5,956 | 0 | 0 / 0 |
| 五会话、全空闲熄屏 | 151 | -16 | 0 | 0 / 0 |
| 六会话、活动亮屏 | 42 | 0 | 0 | 0 / 0 |

这些分组均未出现报告规则定义的持续下降；五会话熄屏前后仅相差 16 字节，最大空闲块与 PSRAM 保持稳定。本轮日常使用的内存趋势验收通过。三／四会话、六会话熄屏以及短时触摸亮屏组数据不足，不据此扩展结论；此次观察也不是所有负载零泄漏或采样最坏执行时延的证明。

原始样本与机器报告已独立归档在本机 `~/Library/Application Support/red-green/mosaico-backups/20261112-local-idea-6d208cf/` 的 `memory-before-save.jsonl` 和 `memory-before-save-report.json`，后续日志轮转不会覆盖该证据。每分钟采样继续保留，无需移除采样、重新构建或刷机。采样不写设备 Flash；Mac 日志最多保留两份 2 MiB，当前每条约 323 字节，全天运行的逻辑日志写入约 0.46 MB／日（不含文件系统开销）。

## 内存采样与同步轮播联合部署（#24、#25）

2026-11-11 已将固件 `e77466b` 写入 CoreBoard V1.2.1，并安装配套的内存记录版电脑常驻应用。应用为 7,311,280 / 7,340,032 字节，SHA256 `12f818a5abef80ec18397da9933737d9bcc3d1f9c841f16bb2afacd53652e1b7`；资源版本仍为 `cc283b9c09fd209d75ede06b6d4fb2ec0f4725ccccded7635b3fd98e4145a5cf`。对应构建提交的 CI `43002240258` 通过，双轴审查无代码问题。

写前读取当前应用与前方保护区域，并与设备摘要核对；只写 `main_app`，写后独立应用校验通过，前方保护区域及后方资源区摘要保持不变。当前应用/保护区恢复备份、本次固件与验证日志保存在本机 `~/Library/Application Support/red-green/mosaico-backups/20261111-183053-before-focus-memory/`；电脑旧应用也保留在本机应用备份目录。这次部署保留了 Vibe 与 NAND 中的旧副本 `dcd1bf`（固件 `23ea7a0`）。

五个检查会话持续运行后切为全空闲；150 秒检查中收到 293 次健康续期、两个快照版本，启动代次未变化，显示/音频健康通过。设备在 uptime 60,192 ms 发出活动亮屏样本，在 120,550 ms 发出空闲熄屏样本，间隔 60,358 ms，均由真实 Rust 串口循环写入独立检查日志。两份样本的内部 RAM 当前剩余分别为 216,103 / 298,039 字节，PSRAM 均为 2,676,728 字节；不同屏幕状态不可据此推断泄漏或长期稳定性。

检查结束已恢复 LaunchAgent、真实会话与用量，日志恢复 `Preparing → Device`。常驻应用在 uptime 180,672 ms 收到新绑定下三会话的真实样本，并写入 `~/Library/Logs/red-green-mosaico-memory.jsonl`，后续每分钟自动记录。当时的短记录只够检查预热与采集通路。后续固件的长期结果见 [11 月 12 日内存趋势验收](#2026-11-12-内存趋势验收)。当前健康续期验证了采样期间正常运行，没有据此声称测得最坏执行时延。首版两次完整闪烁／6 秒的原生 LVGL 边界验证通过；用户随后指出周期内应先闪再稳定停留，此前 e77466b 的顺序不符合这一要求，后续修正验收见下节。

## 先闪再停留修正验收（#25）

2026-11-11 已更新到 `6d0265e`，每轮为淡出 0.4 秒 → 全隐 0.2 秒 → 淡入 0.4 秒 → 常亮 2 秒，完整重复两次／6 秒后切换下一只。用户实机确认“现在顺序和节奏都对了”。修正已通过真实 LVGL 相位/切换回归、C sanitizer、Rust40/JS13、LVGL电源8/气泡18、双轴审查及代码 CI `43007770139`。

固件仍为 7,311,280 / 7,340,032 字节，SHA256 `79186336b07ec9645a30d3e496cb775609a5a7b6df5bae15a3ac98fe561dc7b5`。写前备份当前 e77466b 应用与保护区域，仅写 main_app；写后独立应用校验通过，前方保护区域及后方资源区摘要不变。本次备份及新镜像位于 `~/Library/Application Support/red-green/mosaico-backups/20261111-190020-before-blink-first/`。电脑应用保持原二进制，设备重启后自动恢复真实会话与用量并进入 Device；Vibe 和本地旧 Idea 仍保留。

常驻内存日志已收到新固件/新启动的真实三会话样本，旧固件 22 个样本保留，报告按两组分开统计。本次重启不计作连续采样；新版 2–4 小时趋势从新启动重新积累。视觉与部署验收通过，不把这次短时正常运行当作长期内存或最坏执行时延结论。

## 安装边界

`partitions.csv` 只用于编译容量校验，不是覆盖实物的授权。首次安装前读取真实板型、现有分区和闪存大小，保存可恢复镜像，核对应用槽位足够大后才能写入应用。禁止全片擦除、改写 eFuse，或直接运行会覆盖 bootloader/partition table 的默认 `idf.py flash`。

现有 Vibe/Iris 与维护分区必须保留。对下述已核对布局，只写 `main_app`：

```sh
# 设备须先进入 ROM 下载模式；PORT 是该设备重新枚举出的端口。
/tmp/rg-flash-tools/bin/python -m esptool --chip esp32s31 --port "$PORT" \
  --before no-reset --after hard-reset write-flash \
  --flash-mode keep --flash-freq keep --flash-size keep \
  0x210000 firmware/mosaico/build/red_green_mosaico.bin
```

先比对备份的 MAC、分区表、Flash 容量与镜像目标；本命令只适用于已核对的 `0x210000` / 7 MiB 槽位。esptool 写后会校验摘要；首次部署还独立复核了应用摘要及写前/写后 `0..0x210000` 的保护区域。原数据分区不在写入范围。ROM 下载模式进入方法：关机，按住 USB-C 左侧 BOOT 键开机后松开；进入 Vibe 则是按住 AI 键开机，两者不同。

恢复原应用时，从原 `flash.bin` 提取 `0x210000..0x910000` 的 7 MiB 为 `main-app.bin`，核对备份摘要后用上面相同的应用地址写回；不要把完整 `flash.bin` 作为应用镜像，也不要全片擦除。备份还保留原启动器、Vibe 和数据，但恢复应用无需改写这些区域。

运行桌面应用后无需配置端口。只有 red-green 握手、资源版本及显示/音频健康都通过才接管；运行 Vibe 或其他应用时仍由电脑呈现。日志在 `~/Library/Logs/red-green.log`，可查看 Preparing / Device / Fallback / Desktop 切换。设备初始化失败时的握手包含 `boot_phase`、复位原因及剩余堆空间，健康标记保持 false。

### 只读备份

`scripts/mosaico-backup.py` 使用 esptool 5.6 的 S31 支持。调用前从官方 Iris 的实时设备清单核对 MAC 和板型；脚本只接受对应 MAC 的 Espressif 维护接口或 ROM 接口。Vibe/原厂应用可按官方 DTR/RTS 时序临时进入 ROM；官方 stub 仅加载到 RAM。

```sh
python3 -m venv /tmp/rg-flash-tools
/tmp/rg-flash-tools/bin/pip install esptool==5.6.0
/tmp/rg-flash-tools/bin/python scripts/mosaico-backup.py \
  --port /dev/cu.usbmodem设备端口 --expected-mac 设备MAC \
  --output "$HOME/Library/Application Support/red-green/mosaico-backups/唯一日期目录"
```

两次完整读取必须逐字节一致，才保存 `flash.bin`、`partition-table.bin` 和含 SHA256 的 `manifest.json`。目录权限 700、文件 600；备份可能包含原设备凭据，留在本机，不提交仓库。脚本不含擦除或写 Flash/eFuse 命令。

2026-11-11 实物确认：ESP32-S31 v0.0、板型 eFuse 0x0102、16 MiB NOR、约 16 MiB PSRAM，Vibe 0.3.0 / Recovery ABI 2。分区表 SHA256 为 `f893e928b43d0e497fa9fb07ea383303ba60a8f4b03f425519f29cb6e97856c3`，与官方 Iris 实时清单一致。`main_app` 位于 `0x210000`、容量 `0x700000`；`0x910000` 之后是原有 model/font/product_assets。模板中的更大应用槽位不适用于这台设备。

### 主机与设备核心集成验证

```sh
cargo build --manifest-path app/src-tauri/Cargo.toml --example mosaico_probe
python3 scripts/mosaico-simulator.py
python3 scripts/mosaico-simulator.py --serve
```

模拟器使用真实 C 协议核心，通过 PTY 连接真实 Rust 串口循环；`--serve` 输出端口，供隔离 Tauri 实例使用。它验证单向丢包、渲染停止、manager 停止、迟到授权、重复 Call 与回退后的会话清理。CI 执行 C 核心 ASan/UBSan 和 PTY 集成测试；SDK 固件编译、实际显示和物理声音仍需单独验收。

本地已验证：Rust 36 项、前端 13 项、设备核心与调度、上述 PTY 场景、固定资源完整重建、LVGL 原生预览，以及 Tauri 实际窗口/afplay 的设备独占和桌面回退。回退恢复当前会话，设备期间删除的会话不会复活。原生预览不代表物理屏幕验收。

**真机验收记录：** 启动阶段的 2 秒任务看门狗过早触发，实测复位原因 6，停在显示初始化；已改为初始化完成后监控高优先级业务看门任务，保留运行时 2 秒保护。设备已进入 running，显示/音频健康通过，剩余堆约 2.9 MB。续期只延长授权，不重复切换界面或争用显示锁。用户已确认五会话画面与中文可读性正常、设备单次叫声且电脑静默；实际拔插能回退与重连，没有补播。用户两次睡眠唤醒测试确认通过且没有补播；切到真实会话后，用户确认项目、状态与账号用量一致。用户随后确认当天持续使用超过两小时未遇异常，日常运行稳定性验收通过。随后也完成了 [#24 的内存趋势验收](#2026-11-12-内存趋势验收)。设备支持已合入 [主分支 PR #39](https://github.com/yangzhyo/red-green/pull/39)。

## 主角同步淡入淡出（#26）

用户验收的 Demo 已进入固件实现：每 6 秒开始一轮，下一主角色块和旧宠物/气泡一起淡出 500 ms；完全隐藏时更换宠物、项目名与状态，再一起淡入 500 ms。两者共用透明度函数，余下 2 秒保持显示；每轮第二次只有色块闪烁。主角图像不再在轮次开始立即跳换，实际身份切换位于轮次的 500 ms 处。

过渡只保存固定长度会话 ID 和时间，不保存旧快照或增加动态内存分配。普通状态更新和重排保持相位，显示内容从最新快照读取；退场对象删除后立即弃用，授权失效/空列表清除过渡，单只宠物首次入场后不每轮消失。首次入场没有退场对象，等待第一秒后半段随色块淡入。现有宠物动作、声音、用量、30 秒熄屏与内存采样保持。

2026-11-11 已刷入 `6d208cf`（代码提交 `6d208cf01a03b515df81c2ab13f1a9a1502310a0`），7,311,920 / 7,340,032 字节，SHA256 `3fb0d4c4837bf21e6e9268ddbc5359d0cff171535cf06a98b25794d2d80b7a10`。资源摘要仍为 `cc283b9c09fd209d75ede06b6d4fb2ec0f4725ccccded7635b3fd98e4145a5cf`。恢复备份位于本机 `mosaico-backups/20261111-195447-before-hero-sync`；旧 6d0265e 应用、前方保护区读取与设备摘要匹配，只写 `main_app`，写后独立应用校验与前后保护区域摘要均通过。设备正常 USB 已恢复，主机日志重新进入 Device。

本次核心 sanitizer、真实 LVGL 同步/删除/重排/单宠/跨页、气泡18、电源8及固件代码 CI `43015152745` 全部通过；双轴审查无阻塞项，1 项仅 Demo 未使用方向参数的 Minor 暂缓，不影响固件。用户已验收网页同步效果，并在刷入后明确确认真机测试通过。此次刷机保留了原本地 Idea。次日已把该固件[保存为新版并重新打开](#2026-11-12-新版保存与重新打开)。

新版启动 `1c2904d083b4-ff64a01e284edfa5` 已收到真实三会话、亮屏状态的首条内存样本（uptime 60,296 ms）；此前 6d0265e 的 48 条样本仍保留，常驻应用二进制未变化，日志权限 600。这条样本用于确认刷机后恢复采集。长期趋势使用次日另一次连续启动的数据，见 [11 月 12 日的分组结果](#2026-11-12-内存趋势验收)。

## 多功能交互模块与 LED 灯语（#52）

支持选配官方 **ESP-Mosaico 多功能交互模块**（板载 AT24C02 EEPROM V1 描述符，`"ESP"` 魔数 + 3 段 CRC16 + `board_type = 0x16`），底部槽 `SLOT_RIGHT`（`0x51`，丝印正向）与顶部槽 `SLOT_LEFT`（`0x50`，物理倒置 180°）均在独立 I2C1 上自动探测与去抖挂载；本期启用**顶部 4 颗 WS2812 LED（`LED0–LED3`）**与 **GL5506 光敏电阻自动调光**，按键下方 2 颗 LED（`LED4–LED5`）置灭预留给后续加装机械按键（见 #56），AS312 PIR 与红外发射器留待后续需求。按官方建议断电插拔扩展模块。

- **全局态势 + 瞬时脉冲**：顶部 4 颗 LED 统一按紧急度（`待确认 > 异常中止 > 轮到你 > 已完成 > 运行中 > 空闲`）呈现当前全局态势；任一既有宠物状态变更或新非空闲会话加入时，以变化后的新状态色先触发一次瞬时脉冲（非空闲 650 ms 扫光混合、空闲 400 ms 柔和收束），再平滑落回新全局态势。接管首份快照、重复快照、仅用量/项目名变更、6 秒主角轮播及纯会话退出均不触发脉冲。
- **熄屏、失联与供电安全**：未获有效输出授权、灯语开关关闭、无会话或进入全空闲 30 秒熄屏后，所有 LED 在 ≤ 50 ms 内强制熄灭；GL5506 每 250 ms 经 ESP32-S31 单端 ADC 标定采样，经慢速 IIR 平滑映射到桌面护眼亮度缩放 `3..8 / 255`（上限约 3.1%，避免近距直视刺眼并严守 100 mA 槽位限流），ADC 不可用时降级为 `5 / 255`。
- **Mac 菜单栏灯语开关**：顶部托盘菜单提供「Mosaico LED 灯语」勾选开关，默认开启，写入 `~/Library/Application Support/red-green/mosaico-settings.json`（权限 `0600`，缺失/损坏回退开启）；通过 `snapshot` 顶层可选布尔字段 `led_enabled`（缺省 `true`，协议 v1 与 `RG_RESOURCES` 不变）实时下发。关闭期间静默跟踪会话基线、不影响显示/叫声/授权，重新开启静默恢复当前态势不补发旧脉冲。
- **固件实现与容量**：纯 C 逻辑层 `led_pattern.{h,c}` 纳入 `sh firmware/mosaico/tests/run.sh`（ASan/UBSan），硬件适配层 `interact_hw.{h,c}` 直接基于 `bsp/subboard.h` + 原生 `esp_driver_rmt` / `esp_adc` 运行在独立低优先级任务 `rg_interact`，不引入额外托管组件、不阻塞 LVGL/USB 锁与 2 秒看门狗。浏览器交互模拟器保存在 `app/prototypes/mosaico/interact-led.html`。
- **2026-12-02 真机刷写与验收**：在 CoreBoard V1.2.1（MAC `1c2904d083b4`，板型 eFuse `0x0102`）挂接多功能交互模块实测验收，已合入 [主分支 PR #53](https://github.com/yangzhyo/red-green/pull/53)（提交 `69e1365`）。写前完整备份原 `8e1339b` 应用与前方保护区至本机 `mosaico-backups/20261202-153423-before-interact-led/`；最终刷入顶部 4 颗护眼版 `main_app`（**7,316,400 / 7,340,032 字节**，较基线增 4,336 字节，尚余 23,632 字节，SHA256 `a0a4f07073a746c79d57322c1fd13f5f75db301990a72296b9718838389d2465`，记录存于 `mosaico-backups/20261202-170542-interact-led-4top-soft/`），写后单会话三段 MD5 校验通过（`main_app` 一致，前方保护区 `a33c5372…3ecd2f123` 与后方资源区 `9dc89446…4f1e2381` 未变）。同步更新本机常驻 `red-green.app` 后，用户现场确认：顶部 4 颗灯语显示与色相节奏正常、按键下方 2 颗保持全灭预留、`3..8 / 255` 亮度柔和、顶部菜单栏「Mosaico LED 灯语」开关实时熄灭/恢复正常，首条内存样本内部 RAM 剩余 `219,155 B` 与旧版基本持平。

## 待确认详情卡片与设备端交互（#54）

当任一会话进入「待确认」且携带 `confirm` 负载时，ESP-Mosaico 自动切入全屏待确认卡片（保留右上「总览」入口与底栏点回入口，离开待确认后自动恢复 Metro 界面）：

- **触摸屏交互**：顶部安全区显示项目名、来源与 `1/N` 切换（支持 `<`/`>` 与左右滑动切卡）；中间带玫红边框的滚动卡片展示具体待确认命令/路径/提问内容（超出设备字集的字符按字形表安全替换为 `?`，绝不因命令含生僻字或 emoji 触发设备回退）；底部按卡片类型呈现左「拒绝」/ 右「允许」+「终端」快捷按钮（支持 Claude Code `PermissionRequest` 及 Antigravity CLI 出沙箱 `run_command` 审批，见 #57）、选项列表或全宽「在电脑打开终端」按钮。
- **多功能交互模块（`0x16`）边界**：
  - 实机联调确认原版裸板 `TOUCH & KEY` 黑金电容焊盘（内嵌空置 MX 热插拔轴座）在灵敏度与隔空悬停防误触之间体验不如实体微动按键，因此本版仅启用屏幕触控交互，保持模块顶部 `LED0–LED3` 全局态势灯语不变、按键下方 `LED4–LED5` 固定熄灭预留；待加装 MX 机械轴后再启用物理按键交互（见 [Issue #56](https://github.com/yangzhyo/red-green/issues/56)）。
  - 同步按实机方向校准了扩展槽灯珠映射：底部扩展槽（`SLOT_RIGHT` / `0x51`，丝印正向）左→右为 `LED0..LED3`，顶部扩展槽（`SLOT_LEFT` / `0x50`，倒置 180°）为 `LED3..LED0`。
- **固件容量优化**：`sdkconfig.defaults` 关闭未使用的 LVGL 内置 Montserrat 20/28 字体并启用 `CONFIG_COMPILER_OPTIMIZATION_SIZE=y`，完整包含待确认卡片后的 `red_green_mosaico.bin` 为 **7,123,184 / 7,340,032 字节**（尚余 **216,848 字节 / 211.8 KiB**）。
- **2026-12-03 真机刷写与验收**：在 CoreBoard V1.2.1（MAC `1c2904d083b4`，板型 eFuse `0x0102`，16 MiB Flash）挂载多功能交互模块（底槽 `SLOT_RIGHT` / `0x51`）实测验收：
  - 仅写入 `main_app`（`0x210000`，**7,123,184 B**，MD5 `e5a08098e53ce357f36c981b2da99fac`，SHA256 `9c24045d7fca415b259c80089dcacf07082d86277aca8ff785f85fa27b01433d`），写后单会话三段 MD5 校验通过（`main_app` 一致，前方保护区 `bc3b78223362c68bc041ea7afb784a24` 与后方资源区 `9dc8944619b0603d9ad398f94f1e2381` 未变），镜像与清单留存于本机 `mosaico-backups/20261203-1645-confirm-touchscreen-only/`。
  - 同步更新本机 `~/Applications/red-green.app` 并执行 `./install.sh` 注册 Claude `PermissionRequest` 钩子后，实机完成待确认卡片自动切入、正文滑动、「总览」/底栏切换及屏幕点按回传（经 `.confirm.sock` 返回标准 `PermissionRequest` `allow`/`deny` 决策）；顶部 `LED0–LED3` 保持全局灯语、`LED4–LED5` 熄灭且黑金焊盘无误触发；新启动内存样本 `internal.free = 221,271 B`、`psram.free = 2,845,836 B`，与 PR #53 基线持平。
