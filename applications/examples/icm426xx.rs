//! file name icm426xx.rs
//! 任务：ICM42688 六轴传感器（陀螺仪 + 加速度计）驱动演示。
//! 

use super::DeviceSlot;
use crate::board::{Spi1Resource, Spi4Resource};
use crate::hal::stm32h743::DwtDelay;
use crate::{kprint, tasks::*};

// use crate::drivers::official::imu::icm426xx;
use crate::drivers::thirdParty::imu::icm426xx::{Device, Error, ICM42688, Ready,Config,register_bank, fifo};
use crate::drivers::thirdParty::imu::icm426xx::{
    Uninitialized, Icm42688p,
};

// 测试流程：
static SPI1_SLOT: DeviceSlot<Spi1Resource> = DeviceSlot::new();
static SPI4_SLOT: DeviceSlot<Spi4Resource> = DeviceSlot::new();

fn run_demo<SPI, DEV>(
    imu: &mut ICM42688<SPI, Ready, DEV>,
) -> Result<(), Error<SPI::Error>>
where
    SPI: embedded_hal::spi::SpiDevice<u8>,
    DEV: Device,
{
    const MAX_DRAIN_PACKETS: usize = 128;

    let mut bank = imu.ll().bank::<{ register_bank::BANK0 }>();
    let who_am_i = bank.who_am_i().read()?;
    crate::kprintln!("[imu1] CHIP_ID={:?}", who_am_i);

    let mut overflow_count = 0u32;
    let mut read_error_count = 0u32;
    let mut report_ticks = 0u32;

    loop {
        let mut latest_sample = None;
        let mut drained = 0usize;

        while drained < MAX_DRAIN_PACKETS {
            match imu.read_sample() {
                Ok(Some((sample, more_data))) => {
                    latest_sample = Some(sample);
                    drained += 1;

                    if !more_data {
                        break;
                    }
                }

                Ok(None) => break,

                Err(Error::FifoOverflow) => {
                    overflow_count += 1;

                    if let Err(e) = imu.reset_fifo() {
                        crate::kprintln!(
                            "[imu1] FIFO reset failed: {:?}",
                            e
                        );
                    }

                    break;
                }

                Err(e) => {
                    read_error_count += 1;
                    crate::kprintln!(
                        "[imu1] FIFO read error: {:?}",
                        e
                    );
                    break;
                }
            }
        }

        // 每 100 次循环（约 1 秒）输出一次诊断
        report_ticks += 1;

        if report_ticks >= 100 {
            report_ticks = 0;

            if let Some(sample) = latest_sample {
                crate::kprintln!(
                    "[imu1] ACC={:?} GYRO={:?} TEMP={:.2}C",
                    sample.accel,
                    sample.gyro,
                    sample.temperature_celsius
                );
            }

            crate::kprintln!(
                "[imu1] drained={} overflow={} read_errors={}",
                drained,
                overflow_count,
                read_error_count
            );
        }

        delay_ms(10);
    }
}

// 1. 初始化 SPI1，Mode 0
// 2. 配置 PA4 为 CS，高电平空闲
// 3. 初始化 ICM42688
// 4. 读取 WHO_AM_I
// 5. 配置加速度计、陀螺仪和 FIFO
// 6. 循环读取 FIFO
// 7. 解析六轴数据并输出

const ICM42688_WHO_AM_I: u8 = 0x75;
const ICM42688_DEVICE_ID: u8 = 0x47;

// FIFO 数据格式由驱动的 FifoPacket4 负责解析。
// 不在应用层重复实现寄存器和数据包协议。
/// 启动任务（由 `applications/mod.rs` 在 `app-imu1` feature 下调用）。
pub fn start(
    spi1: Spi1Resource,
    spi4: Spi4Resource,
) -> bool {
    if !SPI1_SLOT.put(spi1) {
        crate::kprintln!("[imu1] SPI1 资源槽重复分配");
        return false;
    }

    if !SPI4_SLOT.put(spi4) {
        crate::kprintln!("[imu2] SPI4 资源槽重复分配");
        return false;
    }

    if !task_create(imu1_task, "imu1", 1024, core::ptr::null_mut(), 2) {
        crate::kprintln!("[imu1] 任务创建失败");
        return false;
    }

    if !task_create(imu2_task, "imu2", 1024, core::ptr::null_mut(), 2) {
        crate::kprintln!("[imu2] 任务创建失败");
        return false;
    }

    true
}

#[unsafe(no_mangle)]
extern "C" fn imu1_task(_param: *mut u8) -> ! {

    // 初始化 SPI1 资源 
    let Some(spi1) = SPI1_SLOT.take() else {
        crate::kprintln!("[imu1] SPI1 资源未分配");
        idle()
    };
    let spi_device = match spi1.into_device_default() {
        Ok(d) => d,
        Err(e) => {
            crate::kprintln!("[imu1] SPI1 初始化失败: {:?}", e);
            idle()
        }
    };
    
    let imu1 = ICM42688::<_, Uninitialized, Icm42688p>::new(spi_device);
    let mut imu1 = match imu1.initialize(DwtDelay, Config::default()) {
        Ok(imu) => imu,
        Err(e) => {
            crate::kprintln!("[imu1] 初始化失败: {:?}", e);
            idle();
        }
    };

     if let Err(e) = run_demo(&mut imu1) {
        crate::kprintln!("[imu1] RESULT: FAIL ({:?})", e);
    }


    idle()
}
#[unsafe(no_mangle)]
extern "C" fn imu2_task(_param: *mut u8) -> ! {

    // 初始化 SPI4
    let Some(spi4) = SPI4_SLOT.take() else {
        crate::kprintln!("[imu2] SPI4 资源未分配");
        idle()
    };
    let spi_device = match spi4.into_device_default() {
        Ok(d) => d,
        Err(e) => {
            crate::kprintln!("[imu2] SPI4 初始化失败: {:?}", e);
            idle()
        }
    };
    let imu2 = ICM42688::<_, Uninitialized, Icm42688p>::new(spi_device);
    let mut imu2 = match imu2.initialize(DwtDelay, Config::default()) {
        Ok(imu) => imu,
        Err(e) => {
            crate::kprintln!("[imu2] 初始化失败: {:?}", e);
            idle();
        }
    };
    if let Err(e) = run_demo(&mut imu2) {
        crate::kprintln!("[imu2] RESULT: FAIL ({:?})", e);
    }

    idle()
}

fn idle() -> ! {
    loop {
        delay_ms(1_000);
    }
}