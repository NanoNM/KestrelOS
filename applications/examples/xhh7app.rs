//! XH-H743 最小应用：把 BMP388 的校准块（0x31 起 21 字节）经 HAL I2C 读出，
//! 用驱动的 `CalibrationData::from_bytes` 解析，并把**原始字节 + 解析结果（f32 的位模式）**
//! 打到 RTT，用于核对系数解码（浮点格式化在 no_std 下太重，所以打 `to_bits()` 十六进制）。
//!
//! 起草：2026-12-26（kestrel-dev），`xhh7app.rs` 原本是用户留的空文件，这里先放最小可跑内容。
//!
//! 数据流：`Board.split()` → `I2c1Resource::into_i2c_default()`（HAL 句柄，PB6/PB7，100 kHz）
//! → `embedded_hal::i2c::I2c::transaction`（写寄存器地址 + repeated START 读 N 字节）
//! → `drivers::official::bmp388::calibration::CalibrationData::from_bytes`。

use super::DeviceSlot;
use crate::board::{self, HalI2cBus, I2c1Resource, HAL_DELAY};
use crate::drivers::official::barometer::bmp388::{Config,Bmp388,Error as BMPError};
use crate::hal::{SharedI2c, SharedSlot};

use crate::tasks::*;

/// I2C1 总线句柄 + 器件 7 位地址的一次性交接槽（由 `start()` 放入、任务入口取走一次）。
static I2C_SLOT: DeviceSlot<(HalI2cBus, u8)> = DeviceSlot::new();
/// 共享总线：发布一次、全工程可共享（M3-4-C C2 的 `hal::slot::SharedSlot`）。
static I2C_BUS: SharedSlot<SharedI2c<HalI2cBus>> = SharedSlot::new();

/// 采样周期（毫秒）——Application 决定。
const SAMPLE_PERIOD_MS: u32 = 200;
/// 连续失败后的退避（毫秒）——Application 的错误策略。
const BACKOFF_MS: u32 = 1_000;

#[unsafe(no_mangle)]
extern "C" fn baro_task(_param: *mut u8) -> ! {
    let Some((bus, addr7)) = I2C_SLOT.take() else {
        crate::kprintln!("[baro] I2C1 资源未分配");
        loop {
            delay_ms(BACKOFF_MS);
        }
    };
    //查询i2c总线状态 没有就手动发布 有 就take过来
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
    // 使用默认配置
    let cfg = Config::default();
    // 创建气压计实例
    let mut baro: Bmp388<crate::hal::i2c::I2cDevice<'_, crate::hal::stm32h743::I2c>, _> = match Bmp388::new(shared.device(addr7), HAL_DELAY, cfg) {
        Ok(d) => d,
        Err(e) => {
            crate::kprintln!("[baro] 配置非法: {:?}", e);
            loop {
                delay_ms(BACKOFF_MS);
            }
        }
    };
    crate::kprintln!("[baro] BMP388 @0x{:02X} 目标配置: {:?}", addr7, cfg);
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

    match baro.identify() {
        Ok(id) => {
            crate::kprintln!(
                "[baro] BMP388 识别成功 CHIP_ID=0x{:02X}",
                id.chip_id
            );
        }
        Err(e) => {
            crate::kprintln!("[baro] BMP388 识别失败: {}", e);
            loop {
                delay_ms(BACKOFF_MS);
            }
        }
    }


    loop {
        match baro.sample() {
            Ok(data) => {
                crate::kprintln!(
                    "[baro] 温度: {:.2} °C | 气压: {:.2} Pa",
                    data.temperature,
                    data.pressure
                );
            }
            Err(e) => {
                crate::kprintln!("[baro] 采样失败: {}", e);
            }
        }
        delay_ms(1000);
    }
}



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


// /// BMP388 的 7 位地址（SDO 拉低；Board 器件表 `baro0` 也写着 0x76）。
// const BMP388_ADDR: u8 = 0x76;
// /// CHIP_ID 寄存器（预期 0x50）。
// const REG_CHIP_ID: u8 = 0x00;
// /// 误差/状态/电源/过采样/输出速率/滤波寄存器（打印当前值，便于确认默认配置）。
// const REG_ERR_REG: u8 = 0x02;
// const REG_STATUS: u8 = 0x03;
// const REG_PWR_CTRL: u8 = 0x1B;
// const REG_OSR: u8 = 0x1C;
// const REG_ODR: u8 = 0x1D;
// const REG_CONFIG: u8 = 0x1F;
// /// 校准数据起始地址与长度（0x31..=0x45）。
// const REG_CALIB: u8 = 0x31;
// const CALIB_LEN: usize = 21;

// /// 静置后再读一次（避免上电瞬间读到全 0）。
// const SETTLE_MS: u32 = 100;
// /// 打印完后的空闲间隔（任务保持存活，不退出）。
// const IDLE_MS: u32 = 1_000;

// /// I2C1 资源槽（`start()` 放入、任务入口取走一次）。
// static I2C_SLOT: DeviceSlot<HalI2cBus> = DeviceSlot::new();

