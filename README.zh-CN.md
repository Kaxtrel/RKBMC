<div align="center">

# RKBMC

[English](README.md) · [部署指南](docs/getting-started.md) · [构建指南](docs/building.md) · [API 文档](docs/api.md)

</div>

[![CI](https://github.com/Kaxtrel/RKBMC/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/Kaxtrel/RKBMC/actions/workflows/ci.yml) [![Web CI](https://github.com/Kaxtrel/RKBMC/actions/workflows/web.yml/badge.svg?branch=main)](https://github.com/Kaxtrel/RKBMC/actions/workflows/web.yml)

RKBMC 是运行在 RK3588 开发板上的远程控制台，参考设备是运行 Linux 和 systemd 的 Radxa ROCK 5T。打开浏览器，就能在同一个页面里控制 HDMI / USB 外接电脑、使用 Radxa 的 Linux 桌面，或打开板子上的终端。

## 选择控制目标

| 工具栏选项 | 打开什么 |
| --- | --- |
| **Windows** | 连接到 Radxa HDMI 输入和 USB OTG 口的外接电脑。可以查看开机画面、操作 BIOS / UEFI，也可以控制进入系统后的桌面。外接电脑无需安装采集程序。 |
| **Linux** | Radxa 自己的桌面。通过 DRM/KMS 采集画面，用 `uinput` 注入键鼠输入。 |
| **Shell** | Radxa 本机终端。 |

画面和音频通过 WebRTC 传输，视频由 Rockchip MPP 硬件编码，支持 H.264 和 H.265。鼠标模式及键盘宏在「设置 → 键盘与鼠标」里调整。对外接目标可以把 ISO 或磁盘镜像挂载为 USB 存储，也可以对已配置的设备发送 Wake-on-LAN。

本地 OCR 使用 RK3588 的 NPU 运行 PP-OCRv4，首次使用时加载模型。无显示器的 Linux 桌面可以通过 EDID 配置启用显示输出。 [OCR 配置](docs/vision.md) · [Linux 桌面配置](docs/linux-desktop.md)

## 在 Radxa 上运行

把应用装到板子现有的 Linux 系统上，使用与系统匹配的 Rockchip 多媒体驱动和 GStreamer MPP 插件。接线、运行文件和 systemd 安装步骤见部署指南。 [部署指南](docs/getting-started.md)

服务安装好后，在板子上启动 RKBMC。

```bash
rkbmc start
rkbmc status
```

在浏览器里打开板子配置的地址。全新安装默认使用自签名 HTTPS，首次打开会进入密码设置向导。远程连接可选用 EasyTier。 [EasyTier 配置](docs/easytier.md)

用 `rkbmc stop` 和 `rkbmc restart` 管理应用，用 `rkbmc enable` 或 `rkbmc disable` 控制开机自启。可执行文件在 `/root/Work/rkbmc/build/rkbmc_app`，配置、EDID 和 OCR 模型放在 `/root/Work/rkbmc/runtime/`。 [运行目录](docs/radxa-runtime-layout.md)

网页「设置 → 网络」通过 NetworkManager 应用 DHCP 或静态 IPv4 设置。「设置 → 访问与安全」可以管理应用密码、TLS、板子上的 OpenSSH 服务和 root 登录公钥。

## 从源码构建

在 Linux 或 WSL 上准备 Trunk、ARM64 交叉编译器和与目标系统匹配的 sysroot。`scripts/build-app.sh` 先用 Trunk 构建 Rust/WebAssembly 前端，再将前端嵌入 ARM64 发布版。根目录的 `rust-toolchain.toml` 为设备构建指定官方 nightly 和 `rust-src`。 [Radxa 交叉编译步骤](docs/building.md#direct-builds-for-the-installed-radxa-linux-system)

使用 Buildroot 时，可以用 SDK 的 host 工具链在本地生成 Docker 构建镜像。

```bash
scripts/devkit.sh buildkit /path/to/buildroot/host
scripts/devkit.sh run scripts/build-app.sh
```

脚本把应用程序打包到 `out/app/rkbmc_app-aarch64-unknown-linux-gnu`。可选的整机固件构建也在构建指南里。 [构建指南](docs/building.md)

## 自动化接口

- `POST /device/rpc` 提供网页使用的 JSON-RPC 方法。
- `POST /mcp` 通过 Streamable HTTP 提供截图、键鼠输入和 RPC 调用等工具。
- `GET /device/health` 查看应用状态，`GET /metrics` 提供 Prometheus 指标。

需要认证的请求可使用 Bearer API Token。项目也支持 MQTT 和 Home Assistant 发现。 [API 文档](docs/api.md)

## 贡献与许可

[贡献指南](CONTRIBUTING.md) · [安全报告](SECURITY.md) · [更新记录](CHANGELOG.md) · [GPL-2.0-only](LICENSE)
