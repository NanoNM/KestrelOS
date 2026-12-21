//! QEMU mock 板配置（纯常量，明确标注模拟）。

/// 板名。
pub const BOARD_NAME: &str =
    "qemu-mock (simulation only: pins are hal::mock::MockPin, NOT hardware)";

/// 板级配置。
#[derive(Clone, Copy)]
pub struct BoardConfig {
    /// 目标节拍（Hz）。QEMU mps2-an386 的 1 kHz 会被合并，默认平台声明 200 Hz。
    pub tick_hz: u32,
    /// 无外部晶振。
    pub hse_hz: u32,
    /// 无 RTT 控制台（半主机或 16550 UART）。
    pub console_rtt: bool,
    /// LED 数量（mock 引脚）。
    pub led_count: u8,
    /// 是否有按键（mock）。
    pub has_button: bool,
}

/// QEMU mock 板配置。
pub const BOARD_CONFIG: BoardConfig = BoardConfig {
    tick_hz: 200,
    hse_hz: 0,
    console_rtt: false,
    led_count: 2,
    has_button: true,
};
