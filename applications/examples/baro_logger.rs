//! 官方示例：DPS310 气压计周期采样（**Application 层**，仅 F405 板；M3-4-D）。
//!
//! # 这个示例演示什么
//!
//! 完整的 `Board → HAL → Driver → Application` 数据流（`docs/architecture/m3-4-driver-design.md`）：
//!
//! ```text
//! Board.devices()  →  找到 driver=="dps310" 的条目，读它的 link.addr7 = 0x76（连接事实）
//! Board.split()    →  i2c1 资源（Board 交给应用的外设句柄）
//! I2c1Resource::into_i2c_default()  → HAL 总线句柄（引脚 PB8/PB7、100 kHz 由 Board/Platform 定）
//! hal::SharedI2c::new(bus) + SharedSlot::publish  → 共享总线（发布一次、取 'static 引用）
//! shared.device(0x76)  → 已绑定地址的设备句柄（驱动不需要知道地址）
//! Dps310::new(dev, HalDelay, Config::default())  → 驱动实例（**纯值，不访问总线**）
//! baro.identify() / baro.init()  → **应用显式初始化**（Q9：Board/Runtime 不自动初始化）
//! baro.sample()  → 温度（m°C）+ 压力（Pa），失败按应用自己的错误策略恢复
//! ```
//!
//! # 应用层的决定（不越界）
//!
//! - **采样周期**（`SAMPLE_PERIOD_MS`）与失败退避属于 Application，不写进 Driver 的 `Config`；
//! - **协议配置**用 `Config::default()`（连续模式、4 Hz、8× 过采样），要改精度/采样率就改这里；
//! - **错误策略**：设备错误先 `baro.recover()`；总线类错误再 `shared.recover()`（HAL 的总线级
//!   恢复 = SWRST + 重写配置）；连续失败则退避 1 s 再试，不放弃任务、不静默吞错。
//!
//! # 不做什么
//!
//! 不碰寄存器/引脚常量（`run.sh --check` 的 `applications/` 纯度检查），不自己 `Board::claim()`，
//! 不替 Driver 决定寄存器序列。

use super::DeviceSlot;
use crate::board::{self, HalI2cBus, HAL_DELAY};
use crate::drivers::official::dps310::{Config, Dps310, Error as DpsError};
use crate::hal::{SharedI2c, SharedSlot};
use crate::tasks::*;

/// 采样周期（毫秒）——Application 决定。
const SAMPLE_PERIOD_MS: u32 = 200;
/// 连续失败后的退避（毫秒）——Application 的错误策略。
const BACKOFF_MS: u32 = 1_000;

/// I2C1 总线句柄 + 器件 7 位地址的一次性交接槽（由 `start()` 放入、任务入口取走一次）。
static I2C_SLOT: DeviceSlot<(HalI2cBus, u8)> = DeviceSlot::new();
/// 共享总线：发布一次、全工程可共享（M3-4-C C2 的 `hal::slot::SharedSlot`）。
static I2C_BUS: SharedSlot<SharedI2c<HalI2cBus>> = SharedSlot::new();

/// 打印一条样本：温度按 `±X.XXX C` 展开（用整数运算，不引入浮点格式化）。
fn print_sample(seq: u32, milli_celsius: i32, pascal: i32) {
    let sign = if milli_celsius < 0 { "-" } else { "" };
    let abs = milli_celsius.unsigned_abs();
    crate::kprintln!(
        "[baro] #{} T={}{}.{:03}C P={}Pa",
        seq,
        sign,
        abs / 1000,
        abs % 1000,
        pascal
    );
}

