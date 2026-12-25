//! 平台无关的**所有权簿记**（HAL 适配器共用）。
//!
//! 各芯片适配器（`hal::stm32f4`、`hal::stm32h743`）都需要做同一件机械的事：把资源编码成
//! 32 位注册表 key、占用引脚、在任务终止回收时按 key 解码回资源。这里放**共用**的那部分；
//! 每个芯片只剩"释放某个外设时还要归还哪些引脚 / 关哪个时钟"这张表（`release_*` 函数）
//! 留在各自适配器里（芯片相关，不能共用）。

use crate::hal::pin::PinClaim;
use crate::hal::reclaim::{Releaser, Tracked};
use crate::hal::HalError;
use crate::platform::{Pin, Port};

/// 把 4 个字节打包成 32 位回收键（低字节在前：`b[0]` 在 bit0..7）。
pub fn pack(b: [u8; 4]) -> u32 {
    (b[0] as u32) | ((b[1] as u32) << 8) | ((b[2] as u32) << 16) | ((b[3] as u32) << 24)
}

/// 取回收键的第 `i` 个字节（0..3）。
pub fn key_byte(key: u32, i: u32) -> u8 {
    (key >> (8 * i)) as u8
}

/// 引脚的紧凑编码：高 4 位 = 端口下标（A=0），低 4 位 = 引脚号。
pub fn pin_code(pin: Pin) -> u8 {
    ((pin.port.index() as u8) << 4) | (pin.number & 0x0F)
}

/// 从紧凑编码还原 `(port_index, pin_number)`。
pub fn code_parts(code: u8) -> (u8, u8) {
    (code >> 4, code & 0x0F)
}

/// 把 `(port_index, pin_number)` 转回抽象 `Pin`（超出 A..=K 或引脚号 > 15 → `None`）。
pub fn pin_of(port: u8, number: u8) -> Option<Pin> {
    if number > 15 {
        return None;
    }
    let port = match port {
        0 => Port::A,
        1 => Port::B,
        2 => Port::C,
        3 => Port::D,
        4 => Port::E,
        5 => Port::F,
        6 => Port::G,
        7 => Port::H,
        8 => Port::I,
        9 => Port::J,
        10 => Port::K,
        _ => return None,
    };
    Some(Pin::new(port, number))
}

/// 占用一个引脚（重复占用 → `Err(HalError::Config)`）。
pub fn claim_pin(pin: Pin) -> Result<PinClaim, HalError> {
    PinClaim::claim(pin.port.index() as u8, pin.number)
}

/// 登记一条任务终止回收记录（调度器未启动/表满/ISR 中返回 `None`，句柄照常工作）。
pub fn track(key: u32, release: Releaser) -> Option<Tracked> {
    Tracked::register(key, release)
}
