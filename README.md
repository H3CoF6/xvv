## `xvv` - `V380` 系列摄像头protocol客户端

> [!important]
>
> 项目通过逆向**`v380`官方`apk`实现**，大部分功能已经在真实摄像头上完成实测
>
> 项目由`gpt-6-3-astra` / `gpt-6-2-sol` / `deepseek-flash-1017` 辅助完成

#### 实现了什么

- **摄像头登录获取凭据**（仅支持内网，可以自行完成WebRtc等等P2P打洞）
- **摄像头画面查看**，暂不支持清晰度调整
- **打开音频流，接受、解码并播放**（摄像头麦克风声音，界面上点喇叭取消静音）
- **上下左右移动摄像头**，协议已实现，但是作者的摄像头不支持上下喵，未实测
- **画面放缩**，tauri自行实现
- **开关灯光**，作者摄像头同样不支持，未实测喵
- **开关夜视模式**
- **喊话**

#### 部分界面截图

![image-20261213040622936](./images/image-20261213040622936.png)

![image-20261213040734254](./images/image-20261213040734254.png)

![image-20261213040948008](./images/image-20261213040948008.png)

#### 快速开始

> 支持平台：windows / macOS / Linux，x64 与 arm64 都有安装包

- 下载 release 里的安装包（`.msi` / `.exe`、`.dmg`、`.deb` / `.rpm` / `.AppImage`）
- 或者本地编译：`cd src-tauri && npx @tauri-apps/cli@2 build`（安装包在 `target/release/bundle`）
- 开发模式：`cd src-tauri && npx @tauri-apps/cli@2 dev`
