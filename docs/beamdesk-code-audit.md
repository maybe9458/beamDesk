# BeamDesk 2.1.1 代码审计报告

审计日期为 2026-12-29。主仓库分支为 `p2p-only`，提交为 `f408a4a`。本地独立组件 `nextp2p` 版本为 0.2.0，受 [.gitignore](../.gitignore#L84) 排除。报告中的组件链接需要本地存在这份源码。

## 结论与处理顺序

建议先修复 **信令连接泄漏和 QUIC 响应截断**，再验证 UDP 受限环境下的 TCP 回退。正常传输测试可以通过，但连接退出时仍有资源残留，半关闭场景还出现了数据缺失且两端均返回成功。

主程序侧优先处理 **单个子流失败导致整条共享隧道关闭**，以及 **发布流程允许缺少正式签名或必要组件**。发布流程的结论来自配置检查，未检查线上安装包或生产密钥。

| 优先级 | 编号 | 建议安排 |
|---|---|---|
| P0 | 01、02 | 发布前优先解决资源持续增长和静默截断 |
| P1 | 03–07、11、12 | 修复连接可用性问题，核实并收紧正式发布条件 |
| P2 | 08–10、13–18 | 修正时序、资源回收、更新、界面和部署说明 |
| P3 | 19、20 | 统一界面提示与文档信息 |

**证据说明**　“已复现”表示本机观察到实际结果。“构建验证”表示执行过对应 Cargo 检查。“静态”表示已核对实现和调用链，触发频率及线上影响仍待验证。编号 01–10 对应首轮审计，11–20 为补查结果。

## 审计范围

| 范围 | 已检查内容 | 验证边界 |
|---|---|---|
| 独立组件 | 信令、采样、NAT 分类与策略、UDP/TCP 并发执行、QUIC 与 TCP 转发 | 现有测试、本机回环实验和静态检查 |
| Rust 主程序 | [连接入口](../src/client/io_loop.rs#L218)、[原生直连失败处理](../src/client.rs#L1364)、[邀请接收](../src/rendezvous_mediator.rs#L348)、共享隧道、进程管理、网络切换、端口转发与 RDP | 重点检查上述路径，未运行主程序完整 Rust 测试 |
| 会话协调服务 | [设备登记、请求校验、邀请分发与过期](../session-service/src/main.rs#L69) | 2 项现有测试，未做容量测试 |
| Flutter 与 Android | 桌面连接页、设备卡片、设置跳转、重试弹窗、移动端 NAT 状态、日志导出、[Kotlin](../flutter/android/app/src/main/kotlin/com/carriez/flutter_hbb/MainApplication.kt#L21) 到 [Rust JNI](../src/flutter_ffi.rs#L3179) 的辅助程序路径传递 | Flutter VM 测试和静态检查，未做真机 UI 验证 |
| 更新与发布 | GitHub 更新候选、制品校验、打包脚本、Android 签名、CI 矩阵、部署文档 | 仓库配置与本地文件核对，未触发发布 |

这是针对当前快照的专项审计。未逐行覆盖全部仓库，尤其未深入检查屏幕捕获、音视频编解码、输入注入、剪贴板、文件传输协议内部、Web 独立客户端和第三方依赖。没有访问生产服务器，也没有评估真实运营商网络的穿透率。

## 一、本机复现的三个运行时故障

### 01 · P0 · V2 信令连接退出后仍占用服务端套接字

**已复现。** 在 macOS 回环地址启动本地服务，禁用公共 STUN，依次完成 3 次正常探测。用 `lsof` 只统计该服务进程的信令端口。

| 阶段 | TCP 句柄总数（含监听） | CLOSE_WAIT |
|---|---:|---:|
| 启动后 | 1 | 0 |
| 第 1 次探测后 | 2 | 1 |
| 第 2 次探测后 | 3 | 2 |
| 第 3 次探测后 | 4 | 3 |
| 再等 2 秒 | 4 | 3 |

另一组实验中，两个客户端成功传输数据并正常退出后，服务端又增加 2 个 `CLOSE_WAIT`。持续累积可能耗尽文件描述符，影响新连接。

[写任务](../nextp2p/src/server.rs#L341) 等待命令通道关闭。[PeerChannel](../nextp2p/src/orchestrator.rs#L53) 持有发送端副本，[探测结束](../nextp2p/src/server.rs#L511) 和 [会话结束](../nextp2p/src/server.rs#L609) 仅释放局部发送端便等待写任务。剩余引用阻止通道关闭。探测失败和服务繁忙分支也有同类等待。

**修复与验收**　在发送最后一条结果后显式结束写任务，确保剩余发送端不会阻止退出。分别重复探测、成功会话和超时会话，确认客户端收到最终结果，服务端信令句柄回到监听基线。

### 02 · P0 · QUIC 在请求端半关闭后截断响应，退出码仍为 0

**已复现。** 请求端发送短请求后仅关闭写方向，继续读取响应。后端读到请求结束后发送固定长度的数据，再关闭写方向。对照组保持请求端写方向打开。

| 请求端行为 | 预期响应字节 | 实收字节 | 观察结果 |
|---|---:|---:|---|
| 保持写方向打开 | 262,144 | 262,144 | 两端正常退出 |
| 半关闭 | 16,384 | 11,377 | 6 秒读超时前收到的字节数 |
| 半关闭 | 262,144 | 11,377 | 独立对照实验等待至两端退出，退出码均为 0 |
| 半关闭 | 1,048,576 | 11,377 | 6 秒读超时前收到的字节数 |

256 KiB 对照实验中，半关闭时仅收到 4.34% 的响应。11,377 是本次观测值，不能视作固定阈值。已证实隧道层丢失数据，尚未证明上层文件传输会保存损坏的文件。

[QUIC 转发](../nextp2p/src/transport.rs#L250) 忽略双向复制和任务结果，调用 `finish()` 后没有等待发送完成就可能执行 `conn.close()`。后续 `wait_idle()` 无法恢复已放弃的待发数据。[TCP 转发](../nextp2p/src/transport.rs#L336) 也吞掉了部分读写错误，但未在 TCP 上复现相同截断。

**修复与验收**　区分本地半关闭、对端正常结束和异常中断。保留反向传输，确认末尾数据交付后再关闭连接，错误应传回调用方。按上表验证完整字节内容，并确认异常中断不会报告成功。

### 03 · P1 · UDP 探测没有结果时，TCP 回显成功仍无法启动公网 TCP 打洞

**已复现。** 本机关闭公共 STUN，保留两个正常 TCP 回显端口，将 UDP 探测指向无回显端口。探测返回 `tcp_nat_type=Stable`、`tcp_mapped_port=58471`、`public_ipv4=null`、`udp_mapped_port=0`。双端短超时实验均返回 `direct punch timed out`。同机恢复 UDP 回显后，另一次连接通过 `standard-tcp` 成功传输数据。

[画像生成](../nextp2p/src/orchestrator.rs#L557) 只从 UDP 样本提取 IPv4，却保留了 TCP 映射端口。[public_tcp_addr](../nextp2p/src/classifier.rs#L222) 要求同时有地址和端口，[标准 TCP](../nextp2p/src/orchestrator.rs#L2081) 和 [非对称 TCP 策略](../nextp2p/src/orchestrator.rs#L2384) 因此可能直接跳过。

**修复与验收**　从同一条有效 TCP 样本取得映射 IP 和端口。仅提供 TCP 回显时，应能生成 TCP 候选并在回环测试中传输数据。真实网络能否建连还取决于双方 NAT 和防火墙。

## 二、首轮审计的其他发现

| 编号与优先级 | 证据与影响 | 修复与验收 |
|---|---|---|
| 04 · P1 · 静态 | [外层取消](../nextp2p/src/executor.rs#L109) 只终止通道任务。[UDP 接收子任务](../nextp2p/src/executor.rs#L977) 和 [TCP 监听子任务](../nextp2p/src/executor.rs#L1352) 的清理依赖外层函数正常运行到末尾。另一条路径胜出时，未获胜的任务可能继续持有套接字。 | 让父任务取消时同步回收子任务。保持获胜隧道运行，核对失败路径的监听端口与 UDP 句柄及时释放。 |
| 05 · P1 · 静态 | [初始采样](../nextp2p/src/sampler.rs#L126) 按成功次数限制 STUN，失败仍逐个等待。[18 个候选](../nextp2p/src/classifier.rs#L11) 若均解析为不同地址且均超时，仅 STUN 就可耗时 21.6 秒，超过[服务端 12 秒预算](../nextp2p/src/orchestrator.rs#L341)。 | 对整个采样阶段设置期限，为 TCP 和结果回传留出时间。模拟多个无响应地址，确认有效样本能及时返回。 |
| 06 · P1 · 静态 | [复用失败分支](../src/p2p_fallback.rs#L1256) 对所有开流错误调用整条隧道的关闭逻辑。达到 [32 条子流上限](../src/p2p_mux.rs#L327) 也会触发，[关闭操作](../src/p2p_mux.rs#L179) 会清空已有流。 | 区分单流失败和底层连接失效。新开流被拒时，已在传输的流应继续收发。 |
| 07 · P1 · 静态 | 客户端缺少编译期公钥时[默认信任开发公钥](../nextp2p/src/protocol.rs#L524)，服务端缺少配置时[使用开发签名配置](../nextp2p/src/server.rs#L166)并[打印警告](../nextp2p/src/bin/nextp2p-server.rs#L74)。[部署示例](deploy-server.md#L114) 未指定生产签名配置。 | 区分开发与正式构建。正式构建或启动缺少必要配置时应明确失败，验证正确配置下双方正常连接。未证实生产环境使用开发密钥。 |
| 08 · P2 · 静态 | [客户端](../nextp2p/src/lib.rs#L279) 连续发送 Hello 和 Ping。[服务端](../nextp2p/src/server.rs#L415) 将两帧处理间隔写入 RTT，可能低至 1 毫秒。[双端调度](../nextp2p/src/orchestrator.rs#L2820) 据此计算发包时间差。 | 用可关联的往返请求与响应测量。分别注入不同延迟，核对估值及调度顺序。 |
| 09 · P2 · 静态 | [IPv6 采样](../nextp2p/src/sampler.rs#L691) 取映射端口与本地端口的较大者。若本地为 60000、映射为 45000，会把对端引向 60000。 | 使用有效映射端口。覆盖映射端口较小、相等和较大三种输入。 |
| 10 · P2 · 构建验证 | [部署命令](deploy-server.md#L99) 缺少 [server 特性](../nextp2p/Cargo.toml#L22)。按文档的目标与默认特性执行 Cargo 检查，报错要求启用 `server`。 | 下方服务端独立特性检查通过。部署命令应加 `--no-default-features --features server`。 |

## 三、补查主程序、界面与发布流程

### 发布和更新

| 编号与优先级 | 触发条件与后果 | 建议与验收 |
|---|---|---|
| 11 · P1 · 静态 | Android 工作流先把 [Release 构建改为调试签名](../.github/workflows/build-beamdesk.yml#L1139)。未提供正式签名密钥时，[重新签名和证书检查](../.github/workflows/build-beamdesk.yml#L1208) 均跳过，但[发布分支仍上传 APK](../.github/workflows/build-beamdesk.yml#L1258)。该包可能无法覆盖安装正式签名版本。 | 缺少正式签名时停止公开发布。上传前核对最终 APK 的签名身份。用空配置验证不会上传同名发布包。 |
| 12 · P1 · 静态 | 干净检出缺少独立源码且未设 `NEXTP2P_BASE_URL` 时，[Windows](../.github/workflows/build-beamdesk.yml#L372)、[macOS](../.github/workflows/build-beamdesk.yml#L821) 和 [Linux](../.github/workflows/build-beamdesk.yml#L1556) 不强制提供组件，[build.py](../build.py#L871) 允许跳过。Android 也同时跳过[下载](../.github/workflows/build-beamdesk.yml#L1142)和[包内检查](../.github/workflows/build-beamdesk.yml#L1191)。运行时[协调器初始化](../src/p2p_fallback.rs#L1103)会失败，影响回退连接和邀请接收，原生直连仍可能成功。 | 正式包应逐平台检查辅助程序是否存在且可启动。缺少组件时中止发布或明确标注功能受限。 |
| 13 · P2 · 静态 | [候选筛选](../src/common.rs#L1381) 允许摘要为空的高版本入选并[提示更新](../src/common.rs#L1418)，[安装前校验](../src/updater/artifact.rs#L130) 随后拒绝。同版 Android 专用包缺摘要时，也可能挤掉摘要完整的通用包。 | 保留安装校验，在选择自动更新包前过滤不可验证候选。验证缺摘要的高版本不会遮挡可安装版本。 |
| 20 · P3 · 静态 | [README](../README.md#L46) 列出四类 Android 包，当前唯一发布工作流的[矩阵](../.github/workflows/build-beamdesk.yml#L936) 只启用 arm64。脚本虽保留其他分支，当前矩阵不会运行它们。 | 区分当前自动构建和其他可手动构建的架构。未核实历史发布页是否另有安装包。 |

### 主程序、网络切换与端口转发

| 编号与优先级 | 触发条件与后果 | 建议与验收 |
|---|---|---|
| 14 · P2 · 静态 | [网络监控](../src/network_monitor.rs#L170) 用进程级标志只启动一次，任务却运行在调用者的 Tokio 运行时中。若首次启动来自[客户端会话](../src/client/io_loop.rs#L350)，[该会话运行时](../src/ui_session_interface.rs#L1970) 结束后任务随之退出，标志仍为已启动。同进程后续会话可能失去网络切换通知。若由常驻服务先启动，则不满足该条件。 | 让任务存活期与标志一致。在仅客户端进程中关闭首个会话，再建立会话并切网，确认网络代次继续更新。 |
| 15 · P2 · 静态 | [端口映射监听器](../src/port_forward.rs#L95) 在[每次建成复用隧道时](../src/port_forward.rs#L467) 追加一个守卫。[旧隧道退出](../src/port_forward_mux.rs#L754) 只重置状态。旧守卫保留到整个映射关闭，有辅助进程时还会保留其句柄和 PID。不能据此认定每次重连都有活进程残留。 | 守卫随对应隧道结束而释放。保持同一映射反复断线重建，核对旧进程是否回收、句柄数是否稳定。 |
| 16 · P2 · 静态 | [桌面状态栏](../flutter/lib/desktop/pages/connection_page.dart#L259) 只在本地值为 `detecting` 时读取 NAT 类型。首次拿到结果后，即便 [Rust 侧重新探测](../src/p2p_fallback.rs#L447)，未重建的页面仍可显示旧值。 | 切网后刷新显示。测试在不重开页面的情况下从一种 NAT 切换到另一种，核对状态栏和新探测结果。 |

### Flutter 桌面与 Android

| 编号与优先级 | 触发条件与后果 | 建议与验收 |
|---|---|---|
| 17 · P2 · 静态 | Android 设置页[最多轮询 6 秒](../flutter/lib/mobile/pages/settings_page.dart#L1141)，[独立探测](../nextp2p/src/lib.rs#L146) 的等待预算为 15 秒。第 6 秒后才返回时，页面可能停留在“检测中”。[点击条目](../flutter/lib/mobile/pages/settings_page.dart#L1105) 只读取缓存，已完成状态[不会自动重测](../src/p2p_fallback.rs#L2042)。 | 覆盖慢探测和手动刷新。第 8 秒才得到结果时页面应自动更新，明确区分读取缓存和重新探测。 |
| 18 · P2 · 静态 | 允许账户和设置功能、且已登录时，[连接页账户按钮](../flutter/lib/desktop/pages/connection_page.dart#L715) 请求打开账户页。但[设置页列表](../flutter/lib/desktop/pages/desktop_setting_page.dart#L67) 已移除该项，[跳转函数](../flutter/lib/desktop/pages/desktop_setting_page.dart#L91) 找不到索引就直接返回。 | 若已取消账户页，应同步调整入口。若保留账户功能，应确保登录后按钮有可见响应。 |
| 19 · P3 · 静态 | [点选设备卡片](../flutter/lib/common/widgets/peer_card.dart#L82) 设置高亮 ID。之后[粘贴、手动编辑或自动补全](../flutter/lib/desktop/pages/connection_page.dart#L547) 只更新输入控制器，旧卡片仍可能高亮。[连接动作](../flutter/lib/desktop/pages/connection_page.dart#L427) 使用新输入的 ID。 | 切换目标时清除或同步高亮。点选 A 再输入 B 后，界面不应继续提示 A 为当前目标。 |

## 四、测试记录与复核方法

| 检查 | 结果与限制 |
|---|---|
| `nextp2p` 全特性测试 | 24 通过。部分端到端用例使用[测试画像](../nextp2p/src/lib.rs#L710)，无法证明公网成功率。 |
| `session-service` | 2 通过，覆盖[邀请归属](../session-service/src/main.rs#L274)和[重放及伪造登记拒绝](../session-service/src/main.rs#L328)。 |
| Flutter VM | 临时副本运行 `flutter/test`，192 通过、2 跳过。跳过的是 [Linux 窗口恢复](../flutter/test/linux_window_restore_test.dart#L26)和 [Web 快捷键](../flutter/test/local_flutter_shortcuts_test.dart#L303) 条件用例。 |
| Cargo 特性组合 | 独立客户端和仅服务端的 `cargo check` 均通过。未执行主程序跨平台发布构建。 |
| 本地预编译组件 | 7 个客户端文件的 SHA-256 均在 CI 配置和本地校验清单中找到。未检出默认开发公钥的文本常量。该检查无法证明线上制品来源或实际运行配置。 |
| 补充回环实验 | 01–03 为临时黑盒测试，未向工程写入新测试。构建目录及临时副本已清理。 |

从仓库根目录复核已有套件时，可在已安装依赖的环境中执行以下命令。回环测试需要允许绑定本地端口。现有套件不包含 01–03 的额外实验。

```sh
cargo test --manifest-path nextp2p/Cargo.toml --all-features --locked --offline
cargo check --manifest-path nextp2p/Cargo.toml --bin nextp2p --locked --offline
cargo check --manifest-path nextp2p/Cargo.toml --no-default-features --features server --bin nextp2p-server --locked --offline
cargo test --manifest-path session-service/Cargo.toml --locked --offline
(cd flutter && flutter --no-version-check test --no-pub --reporter expanded)
```

**变更范围**　仅新增本报告，未修改已有源码、测试、依赖、配置或发布流程。所有列出的问题均保留原状，没有改变现有运行路径。