/// 气压计任务：取资源 → 建共享总线 → 建驱动 → 显式初始化 → 周期采样（含错误恢复）。
#[unsafe(no_mangle)]
extern "C" fn baro_task(_param: *mut u8) -> ! {
    let Some((bus, addr7)) = I2C_SLOT.take() else {
        crate::kprintln!("[baro] I2C1 资源未分配");
        loop {
            delay_ms(BACKOFF_MS);
        }
    };

    // 共享总线：发布一次，取 'static 引用（此后总线只能经 SharedI2c 访问，事务整段持锁）。
    if !I2C_BUS.publish(SharedI2c::new(bus)) {
        crate::kprintln!("[baro] 共享总线重复发布");
        loop {
            delay_ms(BACKOFF_MS);
        }
    }
    let Some(shared) = I2C_BUS.get() else {
        crate::kprintln!("[baro] 共享总线尚未发布");
        loop {
            delay_ms(BACKOFF_MS);
        }
    };

    // 协议配置由应用决定；非法配置在 new() 就返回 Err(ConfigError)（不触碰总线）。
    let cfg = Config::default();
    let mut baro = match Dps310::new(shared.device(addr7), HAL_DELAY, cfg) {
        Ok(d) => d,
        Err(e) => {
            crate::kprintln!("[baro] 配置非法: {}", e);
            loop {
                delay_ms(BACKOFF_MS);
            }
        }
    };
    crate::kprintln!("[baro] DPS310 @0x{:02X} 目标配置: {:?}", addr7, cfg);

    // 显式初始化（由应用执行；失败按次数放弃，绝不静默继续）。
    let mut init_attempts = 0u32;
    loop {
        match baro.init() {
            Ok(()) => break,
            Err(e) => {
                init_attempts += 1;
                crate::kprintln!("[baro] init 失败(第 {} 次): {}", init_attempts, e);
                if init_attempts >= 3 {
                    crate::kprintln!("[baro] 放弃初始化（检查接线/地址/器件型号）");
                    loop {
                        delay_ms(BACKOFF_MS);
                    }
                }
                delay_ms(100);
            }
        }
    }

    // 实机证据要看的内容：身份、真实校准系数（不是默认值/伪造值）。
    if let Some(id) = baro.identity() {
        crate::kprintln!(
            "[baro] 身份: PROD_ID=0x{:02X} REV_ID=0x{:02X} (0x0D=0x{:02X})",
            id.product_id,
            id.revision_id,
            id.raw
        );
    }
    if let Some(c) = baro.coefficients() {
        crate::kprintln!(
            "[baro] 校准: c0={} c1={} c00={} c10={} c01={} c11={} c20={} c21={} c30={}",
            c.c0,
            c.c1,
            c.c00,
            c.c10,
            c.c01,
            c.c11,
            c.c20,
            c.c21,
            c.c30
        );
    }

    // 周期采样：成功就打印，失败按应用策略恢复。
    let mut seq = 0u32;
    let mut failures = 0u32;
    loop {
        match baro.sample() {
            Ok(sample) => {
                failures = 0;
                seq += 1;
                print_sample(
                    seq,
                    sample.temperature.milli_celsius(),
                    sample.pressure.pascal(),
                );
            }
            Err(e) => {
                failures += 1;
                crate::kprintln!("[baro] 采样失败(#{}): {}", failures, e);
                // 总线类错误先做总线级恢复（HAL 能力），再做设备级恢复（= 重新 init）。
                if matches!(e, DpsError::Bus(_)) {
                    match shared.recover() {
                        Ok(()) => crate::kprintln!("[baro] 总线已恢复（SWRST + 重写配置）"),
                        Err(be) => crate::kprintln!("[baro] 总线恢复失败: {:?}", be),
                    }
                }
                match baro.recover() {
                    Ok(()) => crate::kprintln!("[baro] 设备已恢复（重新初始化成功）"),
                    Err(e2) => {
                        crate::kprintln!("[baro] 设备恢复失败: {}", e2);
                        delay_ms(BACKOFF_MS);
                        continue;
                    }
                }
            }
        }
        delay_ms(SAMPLE_PERIOD_MS);
    }
}

/// 创建气压计任务：消费 Board 的 I2C1 资源 + 器件表里的 7 位地址。
///
/// 返回 `false` 表示资源/任务创建失败（调用方应在启动日志里体现，而不是静默忽略）。
pub fn start(i2c1: board::I2c1Resource, addr7: u8) -> bool {
    let bus = match i2c1.into_i2c_default() {
        Ok(b) => b,
        Err(e) => {
            crate::kprintln!("[baro] I2C1 初始化失败: {:?}", e);
            return false;
        }
    };
    if !I2C_SLOT.put((bus, addr7)) {
        crate::kprintln!("[baro] 设备槽重复分配");
        return false;
    }
    task_create(baro_task, "baro", 1024, core::ptr::null_mut(), 2)
}
