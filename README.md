# RustKVM

Kaxtrel 个人维护的 Radxa / RK3588 远程控制项目。通过浏览器查看和控制 Linux 桌面，或通过 HDMI 输入和 USB 键鼠控制外接电脑。

## 功能

- Linux 桌面：KMS 抓屏、MPP 硬件编码、uinput 键鼠输入。
- Windows / 外接电脑：HDMI 采集、USB HID 键盘、绝对和相对鼠标。
- WebRTC 视频和数据通道，支持 H.264 / H.265、分辨率和帧率协商。
- 本地 PP-OCRv4，使用 RK3588 NPU，首次调用时加载模型。
- EasyTier 独立组网，优先 P2P，无法直连时可通过中继连接。
- OpenSSH 访问管理、NetworkManager DHCP / 静态 IPv4 设置、网络唤醒。
- 虚拟介质、Web 终端、键盘宏、JSON-RPC 和 MCP 接口。

已在 Radxa ROCK 5T 上验证 Linux 和 HDMI 两种目标的 2560×1440@120Hz 采集。实际接收帧率和延迟取决于网络、客户端和画面内容。

## 项目结构

```text
app/                 Rust 后端
crates/rkvm-web/     Leptos / WebAssembly 前端
crates/rkvm-proto/   共享协议
crates/rkvm-vision/  本地 OCR
crates/rkvm-net/     网络功能
crates/rkvm-core/    基础功能
scripts/radxa/      Radxa systemd 服务及启动脚本
docs/               构建、部署、API 和功能说明
```

正式测试位于 `app/tests/` 和各 crate 的 `tests/`。设备配置、密码、密钥、OCR 模型、可执行文件和测试产物不放入 Git。

## 构建

在 x86_64 Linux / WSL2 上交叉编译 ARM64 设备程序，先构建前端，再构建后端。准备好 Docker 后：

```bash
git clone https://github.com/Kaxtrel/rustkvm.git
cd rustkvm
scripts/devkit.sh run scripts/build-app.sh
```

产物在 `out/app/`。完整工具链、直接构建和固件构建说明见 [构建文档](docs/building.md)。容器构建仍使用固定版本的公共基础镜像，也可以通过环境变量指定自建镜像。

## Radxa 部署与管理

板子上的推荐布局：

```text
/root/Work/rustkvm/
├── app/、crates/、scripts/…   # 源码
├── build/rustkvm_app         # 正在使用的 ARM64 程序
└── runtime/                 # 配置、OCR 模型、EDID 和运行脚本

/userdata/easytier/           # 独立 EasyTier 程序和配置
```

`/userdata/rustkvm` 兼容链接指向 `runtime/`。运行文件和源码分开，`build/`、`runtime/` 均被 Git 忽略。

```bash
rustkvm status
rustkvm start
rustkvm stop
rustkvm restart
rustkvm enable
rustkvm disable
```

EasyTier 单独使用 `systemctl status easytier`、`systemctl restart easytier` 管理。部署路径、USB 模块加载及无头显示服务见 [Radxa 运行布局](docs/radxa-runtime-layout.md)。

## 文档

- [Linux 桌面](docs/linux-desktop.md)
- [EasyTier 组网](docs/easytier.md)
- [OCR 模型与接口](docs/vision.md)
- [API](docs/api.md)
- [测试](docs/testing.md)
- [安全说明](SECURITY.md)

## 许可证

GPL-2.0-only，见 [LICENSE](LICENSE)。代码来源与第三方许可说明见 [NOTICE](NOTICE)。