// /// 写 1 字节寄存器地址后 repeated START 读 `buf.len()` 字节。
// fn read_regs(bus: &mut HalI2cBus, reg: u8, buf: &mut [u8]) -> Result<(), crate::hal::HalError> {
//     use embedded_hal::i2c::{I2c, Operation};
//     bus.transaction(BMP388_ADDR, &mut [Operation::Write(&[reg]), Operation::Read(buf)])
// }

// /// 入口：由 `applications::main` 在板级资源就绪后调用一次。
// pub fn start(i2c1: I2c1Resource) -> bool {
//     let bus = match i2c1.into_i2c_default() {
//         Ok(b) => b,
//         Err(e) => {
//             crate::kprintln!("[xhh7app] I2C1 初始化失败: {:?}", e);
//             return false;
//         }
//     };
//     if !I2C_SLOT.put(bus) {
//         crate::kprintln!("[xhh7app] I2C1 资源槽重复分配");
//         return false;
//     }
//     task_create(calib_task, "bmp388_calib", 1024, core::ptr::null_mut(), 2)
// }

// /// 校准块转储任务：读 CHIP_ID + 配置寄存器 + 21 字节校准块 → `from_bytes` 解析 → 打印。
// #[unsafe(no_mangle)]
// extern "C" fn calib_task(_param: *mut u8) -> ! {
//     let Some(mut bus) = I2C_SLOT.take() else {
//         crate::kprintln!("[xhh7app] I2C1 资源未分配");
//         loop {
//             delay_ms(IDLE_MS);
//         }
//     };

//     delay_ms(SETTLE_MS);

//     // 1) 身份：CHIP_ID（0x00）+ 相邻的 REV_ID（0x01）。
//     let mut id = [0u8; 2];
//     match read_regs(&mut bus, REG_CHIP_ID, &mut id) {
//         Ok(()) => crate::kprintln!(
//             "[xhh7app] chip_id={:#04x} rev_id={:#04x} (expect chip_id=0x50)",
//             id[0],
//             id[1]
//         ),
//         Err(e) => crate::kprintln!("[xhh7app] 读 CHIP_ID 失败: {:?}", e),
//     }

//     // 2) 当前配置（默认值，供后续 init() 对照）。
//     let mut cfg = [0u8; 6];
//     let mut cfg_ok = true;
//     for (i, reg) in [
//         REG_ERR_REG,
//         REG_STATUS,
//         REG_PWR_CTRL,
//         REG_OSR,
//         REG_ODR,
//         REG_CONFIG,
//     ]
//     .iter()
//     .enumerate()
//     {
//         let mut one = [0u8; 1];
//         match read_regs(&mut bus, *reg, &mut one) {
//             Ok(()) => cfg[i] = one[0],
//             Err(_) => cfg_ok = false,
//         }
//     }
//     if cfg_ok {
//         crate::kprintln!(
//             "[xhh7app] cfg err_reg={:#04x} status={:#04x} pwr_ctrl={:#04x} osr={:#04x} odr={:#04x} config={:#04x}",
//             cfg[0],
//             cfg[1],
//             cfg[2],
//             cfg[3],
//             cfg[4],
//             cfg[5]
//         );
//     } else {
//         crate::kprintln!("[xhh7app] 读配置寄存器有失败项");
//     }

//     // 3) 校准块（0x31 起 21 字节）：打印原始字节 + 用驱动的 from_bytes 解析。
//     let mut raw = [0u8; CALIB_LEN];
//     match read_regs(&mut bus, REG_CALIB, &mut raw) {
//         Ok(()) => {
//             crate::kprintln!(
//                 "[xhh7app] calib_raw[0x31..0x46]={:02x?}",
//                 raw
//             );
//             let c = crate::drivers::official::bmp388::calibration::CalibrationData::from_bytes(&raw);
//             // f32 位模式（十六进制）：与参考实现逐位比对用，避免 no_std 浮点格式化。
//             crate::kprintln!(
//                 "[xhh7app] calib_bits t1={:#010x} t2={:#010x} t3={:#010x} p1={:#010x} p2={:#010x} p3={:#010x} p4={:#010x}",
//                 c.t1.to_bits(),
//                 c.t2.to_bits(),
//                 c.t3.to_bits(),
//                 c.p1.to_bits(),
//                 c.p2.to_bits(),
//                 c.p3.to_bits(),
//                 c.p4.to_bits()
//             );
//             crate::kprintln!(
//                 "[xhh7app] calib_bits p5={:#010x} p6={:#010x} p7={:#010x} p8={:#010x} p9={:#010x} p10={:#010x} p11={:#010x}",
//                 c.p5.to_bits(),
//                 c.p6.to_bits(),
//                 c.p7.to_bits(),
//                 c.p8.to_bits(),
//                 c.p9.to_bits(),
//                 c.p10.to_bits(),
//                 c.p11.to_bits()
//             );
//         }
//         Err(e) => crate::kprintln!("[xhh7app] 读校准块失败: {:?}", e),
//     }

//     // 4) 保持任务存活（不退出、不重新配置设备）。
//     crate::kprintln!("[xhh7app] dump 完成，进入空闲");
//     loop {
//         delay_ms(IDLE_MS);
//     }
// }
