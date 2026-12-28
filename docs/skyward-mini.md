# SKYWARD Mini

SKYWARD Mini 是 KestrelOS 的专用精简产品配置，不是独立内核分支。

## 组成

- 保留：Kernel、Architecture、Platform、HAL、Board、任务/调度 API。
- 启动：平台初始化与时基检查后，注册 idle 任务并启动调度器。
- 不启动：demo、自测运行模式和实时性探针；自测模块仍保留在源码树中供标准构建使用。
- 不默认启用：存储子系统及其可选依赖。
- 飞控功能属于上层 SKYWARD Flight，不进入 Kernel。

## 构建

H743（XH-H743）：

```sh
cargo +stable build --release --no-default-features --features skyward-mini,platform-stm32h743,board-xh-h743
```

F405：

```sh
cargo +stable build --release --no-default-features --features skyward-mini,platform-stm32f405,board-kestrel-f405
```

F407：

```sh
cargo +stable build --release --no-default-features --features skyward-mini,platform-stm32f407,board-kestrel-f405
```

F405/F407 共用 Kestrel F4 Board 描述；平台 feature 选择具体芯片实现。

## 边界

- Mini 是运行配置，不改变 KestrelOS 通用内核定位。
- 不代表三个目标均已完成本次版本的实机回归。
- 生成飞控固件时，在 Mini 配置之上增加 SKYWARD Flight 应用层；不得把姿态估计、控制律、传感器融合或飞行模式塞入 Kernel。
