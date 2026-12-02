<div align="center">

# RustKVM

**基于瑞芯微 RK3588、纯 Rust 实现的开源 KVM-over-IP（IP-KVM）。**
通过 HDMI 和 USB 控制外接电脑，也可以控制 Radxa 自身的 Linux 桌面：
MPP 硬件编码视频经 WebRTC 传输，支持键鼠输入、虚拟介质、本地 OCR 和 MCP 自动化接口。

[![CI](https://github.com/Kaxtrel/rustkvm/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/Kaxtrel/rustkvm/actions/workflows/ci.yml)
[![Web CI](https://github.com/Kaxtrel/rustkvm/actions/workflows/web.yml/badge.svg?branch=main)](https://github.com/Kaxtrel/rustkvm/actions/workflows/web.yml)
[![License: GPL-2.0-only](https://img.shields.io/badge/license-GPL--2.0--only-blue.svg)](LICENSE)

[English](README.md) · [功能](#功能) · [界面](#界面概览) · [快速开始](#快速开始) · [构建](#从源码构建) · [API](#api-概览)

</div>

---

## 这是什么

RustKVM 把一块 RK3588 开发板变成 **IP-KVM**：将它的 HDMI 输入和 USB OTG 口接到目标电脑，
即可在浏览器中查看目标机画面、发送键鼠输入和挂载虚拟介质，包括目标机的 BIOS / 固件界面，目标机无需安装采集程序。
也可以通过 KMS 和 uinput 控制 Radxa 的 Linux 桌面，或打开板子本机的 Shell 终端。

它沿用 [JetKVM](https://github.com/jetkvm/kvm) 的设备端思路，用 Rust 重写并移植到 RK3588，
由 SoC 内置的 **Rockchip MPP** 硬件编码器完成视频编码。后端与浏览器前端（Leptos 编译为 WebAssembly）
都是 Rust，共用同一个协议 crate。

**适合谁用**

- 想要 BIOS 级远程访问、又不想依赖厂商 BMC 的 **家庭实验室和服务器运维者**
- 需要远程看启动日志、刷镜像、给板子断电重启的 **硬件与固件开发者**
- **自动化与 AI 智能体开发者**：设备控制 RPC 可经 WebRTC、HTTP、MQTT 或 MCP 调用

> [!NOTE]
> 当前参考设备为运行 Linux、systemd 的 Radxa ROCK 5T，工作区版本为 `0.1.0`。
> 正常部署是在已有系统上安装应用，不要求重新刷整机固件。Linux 和 HDMI 两种目标均已验证 2560×1440@120Hz 采集，实际接收帧率受客户端、网络和画面内容影响。

## 功能

- **硬件加速视频**：GStreamer + MPP（`mpph264enc` / `mpph265enc`）H.264 / H.265 编码，支持 VBR / CBR / AVBR；命令行默认 60fps，当前 Radxa 服务配置为 1440p120
- **零拷贝推流**：编码帧以 `bytes::Bytes` 直接进入 WebRTC RTP，无逐帧内存拷贝
- **WebRTC 低延迟**：Opus 音频、WebSocket / Socket.IO 信令、视频管线崩溃后自动退避重启
- **USB HID**：键盘 + 绝对 / 相对鼠标，二进制 HID-RPC 走可靠与不可靠两类数据通道
- **键盘布局**（英 / 美、德、法、西、意、日）、Caps Lock / Num Lock 指示灯、Ctrl+Alt+Del、文本输入、键盘宏、鼠标防休眠；鼠标模式在设置中配置
- **虚拟介质**：将 ISO / 磁盘镜像以 USB 光驱或磁盘挂载，来源可以是设备存储、HTTP URL、浏览器上传或内置 [netboot.xyz](https://netboot.xyz)
- **网络唤醒（WoL）**：保存目标网卡并发送唤醒包；ATX / DC、电源指示灯和板载小屏幕接口依赖额外硬件及配置，不是裸 Radxa 板子的通用能力
- **Shell 本机终端**、EDID 设置、JPEG 截图；旧串口设置和 `serial` 通道仍是兼容接口，尚未实现完整的物理 UART 控制台
- **本地 OCR**：PP-OCRv4 在 RK3588 NPU 上识别屏幕文字，首次使用时加载模型，运行在主程序进程内，不依赖 Python 服务或云端 OCR
- **按需采集**：无人观看时暂停视频采集 / 编码，截图和 OCR 可以请求画面；Linux 显示输出电源随采集需求管理
- **JSON-RPC 2.0**：130+ 个方法，与 Web UI 使用同一套
- **MCP 服务**（`POST /mcp`）：截图、打字、组合键、鼠标、电源与通用 `rpc_call`，Claude 等 MCP 客户端可直接驱动目标机
- **API Token**（`Authorization: Bearer rkvm_…`，仅存 SHA-256 哈希）
- **MQTT + Home Assistant 自动发现**、**Prometheus 指标**（`/metrics`）、健康检查（`/device/health`）、OpenAPI（`/scalar-ui`）
- **HTTP / 自签名 HTTPS**、密码 / 免密模式、首次启动向导、登录指数退避限流；TLS 设置重启应用后生效，当前 TLS API 不支持安装自定义证书
- **实际网络设置**：通过 NetworkManager 应用 DHCP / 静态 IPv4、网关和 DNS；通过 OpenSSH 管理服务开关与 root 授权公钥，没有独立“开发者模式”开关
- **EasyTier 独立组网**：虚拟 IP 访问网页和 WebRTC，允许 P2P 并保留中继兜底；与 RustKVM 分开启停。见 [EasyTier 配置指南](docs/easytier.md)
- mDNS、云服务（OIDC）和 MQTT 仍是可选集成；当前 Radxa 服务关闭了 mDNS 和云连接，主要通过 EasyTier 访问
- **Linux 桌面远控**，使用 KMS 抓屏和 uinput 输入，支持在网页切换 Linux 桌面与 HDMI 目标主机，复用硬件编码和 WebRTC。见 [Linux 桌面配置](docs/linux-desktop.md)。

## 界面概览

| 区域 | 内容 |
| --- | --- |
| **控制目标** | Linux：Radxa 桌面；Shell：板子本机终端；Windows：HDMI / USB 外接目标，该目标也可以运行其他系统或处于 BIOS 界面 |
| **视频画面** | 点击接管键鼠；绝对 / 相对鼠标模式在“键盘与鼠标”设置中选择。KMS 不包含独立硬件光标平面，绝对模式使用本地指针 |
| **工具栏** | 连接状态、目标选择、Caps / Num 指示灯、Ctrl+Alt+Del、画质、音频、OCR、专注模式、全屏和右侧设置按钮 |
| **设置页** | 通用、视频、键盘与鼠标、虚拟媒体、网络、访问与安全、硬件、系统；主侧栏、Scroll Lock 指示灯和工具栏鼠标切换已移除 |
| **访问与网络** | NetworkManager 网络设置、EasyTier 状态、OpenSSH 开关和公钥、应用密码及 TLS 模式；硬件扩展项需要相应设备 |

## 与同类项目对比

| | **RustKVM** | [JetKVM](https://github.com/jetkvm/kvm) | [PiKVM](https://github.com/pikvm/pikvm) |
| --- | --- | --- | --- |
| 硬件 | Radxa ROCK 5T 参考部署，其他 RK3588 需匹配驱动 | JetKVM 设备 | 树莓派 + 采集卡 |
| 设备端语言 | Rust | Go | Python |
| Web 界面 | Rust / WebAssembly（Leptos） | React | JavaScript |
| 许可证 | GPL-2.0-only | GPL-2.0 | GPL-3.0 |

RustKVM 的侧重点：RK3588 的 8 核算力与 H.264 / H.265 硬件编码；后端、前端与协议全部使用 Rust；
设备控制 RPC 通过 HTTP、MQTT 和内置 MCP 接口对外开放；Shell 使用独立终端数据通道。

## 快速开始

当前流程是在 Radxa 已有 Linux 系统上部署应用，见 [部署指南](docs/getting-started.md) 和 [运行目录](docs/radxa-runtime-layout.md)。

1. 在 Linux / WSL 构建主机交叉编译 ARM64 程序；先构建前端，再构建后端。
2. 源码放在 `/root/Work/rustkvm/`，程序放在 `build/rustkvm_app`，配置、OCR、EDID 和启动脚本放在 `runtime/`；`/userdata/rustkvm` 是指向 `runtime/` 的兼容链接。
3. EasyTier 独立放在 `/userdata/easytier/`，配置唯一虚拟 IP、相同网络凭据及可用节点，允许 P2P，保留中继兜底。
4. 启动 EasyTier 和 RustKVM。当前部署地址为 `http://10.89.57.1:8443/`；新配置默认使用自签名 HTTPS，实际以设备的 TLS、监听地址及端口为准。
5. 新设备完成首次设置后，在顶部选择 Linux、Shell 或 Windows。

已部署的 Radxa 可直接使用：

```bash
rustkvm status
rustkvm start
rustkvm stop
rustkvm restart
rustkvm enable
rustkvm disable
systemctl status easytier
```

更新应用时，先正常停止 RustKVM，替换 `build/rustkvm_app` 并赋予执行权限，再启动。
旧 `dev_deploy.sh` 对应可选 Buildroot / init 脚本目录，不适用于当前 systemd 部署。

## 从源码构建

**最快路径：任意装了 Docker 的 Linux 主机（含 WSL2）**，无需登录 GitHub 或 `docker login`，镜像都是公开的：

```bash
git clone https://github.com/Kaxtrel/rustkvm && cd rustkvm
scripts/devkit.sh run scripts/build-app.sh   # → out/app/rustkvm_app-aarch64-unknown-linux-gnu
scripts/devkit.sh firmware                   # 可选：构建整机固件，不是当前 Radxa 部署的必要步骤
```

版本固定、磁盘占用、代理与固件构建见 [docs/building.md](docs/building.md)；改主机名、界面名称、USB 标识和固件版本见 [docs/customizing.md](docs/customizing.md)。也可以使用 ARM64 交叉编译器和与 Radxa 系统一致的 sysroot；WSL2 构建应检查其发行版所在虚拟磁盘的实际可用空间。

不用 Docker 时的手动步骤：

```bash
# 1. 前端（任意主机，stable Rust）
rustup target add --toolchain stable wasm32-unknown-unknown
cargo +stable install trunk
cd crates/rkvm-web && trunk build --release --locked && cd -

# 2. x86_64 主机测试（设备程序仍须交叉编译；覆盖 .cargo/config.toml 中的目标 sysroot）
sudo apt install libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev
PKG_CONFIG_SYSROOT_DIR=/ \
PKG_CONFIG_LIBDIR=/usr/lib/x86_64-linux-gnu/pkgconfig:/usr/share/pkgconfig \
PKG_CONFIG_PATH=/usr/lib/x86_64-linux-gnu/pkgconfig:/usr/share/pkgconfig \
  cargo +nightly test --workspace

# 3. aarch64 设备构建（需 /opt/rk3588-buildkit 工具链；stage2 是参考工作站自建的，也可换成 +nightly-2026-06-14）
cargo +stage2 build -Z build-std=std,panic_abort \
  --target aarch64-unknown-linux-gnu -p rustkvm --bin rustkvm_app --release
```

交叉编译环境的完整搭建步骤见 [英文 README](README.md#3-device-build-aarch64--rk3588)。
当前 Radxa Linux 系统使用匹配的交叉工具链 / sysroot 时，需要覆盖默认 Buildroot 配置，见 [直接构建说明](docs/building.md#direct-builds-for-the-installed-radxa-linux-system)。

## API 概览

除公开接口外，均需登录 Cookie 或 `Authorization: Bearer <API token>`。详见 [`docs/api.md`](docs/api.md)。

```bash
export RUSTKVM_URL=http://10.89.57.1:8443
curl "$RUSTKVM_URL/device/rpc" \
  -H 'Content-Type: application/json' \
  -H "Authorization: Bearer $RUSTKVM_TOKEN" \
  -d '{"jsonrpc":"2.0","id":1,"method":"getHealth"}'

# 将设备接入 Claude Code 等 MCP 客户端
claude mcp add --transport http rustkvm "$RUSTKVM_URL/mcp" \
  --header "Authorization: Bearer $RUSTKVM_TOKEN"
```

## 参与贡献

欢迎提交 Issue 与 PR，请先阅读 [`CONTRIBUTING.md`](CONTRIBUTING.md)。
安全问题请按 [`SECURITY.md`](SECURITY.md) 私下报告。

## 许可证

[GPL-2.0-only](LICENSE)
