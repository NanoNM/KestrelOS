//! STM32H743 HAL 的串口适配器（`Serial` + `embedded_io`）。
//!
//! 2026-12-26 新增（H7 全层级完善阶段）。底层是 `platform::stm32h743::uart`
//! （USART v2：`CR1/CR2/CR3/BRR/ISR/ICR/TDR/RDR/PRESC`），**不是** F4 的 `SR/DR` 路径。
//!
//! # 能力（如实）
//!
//! - 只做 **轮询**：`embedded_io::{ErrorType, Write, Read, ReadReady, WriteReady}`。
//! - `read` 是**有界自旋**（不让出 CPU）：等到 `RXNE` 或自旋上限后取最多 `buf.len()` 个字节；
//!   自旋超限返回 `Err(HalError::Timeout)`，不注册中断。
//! - **没有**中断驱动、**没有** DMA、**没有** TX/RX 环形缓冲（F4 的 `queue_write`/`read_block`
//!   等能力在 H7 上不存在，不做空壳假装实现）。
//! - **未实机验证**：没有任何串口设备接入本板，收发时序/波特率误差均为 `NOT VERIFIED`。
//!
//! # 所有权
//!
//! 构造占用 USART 实例 + TX/RX 两个引脚并登记回收记录（任务退役时自动释放）；
//! `Drop` 只释放占用、**不**关外设（保守，避免误关别人刚打开的实例）；
//! `close()` 显式 `CR1=0` + 关时钟门控 + 引脚恢复高阻 + 释放占用。

use crate::hal::pin::{PeripheralClaim, PeripheralKind, PinClaim};
use crate::hal::reclaim::Tracked;
use crate::hal::HalError;
use crate::platform::stm32h743::uart;
use crate::platform::Pin;

use super::map_uart_error;
use super::ownership::{claim_pin, pack, pin_code, release_pin_key, release_usart, track};

/// 默认读自旋上限（约 2×10⁶ 次循环；64 MHz 下数百毫秒量级，**未实测**）。
const DEFAULT_SPIN_LIMIT: u32 = 2_000_000;

/// HAL 串口（轮询，`!Copy`/`!Clone`）。
pub struct Serial {
    uart: uart::Uart,
    tx: Pin,
    rx: Pin,
    claims: [PinClaim; 2],
    instance: PeripheralClaim,
    reclaim: Option<Tracked>,
    spin_limit: u32,
}

impl Serial {
    /// 以 8N1 初始化 `inst` 的 `tx`/`rx`（占用实例 + 两个引脚）。
    pub fn init(inst: uart::Instance, tx: Pin, rx: Pin, baud: u32) -> Result<Self, HalError> {
        Self::init_cfg(inst, tx, rx, crate::platform::config::UartConfig::new(baud))
    }

    /// 统一配置入口（`UartConfig`：波特率 + 字长 + 校验 + 停止位）。
    pub fn init_cfg(
        inst: uart::Instance,
        tx: Pin,
        rx: Pin,
        cfg: crate::platform::config::UartConfig,
    ) -> Result<Self, HalError> {
        let idx = inst.index();
        let instance = PeripheralClaim::claim(PeripheralKind::Usart, idx - 1)?;
        let claims = [claim_pin(tx)?, claim_pin(rx)?];
        let uart = uart::init_cfg(inst, tx, rx, cfg).map_err(map_uart_error)?;
        let reclaim = track(pack([idx, pin_code(tx), pin_code(rx), 0]), release_usart);
        Ok(Self {
            uart,
            tx,
            rx,
            claims,
            instance,
            reclaim,
            spin_limit: DEFAULT_SPIN_LIMIT,
        })
    }

    /// 覆盖读自旋上限（`0` = 只做一次非阻塞尝试）。
    pub fn with_spin_limit(mut self, spins: u32) -> Self {
        self.spin_limit = spins;
        self
    }

    /// 底层平台串口（只读诊断：`BRR`/`ISR`/`CR1` 读回）。
    pub fn raw(&self) -> &uart::Uart {
        &self.uart
    }

    /// 实例。
    pub fn instance(&self) -> uart::Instance {
        self.uart.instance()
    }

    /// 按 `BRR` 反算的实际波特率（数学换算，**未实测**）。
    pub fn effective_baud(&self) -> u32 {
        self.uart.effective_baud()
    }

    /// 非阻塞读一个字节（`None` = 当前无数据）。
    pub fn try_read_byte(&self) -> Option<u8> {
        self.uart.try_read_byte()
    }

    /// 溢出标志（`ISR.ORE`）：上次读取前有新字节未被取走。
    pub fn overrun(&self) -> bool {
        self.uart.overrun()
    }

    /// 清错误/空闲/完成标志。
    pub fn clear_errors(&self) {
        self.uart.clear_errors();
    }

    /// 显式关闭：`CR1=0` + 关时钟门控 + 引脚高阻 + 释放占用。
    pub fn close(self) -> Result<(), HalError> {
        let key = pack([
            self.uart.instance().index(),
            pin_code(self.tx),
            pin_code(self.rx),
            0,
        ]);
        self.uart.deinit();
        crate::kernel::port::critical(|| {
            release_usart(key);
            release_pin_key(pack([pin_code(self.tx), 0, 0, 0]));
            release_pin_key(pack([pin_code(self.rx), 0, 0, 0]));
        });
        core::mem::forget(self);
        Ok(())
    }
}

impl crate::hal::reclaim::TrackedResource for Serial {
    fn token(&self) -> Option<&Tracked> {
        self.reclaim.as_ref()
    }
}

impl embedded_io::ErrorType for Serial {
    type Error = HalError;
}

impl embedded_io::Write for Serial {
    /// 逐字节等 `TXE` 写入；写入 0 字节且 `buf` 非空 → `Err(HalError::Busy)`。
    fn write(&mut self, buf: &[u8]) -> Result<usize, Self::Error> {
        let n = self.uart.write(buf);
        if n == 0 && !buf.is_empty() {
            return Err(HalError::Busy);
        }
        Ok(n)
    }

    /// 等最后一个字节移出移位寄存器（`ISR.TC`）。
    fn flush(&mut self) -> Result<(), Self::Error> {
        if self.uart.flush() {
            Ok(())
        } else {
            Err(HalError::Timeout)
        }
    }
}

impl embedded_io::Read for Serial {
    /// 有界自旋：等到第一个字节后尽量取满 `buf`；超限 → `Err(HalError::Timeout)`。
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Self::Error> {
        if buf.is_empty() {
            return Ok(0);
        }
        let mut n = 0u32;
        let first = loop {
            if let Some(b) = self.uart.try_read_byte() {
                break b;
            }
            n = n.wrapping_add(1);
            if n >= self.spin_limit {
                return Err(HalError::Timeout);
            }
            core::hint::spin_loop();
        };
        buf[0] = first;
        let mut got = 1usize;
        while got < buf.len() {
            match self.uart.try_read_byte() {
                Some(b) => {
                    buf[got] = b;
                    got += 1;
                }
                None => break,
            }
        }
        Ok(got)
    }
}

impl embedded_io::ReadReady for Serial {
    /// 只查 `ISR.RXNE`，不取数据。
    fn read_ready(&mut self) -> Result<bool, Self::Error> {
        Ok(self.uart.rx_ready())
    }
}

impl embedded_io::WriteReady for Serial {
    /// 只查 `ISR.TXE`。
    fn write_ready(&mut self) -> Result<bool, Self::Error> {
        Ok(self.uart.tx_ready())
    }
}
