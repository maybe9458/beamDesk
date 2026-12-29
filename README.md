<p align="center">
  <img src="flutter/assets/icon.svg" alt="BeamDesk" width="84" height="84">
</p>

<h1 align="center">BeamDesk</h1>

<p align="center">
  <strong>纯 P2P 直连 · 端到端加密 · 跨平台远程桌面</strong><br>
  <sub>Pure P2P Direct Connection · End-to-End Encrypted · Cross-Platform Remote Desktop</sub>
</p>

<p align="center">
  <a href="https://github.com/maybe9458/beamDesk/releases">
    <img src="https://img.shields.io/github/v/release/maybe9458/beamDesk?include_prereleases&style=flat-square&color=073AF0" alt="Releases">
  </a>
  <a href="LICENCE">
    <img src="https://img.shields.io/badge/license-AGPL--3.0-00D5CE?style=flat-square" alt="AGPL-3.0 License">
  </a>
</p>

---

## 简介

**BeamDesk** 是一款基于 [RustDesk](https://github.com/rustdesk/rustdesk) 深度定制的跨平台远程桌面软件，专注于**纯点对点（P2P）直连**：不依赖中继流量转发，画面、文件与控制指令全部在受控端与主控端之间端到端加密直传，兼顾低延迟、高画质与数据隐私。

> **BeamDesk** is a cross-platform remote desktop client derived from [RustDesk](https://github.com/rustdesk/rustdesk), designed for **direct P2P-only** connectivity with end-to-end encryption and zero media relay.

## 核心特性

- **纯 P2P 直连，无中继转发**：连接建立后音视频与文件流量完全点对点直传，避免中继带宽瓶颈。
- **复杂网络 NAT 穿透**：支持常规 NAT1–NAT3 与复杂对称型 NAT4 网络环境下的高速直连穿透，并支持同设备多业务复用共享通道。
- **端到端加密**：控制通道与传输隧道均采用端到端加密，保障远程会话与隐私安全。
- **全功能远程协作**：支持远程桌面控制、屏幕墙、文件传输、远程终端、音频传输、硬件编解码与剪贴板同步。
- **跨平台支持**：覆盖 Windows、macOS（Intel / Apple Silicon）、Linux 与 Android。

## 下载安装

前往 [GitHub Releases](https://github.com/maybe9458/beamDesk/releases) 下载对应平台的最新安装包：

| 平台 | 安装包格式 |
|---|---|
| Windows (x64) | `.exe` / `.msi` |
| macOS (Apple Silicon / Intel) | `aarch64.dmg` / `x86_64.dmg` |
| Linux (x64) | `.deb` |
| Android (arm64 / armv7 / x64 / universal) | `.apk` |

## 使用声明

> [!CAUTION]
> 请仅在获得设备所有者明确授权的前提下使用本软件。严禁将本软件用于任何未经授权的远程访问、控制或违法用途，由此产生的任何后果由使用者自行承担。

## 开源协议与致谢

- 本项目基于 [RustDesk](https://github.com/rustdesk/rustdesk) 进行二次开发，遵循 **[GNU Affero General Public License v3.0 (AGPL-3.0)](LICENCE)** 开源协议。
- 感谢 RustDesk 开源社区提供的优秀基础架构。
